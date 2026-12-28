//! The loss reader (#340): how much audio every dstack device lost since
//! its start, asked with dstack's loss figures request on the Dante leg
//! (dstack #673, `dstack::info::client::loss_figures`) and kept as the
//! newest read per device for `GET /api/losses`, which camera-box's rig
//! test reads before and after its recording.
//!
//! Only a dstack device from v0.6.332 on answers, and only such a one is
//! asked. A device is asked by its id: several share one PC's address, and
//! an ask without an id is answered by any of them.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddrV4;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::{State, losses as api};
use dstack::discover::Device;
use dstack::info::{FlowLosses, LossFigures, client};
use dstack::network_floor::Version;
use tracing::{info, warn};

use crate::dante::Shared;
use crate::history::unix_now;
use crate::infopoll::{Cadence, Heard, Poll};

/// How often an answering device is asked; the counts carry their own time.
const READ_EVERY: Duration = Duration::from_secs(5);
/// How long one request waits for its reply.
const WAIT: Duration = Duration::from_millis(300);
/// How long a device that did not answer waits before it is asked again:
/// short, since only devices that know the request are asked.
const RETRY_QUIET: Duration = Duration::from_secs(30);
/// Unanswered reads in a row after which a device is taken as gone quiet.
const MISSES: u32 = 5;
/// A read older than this is no longer listed, seconds.
const STALE_S: u64 = 60;
/// How long what a device said of its flows stands while that one answer is
/// missing: a network that loses packets loses answers too.
const FLOWS_KEPT: Duration = Duration::from_secs(30);

/// The first dstack that answers.
const FIRST: Version = Version::new(0, 6, 332);

/// The first dstack that says it per RX flow (dstack #710).
const FLOWS: Version = Version::new(1, 4, 0);

/// One device's answers of one round: its counts, and by flow when it
/// knows that request and answered it.
struct Answer {
    figures: LossFigures,
    flows: Option<FlowLosses>,
}

/// How to ask `d`: its id, from a device that knows the request.
fn id_to_ask(d: &Device) -> Option<[u8; 8]> {
    d.device_id.filter(|_| crate::resend::runs(d, FIRST))
}

/// The newest read per device (by its name in lower case), and when; and
/// the reads before it that [`api::Recent`] is counted from (#395).
#[derive(Debug, Default)]
pub struct Reads {
    newest: HashMap<String, (api::LossNode, Instant)>,
    window: HashMap<String, Window>,
    flows: HashMap<String, FlowWindows>,
}

pub type Latest = Arc<RwLock<Reads>>;

impl Deref for Reads {
    type Target = HashMap<String, (api::LossNode, Instant)>;
    fn deref(&self) -> &Self::Target {
        &self.newest
    }
}

impl DerefMut for Reads {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.newest
    }
}

/// One device's reads of the last [`api::RECENT_S`], of one run.
#[derive(Debug, Default)]
struct Window {
    run: u64,
    reads: VecDeque<(Instant, api::RxLosses)>,
}

impl Window {
    /// The read `n` made at `at`: what came and was lost since the oldest
    /// one kept. A new run, and counts that fell, begin anew.
    fn add(&mut self, n: &api::LossNode, at: Instant) -> Option<api::Recent> {
        let fell = |last: &(Instant, api::RxLosses)| {
            n.rx.packets < last.1.packets || n.rx.gaps < last.1.gaps
        };
        if self.run != n.run_start_unix_ms || self.reads.back().is_some_and(fell) {
            self.run = n.run_start_unix_ms;
            self.reads.clear();
        }
        let old = |t: Instant| at.saturating_duration_since(t).as_secs() > api::RECENT_S;
        while self.reads.front().is_some_and(|(t, _)| old(*t)) {
            self.reads.pop_front();
        }
        let recent = self.reads.front().map(|(t, rx)| api::Recent {
            secs: at.saturating_duration_since(*t).as_secs(),
            packets: n.rx.packets - rx.packets,
            gaps: n.rx.gaps - rx.gaps,
            lost_frames: n.rx.lost_frames.saturating_sub(rx.lost_frames),
        });
        self.reads.push_back((at, n.rx.clone()));
        recent
    }
}

