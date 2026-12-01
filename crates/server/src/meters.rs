//! Channel meters, as Dante Controller's meters show them. A device sends
//! its levels while a controller holds a meter subscription on its CMC
//! port (dstack `meter`); the server holds one only while someone watches
//! the device: the first request starts a watch, and a watch nobody asked
//! for in [`IDLE`] sends the stop and ends. Frames that stop for [`STALE`]
//! renew the subscription (dstack renews it every 3 s; this is a backstop).
//!
//! Devices send their frames from another source port than the one the
//! subscription went to, so the Dante NIC guard (`deploy/dante-leg.nft`,
//! dstack's generic filter) cannot see them as replies: each watch binds one
//! port of [`PORTS`], inside the CMC ports the filter accepts (8800-8831).

use std::collections::HashMap;
use std::net::SocketAddrV4;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use dstack::cmc;
use dstack::discover::Device;
use dstack::meter::{self, Frame, Level, Meter};
use tracing::{info, warn};

use crate::dante::Shared;

/// A watch nobody asked for this long ends.
pub const IDLE: Duration = Duration::from_secs(15);
/// No frame for this long renews the subscription.
pub const STALE: Duration = Duration::from_secs(5);
/// How long a request that starts a watch waits for its first frame
/// (#178). Devices send about every 0.5 s (dstack's own device every 1 s);
/// the first came ~0.2 s after the start on the site's hardware.
pub const FIRST_FRAME: Duration = Duration::from_millis(1500);
/// How long the watch waits for a frame before it looks around.
const TICK: Duration = Duration::from_millis(500);
/// The controller name the device sees.
pub const NAME: &str = "dcontroller";
/// The local ports meter frames come to, one per watch (the guard opens
/// this range: keep it inside `deploy/dante-leg.nft`'s `dante_udp` set).
pub const PORTS: std::ops::RangeInclusive<u16> = 8810..=8825;

/// The first port of [`PORTS`] no watch holds.
pub fn free_port(used: impl IntoIterator<Item = u16>) -> Option<u16> {
    let used: Vec<u16> = used.into_iter().collect();
    PORTS.clone().find(|p| !used.contains(p))
}

/// The device names of a `/api/levels?devices=` list: comma-separated,
/// blanks and repeats (case aside) dropped, at most as many as [`PORTS`]
/// can watch at once.
pub fn names(list: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_owned());
        }
    }
    out.truncate(PORTS.clone().count());
    out
}

/// The levels of `raw` (one byte per channel) with the channels' labels by
/// number (from 1); a channel without a label shows its number.
pub fn levels(raw: &[u8], labels: &[(u16, String)]) -> Vec<api::ChannelLevel> {
    raw.iter()
        .enumerate()
        .filter_map(|(i, &b)| {
            let channel = u16::try_from(i + 1).ok()?;
            let label = labels
                .iter()
                .find(|(c, _)| *c == channel)
                .map_or_else(|| channel.to_string(), |(_, l)| l.clone());
            let (dbfs, clip, muted) = match meter::level(b) {
                Level::Clipping => (Some(0.0), true, false),
                Level::Dbfs(d) => (Some(d as f32), false, false),
                Level::Muted => (None, false, true),
                Level::Marker => (None, false, false),
            };
            Some(api::ChannelLevel {
                channel,
                label,
                dbfs,
                clip,
                muted,
            })
        })
        .collect()
}

/// Whether `frame` is the watched device's: its device id when discovery
/// has one (several devices can share an address), else any frame from
/// its address.
pub fn ours(frame: &Frame, id: Option<[u8; 8]>) -> bool {
    id.is_none_or(|id| frame.device_id == id)
}

/// A MAC as `/sys/class/net/<iface>/address` writes it.
pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = text
        .trim()
        .split(':')
        .map(|p| u8::from_str_radix(p, 16).ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn mac_of(iface: &str) -> Result<[u8; 6], String> {
    let path = format!("/sys/class/net/{iface}/address");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("read {path}: {e}"))?;
    parse_mac(&text).ok_or_else(|| format!("{path}: not a MAC: {}", text.trim()))
}

