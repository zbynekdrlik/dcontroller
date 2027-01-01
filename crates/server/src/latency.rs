//! The latency recorder: packet latency per receiver, as Dante Controller's
//! Latency tab shows it, recorded all the time for every receiver on the
//! network (not only while a page looks), into the history store.
//!
//! Every receiver sends its latency in a heartbeat once a second (dstack
//! `latency`): each RX flow slot's largest lateness that second and its
//! cumulative late packets. One thread keeps one listener on the heartbeat
//! group (`latency::Listener`), matches each heartbeat to a listed device by
//! its address and device id, and turns it into a sample per active flow,
//! stamped when it came. Samples are written every [`FLUSH_EVERY`]. Every
//! [`FLOWS_EVERY`] the thread reads each receiver's flows over ARC (latency,
//! channels, sources) and records a changed description; every
//! [`ROLLUP_EVERY`] it rolls the history up.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dstack::arc::client::{REPLY_TIMEOUT, Udp};
use dstack::arc::control;
use dstack::ctl::Requests;
use dstack::discover::Device;
use dstack::latency::{Beat, Listener};
use tracing::{info, warn};

use crate::dante::Shared;
use crate::history::{FlowInfo, Sample, Store, unix_now};

/// How often buffered samples are written.
pub const FLUSH_EVERY: Duration = Duration::from_secs(5);
/// How often a receiver's flows (latency, channels, sources) are read again.
pub const FLOWS_EVERY: Duration = Duration::from_secs(60);
/// How often the device list is looked at again (receivers, addresses).
const LOOK_EVERY: Duration = Duration::from_secs(10);
/// How often the history is rolled up and pruned.
const ROLLUP_EVERY: Duration = Duration::from_secs(60);
/// How long the thread waits for a heartbeat before it looks around.
const TICK: Duration = Duration::from_millis(500);

/// A running heartbeat listener: our address, it, and its heartbeats.
type Listening = (Ipv4Addr, Listener, Receiver<(Ipv4Addr, Beat)>);

/// The flows of a device with their RX channel labels and sources.
pub fn describe(flows: &[control::RxFlow], rx: &[control::RxChannel]) -> BTreeMap<u16, FlowInfo> {
    flows
        .iter()
        .filter(|f| !f.channels.is_empty())
        .map(|f| {
            let fed: Vec<&control::RxChannel> = f
                .channels
                .iter()
                .filter_map(|c| rx.iter().find(|r| r.channel == *c))
                .collect();
            let mut sources: Vec<String> = fed.iter().filter_map(|r| r.tx_device.clone()).collect();
            sources.sort_by_key(|s| s.to_ascii_lowercase());
            sources.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            (
                f.slot,
                FlowInfo {
                    latency_us: f.latency_ns / 1000,
                    rate: f.rate,
                    channels: fed.iter().map(|r| r.label.clone()).collect(),
                    sources,
                },
            )
        })
        .collect()
}

/// The listed device a heartbeat from `from` with `id` belongs to: the
/// device at that address with that device id, or the only device at that
/// address when discovery has no id for it.
pub fn owner(devices: &[Device], from: Ipv4Addr, id: [u8; 8]) -> Option<&Device> {
    let at: Vec<&Device> = devices.iter().filter(|d| *d.arc.ip() == from).collect();
    at.iter()
        .find(|d| d.device_id == Some(id))
        .or_else(|| match at.as_slice() {
            [one] if one.device_id.is_none() => Some(one),
            _ => None,
        })
        .copied()
}