/// One flow's counts at a read.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    packets: u64,
    gaps: u64,
    lost_frames: u64,
}

/// One RX flow, by its slot and number: from whom, and its reads of the
/// last [`api::RECENT_S`].
#[derive(Debug)]
struct FlowWindow {
    from: SocketAddrV4,
    /// The device that had the address when these counts were read, by name
    /// and id: a renamed one is the same.
    name: Option<String>,
    id: Option<[u8; 8]>,
    asked_again: u16,
    reads: VecDeque<(Instant, Counts)>,
}

/// One device's flows of the last [`api::RECENT_S`], of one run. A flow
/// that ended stays until its reads are older: what it lost before it was
/// asked for again was lost (dstack #707).
#[derive(Debug, Default)]
struct FlowWindows {
    run: u64,
    /// The read before; `None`: none of this run yet.
    last: Option<Instant>,
    flows: HashMap<(u8, u32), FlowWindow>,
    /// Of flows whose address another device took: what came before stays
    /// the former one's.
    past: Vec<FlowWindow>,
}

impl FlowWindows {
    /// The read `l` made at `at` with `devices` listed: by transmitter, what
    /// came and was lost in the window. A flow begins with counts of 0, so
    /// one that is new since the read before has lost all it counts.
    fn add(&mut self, l: &FlowLosses, at: Instant, devices: &[Device]) -> Vec<api::FromRecent> {
        if self.run != l.run_start_unix_ms {
            *self = FlowWindows {
                run: l.run_start_unix_ms,
                ..FlowWindows::default()
            };
        }
        let last = self.last.replace(at);
        for f in &l.flows {
            let now = Counts {
                packets: f.packets,
                gaps: f.gaps,
                lost_frames: f.lost_frames,
            };
            let begin = |read: Option<(Instant, Counts)>| FlowWindow {
                from: f.transmitter,
                name: None,
                id: None,
                asked_again: 0,
                reads: read.into_iter().collect(),
            };
            let w = self
                .flows
                .entry((f.slot, f.number))
                .or_insert_with(|| begin(last.map(|t| (t, Counts::default()))));
            if let Some(d) = at_flow_control(devices, f.transmitter) {
                let same = |was: &String| {
                    was.eq_ignore_ascii_case(&d.name) || (w.id.is_some() && w.id == d.device_id)
                };
                if w.name.as_ref().is_some_and(|was| !same(was)) {
                    let next = begin(w.reads.back().copied());
                    self.past.push(std::mem::replace(w, next));
                }
                (w.name, w.id) = (Some(d.name.clone()), d.device_id);
            }
            w.asked_again = f.loss_asks;
            w.reads.push_back((at, now));
        }
        let old = |t: Instant| at.saturating_duration_since(t).as_secs() > api::RECENT_S;
        let recent = |w: &mut FlowWindow| {
            while w.reads.front().is_some_and(|(t, _)| old(*t)) {
                w.reads.pop_front();
            }
            !w.reads.is_empty()
        };
        self.flows.retain(|_, w| recent(w));
        self.past.retain_mut(recent);
        for w in self.flows.values_mut().chain(&mut self.past) {
            let mut now = devices.iter().filter(|d| d.device_id == w.id);
            let only = now.next().filter(|_| now.next().is_none());
            if let Some(d) = only.filter(|_| w.id.is_some()) {
                w.name = Some(d.name.clone());
            }
        }
        let mut by_slot: Vec<_> = self.flows.iter().collect();
        by_slot.sort_by_key(|(slot, _)| **slot);
        let mut all: Vec<api::FromRecent> = Vec::new();
        for w in by_slot.into_iter().map(|(_, w)| w).chain(&self.past) {
            let (Some((t, a)), Some((_, b))) = (w.reads.front(), w.reads.back()) else {
                continue;
            };
            let address = w.from.to_string();
            // A device that started again has another port: one all the same.
            let same = |x: &api::FromRecent| match (&x.from, &w.name) {
                (Some(x), Some(name)) => x.eq_ignore_ascii_case(name),
                (None, None) => x.address == address,
                _ => false,
            };
            let i = all.iter().position(same).unwrap_or_else(|| {
                all.push(api::FromRecent {
                    from: w.name.clone(),
                    address: address.clone(),
                    ..api::FromRecent::default()
                });
                all.len() - 1
            });
            let api::FromRecent {
                asked_again,
                recent: r,
                ..
            } = &mut all[i];
            *asked_again = (*asked_again).max(w.asked_again);
            r.secs = r.secs.max(at.saturating_duration_since(*t).as_secs());
            r.packets += b.packets.saturating_sub(a.packets);
            r.gaps += b.gaps.saturating_sub(a.gaps);
            r.lost_frames += b.lost_frames.saturating_sub(a.lost_frames);
        }
        all.sort_by(|a, b| (&a.from, &a.address).cmp(&(&b.from, &b.address)));
        all
    }