/// What a watch gathered.
#[derive(Debug, Default)]
struct Watched {
    last: Option<(Instant, Frame)>,
    frames: u64,
    error: Option<String>,
}

/// A watch's gathered data and the signal its thread gives on every frame
/// and every error, which a starting request waits on (#178).
#[derive(Debug, Default)]
struct Slot {
    data: Mutex<Watched>,
    came: Condvar,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, Watched> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes the data and wakes whoever waits for the first frame.
    fn update(&self, f: impl FnOnce(&mut Watched)) {
        f(&mut self.lock());
        self.came.notify_all();
    }

    /// Waits until a frame or an error came, or until `deadline`.
    fn wait_first(&self, deadline: Instant) {
        let left = deadline.saturating_duration_since(Instant::now());
        let guard = self.lock();
        drop(
            self.came
                .wait_timeout_while(guard, left, |d| d.frames == 0 && d.error.is_none())
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
}

struct Watch {
    asked: Instant,
    started: Instant,
    port: u16,
    slot: Arc<Slot>,
}

/// A device's watch as one request sees it.
struct Open {
    slot: Arc<Slot>,
    started: Instant,
    tx: Vec<(u16, String)>,
    rx: Vec<(u16, String)>,
}

/// Waits until each watch still in its first [`FIRST_FRAME`] (by its
/// `started`) has a frame or an error, or until `deadline`, whichever comes
/// first: one deadline for all, so a list of new watches waits no longer
/// than one (#178). A watch past its first [`FIRST_FRAME`] is not waited
/// for (it has its error or its frames by then, or the note says why not).
fn wait_first_frames<'a>(
    watches: impl IntoIterator<Item = (&'a Slot, Instant)>,
    deadline: Instant,
) {
    for (slot, started) in watches {
        slot.wait_first(deadline.min(started + FIRST_FRAME));
    }
}

/// What a report says while a watch has no frame and no error yet: the
/// watch runs, the first frame is not here (#178), never an empty answer
/// that looks like silence.
pub fn starting_note(name: &str, since: Duration) -> String {
    format!(
        "meter starting: no frame from {name} yet (watch started {} ms ago; devices send about every 0.5 s, ask again)",
        since.as_millis()
    )
}

/// The report of `name` from what its watch gathered.
fn view(
    name: &str,
    d: &Watched,
    started: Instant,
    tx: &[(u16, String)],
    rx: &[(u16, String)],
) -> api::MeterReport {
    let note = (d.frames == 0 && d.error.is_none()).then(|| starting_note(name, started.elapsed()));
    api::MeterReport {
        device: name.to_owned(),
        age_ms: d
            .last
            .as_ref()
            .map(|(t, _)| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)),
        frames: d.frames,
        tx: d
            .last
            .as_ref()
            .map(|(_, f)| levels(&f.tx, tx))
            .unwrap_or_default(),
        rx: d
            .last
            .as_ref()
            .map(|(_, f)| levels(&f.rx, rx))
            .unwrap_or_default(),
        error: d.error.clone(),
        note,
    }
}

/// The watches, by device name (case aside).
#[derive(Default)]
pub struct Watches {
    map: Mutex<HashMap<String, Watch>>,
}

impl Watches {
    /// The levels of `name`, starting a watch when none runs.
    pub fn report(self: &Arc<Self>, dante: &Shared, name: &str) -> api::MeterReport {
        self.reports(dante, &[name.to_owned()])
            .pop()
            .unwrap_or_default()
    }

