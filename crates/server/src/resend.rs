//! The resend links (dcontroller #219, dstack #524): a dstack receiver
//! asks its source device again for the packets the network lost, per
//! link (receiver ← source device), from dstack v0.6.267.
//!
//! The reader asks every listed dstack device from v0.6.267 for its
//! resend state on the Dante leg (dstack's `info::client::resend_state`,
//! request `d5 b7`) every [`CADENCE`]'s 5 s: dstack's own doc says
//! dcontroller polls it every few seconds and diffs the counts of two
//! reads; 5 s gives the 5-minute chart 60 points of bars and costs at most
//! 5 pages of 1376 bytes per answering device, half of a second of its
//! 10-a-second bound. A device whose ARC record names no such dstack (an
//! older one, or Dante hardware, would only time out) is never asked: it
//! is said once in the log while it stays listed, and its lines have no
//! switch. One that does not answer all the same is asked again only
//! every 5 minutes. What each read added on each line ([`step`]) goes to
//! the history DB (`store.rs`, schema step 16), the newest read per device
//! stays in [`Latest`] for `/api/links`. `switch.rs` switches one link
//! (`d5 b9`), confirmed and logged.
//!
//! From v0.6.313 (#164) a receiver links every dstack source by itself and
//! keeps only the links switched off ([`automatic_links`]): it lists a
//! source only while a flow comes from it, and Dante hardware not at all.
//! What it does not list is not said, never "off".

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::resend as api;
use dstack::announce::VERSION_KEY;
use dstack::discover::Device;
use dstack::info::client;
use dstack::info::resend_links::{Ability, ResendState, SlotState};
use dstack::network_floor::Version;
use dstack::resend::asking::AskCounts;
use tracing::{info, warn};

use crate::dante;
use crate::history::{Store, unix_now};
use crate::infopoll::{Cadence, Heard, Poll};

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
    /// Its links are automatic ([`automatic_links`]).
    pub automatic: bool,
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
    /// Lost and not recovered in time: gaps the audio had. A version-2
    /// read (dstack v0.6.278) gives it exactly, the growth of the slot's
    /// `given_up` (holes still open at the playout point). A version-1
    /// read has no such counter: `lost - recovered`, counted once holes
    /// are settled, open at two reads in a row ([`step`]); dstack counts a
    /// loss at its first ask and its recovery when the resent packet
    /// comes, so a hole open at one read may be recovered right after it.
    /// That estimate is per slot, not per hole (two holes each open at one
    /// read count as one), and a hole the late original filled stays in
    /// `lost`.
    pub missing: u64,
    pub duplicated: u64,
    pub too_late: u64,
    /// What the late originals filled (dstack#583): `lost - recovered -
    /// given_up` of this read's growth, version 2 only (0 for version 1).
    /// Signed: a hole lost at one read and given up at the next counts +1
    /// then -1, so any range's sum is that range's figure (shown clamped
    /// at 0).
    pub filled: i64,
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.asked += o.asked;
        self.lost += o.lost;
        self.recovered += o.recovered;
        self.missing += o.missing;
        self.duplicated += o.duplicated;
        self.too_late += o.too_late;
        self.filled += o.filled;
    }

    /// It counted anything.
    pub fn any(&self) -> bool {
        *self != Counts::default()
    }
}

/// The holes a slot's counts leave open: lost and not (yet) recovered.
fn open(c: &AskCounts) -> u64 {
    c.lost.saturating_sub(c.recovered)
}

/// One slot as the last read left it: its counts, and how many of its
/// holes are counted as missing already (settled).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    slot: u8,
    source: String,
    counts: AskCounts,
    settled: u64,
}

/// A device's slots at its last read, which the next read is diffed
/// against.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baseline {
    started_unix_ms: u64,
    slots: Vec<Slot>,
}

/// What a slot of the read `now` starts from, before its counts are diffed.
enum From {
    /// Its counts and settled holes at the last read.
    Last(AskCounts, u64),
    /// Nothing: counted from zero (another start of the device, a counter
    /// that fell, a slot not listed before: it had no counts).
    Zero,
    /// A new baseline: the slot was listed with another source (its counts
    /// cannot be split), or this is the device's first read (their time is
    /// not known).
    Base,
}

