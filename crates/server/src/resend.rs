//! The resend links (dcontroller #219, dstack #524): a dstack receiver
//! asks its source device again for the packets the network lost, per
//! link (receiver ← source device), from dstack v0.6.267.
//!
//! The reader asks every listed device for its resend state on the Dante
//! leg (dstack's `info::client::resend_state`, request `d5 b7`) every
//! [`CADENCE`]'s 5 s: dstack's own doc says dcontroller polls it every
//! few seconds and diffs the counts of two reads; 5 s gives the 5-minute
//! chart 60 points of bars and costs at most 5 pages of 1376 bytes per
//! answering device, half of a second of its 10-a-second bound. A device
//! that does not answer (no dstack device, or one older than v0.6.267:
//! a timeout) is said once in the log and asked again only every 5
//! minutes; its lines have no switch. What each read added on each line
//! ([`deltas`]) goes to the history DB (`store.rs`, schema step 16), the
//! newest read per device stays in [`Latest`] for `/api/links`.
//! `switch.rs` switches one link (`d5 b9`), confirmed and logged.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::resend as api;
use dstack::info::client::{self, InfoError};
use dstack::info::resend_links::{Ability, ResendState, SlotState};
use dstack::resend::asking::AskCounts;
use tracing::{info, warn};

use crate::clocks::{Cadence, Peer};
use crate::dante;
use crate::history::{Store, unix_now};

pub mod store;
mod switch;
pub use switch::{Done, Link, Switcher, outcome, switch_route, switch_with};

#[cfg(test)]
mod tests;

/// How often an answering device is read, and a quiet one asked again.
pub const CADENCE: Cadence = Cadence {
    every: Duration::from_secs(5),
    retry_quiet: Duration::from_secs(300),
    misses: 5,
};
/// How long one read (every page of it) waits.
pub const WAIT: Duration = Duration::from_millis(1000);
/// A read older than this is no longer shown: the device stopped answering.
pub const STALE: Duration = Duration::from_secs(30);
/// How often the reads are rolled up into minutes and hours.
const ROLL_EVERY: Duration = Duration::from_secs(60);

/// The newest read of one device.
#[derive(Debug, Clone)]
pub struct Read {
    /// The device as discovery names it.
    pub device: String,
    pub state: ResendState,
    pub at: Instant,
}

/// The newest read per device, by its name in lower case.
pub type Latest = Arc<RwLock<HashMap<String, Read>>>;

/// What one read added on one line, or a sum of such.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub asked: u64,
    pub lost: u64,
    pub recovered: u64,
    /// Lost and not recovered in this read: `lost - recovered`, never
    /// below 0, kept per read so every sum of it agrees (bars, tiles,
    /// the line's label).
    pub missing: u64,
    pub duplicated: u64,
    pub too_late: u64,
}

impl Counts {
    /// How much `now` grew since `before`; a counter that fell started
    /// again from zero (counts its new value).
    fn grown(now: &AskCounts, before: &AskCounts) -> Counts {
        let g = |n: u64, b: u64| if n >= b { n - b } else { n };
        let lost = g(now.lost, before.lost);
        let recovered = g(now.recovered, before.recovered);
        Counts {
            asked: g(now.asked, before.asked),
            lost,
            recovered,
            missing: lost.saturating_sub(recovered),
            duplicated: g(now.duplicated, before.duplicated),
            too_late: g(now.too_late, before.too_late),
        }
    }

    fn add(&mut self, o: &Counts) {
        self.asked += o.asked;
        self.lost += o.lost;
        self.recovered += o.recovered;
        self.missing += o.missing;
        self.duplicated += o.duplicated;
        self.too_late += o.too_late;
    }

    /// It counted anything.
    pub fn any(&self) -> bool {
        *self != Counts::default()
    }
}

/// A device's counts per slot at its last read, which the next read is
/// diffed against.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baseline {
    started_unix_ms: u64,
    slots: Vec<(u8, String, AskCounts)>,
}

