//! The loss reader (#340): how much audio every dstack device lost since
//! its start, asked with dstack's loss figures request on the Dante leg
//! (dstack #673, `dstack::info::client::loss_figures`) and kept as the
//! newest read per device for `GET /api/losses`, which camera-box's rig
//! test reads before and after its recording.
//!
//! Only a dstack device from v0.6.332 on answers. A device is asked by its
//! id: several share one PC's address, and an ask without an id is answered
//! by any of them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use dcontroller_api::losses as api;
use dstack::info::{LossFigures, client};
use tracing::{info, warn};

use crate::dante::Shared;
use crate::history::unix_now;
use crate::infopoll::{Cadence, Heard, Poll};

/// How often an answering device is asked; the counts carry their own time.
const READ_EVERY: Duration = Duration::from_secs(5);
/// How long one request waits for its reply.
const WAIT: Duration = Duration::from_millis(300);
/// How long a device that did not answer waits before it is asked again.
const RETRY_QUIET: Duration = Duration::from_secs(300);
/// Unanswered reads in a row after which a device is taken as gone quiet.
const MISSES: u32 = 5;
/// A read older than this is no longer listed, seconds.
const STALE_S: u64 = 60;

/// The newest read per device (by its name in lower case), and when.
pub type Latest = Arc<RwLock<HashMap<String, (api::LossNode, Instant)>>>;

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
                let id = d.device_id?;
                Some(client::loss_figures(s, *d.arc.ip(), Some(id), WAIT))
            },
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
fn heard_from(latest: &Latest, device: &str, heard: Heard<LossFigures>) {
    match heard {
        Heard::Reply {
            value: f, first, ..
        } => {
            if first {
                info!(%device, app = f.app.is_some(), "losses: device answers its loss figures");
            }
            latest.write().unwrap_or_else(|e| e.into_inner()).insert(
                device.to_ascii_lowercase(),
                (node(device, &f), Instant::now()),
            );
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
}