    /// The levels of each of `names`, in order, starting a watch for each
    /// that has none. Every watch still in its first [`FIRST_FRAME`] with
    /// no frame and no error is waited for (#178), the ones this call
    /// started and the ones another reader started a moment ago, all
    /// against one deadline: a one-shot reader gets levels, and a list of
    /// new devices waits no longer than one.
    pub fn reports(self: &Arc<Self>, dante: &Shared, names: &[String]) -> Vec<api::MeterReport> {
        let opened: Vec<Result<Open, String>> = names.iter().map(|n| self.open(dante, n)).collect();
        wait_first_frames(
            opened.iter().flatten().map(|o| (&*o.slot, o.started)),
            Instant::now() + FIRST_FRAME,
        );
        names
            .iter()
            .zip(opened)
            .map(|(name, o)| match o {
                Ok(o) => view(name, &o.slot.lock(), o.started, &o.tx, &o.rx),
                Err(error) => api::MeterReport {
                    device: name.clone(),
                    error: Some(error),
                    ..api::MeterReport::default()
                },
            })
            .collect()
    }

    /// `name`'s watch, started when none runs; why not when it cannot be.
    fn open(self: &Arc<Self>, dante: &Shared, name: &str) -> Result<Open, String> {
        let (target, iface, channels) = {
            let st = dante.read().unwrap_or_else(|e| e.into_inner());
            (st.target(name), st.interface(), st.channels(name))
        };
        let labels = |dir: fn(&api::Channels) -> Vec<(u16, String)>| {
            channels.as_ref().map(dir).unwrap_or_default()
        };
        let tx = labels(|c| c.tx.iter().map(|t| (t.channel, t.label.clone())).collect());
        let rx = labels(|c| c.rx.iter().map(|r| (r.channel, r.label.clone())).collect());
        let key = name.to_ascii_lowercase();
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = map.get_mut(&key) {
            w.asked = Instant::now();
            return Ok(Open {
                slot: Arc::clone(&w.slot),
                started: w.started,
                tx,
                rx,
            });
        }
        let (Some((ip, device)), Some(iface)) = (target, iface) else {
            return Err(format!(
                "{name} is not listed (discovery off or device gone)"
            ));
        };
        let Some(port) = free_port(map.values().map(|w| w.port)) else {
            return Err(format!(
                "{} devices' meters are open already, the most at once; close one",
                PORTS.clone().count()
            ));
        };
        let slot = Arc::new(Slot::default());
        let started = Instant::now();
        map.insert(
            key.clone(),
            Watch {
                asked: started,
                started,
                port,
                slot: Arc::clone(&slot),
            },
        );
        drop(map);
        info!(device = %device.name, port, at = %meter_at(&device), cmc_record = device.cmc.is_some(), "meters: watch started");
        let me = Arc::clone(self);
        let theirs = Arc::clone(&slot);
        let thread_key = key.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("meters".into())
            .spawn(move || {
                me.run(
                    &thread_key,
                    SocketAddrV4::new(ip, port),
                    &iface,
                    &device,
                    &theirs,
                )
            })
        {
            // No thread, no watch: a later request tries again rather
            // than finding a watch that never gets a frame.
            self.map
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
            warn!(device = %name, error = %e, "meters: no watch thread");
            return Err(format!("{name}'s meter watch could not start: {e}"));
        }
        Ok(Open {
            slot,
            started,
            tx,
            rx,
        })
    }

    fn asked_lately(&self, key: &str) -> bool {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .is_some_and(|w| w.asked.elapsed() < IDLE)
    }