/// The read `now` against the last one (`prev`): what it added per source
/// device (case aside, its first spelling; only sources that counted
/// anything) and the baseline for the next read. Every counter grows by
/// its difference; one that fell started again from zero. Still missing:
/// a version-2 read's `given_up` growth (exact), and what the late
/// originals filled beside it ([`Counts::filled`]); a version-1 read's
/// hole is missing once it is open at two reads in a row (`min` of the two
/// reads' open holes), counted once (`Slot::settled`): a hole whose resend
/// comes right after a read is never missing. A slot with no flow (no
/// source) belongs to no line.
pub fn step(prev: Option<&Baseline>, now: &ResendState) -> (Vec<(String, Counts)>, Baseline) {
    let restarted = prev.is_some_and(|p| p.started_unix_ms != now.started_unix_ms);
    // dstack v0.6.278's state body: each slot's packets given up.
    let exact = now.version >= 2;
    let mut out: Vec<(String, Counts)> = Vec::new();
    let mut next = Baseline {
        started_unix_ms: now.started_unix_ms,
        slots: Vec::new(),
    };
    for e in &now.slots {
        let src = e.source.as_str();
        let from = match prev {
            None => From::Base,
            Some(_) if restarted => From::Zero,
            Some(p) => match p
                .slots
                .iter()
                .find(|x| x.slot == e.slot && x.source.eq_ignore_ascii_case(src))
            {
                Some(x)
                    if e.counts.lost < x.counts.lost
                        || e.counts.recovered < x.counts.recovered
                        || e.counts.given_up < x.counts.given_up =>
                {
                    From::Zero
                }
                Some(x) => From::Last(x.counts, x.settled),
                None if p.slots.iter().any(|x| x.slot == e.slot) => From::Base,
                None => From::Zero,
            },
        };
        let (before, settled) = match from {
            From::Last(c, s) => (c, s),
            From::Zero => (AskCounts::default(), 0),
            From::Base => (e.counts, open(&e.counts)),
        };
        let g = |n: u64, b: u64| if n >= b { n - b } else { n };
        let held = open(&before).min(open(&e.counts));
        let (lost, recovered) = (
            g(e.counts.lost, before.lost),
            g(e.counts.recovered, before.recovered),
        );
        let (missing, filled) = if exact {
            let given_up = g(e.counts.given_up, before.given_up);
            let s = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
            (given_up, s(lost) - s(recovered) - s(given_up))
        } else {
            (held.saturating_sub(settled), 0)
        };
        let d = Counts {
            asked: g(e.counts.asked, before.asked),
            lost,
            recovered,
            missing,
            duplicated: g(e.counts.duplicated, before.duplicated),
            too_late: g(e.counts.too_late, before.too_late),
            filled,
        };
        next.slots.push(Slot {
            slot: e.slot,
            source: src.to_owned(),
            counts: e.counts,
            settled: settled.max(held),
        });
        if src.is_empty() || !d.any() {
            continue;
        }
        match out.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(src)) {
            Some((_, c)) => c.add(&d),
            None => out.push((src.to_owned(), d)),
        }
    }
    (out, next)
}