/// One heartbeat's samples at `t` (unix seconds): a peak per active flow
/// (lateness samples at the beat's rate, in µs, as dstack's `Gather`), and
/// the late packets since the last sample stored for that slot (`last`
/// holds each slot's cumulative count; the first heartbeat sets it; a count
/// that went down is a restart, credited nothing, and the new baseline). A heartbeat that stores no sample for a
/// slot (no lateness record, no flow known yet) leaves its count pending.
pub fn beat_samples(
    beat: &Beat,
    active: &BTreeMap<u16, FlowInfo>,
    last: &mut BTreeMap<u16, u32>,
    t: i64,
) -> Vec<Sample> {
    let totals: BTreeMap<u16, u32> = (1u16..).zip(beat.late.iter().flatten().copied()).collect();
    for (&slot, &total) in &totals {
        if active.contains_key(&slot) {
            last.entry(slot).or_insert(total);
        } else {
            // No flow on this slot: its late packets are nobody's.
            last.insert(slot, total);
        }
    }
    let Some((rate, lateness)) = &beat.lateness else {
        return Vec::new();
    };
    (1u16..)
        .zip(lateness)
        .filter(|(slot, _)| active.contains_key(slot))
        .map(|(slot, &samples)| {
            let late = match (totals.get(&slot), last.get(&slot)) {
                (Some(&total), Some(&prev)) => {
                    last.insert(slot, total);
                    // A count that went down: the device started again; what
                    // it counted while starting is not the network's.
                    total.saturating_sub(prev)
                }
                _ => 0,
            };
            Sample {
                slot,
                t,
                peak_us: u32::try_from(u64::from(samples) * 1_000_000 / u64::from((*rate).max(1)))
                    .unwrap_or(u32::MAX),
                late,
            }
        })
        .collect()
}

/// The longest wait between two heartbeats of a running device, seconds:
/// a longer one means it stopped (a restart, a deploy).
pub const STOP_GAP_S: i64 = 2;

/// Passes one heartbeat's samples (`next`, all of one second) on to `out`
/// a heartbeat late: the one before a gap of [`STOP_GAP_S`] or more (the
/// device stopping) and the one after it (starting again) keep their peaks
/// but credit no late packets, which are the restart's, not the network's.
pub fn settle(held: &mut Option<Vec<Sample>>, mut next: Vec<Sample>, out: &mut Vec<Sample>) {
    let Some(t) = next.first().map(|s| s.t) else {
        return;
    };
    if let Some(mut prev) = held.take() {
        if prev.first().is_some_and(|p| t - p.t >= STOP_GAP_S) {
            for s in prev.iter_mut().chain(next.iter_mut()) {
                s.late = 0;
            }
        }
        out.extend(prev);
    }
    *held = Some(next);
}

/// Passes on what [`settle`] holds (the receiver is gone, or the recorder stops).
pub fn release(held: &mut Option<Vec<Sample>>, out: &mut Vec<Sample>) {
    out.extend(held.take().unwrap_or_default());
}

/// Moves the late counts on for a device whose flows are not read yet:
/// nothing is recorded for that time, its late packets included (crediting
/// them later would put them all on one second).
pub fn remember(beat: &Beat, last: &mut BTreeMap<u16, u32>) {
    for (slot, &total) in (1u16..).zip(beat.late.iter().flatten()) {
        last.insert(slot, total);
    }
}

/// How many heartbeats in a row say 0 for a flow that should be running
/// before it gets nothing (#473): one a second. A transmitter that starts
/// again is back sooner, or leaves the subscription unconnected.
pub const SILENT_BEATS: u32 = 10;
/// A receiver not heard for longer is unknown, not silent.
pub const HEARD: Duration = Duration::from_secs(5);

/// A receiver's flows over ARC, and when that read began.
#[derive(Debug, Clone)]
pub struct ReadFlows {
    pub at: Instant,
    pub flows: BTreeMap<u16, FlowInfo>,
}

/// Which flows of one receiver get nothing (#473). A receiver says each
/// second how late a flow's latest packet came; a second without a packet
/// reads 0, and so does a slot without a flow. So a slot counts only once
/// its flows were read after it fell silent and it still feeds a channel:
/// a change of the patch moves a channel to another slot up to a minute
/// before the description here follows.
#[derive(Debug, Default)]
pub struct Quiet {
    /// Per slot that reads 0: since when, and for how many heartbeats.
    zero: BTreeMap<u16, (Instant, u32)>,
    heard: Option<Instant>,
}

impl Quiet {
    /// Counts one heartbeat's samples (one that carries them).
    pub fn beat(&mut self, samples: &[Sample], now: Instant) {
        self.heard = Some(now);
        let zero = |slot: u16| samples.iter().any(|s| s.slot == slot && s.peak_us == 0);
        self.zero.retain(|slot, _| zero(*slot));
        for s in samples.iter().filter(|s| s.peak_us == 0) {
            let z = self.zero.entry(s.slot).or_insert((now, 0));
            z.1 = z.1.saturating_add(1);
        }
    }