impl Baseline {
    pub fn of(s: &ResendState) -> Baseline {
        Baseline {
            started_unix_ms: s.started_unix_ms,
            slots: s
                .slots
                .iter()
                .map(|e| (e.slot, e.source.as_str().to_owned(), e.counts))
                .collect(),
        }
    }
}

/// What `now` added since `prev` per source device (case aside, its
/// first spelling), only sources that counted anything. No baseline (the
/// first read): nothing, the counts' time is not known. Another start of
/// the device (`started_unix_ms`): its counts started again from zero,
/// all of them are new. A slot listed before under another source: its
/// counts cannot be split, it is a new baseline. A slot not listed before
/// had no counts (a slot is listed once it has some), all of them are new.
/// A slot with no flow (no source) belongs to no line.
pub fn deltas(prev: Option<&Baseline>, now: &ResendState) -> Vec<(String, Counts)> {
    let Some(prev) = prev else {
        return Vec::new();
    };
    let restarted = prev.started_unix_ms != now.started_unix_ms;
    let mut out: Vec<(String, Counts)> = Vec::new();
    for e in &now.slots {
        let src = e.source.as_str();
        if src.is_empty() {
            continue;
        }
        let before = if restarted {
            Some(AskCounts::default())
        } else {
            match prev
                .slots
                .iter()
                .find(|(s, n, _)| *s == e.slot && n.eq_ignore_ascii_case(src))
            {
                Some((.., c)) => Some(*c),
                None if prev.slots.iter().any(|(s, ..)| *s == e.slot) => None,
                None => Some(AskCounts::default()),
            }
        };
        let Some(before) = before else {
            continue;
        };
        let d = Counts::grown(&e.counts, &before);
        if !d.any() {
            continue;
        }
        match out.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(src)) {
            Some((_, c)) => c.add(&d),
            None => out.push((src.to_owned(), d)),
        }
    }
    out
}

/// A slot state's key (dstack#524 issuecomment-7520586532's table).
pub fn key(s: SlotState) -> &'static str {
    match s {
        SlotState::Off => "off",
        SlotState::Multicast => "multicast",
        SlotState::NoDstack => "no_dstack",
        SlotState::Asking => "asking",
        SlotState::Granted => "granted",
        SlotState::NoFlow => "no_flow",
        SlotState::TooWide => "too_wide",
        SlotState::Silent => "silent",
    }
}

/// A device's ability's key.
pub fn ability(a: Ability) -> &'static str {
    match a {
        Ability::Asks => "asks",
        Ability::LowLatency => "low_latency",
        Ability::NoEndpoint => "no_endpoint",
    }
}

/// The link from `source` in the read `s`: whether it is on, and its
/// state's key. Several flows from one source: the worst of their slots
/// (not working, not working yet, not supported, then working). On with
/// no slot from that source: `no_slot` (no flow from it now).
pub fn line_state(s: &ResendState, source: &str) -> (bool, &'static str) {
    let on = s
        .links
        .iter()
        .any(|n| n.as_str().eq_ignore_ascii_case(source));
    if !on {
        return (false, "off");
    }
    const WORST: [SlotState; 8] = [
        SlotState::Silent,
        SlotState::Asking,
        SlotState::Off,
        SlotState::NoFlow,
        SlotState::TooWide,
        SlotState::Multicast,
        SlotState::NoDstack,
        SlotState::Granted,
    ];
    let states: Vec<SlotState> = s
        .slots
        .iter()
        .filter(|e| e.source.as_str().eq_ignore_ascii_case(source))
        .map(|e| e.state)
        .collect();
    WORST
        .iter()
        .find(|w| states.contains(w))
        .map_or((true, "no_slot"), |w| (true, key(*w)))
}

/// The source devices a read names: its links and its slots' sources.
fn sources(s: &ResendState) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let names = s
        .slots
        .iter()
        .map(|e| e.source.as_str())
        .chain(s.links.iter().map(|n| n.as_str()));
    for n in names.filter(|n| !n.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_owned());
        }
    }
    out
}