    fn run(&self, key: &str, bind: SocketAddrV4, iface: &str, device: &Device, slot: &Slot) {
        let at = meter_at(device);
        let set_error = |e: String| {
            warn!(device = %device.name, error = %e, "meters: no subscription");
            slot.update(|d| d.error = Some(e));
        };
        let mut sub: Option<(Meter, std::sync::mpsc::Receiver<Frame>, Instant)> = None;
        while self.asked_lately(key) {
            let Some((_, frames, since)) = sub.as_mut() else {
                match mac_of(iface).and_then(|mac| {
                    Meter::start_at(bind, at, NAME, mac).map_err(|e| format!("subscribe: {e}"))
                }) {
                    Ok((m, rx)) => sub = Some((m, rx, Instant::now())),
                    Err(e) => {
                        set_error(e);
                        std::thread::sleep(STALE);
                    }
                }
                continue;
            };
            match frames.recv_timeout(TICK) {
                Ok(f) if ours(&f, device.device_id) => {
                    *since = Instant::now();
                    slot.update(|d| {
                        d.frames += 1;
                        d.error = None;
                        d.last = Some((Instant::now(), f));
                    });
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    set_error("the meter listener ended".into());
                    sub = None;
                    continue;
                }
            }
            if since.elapsed() >= STALE {
                slot.update(|d| {
                    if d.error.is_none() {
                        d.error = Some(format!(
                            "no meter frames from {} for {} s: subscription renewed",
                            device.name,
                            STALE.as_secs()
                        ));
                    }
                });
                info!(device = %device.name, "meters: no frames, renewing the subscription");
                if let Some((m, _, _)) = sub.take()
                    && let Err(e) = m.stop()
                {
                    warn!(device = %device.name, error = %e, "meters: stop not sent");
                }
            }
        }
        if let Some((m, _, _)) = sub
            && let Err(e) = m.stop()
        {
            warn!(device = %device.name, error = %e, "meters: stop not sent");
        }
        // A request between the last `asked_lately` and this removal gets
        // this ending watch's last view; the next one starts a new watch.
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        let frames = slot.lock().frames;
        info!(device = %device.name, frames, "meters: watch ended (nobody asked for {}s)", IDLE.as_secs());
    }
}

/// Where a meter subscription goes: the device's CMC port from its
/// `_netaudio-cmc` record (each device on one PC has its own, 8800+k);
/// the IP's 8800 only when no record was read.
pub fn meter_at(device: &Device) -> SocketAddrV4 {
    device
        .cmc
        .unwrap_or_else(|| SocketAddrV4::new(*device.arc.ip(), cmc::PORT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_levels_list_drops_blanks_and_repeats_and_keeps_to_the_ports() {
        assert_eq!(names(" a, b,,A ,c"), vec!["a", "b", "c"]);
        assert!(names("").is_empty());
        let many: Vec<String> = (0..40).map(|i| format!("d{i}")).collect();
        let got = names(&many.join(","));
        assert_eq!(got.len(), PORTS.clone().count());
        assert_eq!(got[0], "d0");
    }

    #[test]
    fn levels_read_the_meter_scale_with_the_channel_labels() {
        let labels = vec![(1, "Mix L".to_owned()), (2, "Mix R".to_owned())];
        let l = levels(&[0, 1, 41, 254, 255], &labels);
        assert_eq!(l.len(), 5);
        assert_eq!(
            (l[0].label.as_str(), l[0].dbfs, l[0].clip),
            ("Mix L", Some(0.0), true)
        );
        assert_eq!(
            (l[1].label.as_str(), l[1].dbfs, l[1].clip),
            ("Mix R", Some(0.0), false)
        );
        assert_eq!(l[2].dbfs, Some(-20.0));
        assert_eq!(l[2].label, "3");
        assert_eq!((l[3].dbfs, l[3].muted), (None, true));
        assert_eq!((l[4].dbfs, l[4].muted, l[4].clip), (None, false, false));
        assert_eq!(l[4].channel, 5);
    }

    #[test]
    fn a_version_3_frame_from_a_128_channel_card_reads_whole() {
        // The FOH Yamaha AIC128-D's frame as captured on the site (3.11.2026):
        // version 3, u16 counts, levels from byte 30, 286 bytes in all.
        let mut frame = vec![0xff, 0xff, 0x01, 0x1e, 0x27, 0x1b, 0x00, 0x00];
        frame.extend_from_slice(&[0x00, 0x1d, 0xc1, 0x08, 0x02, 0x14, 0x00, 0x00]);
        frame.extend_from_slice(b"Audinate");
        frame.extend_from_slice(&[0x03, 0x00, 0x00, 0x80, 0x00, 0x80]);
        let mut raw = vec![0xfe; 256];
        raw[8] = 0xb9;
        raw[9] = 0xb9;
        frame.extend_from_slice(&raw);
        assert_eq!(frame.len(), 286);
        let f = meter::parse_frame(&frame).expect("a version 3 frame reads");
        assert_eq!(
            f.device_id,
            [0x00, 0x1d, 0xc1, 0x08, 0x02, 0x14, 0x00, 0x00]
        );
        assert!(ours(
            &f,
            Some([0x00, 0x1d, 0xc1, 0x08, 0x02, 0x14, 0x00, 0x00])
        ));
        let tx = levels(&f.tx, &[]);
        assert_eq!((tx.len(), f.rx.len()), (128, 128));
        assert!(tx[0].muted);
        assert_eq!(tx[8].dbfs, Some(-92.0));
    }

    #[test]
    fn frames_are_taken_by_device_id_when_discovery_has_one() {
        let f = Frame {
            device_id: [7; 8],
            tx: vec![],
            rx: vec![],
        };
        assert!(ours(&f, Some([7; 8])));
        assert!(!ours(&f, Some([8; 8])));
        assert!(ours(&f, None));
    }

    #[test]
    fn each_watch_takes_the_first_free_port_of_the_range() {
        assert_eq!(free_port([]), Some(8810));
        assert_eq!(free_port([8810, 8811]), Some(8812));
        assert_eq!(free_port([8811]), Some(8810));
        assert_eq!(free_port(PORTS), None);
        assert_eq!(PORTS.clone().count(), 16);
        // The generic Dante-leg filter accepts every port of the range.
        let filter = include_str!("../../../deploy/dante-leg.nft");
        let set = filter
            .lines()
            .skip_while(|l| !l.contains("set dante_udp"))
            .find_map(|l| l.trim().strip_prefix("elements = {"))
            .expect("the dante_udp set");
        let accepted = |port: u16| {
            set.trim_end_matches('}').split(',').any(|e| {
                let (a, b) = e.trim().split_once('-').unwrap_or((e.trim(), e.trim()));
                (a.parse::<u16>().unwrap()..=b.parse::<u16>().unwrap()).contains(&port)
            })
        };
        assert!(PORTS.clone().all(accepted));
        assert!(!accepted(9));
    }

    #[test]
    fn meters_go_to_the_device_cmc_port_and_8800_without_a_record() {
        let at = |cmc: Option<&str>| Device {
            name: "dsend".into(),
            arc: "10.0.0.30:4442".parse().unwrap(),
            dbc: None,
            cmc: cmc.map(|c| c.parse().unwrap()),
            device_id: None,
            txt: Default::default(),
        };
        // The third device on a PC: its own CMC port, not the first one's.
        assert_eq!(
            meter_at(&at(Some("10.0.0.30:8802"))),
            "10.0.0.30:8802".parse().unwrap()
        );
        assert_eq!(meter_at(&at(None)), "10.0.0.30:8800".parse().unwrap());
    }

    fn frame() -> Frame {
        Frame {
            device_id: [1; 8],
            tx: vec![41],
            rx: vec![],
        }
    }

    #[test]
    fn a_starting_read_waits_for_the_first_frame_and_gives_its_levels() {
        let slot = Arc::new(Slot::default());
        let started = Instant::now();
        let feeder = Arc::clone(&slot);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            feeder.update(|d| {
                d.frames += 1;
                d.last = Some((Instant::now(), frame()));
            });
        });
        slot.wait_first(started + FIRST_FRAME);
        let waited = started.elapsed();
        t.join().unwrap();
        assert!(waited >= Duration::from_millis(200), "{waited:?}");
        assert!(
            waited < FIRST_FRAME,
            "woke on the frame, not the deadline: {waited:?}"
        );
        let r = view("dsg", &slot.lock(), started, &[(1, "Mix L".into())], &[]);
        assert_eq!(r.frames, 1);
        assert!(r.age_ms.is_some());
        assert_eq!(r.tx[0].label, "Mix L");
        assert_eq!(r.tx[0].dbfs, Some(-20.0));
        assert_eq!((r.error, r.note), (None, None));
    }

    #[test]
    fn a_starting_read_with_no_frame_in_time_says_so_plainly() {
        let slot = Slot::default();
        let started = Instant::now();
        slot.wait_first(started + Duration::from_millis(150));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(150), "{waited:?}");
        assert!(waited < Duration::from_secs(1), "bounded: {waited:?}");
        let r = view("dsg", &slot.lock(), started, &[], &[]);
        assert_eq!((r.frames, r.age_ms, r.error.as_deref()), (0, None, None));
        let note = r.note.expect("a note while the watch starts");
        assert!(
            note.starts_with("meter starting: no frame from dsg yet (watch started "),
            "{note}"
        );
        // Not an error: the matrix's "no meters" reads `error` (web mtr::no_meters).
        assert_eq!(
            starting_note("dsg", Duration::from_millis(1500)),
            "meter starting: no frame from dsg yet (watch started 1500 ms ago; devices send about every 0.5 s, ask again)"
        );
    }