/// Whether the read `s` has the link from `source` on. A receiver whose
/// links are switched on one by one names every link on, so any other is
/// off; an `automatic` one names at most 8 of the sources linked now and
/// lists a slot of each, so one in neither is not known (`None`).
pub fn listed(s: &ResendState, source: &str, automatic: bool) -> Option<bool> {
    let named = s
        .links
        .iter()
        .any(|n| n.as_str().eq_ignore_ascii_case(source));
    if named || !automatic {
        return Some(named);
    }
    s.slots
        .iter()
        .filter(|e| e.source.as_str().eq_ignore_ascii_case(source))
        .map(|e| e.state != SlotState::Off)
        .max()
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
/// no slot from that source: `no_slot` (no flow from it now). An
/// `automatic` receiver that does not list the source says nothing of it:
/// off, with no key.
pub fn line_state(s: &ResendState, source: &str, automatic: bool) -> (bool, &'static str) {
    match listed(s, source, automatic) {
        Some(true) => {}
        Some(false) => return (false, "off"),
        None => return (false, ""),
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

/// `/api/links`' resend part from the reads and the stored windows: every
/// line with its link on, a slot or counts in the last 6 hours; every
/// device that answers. `name_of` gives a source its listed spelling (a
/// link's name is lower case on the wire). `hardware`: a listed device that
/// is no dstack one. An automatic receiver lists it `off` while its slot
/// still has counts of a flow before, though nobody switched it off: its
/// line says nothing then.
pub fn lines(
    reads: &[Read],
    windows: &store::Windows,
    name_of: impl Fn(&str) -> String,
    hardware: impl Fn(&str) -> bool,
) -> (Vec<api::ResendLine>, Vec<api::ResendDevice>) {
    let mut out: Vec<api::ResendLine> = Vec::new();
    let mut devices = Vec::new();
    for Read {
        device,
        state: s,
        automatic,
        ..
    } in reads
    {
        devices.push(api::ResendDevice {
            device: device.clone(),
            ability: ability(s.ability).to_owned(),
            serves: s.serves,
            links_on: s.links_total,
            automatic: *automatic,
        });
        for src in sources(s) {
            let (on, state) = match line_state(s, &src, *automatic) {
                (false, _) if *automatic && hardware(&src) => (false, ""),
                said => said,
            };
            out.push(api::ResendLine {
                from: name_of(&src),
                to: device.clone(),
                on,
                state: state.to_owned(),
                exact: s.version >= 2,
                automatic: *automatic,
                ..api::ResendLine::default()
            });
        }
    }
    for w in windows {
        let same = |l: &api::ResendLine| {
            l.to.eq_ignore_ascii_case(&w.rx) && l.from.eq_ignore_ascii_case(&w.tx)
        };
        match out.iter_mut().find(|l| same(l)) {
            Some(l) => {
                l.recovered = w.recovered;
                l.missing = w.missing;
                l.filled_late = w.filled;
            }
            None => {
                let read = reads.iter().find(|r| r.device.eq_ignore_ascii_case(&w.rx));
                out.push(api::ResendLine {
                    from: w.tx.clone(),
                    to: w.rx.clone(),
                    on: false,
                    state: if read.is_some_and(|r| !r.automatic) {
                        "off"
                    } else {
                        ""
                    }
                    .to_owned(),
                    recovered: w.recovered,
                    missing: w.missing,
                    filled_late: w.filled,
                    exact: read.is_some_and(|r| r.state.version >= 2),
                    automatic: read.is_some_and(|r| r.automatic),
                });
            }
        }
    }
    out.sort_by_key(|l| (l.to.to_ascii_lowercase(), l.from.to_ascii_lowercase()));
    devices.sort_by_key(|d| d.device.to_ascii_lowercase());
    (out, devices)
}

/// The fresh reads in `latest` (younger than [`STALE`]).
pub fn fresh(latest: &Latest, now: Instant) -> Vec<Read> {
    let map = latest.read().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<Read> = map
        .values()
        .filter(|r| now.saturating_duration_since(r.at) <= STALE)
        .cloned()
        .collect();
    out.sort_by_key(|r| r.device.to_ascii_lowercase());
    out
}

/// `/api/links`' resend part now: the fresh reads, the stored windows
/// ending at `now` (unix seconds), sources by the names `listed`, those
/// that are no dstack device in `hardware`.
pub fn links_part(
    latest: &Latest,
    store: &Store,
    listed: &[String],
    hardware: &[String],
    now: i64,
) -> Result<(Vec<api::ResendLine>, Vec<api::ResendDevice>), String> {
    let windows = store.resend_windows(now)?;
    let reads = fresh(latest, Instant::now());
    Ok(lines(
        &reads,
        &windows,
        |n| name_in(listed, n),
        |n| hardware.iter().any(|h| h.eq_ignore_ascii_case(n)),
    ))
}

/// `name` as `listed` spells it (case aside), else as it is.
pub fn name_in(listed: &[String], name: &str) -> String {
    listed
        .iter()
        .find(|l| l.eq_ignore_ascii_case(name))
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}

/// The first dstack that answers the resend state (dstack #524).
pub const FIRST: Version = Version::new(0, 6, 267);

/// Whether `d` is a dstack device that answers the resend state: its ARC
/// record's `dstack_vers` is [`FIRST`] or newer. Anything else (Dante
/// hardware, an older dstack) is never asked: it would only time out.
/// (dstack keeps such checks on its `Device`, as `states_flow_slots`: this
/// one belongs there too, a follow-up for dstack; until then it is here.)
pub fn answers_resend(d: &Device) -> bool {
    runs(d, FIRST)
}

/// The first dstack whose receivers link every dstack source by themselves
/// and keep only the links switched off (dstack #524, #164). The state's
/// body does not say it, so the version does.
pub const AUTOMATIC: Version = Version::new(0, 6, 313);

/// Whether `d`'s resend links are automatic ([`AUTOMATIC`]).
pub fn automatic_links(d: &Device) -> bool {
    runs(d, AUTOMATIC)
}

/// Whether `d` runs dstack `first` or newer (its ARC record's
/// `dstack_vers`).
pub(crate) fn runs(d: &Device, first: Version) -> bool {
    d.txt
        .get(VERSION_KEY)
        .and_then(|v| Version::parse(v))
        .is_some_and(|v| v >= first)
}

/// Starts the reader thread.
pub fn start(dante: dante::Shared, store: Arc<Store>, latest: Latest, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("resend".into())
        .spawn(move || run(&dante, &store, &latest, &stop))
        .expect("spawn the resend reader");
}

fn run(dante: &dante::Shared, store: &Store, latest: &Latest, stop: &AtomicBool) {
    info!(
        every_s = CADENCE.every.as_secs(),
        "resend: reading the devices' resend links"
    );
    if let Err(e) = store.catch_up_resend(unix_now()) {
        warn!(error = %e, "resend: the rollup after the start failed");
    }
    let mut poll = Poll::new("resend", CADENCE);
    let mut base: HashMap<String, Baseline> = HashMap::new();
    // Devices whose first silence was said in the log, and those not
    // asked (their ARC record names no dstack that answers).
    let mut told: HashSet<String> = HashSet::new();
    let mut skipped: HashSet<String> = HashSet::new();
    let mut rolled = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let names = dante.read().unwrap_or_else(|e| e.into_inner()).names();
        let keys = poll.round(
            dante,
            stop,
            // Only a dstack device that can answer (its ARC record says
            // so), and never without its own id (several devices can share
            // an address).
            |s, d| {
                if !answers_resend(d) {
                    if skipped.insert(d.name.to_ascii_lowercase()) {
                        info!(device = %d.name, dstack = d.txt.get(VERSION_KEY).map_or("none", String::as_str),
                            "resend: not asked: no dstack device, or one older than v0.6.267 (its lines get no switch)");
                    }
                    return None;
                }
                d.device_id
                    .map(|id| client::resend_state(s, *d.arc.ip(), id, WAIT))
            },
            |d, heard| {
                let key = d.name.to_ascii_lowercase();
                match heard {
                    Heard::Reply {
                        value: s,
                        first,
                        asked,
                    } => {
                        if first {
                            let counts = if s.version >= 2 {
                                "still missing is its own given_up count"
                            } else {
                                "dstack older than 0.6.278: still missing is the two-reads estimate"
                            };
                            info!(device = %d.name, ability = ability(s.ability), serves = s.serves,
                                links_on = s.links_total, automatic = automatic_links(d), state_version = s.version, counts,
                                "resend: device answers its resend state");
                        }
                        let (rows, next) = step(base.get(&key), &s);
                        base.insert(key.clone(), next);
                        let rows: Vec<(String, Counts)> = rows
                            .into_iter()
                            .map(|(n, c)| (name_in(&names, &n), c))
                            .collect();
                        if !rows.is_empty()
                            && let Err(e) = store.add_resend(unix_now(), &d.name, &rows)
                        {
                            warn!(device = %d.name, error = %e, "resend: counts not stored");
                        }
                        keep(latest, &d.name, s, automatic_links(d), asked);
                    }
                    Heard::Stopped => {
                        warn!(device = %d.name, misses = CADENCE.misses,
                            "resend: device stopped answering its resend state");
                        // It answered: its silence is no old dstack.
                        told.insert(key.clone());
                        latest
                            .write()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&key);
                    }
                    Heard::Quiet => {
                        if told.insert(key) {
                            info!(device = %d.name,
                                "resend: device does not answer the resend state (another app holds its address's info port?): its lines get no switch");
                        }
                    }
                    Heard::Failed(e) => {
                        warn!(device = %d.name, error = %e, "resend: state not read")
                    }
                }
            },
        );
        base.retain(|k, _| keys.contains(k));
        // A device that leaves and comes back is said again.
        told.retain(|k| keys.contains(k));
        skipped.retain(|k| keys.contains(k));
        latest
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| keys.contains(k));
        if rolled.elapsed() >= ROLL_EVERY {
            if let Err(e) = store.roll_resend(unix_now(), 600) {
                warn!(error = %e, "resend: rollup failed");
            }
            rolled = Instant::now();
        }
        crate::infopoll::pause(stop);
    }
}