/// `/api/links`' resend part from the reads (`reads`: each device's name
/// and its read) and the stored windows: every line with its link on, a
/// slot or counts in the last 6 hours; every device that answers.
/// `name_of` gives a source its listed spelling (a link's name is lower
/// case on the wire).
pub fn lines(
    reads: &[(String, ResendState)],
    windows: &store::Windows,
    name_of: impl Fn(&str) -> String,
) -> (Vec<api::ResendLine>, Vec<api::ResendDevice>) {
    let mut out: Vec<api::ResendLine> = Vec::new();
    let mut devices = Vec::new();
    for (device, s) in reads {
        devices.push(api::ResendDevice {
            device: device.clone(),
            ability: ability(s.ability).to_owned(),
            serves: s.serves,
            links_on: s.links_total,
        });
        for src in sources(s) {
            let (on, state) = line_state(s, &src);
            out.push(api::ResendLine {
                from: name_of(&src),
                to: device.clone(),
                on,
                state: state.to_owned(),
                ..api::ResendLine::default()
            });
        }
    }
    for (rx, tx, recovered, missing) in windows {
        let same =
            |l: &api::ResendLine| l.to.eq_ignore_ascii_case(rx) && l.from.eq_ignore_ascii_case(tx);
        match out.iter_mut().find(|l| same(l)) {
            Some(l) => {
                l.recovered = *recovered;
                l.missing = *missing;
            }
            None => {
                let answers = reads.iter().any(|(d, _)| d.eq_ignore_ascii_case(rx));
                out.push(api::ResendLine {
                    from: tx.clone(),
                    to: rx.clone(),
                    on: false,
                    state: if answers { "off" } else { "" }.to_owned(),
                    recovered: *recovered,
                    missing: *missing,
                });
            }
        }
    }
    out.sort_by_key(|l| (l.to.to_ascii_lowercase(), l.from.to_ascii_lowercase()));
    devices.sort_by_key(|d| d.device.to_ascii_lowercase());
    (out, devices)
}

/// The fresh reads in `latest` (younger than [`STALE`]).
pub fn fresh(latest: &Latest, now: Instant) -> Vec<(String, ResendState)> {
    let map = latest.read().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<(String, ResendState)> = map
        .values()
        .filter(|r| now.saturating_duration_since(r.at) <= STALE)
        .map(|r| (r.device.clone(), r.state.clone()))
        .collect();
    out.sort_by_key(|(d, _)| d.to_ascii_lowercase());
    out
}

/// `/api/links`' resend part now: the fresh reads, the stored windows
/// ending at `now` (unix seconds), sources by the names `listed`.
pub fn links_part(
    latest: &Latest,
    store: &Store,
    listed: &[String],
    now: i64,
) -> Result<(Vec<api::ResendLine>, Vec<api::ResendDevice>), String> {
    let windows = store.resend_windows(now)?;
    let reads = fresh(latest, Instant::now());
    Ok(lines(&reads, &windows, |n| name_in(listed, n)))
}

/// `name` as `listed` spells it (case aside), else as it is.
pub fn name_in(listed: &[String], name: &str) -> String {
    listed
        .iter()
        .find(|l| l.eq_ignore_ascii_case(name))
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}

/// Starts the reader thread.
pub fn start(dante: dante::Shared, store: Arc<Store>, latest: Latest, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("resend".into())
        .spawn(move || Reader::default().run(&dante, &store, &latest, &stop))
        .expect("spawn the resend reader");
}

/// The reader's own state across its rounds.
#[derive(Default)]
struct Reader {
    peers: HashMap<String, Peer>,
    base: HashMap<String, Baseline>,
    /// Devices whose first silence was said in the log.
    told: HashSet<String>,
    sock: Option<(Ipv4Addr, UdpSocket)>,
}

