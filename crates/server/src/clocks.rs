//! The clock reader (dcontroller #124): every dstack device's own clock
//! figures (dsync's follower in the device, and its poll of the PC's dsync
//! service), asked with dstack's clock figures request on the Dante leg
//! (dstack #429, `dstack::info::client::clock_figures`) and kept as the
//! newest read per device for `GET /api/clocks`.
//!
//! Only a dstack device from v0.6.187 on answers. Every listed device is
//! asked; one that does not answer is asked again only after
//! [`RETRY_QUIET`], so the reader sends a request every [`READ_EVERY`] per
//! answering device and a few an hour per other device.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use dstack::info::ClockFigures;
use dstack::info::client;
use dstack::info::clock_figures::{TimeSource, poll_code, waiting_code};
use tracing::{info, warn};

use crate::dante::Shared;
use crate::history::unix_now;
pub use crate::infopoll::Cadence;
use crate::infopoll::{Heard, Poll};

/// How often an answering device is asked.
pub const READ_EVERY: Duration = Duration::from_secs(2);
/// How long one request waits for its reply.
pub const WAIT: Duration = Duration::from_millis(300);
/// How long a device that did not answer waits before it is asked again.
pub const RETRY_QUIET: Duration = Duration::from_secs(300);
/// Unanswered reads in a row after which a device is taken as gone quiet.
pub const MISSES: u32 = 5;
/// A read older than this is no longer listed, seconds.
pub const STALE_S: u64 = 60;

/// The newest read per device (by its name in lower case), and when.
pub type Latest = Arc<RwLock<HashMap<String, (api::ClockNode, Instant)>>>;

fn mac(id: [u8; 6]) -> String {
    id.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// One read as the API gives it.
pub fn node(device: &str, f: &ClockFigures) -> api::ClockNode {
    api::ClockNode {
        device: device.to_owned(),
        age_s: 0,
        source: match f.source {
            TimeSource::None => "none",
            TimeSource::Internal => "follower",
            TimeSource::Service => "service",
            TimeSource::System => "system",
        }
        .to_owned(),
        ready: f.ready,
        follower: f.follower.as_ref().map(|x| api::Follower {
            locked: x.locked,
            settled: x.settled,
            holdover: x.holdover,
            waiting: match waiting_code(x.waiting) {
                0 => None,
                1 => Some("stopped"),
                2 => Some("no PTP heard"),
                3 => Some("not locked"),
                4 => Some("not settled"),
                _ => Some("waits to agree"),
            }
            .map(str::to_owned),
            grandmaster: x.grandmaster.map(mac),
            holdovers: x.holdovers,
            freq_ppb: x.freq_ppb,
            error_p90_ns: x.error_p90_ns,
        }),
        service: f.service.as_ref().map(|x| api::ServicePoll {
            poll: match poll_code(Some(x.poll)) {
                1 => "usable",
                2 => "no reply",
                3 => "not locked",
                4 => "no date state",
                5 => "step near",
                6 => "slewing",
                _ => "none",
            }
            .to_owned(),
            reply_age_ms: x.reply_age_ms,
            locked: x.locked,
            settled: x.settled,
            holdover: x.holdover,
            holdovers: x.holdovers,
            freq_ppb: x.freq_ppb,
            grandmaster: x.grandmaster.map(mac),
        }),
        unwell_ms: None,
        ill_ms: None,
    }
}

/// A read this long after the one before it says nothing of the time
/// between them: twice what [`MISSES`] missed asks take, well below
/// [`RETRY_QUIET`].
const GAP: Duration = Duration::from_secs(2 * READ_EVERY.as_secs() * (MISSES as u64 + 1));

/// For how long `new` is not at its best for its cause: since the first
/// read that said it (`before`: the read before it, and how long ago),
/// `None` while it is. Another cause, or a gap in the reads, starts anew.
fn unwell(new: &api::ClockNode, before: Option<(&api::ClockNode, Duration)>) -> Option<u64> {
    let cause = new.unwell();
    let same = before.filter(|(b, _)| b.unwell() == cause);
    crate::unwell::count(
        cause.is_some(),
        same.map(|(b, ago)| (b.unwell_ms, ago)),
        GAP,
    )
}

/// For how long the health of `new` has not been ok, for any cause: as
/// [`unwell`], but only a gap in the reads starts it anew (#345).
fn ill(new: &api::ClockNode, before: Option<(&api::ClockNode, Duration)>) -> Option<u64> {
    crate::unwell::count(new.ill(), before.map(|(b, ago)| (b.ill_ms, ago)), GAP)
}

/// Every device read within [`STALE_S`], by name, each with its read's age.
pub fn snapshot(latest: &Latest, now: Instant) -> api::Clocks {
    let map = latest.read().unwrap_or_else(|e| e.into_inner());
    let mut nodes: Vec<api::ClockNode> = map
        .values()
        .filter_map(|(n, at)| {
            let age = now.saturating_duration_since(*at).as_secs();
            (age <= STALE_S).then(|| api::ClockNode {
                age_s: i64::try_from(age).unwrap_or(i64::MAX),
                ill_ms: n.ill_ms.map(crate::unwell::said),
                ..n.clone()
            })
        })
        .collect();
    nodes.sort_by_key(|n| n.device.to_lowercase());
    api::Clocks {
        now: unix_now(),
        nodes,
        services: Vec::new(),
    }
}

/// How long ago the newest read of any device was (#259: a reader that
/// stands still); `None` with fewer than two devices read, when one that
/// went silent would look the same.
pub fn silent(latest: &Latest, now: Instant) -> Option<Duration> {
    let map = latest.read().unwrap_or_else(|e| e.into_inner());
    map.values()
        .map(|(_, at)| now.saturating_duration_since(*at))
        .min()
        .filter(|_| map.len() >= 2)
}

/// The clock reader's cadence on the info port ([`crate::infopoll`]).
pub const CADENCE: Cadence = Cadence {
    every: READ_EVERY,
    retry_quiet: RETRY_QUIET,
    misses: MISSES,
};

/// Starts the reader thread.
pub fn start(dante: Shared, latest: Latest, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("clocks".into())
        .spawn(move || run(&dante, &latest, &stop))
        .expect("spawn the clock reader");
}

fn run(dante: &Shared, latest: &Latest, stop: &AtomicBool) {
    let mut poll = Poll::new("clocks", CADENCE);
    while !stop.load(Ordering::Relaxed) {
        let keys = poll.round(
            dante,
            stop,
            |s, d| Some(client::clock_figures(s, *d.arc.ip(), d.device_id, WAIT)),
            |d, heard| heard_from(latest, &d.name, heard),
        );
        latest
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| keys.contains(k));
        crate::infopoll::pause(stop);
    }
}