/// Keeps `device`'s read `s`, asked at `asked`, as its newest, unless a
/// newer one is kept already (a switch's read made meanwhile: it must not
/// be put back by an older one); logs each line whose state changed.
/// `automatic`: the device's links are ([`automatic_links`]).
pub fn keep(latest: &Latest, device: &str, s: ResendState, automatic: bool, asked: Instant) {
    let mut map = latest.write().unwrap_or_else(|e| e.into_inner());
    let key = device.to_ascii_lowercase();
    if let Some(before) = map.get(&key) {
        if before.at > asked {
            return;
        }
        changed(device, &before.state, &s, automatic);
    }
    map.insert(
        key,
        Read {
            device: device.to_owned(),
            state: s,
            automatic,
            at: Instant::now(),
        },
    );
}

/// A line's state in a log line: a source not listed has no key.
fn said(key: &'static str) -> &'static str {
    if key.is_empty() { "not_listed" } else { key }
}

/// Logs each line of `device` whose state changed between two reads (a
/// link switched, a lease granted or run out): the event.
fn changed(device: &str, before: &ResendState, now: &ResendState, automatic: bool) {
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
        let (a, b) = (
            line_state(before, &src, automatic),
            line_state(now, &src, automatic),
        );
        if a != b {
            info!(%device, source = %src, from = said(a.1), to = said(b.1), on = b.0, "resend: a link's state changed");
        }
    }
}
