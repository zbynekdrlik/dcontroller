//! The read-back of a switch and of an arrival (#168, #258): the receivers
//! read again while a row of the scene is still being set up, then each
//! row's result. Its loop is pure over its callbacks, so it is tested
//! without a network (`tests/read_back.rs`).

use std::collections::{BTreeMap, BTreeSet};

use dcontroller_api as api;
use tracing::{info, warn};

use super::{SETTLE_EVERY, SETTLE_READS, Scenes, listed, outcome};
use crate::change;
use crate::dante::{self, Shared};

/// The rows still being set up, each with its action and its channel as
/// read: sent (`changed`) or already as the scene (`kept`), its source on
/// the network, read `pending` from the source the scene asks. A kept row
/// counts too (#258): a receiver that just came online holds the scene's
/// subscription in its own memory and still resolves it. A `failed` row's
/// send did not take and a `held` one is never sent: neither waits. Nor
/// does a row read from another source (re-patched since): it cannot end
/// as the scene.
pub(super) fn settling<'a>(
    rows: &'a [(api::SceneRow, String)],
    devices: &api::Devices,
    read: &'a BTreeMap<String, Result<Vec<api::RxChannel>, String>>,
) -> Vec<(&'a api::SceneRow, &'a str, &'a api::RxChannel)> {
    rows.iter()
        .filter(|(r, action)| {
            (action == "changed" || action == "kept")
                && r.source
                    .as_ref()
                    .is_some_and(|s| listed(devices, &s.device).is_some())
        })
        .filter_map(|(r, action)| {
            read.get(&r.rx_device.to_ascii_lowercase())
                .and_then(|x| x.as_ref().ok())
                .and_then(|rx| rx.iter().find(|c| c.channel == r.rx_channel))
                .filter(|c| {
                    c.state.as_deref() == Some("pending") && change::same(&c.source, &r.source)
                })
                .map(|c| (r, action.as_str(), c))
        })
        .collect()
}

/// Reads the receivers `devices` (`read_rx`) until no row of `rows` is
/// still being set up ([`settling`] against what `listed_now` lists), at
/// most `reads` times with `wait` between two reads, and gives each
/// receiver's last read by its lowercase name. A re-read that fails after
/// a good read keeps the good one and ends that receiver's wait (#258):
/// one lost reply is no "not read back" (a row still pending in the kept
/// read stays not as the scene), and a receiver that died costs one
/// failed read, not the bound. `name` is the scene's, for the log.
/// Pure over its three callbacks, so the loop is unit-tested without a
/// network.
pub(super) fn settle(
    name: &str,
    devices: &[String],
    rows: &[(api::SceneRow, String)],
    reads: usize,
    mut read_rx: impl FnMut(&str) -> Result<Vec<api::RxChannel>, String>,
    mut listed_now: impl FnMut() -> api::Devices,
    mut wait: impl FnMut(),
) -> BTreeMap<String, Result<Vec<api::RxChannel>, String>> {
    let reads = reads.max(1);
    let mut read: BTreeMap<String, Result<Vec<api::RxChannel>, String>> = BTreeMap::new();
    // Receivers read no more: their good read stands.
    let mut ended: BTreeSet<String> = BTreeSet::new();
    for attempt in 1..=reads {
        for d in devices {
            let key = d.to_ascii_lowercase();
            if ended.contains(&key) {
                continue;
            }
            match read_rx(d) {
                Err(e) if matches!(read.get(&key), Some(Ok(_))) => {
                    warn!(device = %d, attempt, error = %e,
                        "scene: read back failed, its earlier read stands and it is read no more");
                    ended.insert(key);
                }
                r => {
                    if let Err(e) = &r {
                        warn!(device = %d, attempt, error = %e, "scene: read back failed");
                    }
                    read.insert(key, r);
                }
            }
        }
        let listed = listed_now();
        let waits: Vec<_> = settling(rows, &listed, &read)
            .into_iter()
            .filter(|(r, _, _)| !ended.contains(&r.rx_device.to_ascii_lowercase()))
            .collect();
        if waits.is_empty() {
            info!(%name, attempt, ended = ended.len(), "scene: read back settled");
            break;
        }
        for (r, action, c) in &waits {
            info!(%name, attempt, reads, rx_device = %r.rx_device, rx_channel = r.rx_channel,
                %action, asked = ?r.source, status = ?c.status,
                "scene: read back waits for a row still being set up");
        }
        if attempt == reads {
            warn!(%name, attempt, rows = waits.len(), "scene: rows still being set up after the last read back");
        } else {
            wait();
        }
    }
    read
}

/// A read-back's rows: the receivers `devices` read until none of `done`'s
/// rows (row, action, message) is still being set up ([`settle`]), then
/// each row's result against its receiver's last good read (its error
/// when it never answered), logged. Pure over its three callbacks like
/// [`settle`].
pub(super) fn read_rows(
    name: &str,
    devices: &[String],
    done: &[(api::SceneRow, String, String)],
    reads: usize,
    read_rx: impl FnMut(&str) -> Result<Vec<api::RxChannel>, String>,
    listed_now: impl FnMut() -> api::Devices,
    wait: impl FnMut(),
) -> Vec<api::ApplyRow> {
    let pairs: Vec<(api::SceneRow, String)> = done
        .iter()
        .map(|(r, a, _)| (r.clone(), a.clone()))
        .collect();
    let read = settle(name, devices, &pairs, reads, read_rx, listed_now, wait);
    done.iter()
        .map(|(row, action, message)| {
            let out = outcome(
                row,
                action,
                message,
                read.get(&row.rx_device.to_ascii_lowercase()),
            );
            info!(rx_device = %out.rx_device, rx_channel = out.rx_channel, action = %out.action,
                asked = ?out.asked, after = ?out.after, state = ?out.state, status = ?out.status,
                ok = out.ok, message = %out.message, "scene: row result");
            out
        })
        .collect()
}

impl Scenes {
    /// Reads every receiver of `scene` back, again while a row is still
    /// being set up ([`settling`]), and gives each row's result. The reads do not
    /// replace the shown state (the background read compares against it
    /// to log changes made outside dcontroller): the receivers are made
    /// due for it instead.
    pub(super) fn read_back(
        &self,
        dante: &Shared,
        scene: &api::Scene,
        done: &[(api::SceneRow, String, String)],
    ) -> Vec<api::ApplyRow> {
        let rows = read_rows(
            &scene.name,
            &scene.devices,
            done,
            SETTLE_READS,
            |d| dante::read_rx_now(dante, d),
            || dante::snapshot(dante),
            || std::thread::sleep(SETTLE_EVERY),
        );
        dante::mark_all_due(dante, &scene.devices);
        rows
    }
}