    /// The flows that get nothing, by what they feed.
    pub fn silent(&self, read: &ReadFlows, now: Instant) -> Vec<FlowInfo> {
        if self.heard.is_none_or(|at| now.duration_since(at) > HEARD) {
            return Vec::new();
        }
        self.long()
            .filter(|(_, since)| *since <= read.at)
            .filter_map(|(slot, _)| read.flows.get(&slot).cloned())
            .collect()
    }

    /// Whether a slot is silent long enough and the flows, read at `read`,
    /// were not read since it fell silent: they are read again now.
    pub fn asks(&self, read: Instant) -> bool {
        self.long().any(|(_, since)| since > read)
    }

    /// The slots silent for [`SILENT_BEATS`], and since when.
    fn long(&self) -> impl Iterator<Item = (u16, Instant)> + '_ {
        self.zero
            .iter()
            .filter(|(_, (_, beats))| *beats >= SILENT_BEATS)
            .map(|(slot, (since, _))| (*slot, *since))
    }
}

/// Starts the recorder: the heartbeat thread, and the flows thread that
/// keeps each receiver's flows read (so a slow device never holds the
/// heartbeats up).
pub fn start(dante: Shared, store: Arc<Store>, stop: Arc<AtomicBool>) {
    let flows: Flows = Arc::default();
    {
        let (dante, store, stop, flows) = (
            Arc::clone(&dante),
            Arc::clone(&store),
            Arc::clone(&stop),
            Arc::clone(&flows),
        );
        std::thread::Builder::new()
            .name("recorder-flows".into())
            .spawn(move || read_flows_loop(&dante, &store, &stop, &flows))
            .expect("spawn the recorder's flows thread");
    }
    std::thread::Builder::new()
        .name("recorder".into())
        .spawn(move || run(&dante, &store, &stop, &flows))
        .expect("spawn the recorder");
}

/// What the heartbeats and the flows thread tell each other.
#[derive(Default)]
struct Described {
    /// Each receiver's flows as last read, by name (lowercase); shared, so
    /// a heartbeat takes them without copying.
    flows: HashMap<String, Arc<ReadFlows>>,
    /// Receivers whose flows are read again before [`FLOWS_EVERY`] is over
    /// ([`Quiet::asks`]).
    again: BTreeSet<String>,
}

type Flows = Arc<Mutex<Described>>;

/// What the recorder keeps per receiver.
#[derive(Default)]
struct Receiving {
    /// The device's name as discovery lists it (the store matches case aside).
    name: String,
    last_late: BTreeMap<u16, u32>,
    /// The last heartbeat's samples, until the next one (see [`settle`]).
    held: Option<Vec<Sample>>,
    buffer: Vec<Sample>,
    stored: u64,
    quiet: Quiet,
    /// Its flows that get nothing, as last told ([`tell`]).
    silent: Vec<FlowInfo>,
}

/// Tells the device state which flows of `r` get nothing now, when that
/// changed: a write lock a second for every receiver would hold up the pages.
fn tell(dante: &Shared, r: &mut Receiving, now: Vec<FlowInfo>) {
    if now == r.silent {
        return;
    }
    let from = |f: &[FlowInfo]| {
        let mut names: Vec<String> = f.iter().flat_map(|f| f.sources.clone()).collect();
        names.sort();
        names.dedup();
        names.join(", ")
    };
    if now.is_empty() {
        info!(device = %r.name, from = %from(&r.silent), "recorder: every flow receives again, or the receiver is not heard");
    } else {
        warn!(device = %r.name, from = %from(&now), "recorder: nothing arrives on a running flow");
    }
    dante
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .set_silent(&r.name, now.clone());
    r.silent = now;
}