    /// Whether what was said of run `run` still stands at `at` without a new
    /// answer.
    fn stands(&self, run: u64, at: Instant) -> bool {
        self.run == run
            && self
                .last
                .is_some_and(|t| at.saturating_duration_since(t) <= FLOWS_KEPT)
    }
}

/// The listed device whose flow control is at `at`: by its record, else
/// the only one at that address.
fn at_flow_control(devices: &[Device], at: SocketAddrV4) -> Option<&Device> {
    let named = devices.iter().find(|d| d.dbc == Some(at));
    let mut there = devices.iter().filter(|d| d.arc.ip() == at.ip());
    let only = there.next().filter(|_| there.next().is_none());
    named.or(only)
}

/// One read as the API gives it.
fn node(device: &str, f: &LossFigures) -> api::LossNode {
    api::LossNode {
        device: device.to_owned(),
        age_s: 0,
        run_start_unix_ms: f.run_start_unix_ms,
        read_unix_ms: f.read_unix_ms,
        rx: api::RxLosses {
            packets: f.rx.packets,
            gaps: f.rx.gaps,
            lost_frames: f.rx.lost_frames,
            last_lost_unix_ms: f.rx.last_lost_unix_ms,
            unicast_drops: f.rx.unicast_drops,
            late_packets: f.rx.late_packets,
        },
        recent: None,
        flows: None,
        tx: api::TxLosses {
            packets: f.tx.packets,
            restarts: f.tx.restarts,
            send_errors: f.tx.send_errors,
            silent_samples: f.tx.silent_samples,
        },
        engine: f.engine.map(|e| api::EngineLosses {
            missed: e.missed,
            restarts: e.restarts,
        }),
        app: f.app.map(|a| api::AppLosses {
            missed: a.missed,
            late: a.late,
            startup_missed: a.startup_missed,
        }),
    }
}

/// Every device read within [`STALE_S`], by name, each with its read's age.
pub fn snapshot(latest: &Latest, now: Instant) -> api::Losses {
    let map = latest.read().unwrap_or_else(|e| e.into_inner());
    let mut nodes: Vec<api::LossNode> = map
        .values()
        .filter_map(|(n, at)| {
            let age = now.saturating_duration_since(*at).as_secs();
            (age <= STALE_S).then(|| api::LossNode {
                age_s: i64::try_from(age).unwrap_or(i64::MAX),
                ..n.clone()
            })
        })
        .collect();
    nodes.sort_by_key(|n| n.device.to_lowercase());
    api::Losses {
        now: unix_now(),
        nodes,
    }
}

/// Starts the reader thread.
pub fn start(dante: Shared, latest: Latest, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("losses".into())
        .spawn(move || run(&dante, &latest, &stop))
        .expect("spawn the loss reader");
}