/// Keeps and logs what one ask of `device` came to.
fn heard_from(latest: &Latest, device: &str, heard: Heard<ClockFigures>) {
    match heard {
        Heard::Reply {
            value: f, first, ..
        } => {
            if first {
                info!(%device, source = ?f.source, ready = f.ready,
                    "clocks: device answers its clock figures");
            }
            let mut new = node(device, &f);
            let mut map = latest.write().unwrap_or_else(|e| e.into_inner());
            let key = device.to_ascii_lowercase();
            let before = map.get(&key).map(|(n, at)| (n, at.elapsed()));
            new.unwell_ms = unwell(&new, before);
            // After it: the health reads how long one cause has lasted.
            new.ill_ms = ill(&new, before);
            // A change of health is worth a line: it is the event.
            let before = map.get(&key).map(|(n, _)| n.health());
            if before.as_ref().is_some_and(|b| *b != new.health()) {
                let (state, why) = new.health();
                info!(%device, state, why, "clocks: clock state changed");
            }
            map.insert(key, (new, Instant::now()));
        }
        Heard::Stopped => {
            warn!(%device, misses = MISSES, "clocks: device stopped answering its clock figures");
        }
        Heard::Quiet => {}
        Heard::Failed(e) => warn!(%device, error = %e, "clocks: figures not read"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dstack::info::clock_figures::{FollowerFigures, ServiceFigures, poll_of_code};

    fn figures() -> ClockFigures {
        ClockFigures {
            sequence: 7,
            source: TimeSource::Internal,
            ready: true,
            follower: Some(FollowerFigures {
                locked: true,
                settled: true,
                holdover: false,
                waiting: None,
                grandmaster: Some([0, 0x1d, 0xc1, 0xaa, 0xbb, 0xcc]),
                holdovers: 2,
                freq_ppb: -41,
                error_p90_ns: Some(850),
                offset_from_service_ns: None,
            }),
            service: Some(ServiceFigures {
                poll: poll_of_code(2).flatten().expect("poll 2 is no reply"),
                reply_age_ms: Some(1500),
                locked: false,
                settled: false,
                mode: 0,
                holdover: false,
                holdovers: 0,
                freq_ppb: 0,
                grandmaster: None,
            }),
        }
    }

    #[test]
    fn a_read_names_its_source_states_and_grandmaster() {
        let n = node("dsg", &figures());
        assert_eq!(
            (n.device.as_str(), n.source.as_str(), n.ready),
            ("dsg", "follower", true)
        );
        let f = n.follower.as_ref().unwrap();
        assert!(f.locked && f.settled && !f.holdover);
        assert_eq!(f.waiting, None);
        assert_eq!(f.grandmaster.as_deref(), Some("00:1d:c1:aa:bb:cc"));
        assert_eq!(
            (f.holdovers, f.freq_ppb, f.error_p90_ns),
            (2, -41, Some(850))
        );
        let s = n.service.as_ref().unwrap();
        assert_eq!((s.poll.as_str(), s.reply_age_ms), ("no reply", Some(1500)));
        assert_eq!(n.health().0, "ok");
        // A device on the service alone, which does not reply.
        let mut on_service = figures();
        on_service.source = TimeSource::Service;
        on_service.follower = None;
        let n = node("pc", &on_service);
        assert_eq!(n.source, "service");
        assert_eq!(n.health(), ("bad", "dsync service: no reply".to_owned()));
    }

    #[test]
    fn how_long_a_clock_is_not_at_its_best_is_counted_from_its_first_such_read() {
        let mut unsettled = figures();
        unsettled.follower.as_mut().unwrap().settled = false;
        let well = node("dsg", &figures());
        let mut n = node("dsg", &unsettled);
        let two = Duration::from_secs(2);
        assert_eq!(unwell(&well, None), None);
        // The first read that says it, after a good one or as the first.
        assert_eq!(unwell(&n, None), Some(0));
        assert_eq!(unwell(&n, Some((&well, two))), Some(0));
        n.unwell_ms = Some(4_000);
        assert_eq!(unwell(&n, Some((&n, two))), Some(6_000));
        // Well again: nothing left of it.
        assert_eq!(unwell(&well, Some((&n, two))), None);
    }

    #[test]
    fn the_count_starts_again_with_another_cause_and_after_a_gap_in_the_reads() {
        let two = Duration::from_secs(2);
        let with = |settled: bool, holdover: bool| {
            let mut f = figures();
            let x = f.follower.as_mut().unwrap();
            (x.settled, x.holdover) = (settled, holdover);
            node("dsg", &f)
        };
        // The PTP leader was off for 20 minutes and is back: the clock
        // locks and settles, no fault from the minutes before.
        let mut alone = with(true, true);
        alone.unwell_ms = Some(1_200_000);
        let settling = with(false, false);
        assert_eq!(unwell(&settling, Some((&alone, two))), Some(0));
        // Not read for five minutes: what it was before says nothing of
        // the time between.
        let mut before = with(false, false);
        before.unwell_ms = Some(4_000);
        assert_eq!(unwell(&settling, Some((&before, RETRY_QUIET))), Some(0));
    }

    #[test]
    fn how_long_a_clock_is_in_trouble_goes_on_through_a_change_of_cause() {
        let latest = Latest::default();
        let (holdover, lost) = {
            let mut h = figures();
            h.follower.as_mut().unwrap().holdover = true;
            let mut l = figures();
            l.follower.as_mut().unwrap().locked = false;
            (h, l)
        };
        let read = |f: &ClockFigures| {
            heard_from(
                &latest,
                "Dsg",
                Heard::Reply {
                    value: f.clone(),
                    first: false,
                    asked: Instant::now(),
                },
            );
        };
        // The newest read put `s` seconds back.
        let earlier = |s: u64| {
            let mut m = latest.write().unwrap();
            let at = &mut m.get_mut("dsg").unwrap().1;
            *at = at.checked_sub(Duration::from_secs(s)).unwrap();
        };
        // Both counts in whole tens of seconds: the test's own time aside.
        let counts = || {
            let m = latest.read().unwrap();
            let n = &m["dsg"].0;
            let tens = |ms: u64| ms / 10_000;
            (n.unwell_ms.map(tens), n.ill_ms.map(tens))
        };
        read(&figures());
        assert_eq!(counts(), (None, None));
        read(&holdover);
        for _ in 0..3 {
            earlier(20);
            read(&holdover);
        }
        assert_eq!(counts(), (Some(6), Some(6)));
        // The PTP leader is back, the clock not locked yet: another cause.
        earlier(20);
        read(&lost);
        assert_eq!(counts(), (Some(0), Some(8)));
        // The answer says it in steps, a minute at most, and it lasts.
        let said = &snapshot(&latest, Instant::now()).nodes[0];
        assert_eq!(said.ill_ms, Some(api::HELD_MS));
        assert_eq!(said.lasting(), said.health());
        read(&figures());
        assert_eq!(counts(), (None, None));
        // Not read for longer than the reader's misses take: anew.
        read(&lost);
        earlier(20);
        read(&lost);
        assert_eq!(counts(), (Some(2), Some(2)));
        earlier(GAP.as_secs() + 1);
        read(&lost);
        assert_eq!(counts(), (Some(0), Some(0)));
    }

    #[test]
    fn the_list_drops_a_read_gone_stale_and_ages_the_rest() {
        let latest: Latest = Latest::default();
        let now = Instant::now();
        {
            let mut m = latest.write().unwrap();
            m.insert(
                "b".into(),
                (node("B", &figures()), now - Duration::from_secs(3)),
            );
            m.insert(
                "a".into(),
                (
                    node("a", &figures()),
                    now - Duration::from_secs(STALE_S + 5),
                ),
            );
            m.insert("c".into(), (node("c", &figures()), now));
        }
        let c = snapshot(&latest, now);
        let got: Vec<(&str, i64)> = c
            .nodes
            .iter()
            .map(|n| (n.device.as_str(), n.age_s))
            .collect();
        assert_eq!(got, [("B", 3), ("c", 0)]);
    }
}