impl Reader {
    fn run(mut self, dante: &dante::Shared, store: &Store, latest: &Latest, stop: &AtomicBool) {
        info!(
            every_s = CADENCE.every.as_secs(),
            "resend: reading the devices' resend links"
        );
        if let Err(e) = store.catch_up_resend(unix_now()) {
            warn!(error = %e, "resend: the rollup after the start failed");
        }
        let mut rolled = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            self.round(dante, store, latest, stop);
            if rolled.elapsed() >= ROLL_EVERY {
                if let Err(e) = store.roll_resend(unix_now(), 600) {
                    warn!(error = %e, "resend: rollup failed");
                }
                rolled = Instant::now();
            }
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    fn round(&mut self, dante: &dante::Shared, store: &Store, latest: &Latest, stop: &AtomicBool) {
        let (ip, devices) = {
            let st = dante.read().unwrap_or_else(|e| e.into_inner());
            (st.our_ip(), st.with_latency())
        };
        let names: Vec<String> = devices.iter().map(|(d, _)| d.name.clone()).collect();
        let keys: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
        self.peers.retain(|k, _| keys.contains(k));
        self.base.retain(|k, _| keys.contains(k));
        latest
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| keys.contains(k));
        if self.sock.as_ref().map(|(a, _)| Some(*a)) != Some(ip) {
            self.sock = ip.and_then(|ip| match client::unicast_socket(ip) {
                Ok(s) => {
                    info!(%ip, "resend: asking from the Dante address");
                    Some((ip, s))
                }
                Err(e) => {
                    warn!(%ip, error = %e, "resend: no socket");
                    None
                }
            });
        }
        let Some((_, sock)) = &self.sock else {
            return;
        };
        for (d, _) in &devices {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let key = d.name.to_ascii_lowercase();
            let peer = self.peers.entry(key.clone()).or_default();
            if peer.next.is_some_and(|n| n > Instant::now()) {
                continue;
            }
            // Several devices can share an address: never asked without
            // its own id.
            let Some(id) = d.device_id else {
                continue;
            };
            match client::resend_state(sock, *d.arc.ip(), id, WAIT) {
                Ok(s) => {
                    let now = Instant::now();
                    if !peer.answers {
                        info!(device = %d.name, ability = ability(s.ability), serves = s.serves,
                            links_on = s.links_total, "resend: device answers its resend state");
                    }
                    peer.answered_at(now, CADENCE);
                    let rows: Vec<(String, Counts)> = deltas(self.base.get(&key), &s)
                        .into_iter()
                        .map(|(n, c)| (name_in(&names, &n), c))
                        .collect();
                    if !rows.is_empty()
                        && let Err(e) = store.add_resend(unix_now(), &d.name, &rows)
                    {
                        warn!(device = %d.name, error = %e, "resend: counts not stored");
                    }
                    self.base.insert(key.clone(), Baseline::of(&s));
                    let mut map = latest.write().unwrap_or_else(|e| e.into_inner());
                    if let Some(before) = map.get(&key) {
                        changed(&d.name, &before.state, &s);
                    }
                    map.insert(
                        key,
                        Read {
                            device: d.name.clone(),
                            state: s,
                            at: now,
                        },
                    );
                }
                Err(InfoError::Timeout { .. }) => {
                    let was = peer.answers;
                    peer.quiet_at(Instant::now(), CADENCE);
                    if was && !peer.answers {
                        warn!(device = %d.name, misses = CADENCE.misses,
                            "resend: device stopped answering its resend state");
                        latest
                            .write()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&key);
                    } else if !was && self.told.insert(key) {
                        info!(device = %d.name,
                            "resend: device does not answer the resend state (no dstack device, or one older than v0.6.267): its lines get no switch");
                    }
                }
                Err(e) => {
                    warn!(device = %d.name, error = %e, "resend: state not read");
                    peer.quiet_at(Instant::now(), CADENCE);
                }
            }
        }
    }
}

/// Logs each line of `device` whose state changed between two reads (a
/// link switched, a lease granted or run out): the event.
fn changed(device: &str, before: &ResendState, now: &ResendState) {
    if before.started_unix_ms != now.started_unix_ms {
        info!(%device, "resend: the device started again, its counts count from zero");
    }
    let mut all = sources(now);
    for b in sources(before) {
        if !all.iter().any(|a| a.eq_ignore_ascii_case(&b)) {
            all.push(b);
        }
    }
    for src in all {
        let (a, b) = (line_state(before, &src), line_state(now, &src));
        if a != b {
            info!(%device, source = %src, from = a.1, to = b.1, on = b.0, "resend: a link's state changed");
        }
    }
}