fn run(dante: &Shared, latest: &Latest, stop: &AtomicBool) {
    let mut poll = Poll::new(
        "losses",
        Cadence {
            every: READ_EVERY,
            retry_quiet: RETRY_QUIET,
            misses: MISSES,
        },
    );
    while !stop.load(Ordering::Relaxed) {
        let keys = poll.round(
            dante,
            stop,
            |s, d| {
                let id = id_to_ask(d)?;
                let figures = client::loss_figures(s, *d.arc.ip(), Some(id), WAIT);
                // By flow only from one that has just answered: a quiet
                // device costs one wait a round, not two.
                Some(figures.map(|figures| {
                    Answer {
                        figures,
                        flows: crate::resend::runs(d, FLOWS)
                            .then(|| client::flow_losses(s, *d.arc.ip(), Some(id), WAIT).ok())
                            .flatten(),
                    }
                }))
            },
            |d, heard| {
                let listed = || {
                    let st = dante.read().unwrap_or_else(|e| e.into_inner());
                    st.with_latency().into_iter().map(|(d, _)| d).collect()
                };
                heard_from(latest, &d.name, heard, &listed);
            },
        );
        let mut all = latest.write().unwrap_or_else(|e| e.into_inner());
        all.retain(|k, _| keys.contains(k));
        all.window.retain(|k, _| keys.contains(k));
        all.flows.retain(|k, _| keys.contains(k));
        drop(all);
        crate::infopoll::pause(stop);
    }
}

/// Says once that a device began to lose what it receives, or stopped.
fn log_change(device: &str, before: Option<&api::LossNode>, now: &api::LossNode) {
    let state = |n: &api::LossNode| n.recent.as_ref().map_or(State::Ok, api::Recent::state);
    let (was, is) = (before.map_or(State::Ok, state), state(now));
    let r = now.recent.clone().unwrap_or_default();
    if is > State::Ok && was != is {
        let from = now.losing_from().join(", ");
        warn!(%device, state = is.class(), gaps = r.gaps, packets = r.packets, secs = r.secs, %from,
            "losses: device loses what it receives");
    } else if was > State::Ok && is == State::Ok {
        info!(%device, "losses: device loses nothing any more");
    }
}