fn run(dante: &Shared, store: &Store, stop: &AtomicBool, flows: &Flows) {
    let mut listening: Option<Listening> = None;
    let mut devices: Vec<Device> = Vec::new();
    let mut state: HashMap<String, Receiving> = HashMap::new();
    let mut looked: Option<Instant> = None;
    let mut flushed = Instant::now();
    let mut rolled = Instant::now();
    match store.catch_up(unix_now()) {
        Ok(()) => info!("recorder: started, history caught up"),
        Err(e) => warn!(error = %e, "recorder: started, catch-up rollup failed"),
    }
    while !stop.load(Ordering::Relaxed) {
        if looked.is_none_or(|t| t.elapsed() >= LOOK_EVERY) {
            looked = Some(Instant::now());
            let (ip, receivers) = {
                let st = dante.read().unwrap_or_else(|e| e.into_inner());
                (st.our_ip(), st.receivers())
            };
            devices = receivers.into_iter().map(|(_, d)| d).collect();
            let names: Vec<String> = devices
                .iter()
                .map(|d| d.name.to_ascii_lowercase())
                .collect();
            state.retain(|key, r| {
                let keep = names.contains(key);
                if !keep {
                    release(&mut r.held, &mut r.buffer);
                    flush(store, r);
                    tell(dante, r, Vec::new());
                    info!(device = %r.name, samples = r.stored, "recorder: receiver gone");
                }
                keep
            });
            // One whose heartbeat stays away is not silent any more: unknown.
            for r in state.values_mut().filter(|r| !r.silent.is_empty()) {
                if r.quiet.heard.is_none_or(|at| at.elapsed() > HEARD) {
                    tell(dante, r, Vec::new());
                }
            }
            // The listener follows our address on the Dante interface.
            if listening.as_ref().map(|(at, _, _)| *at) != ip {
                listening = None;
                if let Some(ip) = ip {
                    match Listener::start(ip) {
                        Ok((l, rx)) => {
                            info!("recorder: listening to heartbeats");
                            listening = Some((ip, l, rx));
                        }
                        Err(e) => warn!(error = %e, "recorder: heartbeat listener not started"),
                    }
                }
            }
        }
        let Some((_, _, rx)) = listening.as_ref() else {
            std::thread::sleep(TICK);
            continue;
        };
        match rx.recv_timeout(TICK) {
            Ok((from, beat)) => {
                if let Some(d) = owner(&devices, from, beat.device_id) {
                    let key = d.name.to_ascii_lowercase();
                    let active = flows
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .flows
                        .get(&key)
                        .cloned();
                    let r = state.entry(key.clone()).or_default();
                    r.name.clone_from(&d.name);
                    let Some(active) = active else {
                        remember(&beat, &mut r.last_late);
                        continue;
                    };
                    // Stamped as it is taken: the beat loop waits on nothing
                    // but the store, and a second written twice is merged.
                    let samples = beat_samples(&beat, &active.flows, &mut r.last_late, unix_now());
                    if beat.lateness.is_some() {
                        let now = Instant::now();
                        r.quiet.beat(&samples, now);
                        if r.quiet.asks(active.at) {
                            let mut f = flows.lock().unwrap_or_else(|e| e.into_inner());
                            f.again.insert(key);
                        }
                        tell(dante, r, r.quiet.silent(&active, now));
                    }
                    settle(&mut r.held, samples, &mut r.buffer);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                warn!("recorder: heartbeat listener ended, starting it again");
                listening = None;
                looked = None;
            }
        }
        if flushed.elapsed() >= FLUSH_EVERY {
            flushed = Instant::now();
            for r in state.values_mut() {
                flush(store, r);
            }
        }
        if rolled.elapsed() >= ROLLUP_EVERY {
            rolled = Instant::now();
            let started = Instant::now();
            match store.rollup(unix_now(), 600) {
                Ok(()) => info!(
                    ms = started.elapsed().as_millis() as u64,
                    "recorder: history rolled up"
                ),
                Err(e) => warn!(error = %e, "recorder: rollup failed"),
            }
        }
    }
    for r in state.values_mut() {
        release(&mut r.held, &mut r.buffer);
        flush(store, r);
    }
    info!("recorder: stopped");
}

/// Keeps every receiver's flows read, one device at a time, each again
/// after [`FLOWS_EVERY`]; records a changed description.
fn read_flows_loop(dante: &Shared, store: &Store, stop: &AtomicBool, flows: &Flows) {
    let seq = AtomicU16::new(1);
    let requests = Requests::default();
    let mut read_at: HashMap<String, Instant> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        let (ip, receivers) = {
            let st = dante.read().unwrap_or_else(|e| e.into_inner());
            (st.our_ip(), st.receivers())
        };
        let names: Vec<String> = receivers
            .iter()
            .map(|(_, d)| d.name.to_ascii_lowercase())
            .collect();
        read_at.retain(|k, _| names.contains(k));
        flows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flows
            .retain(|k, _| names.contains(k));
        if let Some(ip) = ip {
            for (_, d) in &receivers {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let key = d.name.to_ascii_lowercase();
                let again = flows
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .again
                    .remove(&key);
                if !again && read_at.get(&key).is_some_and(|t| t.elapsed() < FLOWS_EVERY) {
                    continue;
                }
                let at = Instant::now();
                read_at.insert(key.clone(), at);
                match read_flows(ip, d, &seq, &requests, stop) {
                    Ok(f) => {
                        let now = unix_now();
                        for (slot, info) in &f {
                            if let Err(e) = store.set_flow(&d.name, *slot, info, now) {
                                warn!(device = %d.name, error = %e, "recorder: flow not stored");
                            }
                        }
                        let mut all = flows.lock().unwrap_or_else(|e| e.into_inner());
                        let before = all.flows.get(&key);
                        if before.is_none_or(|m| m.flows.is_empty()) && !f.is_empty() {
                            info!(device = %d.name, flows = f.len(), "recorder: recording");
                        }
                        all.flows.insert(key, Arc::new(ReadFlows { at, flows: f }));
                    }
                    Err(e) => warn!(device = %d.name, error = %e, "recorder: flows not read"),
                }
            }
        }
        let until = Instant::now() + LOOK_EVERY;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Writes a receiver's buffered samples.
fn flush(store: &Store, r: &mut Receiving) {
    if r.buffer.is_empty() {
        return;
    }
    let n = r.buffer.len() as u64;
    match store.add(&r.name, &r.buffer) {
        Ok(()) => r.stored += n,
        Err(e) => warn!(device = %r.name, error = %e, samples = n, "recorder: samples not stored"),
    }
    r.buffer.clear();
}

/// A receiver's flows over ARC, described.
fn read_flows(
    our: Ipv4Addr,
    d: &Device,
    seq: &AtomicU16,
    requests: &Requests,
    stop: &AtomicBool,
) -> Result<BTreeMap<u16, FlowInfo>, String> {
    let mut udp = Udp::open(our, d.arc, seq, REPLY_TIMEOUT, requests, stop)
        .map_err(|e| format!("socket: {e}"))?;
    let f = control::rx_flows(&mut udp).map_err(|e| format!("RX flows: {e}"))?;
    let rx = control::rx_channels(&mut udp).map_err(|e| format!("RX channels: {e}"))?;
    Ok(describe(&f, &rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flows_get_their_channels_and_sources_and_empty_slots_go() {
        let flows = vec![
            control::RxFlow {
                slot: 1,
                rate: 48000,
                latency_ns: 1_000_000,
                channels: vec![1, 2],
            },
            control::RxFlow {
                slot: 2,
                rate: 48000,
                latency_ns: 250_000,
                channels: vec![],
            },
        ];
        let rx = vec![
            control::RxChannel {
                channel: 1,
                label: "In 1".into(),
                tx_channel: Some("A".into()),
                tx_device: Some("desk".into()),
                status: 9,
            },
            control::RxChannel {
                channel: 2,
                label: "In 2".into(),
                tx_channel: Some("B".into()),
                tx_device: Some("DESK".into()),
                status: 9,
            },
        ];
        let d = describe(&flows, &rx);
        assert_eq!(d.len(), 1);
        let f = &d[&1];
        assert_eq!(f.latency_us, 1000);
        assert_eq!(f.channels, ["In 1", "In 2"]);
        assert_eq!(f.sources, ["desk"]);
    }

    fn dev(name: &str, last: u8, id: Option<u8>) -> Device {
        Device {
            name: name.into(),
            arc: std::net::SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, last), 4440),
            dbc: None,
            cmc: None,
            device_id: id.map(|i| [i; 8]),
            txt: BTreeMap::new(),
        }
    }

    #[test]
    fn late_packets_wait_for_a_heartbeat_that_stores_a_sample() {
        // A heartbeat without a lateness record stores nothing; its late
        // packets wait for the next sample of the slot.
        let active: BTreeMap<u16, FlowInfo> = [(1, FlowInfo::default())].into();
        let mut last = BTreeMap::new();
        let with = |late: u32| Beat {
            device_id: [0; 8],
            lateness: Some((48000, vec![0])),
            late: Some(vec![late]),
        };
        let without = |late: u32| Beat {
            device_id: [0; 8],
            lateness: None,
            late: Some(vec![late]),
        };
        assert_eq!(beat_samples(&with(10), &active, &mut last, 1)[0].late, 0); // the baseline
        assert!(beat_samples(&without(14), &active, &mut last, 2).is_empty());
        // Flows not read yet: nothing is recorded for that time, late packets
        // included (crediting them later spikes one second with packets
        // from a time without peaks); the count moves on.
        remember(&with(16), &mut last);
        assert_eq!(beat_samples(&with(17), &active, &mut last, 4)[0].late, 1);
    }

    #[test]
    fn late_packets_of_a_slot_without_a_flow_are_not_credited_later() {
        // A slot with no flow counts late packets nobody records; once a flow
        // starts there, only the packets since count.
        let none: BTreeMap<u16, FlowInfo> = BTreeMap::new();
        let active: BTreeMap<u16, FlowInfo> = [(1, FlowInfo::default())].into();
        let mut last = BTreeMap::new();
        let beat = |late: u32| Beat {
            device_id: [0; 8],
            lateness: Some((48000, vec![0])),
            late: Some(vec![late]),
        };
        assert!(beat_samples(&beat(0), &none, &mut last, 1).is_empty());
        assert!(beat_samples(&beat(50_000), &none, &mut last, 2).is_empty());
        assert_eq!(
            beat_samples(&beat(50_003), &active, &mut last, 3)[0].late,
            3
        );
    }

    fn music() -> FlowInfo {
        FlowInfo {
            channels: vec!["CG IN L".into(), "CG IN R".into()],
            sources: vec!["songplayer-snv".into()],
            ..FlowInfo::default()
        }
    }

    /// Each slot's peak in one heartbeat.
    fn peaks(of: &[(u16, u32)]) -> Vec<Sample> {
        of.iter()
            .map(|&(slot, peak_us)| Sample {
                slot,
                t: 0,
                peak_us,
                late: 0,
            })
            .collect()
    }

    /// SNV, 1.1.2027, 16:39:37 to 16:55:30 CET: SongPlayer's flow to the FOH
    /// card read 0 every second, the card's other flows as always (#473).
    #[test]
    fn a_flow_that_reads_nothing_is_silent_once_its_flows_were_read_again() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let flows = |read: u64| ReadFlows {
            at: at(read),
            flows: [(1, music()), (3, FlowInfo::default())].into(),
        };
        let mut q = Quiet::default();
        q.beat(&peaks(&[(1, 2031), (3, 62)]), at(1));
        for s in 2..=10 {
            q.beat(&peaks(&[(1, 0), (3, 62)]), at(s));
        }
        assert!(!q.asks(at(0)), "nine seconds are a program that starts");
        q.beat(&peaks(&[(1, 0), (3, 62)]), at(11));
        assert!(q.asks(at(0)), "its flows are read again at once");
        assert!(
            q.silent(&flows(0), at(11)).is_empty(),
            "the flows read before it fell silent may be another patch's"
        );
        assert!(!q.asks(at(12)));
        assert_eq!(q.silent(&flows(12), at(12)), [music()]);
        // The slot no longer feeds anything: unpatched.
        let bare = ReadFlows {
            at: at(12),
            flows: BTreeMap::new(),
        };
        assert!(q.silent(&bare, at(12)).is_empty());
        // One packet is enough: it receives.
        q.beat(&peaks(&[(1, 1958), (3, 62)]), at(13));
        assert!(q.silent(&flows(12), at(13)).is_empty() && !q.asks(at(0)));
    }

    #[test]
    fn a_receiver_that_is_not_heard_is_unknown_and_not_silent() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let read = ReadFlows {
            at: at(12),
            flows: [(1, music())].into(),
        };
        let mut q = Quiet::default();
        for s in 1..=12 {
            q.beat(&peaks(&[(1, 0)]), at(s));
        }
        assert_eq!(q.silent(&read, at(14)), [music()]);
        assert!(q.silent(&read, at(18)).is_empty());
    }

    #[test]
    fn a_heartbeat_belongs_to_the_device_at_its_address_with_its_id() {
        let devs = vec![
            dev("a", 1, Some(1)),
            dev("b", 1, Some(2)),
            dev("c", 2, None),
            dev("d", 3, None),
            dev("e", 3, None),
        ];
        let ip = |l| Ipv4Addr::new(10, 0, 0, l);
        assert_eq!(
            owner(&devs, ip(1), [2; 8]).map(|d| d.name.as_str()),
            Some("b")
        );
        assert_eq!(owner(&devs, ip(1), [9; 8]), None);
        // The only device at the address and no id from discovery: it.
        assert_eq!(
            owner(&devs, ip(2), [7; 8]).map(|d| d.name.as_str()),
            Some("c")
        );
        // Two at one address, no ids: which is unknown.
        assert_eq!(owner(&devs, ip(3), [7; 8]), None);
        assert_eq!(owner(&devs, ip(4), [7; 8]), None);
    }

    #[test]
    fn a_heartbeat_becomes_a_sample_per_active_flow_with_its_late_packets() {
        let active: BTreeMap<u16, FlowInfo> =
            [(1, FlowInfo::default()), (3, FlowInfo::default())].into();
        let beat = |lat: Vec<u32>, late: Vec<u32>| Beat {
            device_id: [0; 8],
            lateness: Some((48000, lat)),
            late: Some(late),
        };
        let mut last = BTreeMap::new();
        // The first heartbeat only sets the counts; 48 samples at 48 kHz = 1000 µs.
        let s = beat_samples(
            &beat(vec![48, 5, 12], vec![7, 0, 0]),
            &active,
            &mut last,
            100,
        );
        assert_eq!(
            s,
            vec![
                Sample {
                    slot: 1,
                    t: 100,
                    peak_us: 1000,
                    late: 0
                },
                Sample {
                    slot: 3,
                    t: 100,
                    peak_us: 250,
                    late: 0
                },
            ]
        );
        let s = beat_samples(
            &beat(vec![24, 5, 0], vec![10, 0, 2]),
            &active,
            &mut last,
            101,
        );
        assert_eq!(
            s[0],
            Sample {
                slot: 1,
                t: 101,
                peak_us: 500,
                late: 3
            }
        );
        assert_eq!(
            s[1],
            Sample {
                slot: 3,
                t: 101,
                peak_us: 0,
                late: 2
            }
        );
        // A count that went down: the device started again. What it counted
        // while starting is the restart, not the network: none is credited,
        // the count since then is the new baseline.
        let s = beat_samples(&beat(vec![0, 0, 0], vec![1, 0, 2]), &active, &mut last, 102);
        assert_eq!(s[0].late, 0);
        let s = beat_samples(&beat(vec![0, 0, 0], vec![4, 0, 2]), &active, &mut last, 103);
        assert_eq!(s[0].late, 3);
        // No lateness record: nothing to store.
        let none = Beat {
            device_id: [0; 8],
            lateness: None,
            late: Some(vec![1]),
        };
        assert!(beat_samples(&none, &active, &mut last, 104).is_empty());
    }

    fn at(t: i64, late: u32) -> Sample {
        Sample {
            slot: 1,
            t,
            peak_us: 100,
            late,
        }
    }

    #[test]
    fn the_heartbeats_around_a_device_stop_credit_no_late_packets() {
        // dstack: iemmixer's deploy stopped its engine at 22:18:31 and it was
        // up at 22:18:33; its last heartbeat before the stop carried 1375
        // late packets. A heartbeat is held until the next one: one followed
        // by a gap (the device stopping) and the one after it (starting
        // again) store their peaks, but no late packets.
        let mut held = None;
        let mut out = Vec::new();
        settle(&mut held, vec![at(100, 2)], &mut out);
        assert!(out.is_empty());
        settle(&mut held, vec![at(101, 3)], &mut out);
        assert_eq!(out, vec![at(100, 2)]);
        settle(&mut held, vec![at(102, 1375)], &mut out);
        // Two seconds without a heartbeat: the device stopped.
        settle(&mut held, vec![at(104, 9)], &mut out);
        settle(&mut held, vec![at(105, 1)], &mut out);
        assert_eq!(out, vec![at(100, 2), at(101, 3), at(102, 0), at(104, 0)]);
        // What is held goes out when the receiver is flushed for good.
        release(&mut held, &mut out);
        assert_eq!(out.last(), Some(&at(105, 1)));
        assert!(held.is_none());
    }
}
