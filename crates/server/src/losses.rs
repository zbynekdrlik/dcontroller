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
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::{State, losses as api};
use dstack::discover::Device;
use dstack::info::{LossFigures, client};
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

/// The first dstack that answers.
const FIRST: Version = Version::new(0, 6, 332);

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
                Some(client::loss_figures(s, *d.arc.ip(), Some(id), WAIT))
            },
            |d, heard| heard_from(latest, &d.name, heard),
        );
        let mut all = latest.write().unwrap_or_else(|e| e.into_inner());
        all.retain(|k, _| keys.contains(k));
        all.window.retain(|k, _| keys.contains(k));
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
        warn!(%device, state = is.class(), gaps = r.gaps, packets = r.packets, secs = r.secs,
            "losses: device loses what it receives");
    } else if was > State::Ok && is == State::Ok {
        info!(%device, "losses: device loses nothing any more");
    }
}

/// Keeps and logs what one ask of `device` came to.
fn heard_from(latest: &Latest, device: &str, heard: Heard<LossFigures>) {
    match heard {
        Heard::Reply {
            value: f, first, ..
        } => {
            if first {
                info!(%device, app = f.app.is_some(), "losses: device answers its loss figures");
            }
            let (key, at) = (device.to_ascii_lowercase(), Instant::now());
            let mut n = node(device, &f);
            let mut all = latest.write().unwrap_or_else(|e| e.into_inner());
            n.recent = all.window.entry(key.clone()).or_default().add(&n, at);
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
    use dstack::info::{AppLosses, loss_figures};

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
                value,
                first: false,
                asked: Instant::now(),
            }
        };
        heard_from(&latest, "mbc-snv", reply(100));
        heard_from(&latest, "MBC-snv", reply(200));
        heard_from(&latest, "mbc-snv", Heard::Quiet);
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
                    value,
                    first: false,
                    asked: Instant::now(),
                },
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
}