/// Keeps and logs what one ask of `device` came to.
fn heard_from(
    latest: &Latest,
    device: &str,
    heard: Heard<Answer>,
    listed: &dyn Fn() -> Vec<Device>,
) {
    match heard {
        Heard::Reply {
            value: Answer { figures: f, flows },
            first,
            ..
        } => {
            if first {
                info!(%device, app = f.app.is_some(), "losses: device answers its loss figures");
            }
            let (key, at) = (device.to_ascii_lowercase(), Instant::now());
            let mut n = node(device, &f);
            // Before the lock below: never two at once.
            let devices = flows.as_ref().map(|_| listed()).unwrap_or_default();
            let mut all = latest.write().unwrap_or_else(|e| e.into_inner());
            n.recent = all.window.entry(key.clone()).or_default().add(&n, at);
            n.flows = match flows {
                Some(l) => {
                    let w = all.flows.entry(key.clone()).or_default();
                    Some(w.add(&l, at, &devices))
                }
                None => {
                    let w = all.flows.get(&key);
                    let kept = w.is_some_and(|w| w.stands(n.run_start_unix_ms, at));
                    all.get(&key)
                        .filter(|_| kept)
                        .and_then(|(before, _)| before.flows.clone())
                }
            };
            log_change(device, all.get(&key).map(|o| &o.0), &n);
            all.insert(key, (n, at));
        }
        Heard::Stopped => {
            warn!(%device, misses = MISSES, "losses: device stopped answering its loss figures");
        }
        Heard::Quiet => {}
        Heard::Failed(e) => warn!(%device, error = %e, "losses: figures not read"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dstack::info::{AppLosses, FlowLoss, FlowState, loss_figures};

    /// Every field its own value, so a swapped one shows.
    fn figures() -> LossFigures {
        LossFigures {
            sequence: 1,
            run_start_unix_ms: 2,
            read_unix_ms: 3,
            rx: loss_figures::RxLosses {
                packets: 4,
                gaps: 5,
                lost_frames: 6,
                last_lost_unix_ms: Some(7),
                unicast_drops: Some(8),
                late_packets: 9,
            },
            tx: loss_figures::TxLosses {
                packets: 10,
                restarts: 11,
                send_errors: 12,
                silent_samples: 13,
            },
            engine: Some(loss_figures::EngineLosses {
                missed: 14,
                restarts: 15,
            }),
            app: Some(AppLosses {
                missed: 16,
                late: 17,
                startup_missed: 18,
            }),
        }
    }

    #[test]
    fn a_read_keeps_every_count_under_its_own_name() {
        let n = serde_json::to_value(node("mbc-snv", &figures())).unwrap();
        assert_eq!(
            n,
            serde_json::json!({
                "device": "mbc-snv", "age_s": 0, "run_start_unix_ms": 2, "read_unix_ms": 3,
                "rx": {"packets": 4, "gaps": 5, "lost_frames": 6, "last_lost_unix_ms": 7,
                       "unicast_drops": 8, "late_packets": 9},
                "tx": {"packets": 10, "restarts": 11, "send_errors": 12, "silent_samples": 13},
                "engine": {"missed": 14, "restarts": 15},
                "app": {"missed": 16, "late": 17, "startup_missed": 18},
            })
        );
    }

    #[test]
    fn what_a_device_does_not_know_is_null_never_zero() {
        let mut f = figures();
        (f.engine, f.app) = (None, None);
        (f.rx.last_lost_unix_ms, f.rx.unicast_drops) = (None, None);
        let n = serde_json::to_value(node("obs", &f)).unwrap();
        for at in [
            "/engine",
            "/app",
            "/rx/last_lost_unix_ms",
            "/rx/unicast_drops",
        ] {
            assert_eq!(n.pointer(at), Some(&serde_json::Value::Null), "{at}");
        }
    }

    #[test]
    fn only_a_device_with_an_id_that_knows_the_request_is_asked() {
        let dev = |id: Option<[u8; 8]>, version: Option<&str>| Device {
            name: "x".into(),
            arc: "10.0.0.1:4440".parse().unwrap(),
            dbc: None,
            cmc: None,
            device_id: id,
            txt: version
                .map(|v| (dstack::announce::VERSION_KEY.to_owned(), v.to_owned()))
                .into_iter()
                .collect(),
        };
        let id = Some([7; 8]);
        assert_eq!(id_to_ask(&dev(id, Some("0.6.332"))), id);
        assert_eq!(id_to_ask(&dev(id, Some("0.7.0"))), id);
        assert_eq!(id_to_ask(&dev(id, Some("1.0.0"))), id);
        assert_eq!(id_to_ask(&dev(id, Some("0.6.331"))), None);
        assert_eq!(id_to_ask(&dev(id, None)), None);
        assert_eq!(id_to_ask(&dev(None, Some("0.6.332"))), None);
    }

    #[test]
    fn the_list_is_by_name_ages_its_reads_and_drops_a_stale_one() {
        let latest = Latest::default();
        let now = Instant::now() + Duration::from_secs(100);
        for (name, ago) in [("b", 3), ("A", 60), ("gone", 61)] {
            latest.write().unwrap().insert(
                name.to_ascii_lowercase(),
                (node(name, &figures()), now - Duration::from_secs(ago)),
            );
        }
        let listed: Vec<_> = snapshot(&latest, now)
            .nodes
            .into_iter()
            .map(|n| (n.device, n.age_s))
            .collect();
        assert_eq!(listed, [("A".to_owned(), 60), ("b".to_owned(), 3)]);
    }

    #[test]
    fn a_reply_replaces_the_read_before_and_silence_keeps_it() {
        let latest = Latest::default();
        let reply = |packets| {
            let mut value = figures();
            value.rx.packets = packets;
            Heard::Reply {
                value: Answer {
                    figures: value,
                    flows: None,
                },
                first: false,
                asked: Instant::now(),
            }
        };
        heard_from(&latest, "mbc-snv", reply(100), &Vec::new);
        heard_from(&latest, "MBC-snv", reply(200), &Vec::new);
        heard_from(&latest, "mbc-snv", Heard::Quiet, &Vec::new);
        let nodes = snapshot(&latest, Instant::now()).nodes;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].rx.packets, 200);
    }

    /// SNV, 27.12.2026 17:28 to 18:25 CET: `iem-snv` lost 4 % of what it
    /// received and nothing said it: only the counts since its start were
    /// kept.
    #[test]
    fn a_device_says_what_it_lost_since_the_reads_before() {
        let latest = Latest::default();
        let read = |run, packets, gaps| {
            let mut value = figures();
            value.run_start_unix_ms = run;
            (value.rx.packets, value.rx.gaps, value.rx.lost_frames) = (packets, gaps, 4 * gaps);
            heard_from(
                &latest,
                "iem-snv",
                Heard::Reply {
                    value: Answer {
                        figures: value,
                        flows: None,
                    },
                    first: false,
                    asked: Instant::now(),
                },
                &Vec::new,
            );
            let all = serde_json::to_value(snapshot(&latest, Instant::now())).unwrap();
            all["nodes"][0]["recent"].clone()
        };
        assert!(read(1, 1000, 7).is_null(), "one read tells no loss");
        let r = read(1, 433_500, 18_407);
        assert_eq!(
            (&r["packets"], &r["gaps"], &r["lost_frames"]),
            (&432_500.into(), &18_400.into(), &73_600.into())
        );
        // Started again: what it lost before is no loss of this run.
        assert!(read(2, 100, 0).is_null());
        assert_eq!(read(2, 200, 0)["gaps"], 0);
    }

    /// One flow of a read: slot, number, transmitter's last octet and port,
    /// packets, gaps.
    fn flow(slot: u8, number: u32, from: (u8, u16), packets: u64, gaps: u64) -> FlowLoss {
        FlowLoss {
            slot,
            state: FlowState::Unicast,
            loss_asks: 0,
            transmitter: SocketAddrV4::new([10, 77, 7, from.0].into(), from.1),
            number,
            began_s: 0,
            packets,
            gaps,
            lost_frames: 4 * gaps,
            fpp: 4,
        }
    }

    fn flows(run: u64, flows: Vec<FlowLoss>) -> FlowLosses {
        FlowLosses {
            sequence: 1,
            run_start_unix_ms: run,
            read_unix_ms: 0,
            flows,
        }
    }

    /// SNV, 27.12.2026: one of two flows of the stage rack to `iem-snv` lost
    /// 15 %; nothing but a capture said whose flow it was.
    #[test]
    fn what_was_lost_is_said_by_transmitter_across_a_new_request_of_the_flow() {
        const RACK: (u8, u16) = (16, 4455);
        const BAND: (u8, u16) = (30, 4456);
        let mut w = FlowWindows::default();
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let gaps = |r: &[api::FromRecent]| -> Vec<(String, u64, u64)> {
            r.iter()
                .map(|f| (f.address.clone(), f.recent.gaps, f.recent.secs))
                .collect()
        };
        let (rack, band) = ("10.77.7.16:4455", "10.77.7.30:4456");
        let is = |of: &[(&str, u64, u64)]| -> Vec<(String, u64, u64)> {
            of.iter().map(|&(a, g, s)| (a.to_owned(), g, s)).collect()
        };
        // The first read of a run: nobody knows when its counts came.
        let first = vec![
            flow(1, 1, RACK, 1000, 0),
            flow(2, 2, RACK, 1000, 700),
            flow(3, 3, BAND, 1000, 0),
        ];
        assert_eq!(
            gaps(&w.add(&flows(1, first), at(0), &[])),
            is(&[(rack, 0, 0), (band, 0, 0)])
        );
        let second = vec![
            flow(1, 1, RACK, 9000, 0),
            flow(2, 2, RACK, 9000, 1900),
            flow(3, 3, BAND, 9000, 0),
        ];
        assert_eq!(
            gaps(&w.add(&flows(1, second), at(5), &[])),
            is(&[(rack, 1200, 5), (band, 0, 5)])
        );
        // Slot 2 asked for again (a new number, counts from 0): what it lost
        // before stays, what the new one lost is added.
        let mut again = flow(2, 9, RACK, 500, 3);
        again.loss_asks = 1;
        let third = vec![
            flow(1, 1, RACK, 17_000, 0),
            again,
            flow(3, 3, BAND, 17_000, 0),
        ];
        let r = w.add(&flows(1, third), at(10), &[]);
        assert_eq!(gaps(&r), is(&[(rack, 1203, 10), (band, 0, 10)]));
        assert_eq!(r[0].asked_again, 1, "asked for again once");
        // Five minutes later the lossy flow is out of the window.
        let late = vec![flow(1, 1, RACK, 90_000, 0), flow(2, 9, RACK, 80_000, 3)];
        assert_eq!(
            gaps(&w.add(&flows(1, late), at(306), &[])),
            is(&[(rack, 0, 296), (band, 0, 296)])
        );
        // The device started again: a new count.
        let new = vec![flow(1, 1, RACK, 10, 5)];
        assert_eq!(
            gaps(&w.add(&flows(2, new), at(311), &[])),
            is(&[(rack, 0, 0)])
        );
    }

    /// One read of `iem-snv` as it is kept: its flows, `None` = it did not
    /// answer that request, and the devices listed then. What it says of
    /// each transmitter.
    fn heard(
        latest: &Latest,
        run: u64,
        of: Option<Vec<FlowLoss>>,
        listed: &[(&str, u16, u8)],
    ) -> Vec<(Option<String>, u64)> {
        let devices: Vec<Device> = listed
            .iter()
            .map(|&(name, port, id)| Device {
                name: name.into(),
                arc: SocketAddrV4::new([10, 77, 7, 32].into(), port - 15),
                dbc: Some(SocketAddrV4::new([10, 77, 7, 32].into(), port)),
                cmc: None,
                device_id: Some([id; 8]),
                txt: Default::default(),
            })
            .collect();
        let mut value = figures();
        value.run_start_unix_ms = run;
        heard_from(
            latest,
            "iem-snv",
            Heard::Reply {
                value: Answer {
                    figures: value,
                    flows: of.map(|f| flows(run, f)),
                },
                first: false,
                asked: Instant::now(),
            },
            &|| devices.clone(),
        );
        let nodes = snapshot(latest, Instant::now()).nodes;
        let flows = nodes[0].flows.clone().unwrap_or_default();
        flows.into_iter().map(|f| (f.from, f.recent.gaps)).collect()
    }

    /// A transmitter that started again has another port: it is one, not two.
    #[test]
    fn two_addresses_of_one_transmitter_are_said_once() {
        let latest = Latest::default();
        heard(
            &latest,
            1,
            Some(vec![flow(1, 1, (32, 4456), 100, 0)]),
            &[("mbc-snv", 4456, 1)],
        );
        heard(
            &latest,
            1,
            Some(vec![flow(1, 1, (32, 4456), 900, 40)]),
            &[("mbc-snv", 4456, 1)],
        );
        let after = heard(
            &latest,
            1,
            Some(vec![flow(1, 2, (32, 4470), 90, 5)]),
            &[("mbc-snv", 4470, 1)],
        );
        assert_eq!(after, [(Some("mbc-snv".into()), 45)]);
    }

    /// Two devices of one PC started again and took each other's port: what
    /// was lost before stays with the one that sent it.
    #[test]
    fn a_loss_stays_with_the_one_that_had_the_port_then() {
        let latest = Latest::default();
        let (before, after) = (
            [("mbc-snv", 4456, 1), ("smixer-snv", 4470, 2)],
            [("mbc-snv", 4470, 1), ("smixer-snv", 4456, 2)],
        );
        heard(
            &latest,
            1,
            Some(vec![flow(1, 1, (32, 4456), 100, 0)]),
            &before,
        );
        heard(
            &latest,
            1,
            Some(vec![flow(1, 1, (32, 4456), 900, 40)]),
            &before,
        );
        let now = heard(&latest, 1, Some(vec![]), &after);
        assert_eq!(now, [(Some("mbc-snv".into()), 40)]);
        // The receiver may still list the flow when the ports are swapped, or
        // the new holder of the port sends on: what comes now is its own.
        let one = |packets, gaps| Some(vec![flow(1, 1, (32, 4456), packets, gaps)]);
        assert_eq!(
            heard(&latest, 1, one(900, 40), &after),
            [(Some("mbc-snv".into()), 40), (Some("smixer-snv".into()), 0)]
        );
        assert_eq!(
            heard(&latest, 1, one(990, 47), &after),
            [(Some("mbc-snv".into()), 40), (Some("smixer-snv".into()), 7)]
        );
    }

    /// A network that loses packets loses this answer too: the transmitters
    /// stay named, else the red moves from the line to the box and back.
    #[test]
    fn one_answer_about_the_flows_that_is_lost_takes_no_name_away() {
        let latest = Latest::default();
        let one = |gaps| Some(vec![flow(1, 1, (32, 4456), 100 + gaps, gaps)]);
        let mbc = [("mbc-snv", 4456, 1)];
        heard(&latest, 1, one(0), &mbc);
        heard(&latest, 1, one(40), &mbc);
        assert_eq!(
            heard(&latest, 1, None, &mbc),
            [(Some("mbc-snv".into()), 40)]
        );
        assert_eq!(
            heard(&latest, 2, None, &mbc),
            [],
            "another run: nothing is known of it"
        );
    }

    /// A transmitter that is renamed is the same one: its loss goes with it.
    #[test]
    fn a_loss_goes_with_a_transmitter_that_is_renamed() {
        let latest = Latest::default();
        let (was, is) = ([("mbc-snv", 4456, 1)], [("band-snv", 4456, 1)]);
        let one = |number, packets, gaps| flow(1, number, (32, 4456), packets, gaps);
        heard(&latest, 1, Some(vec![one(1, 100, 0)]), &was);
        heard(&latest, 1, Some(vec![one(1, 900, 40)]), &was);
        let now = heard(&latest, 1, Some(vec![one(1, 990, 47)]), &is);
        assert_eq!(now, [(Some("band-snv".into()), 47)]);
        // ... also of a flow that ended before.
        let now = heard(
            &latest,
            1,
            Some(vec![one(2, 50, 1)]),
            &[("rack-snv", 4456, 1)],
        );
        assert_eq!(now, [(Some("rack-snv".into()), 48)]);
    }

    /// ... but not for good: a device that answers its counts and never its
    /// flows again is as one that does not say them.
    #[test]
    fn what_was_said_of_the_flows_stands_for_half_a_minute() {
        let mut w = FlowWindows::default();
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        assert!(!w.stands(0, at(0)), "nothing was said yet");
        w.add(&flows(1, vec![]), at(0), &[]);
        assert!(w.stands(1, at(30)) && !w.stands(1, at(31)) && !w.stands(2, at(1)));
    }

    /// Several devices share one PC's address: the flow control's port tells
    /// them apart; hardware may publish no flow control record.
    #[test]
    fn a_transmitter_is_named_by_its_flow_control() {
        let dev = |name: &str, last: u8, arc: u16, dbc: Option<u16>| Device {
            name: name.into(),
            arc: SocketAddrV4::new([10, 77, 7, last].into(), arc),
            dbc: dbc.map(|p| SocketAddrV4::new([10, 77, 7, last].into(), p)),
            cmc: None,
            device_id: None,
            txt: Default::default(),
        };
        let all = [
            dev("mbc-snv", 32, 4441, Some(4456)),
            dev("smixer-snv", 32, 4443, Some(4458)),
            dev("stage-rack-snv", 16, 4440, None),
        ];
        let at = |last: u8, port| SocketAddrV4::new([10, 77, 7, last].into(), port);
        let named = |a| at_flow_control(&all, a).map(|d| d.name.clone());
        assert_eq!(named(at(32, 4458)).as_deref(), Some("smixer-snv"));
        assert_eq!(named(at(16, 4455)).as_deref(), Some("stage-rack-snv"));
        assert_eq!(named(at(32, 4999)), None, "one of two: nobody knows which");
        assert_eq!(named(at(99, 4455)), None);
    }
}