    #[test]
    fn an_error_ends_the_wait_at_once_and_no_note_hides_it() {
        let slot = Arc::new(Slot::default());
        let started = Instant::now();
        let feeder = Arc::clone(&slot);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            feeder.update(|d| d.error = Some("subscribe: refused".into()));
        });
        slot.wait_first(started + Duration::from_secs(5));
        t.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        let r = view("dsg", &slot.lock(), started, &[], &[]);
        assert_eq!(r.error.as_deref(), Some("subscribe: refused"));
        assert_eq!(r.note, None);
    }

    #[test]
    fn silent_new_watches_wait_together_against_one_deadline() {
        let (a, b) = (Slot::default(), Slot::default());
        let t = Instant::now();
        wait_first_frames([(&a, t), (&b, t)], t + Duration::from_millis(300));
        let waited = t.elapsed();
        assert!(waited >= Duration::from_millis(300), "{waited:?}");
        // One wait for both, not one each (600 ms).
        assert!(waited < Duration::from_millis(550), "{waited:?}");
    }

    #[test]
    fn a_watch_another_reader_just_started_is_waited_for_its_first_frame() {
        let slot = Arc::new(Slot::default());
        let started = Instant::now();
        let feeder = Arc::clone(&slot);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            feeder.update(|d| d.frames += 1);
        });
        wait_first_frames([(&*slot, started)], Instant::now() + FIRST_FRAME);
        t.join().unwrap();
        assert_eq!(slot.lock().frames, 1);
        assert!(started.elapsed() < FIRST_FRAME);
    }

    #[test]
    fn a_watch_past_its_first_frame_time_is_not_waited_for() {
        let slot = Slot::default();
        let long_ago = Instant::now()
            .checked_sub(FIRST_FRAME * 2)
            .expect("an instant 3 s back");
        let t = Instant::now();
        wait_first_frames([(&slot, long_ago)], t + FIRST_FRAME);
        assert!(t.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn a_deadline_already_past_does_not_wait() {
        let slot = Slot::default();
        let t = Instant::now();
        slot.wait_first(t);
        assert!(t.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn macs_read_as_sysfs_writes_them() {
        assert_eq!(
            parse_mac("6c:1f:f7:c5:df:69\n"),
            Some([0x6c, 0x1f, 0xf7, 0xc5, 0xdf, 0x69])
        );
        assert_eq!(parse_mac("6c:1f:f7"), None);
        assert_eq!(parse_mac("zz:1f:f7:c5:df:69"), None);
    }
}
