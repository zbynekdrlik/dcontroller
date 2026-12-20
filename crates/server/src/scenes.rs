//! Dante patch scenes (#168): a named set of RX subscriptions of chosen
//! receivers, saved from their live state in the history DB (site data,
//! never in the repo), previewed row by row against the live state, and
//! switched to only on an operator's confirmed request. A switch first
//! saves the receivers' state as `before <scene> <time>` (the way back),
//! sends each differing row through the one subscription path
//! ([`Changes::apply`], logged with the user), skips rows already as the
//! scene asks, keeps going past a failed row, then reads every receiver
//! back and reports each row. A switch is never made on its own; the
//! receivers of the last one that come online after it get their rows set
//! ([`follow`], #252). A row naming a device renamed outside dcontroller,
//! or a source never on the network here, is held: never sent; the scene
//! takes the new names only on a confirm ([`renames`], #251). Renames,
//! latency, clock and multicast flows are never part of a scene.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use dcontroller_api as api;
use tracing::{info, warn};

use crate::asked::{Asked, ONE_WRITE};
use crate::change::{self, Changes};
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};

mod compare;
pub mod follow;
pub(crate) mod http;
pub mod renames;
mod store;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub use compare::preview;
pub use compare::preview_with;
use compare::push_once;
pub use follow::{FollowStep, follow_step, still_target};

/// How many times a switch reads its receivers back while a subscription
/// of the scene is still being set up, and how long it waits between
/// reads. A new unicast flow takes a while: dstack's own device took 7.6 s
/// to ask for the flow of a subscription set 0.3 s after the same one was
/// removed (E2E, 30.11.2026), Dante hardware resolves in seconds too, and
/// so does a receiver that just booted with the subscription in its own
/// memory (#258). A row whose source is not on the network is not waited
/// for; one still pending at the last read is reported as it stands then.
/// Reads stop as soon as nothing waits.
pub const SETTLE_READS: usize = 15;
pub const SETTLE_EVERY: Duration = Duration::from_secs(1);
/// What a switch needs at most: its rows sent one by one, then the
/// read-back above.
const SWITCH: Duration = Duration::from_secs(45);
/// The longest `at` label of a switch (the browser's local time).
pub const AT_MAX: usize = 40;
/// The most receivers one scene covers.
pub const DEVICES_MAX: usize = 64;

/// The one line every preview carries: what a switch cannot see.
pub const NOTE: &str = "A switch changes only the devices' live state: an app that restarts \
     (a PC's Dante software) can restore subscriptions from its own config, which this server \
     cannot see. Check the receivers again after such a restart.";

/// Why a scene request was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneError {
    /// The request itself is not valid (a name, a list of receivers).
    Bad(String),
    /// No scene of that name.
    NotFound(String),
    /// Refused before anything was sent or stored (a name in use, a
    /// receiver that does not answer, a state that moved since the draft
    /// or the preview).
    Refused(String),
    /// The store failed.
    Store(String),
}

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SceneError::Bad(m)
            | SceneError::NotFound(m)
            | SceneError::Refused(m)
            | SceneError::Store(m) => f.write_str(m),
        }
    }
}

/// A scene name as typed, trimmed; refused when empty, too long or with
/// control characters.
pub fn valid_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("a scene needs a name".into());
    }
    if n.chars().count() > api::SCENE_NAME_MAX {
        return Err(format!(
            "a scene name has at most {} characters",
            api::SCENE_NAME_MAX
        ));
    }
    if n.chars().any(char::is_control) {
        return Err("a scene name cannot hold control characters".into());
    }
    Ok(n.to_owned())
}

/// The chosen receivers (blank and repeated names, case aside, dropped).
pub fn device_names(devices: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for d in devices.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(d)) {
            out.push(d.to_owned());
        }
    }
    if out.is_empty() {
        return Err("choose at least one receiver".into());
    }
    if out.len() > DEVICES_MAX {
        return Err(format!("a scene covers at most {DEVICES_MAX} receivers"));
    }
    Ok(out)
}

fn listed<'a>(devices: &'a api::Devices, name: &str) -> Option<&'a api::Device> {
    devices
        .devices
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(name))
}

/// The rows of the receivers `names` as `devices` reports them now, every
/// RX channel with its subscription or none, in the order chosen and by
/// channel; their addresses and their sources' addresses; and the names
/// that are not listed or not read yet (no rows for them).
pub fn rows_of(
    devices: &api::Devices,
    names: &[String],
) -> (Vec<api::SceneRow>, Vec<api::SceneAddress>, Vec<String>) {
    let (mut rows, mut addrs, mut missing) = (Vec::new(), Vec::new(), Vec::new());
    let add_addr = |addrs: &mut Vec<api::SceneAddress>, name: &str| {
        if let Some(d) = listed(devices, name)
            && !addrs
                .iter()
                .any(|a: &api::SceneAddress| a.device.eq_ignore_ascii_case(&d.name))
        {
            addrs.push(api::SceneAddress {
                device: d.name.clone(),
                address: d.address.clone(),
            });
        }
    };
    for name in names {
        let Some((d, ch)) = listed(devices, name).and_then(|d| Some((d, d.channels.as_ref()?)))
        else {
            missing.push(name.clone());
            continue;
        };
        add_addr(&mut addrs, &d.name);
        let mut rx = ch.rx.clone();
        rx.sort_by_key(|r| r.channel);
        for r in rx {
            if let Some(s) = &r.source {
                add_addr(&mut addrs, &s.device);
            }
            rows.push(api::SceneRow {
                rx_device: d.name.clone(),
                rx_channel: r.channel,
                rx_label: r.label.clone(),
                source: r.source.clone(),
            });
        }
    }
    (rows, addrs, missing)
}

/// A scene to save from the live state of `names`: refused when one of
/// them is not listed or not read yet (its rows would be missing).
pub fn draft(devices: &api::Devices, name: &str, names: &[String]) -> Result<api::Scene, String> {
    let (rows, addresses, missing) = rows_of(devices, names);
    if !missing.is_empty() {
        return Err(format!(
            "not listed or not read yet: {} (a scene is saved only from devices that answer)",
            missing.join(", ")
        ));
    }
    Ok(api::Scene {
        name: name.to_owned(),
        devices: names.to_vec(),
        rows,
        addresses,
        ..api::Scene::default()
    })
}

/// The rows the operator saw are the rows the devices report now.
pub fn same_rows(a: &[api::SceneRow], b: &[api::SceneRow]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.rx_device.eq_ignore_ascii_case(&y.rx_device)
                && x.rx_channel == y.rx_channel
                && change::same(&x.source, &y.source)
        })
}

/// The name of the scene a switch saves first: `before <scene> <at>`,
/// with ` (2)`, ` (3)` … when that name is taken (case aside).
/// It fits [`api::SCENE_NAME_MAX`] with room for the ` (n)`: the scene's
/// part is cut, the time kept; control characters in `at` are dropped.
pub fn before_name(scene: &str, at: &str, taken: &[String]) -> String {
    let at: String = at
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(AT_MAX)
        .collect();
    let at = if at.is_empty() {
        unix_now().to_string()
    } else {
        at
    };
    let room = api::SCENE_NAME_MAX - 5 - "before ".len() - 1 - at.chars().count();
    let part: String = scene.chars().take(room).collect();
    let base = format!("before {} {at}", part.trim_end());
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if free(&base) {
        return base;
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| free(n))
        .expect("a free name")
}

/// One row's result: what was done (`changed`, `kept`, `failed`) and the
/// receiver read back (`read`: its RX channels, or why it did not read).
/// A row with a source is done when it is connected.
pub fn outcome(
    row: &api::SceneRow,
    action: &str,
    message: &str,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
) -> api::ApplyRow {
    read_row(row, action, message, read, row.source.is_some())
}

/// A row as read back against the source it should have (`row.source`):
/// done when it has that source and, when `connected` is asked, is
/// connected. A scene asks it of every row with a source; a carried rename
/// (#164) of the rows that were connected before it.
pub fn read_row(
    row: &api::SceneRow,
    action: &str,
    message: &str,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
    connected: bool,
) -> api::ApplyRow {
    let with = |more: String| {
        if message.is_empty() {
            more
        } else {
            format!("{message}; {more}")
        }
    };
    let mut out = api::ApplyRow {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        rx_label: row.rx_label.clone(),
        asked: row.source.clone(),
        action: action.to_owned(),
        message: message.to_owned(),
        ..api::ApplyRow::default()
    };
    let back = match read {
        Some(Ok(rx)) => rx.iter().find(|c| c.channel == row.rx_channel),
        Some(Err(e)) => {
            out.message = with(format!("not read back: {e}"));
            return out;
        }
        None => {
            out.message = with("not read back".into());
            return out;
        }
    };
    let Some(back) = back else {
        out.message = with("the channel is not there when read back".into());
        return out;
    };
    out.after = back.source.clone();
    out.state = back.state.clone();
    out.status = back.status.clone();
    out.ok = change::same(&out.after, &out.asked)
        && (!connected || out.state.as_deref() == Some("connected"));
    out
}

/// The totals of a switch's rows.
pub fn totals(rows: &[api::ApplyRow]) -> api::ApplyTotals {
    let n = |a: &str| rows.iter().filter(|r| r.action == a).count();
    let ok = rows.iter().filter(|r| r.ok).count();
    api::ApplyTotals {
        rows: rows.len(),
        changed: n("changed"),
        kept: n("kept"),
        failed: n("failed"),
        held: n("held"),
        ok,
        not_ok: rows.len() - ok,
    }
}

/// The rows still being set up, each with its action and its channel as
/// read: sent (`changed`) or already as the scene (`kept`), its source on
/// the network, read `pending` from the source the scene asks. A kept row
/// counts too (#258): a receiver that just came online holds the scene's
/// subscription in its own memory and still resolves it. A `failed` row's
/// send did not take and a `held` one is never sent: neither waits. Nor
/// does a row read from another source (re-patched since): it cannot end
/// as the scene.
fn settling<'a>(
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
fn settle(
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
fn read_rows(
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

/// The rows a preview shows as changing.
pub fn changed_keys(p: &api::ScenePreview) -> Vec<api::RowKey> {
    p.rows
        .iter()
        .filter(|r| r.change)
        .map(api::PreviewRow::key)
        .collect()
}

/// The same rows, in any order, receiver names case aside.
pub fn same_keys(a: &[api::RowKey], b: &[api::RowKey]) -> bool {
    let norm = |v: &[api::RowKey]| {
        let mut v: Vec<(String, u16)> = v
            .iter()
            .map(|k| (k.rx_device.to_ascii_lowercase(), k.rx_channel))
            .collect();
        v.sort();
        v
    };
    norm(a) == norm(b)
}

/// The rows of a preview where the live state differs from the scene.
pub fn drift(p: &api::ScenePreview) -> Vec<api::PreviewRow> {
    p.rows.iter().filter(|r| r.change).cloned().collect()
}

/// What a switch does with one row, decided from the live state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Already as the scene: not sent.
    Keep,
    /// Differs: sent through [`Changes::apply`].
    Send,
    /// Cannot be sent (its receiver did not answer the live read).
    Fail(String),
    /// Never sent: a name of the row is not on the network under the
    /// scene's name (#251); why.
    Hold(String),
}

/// The steps of a switch to `scene`, from its preview against the live
/// state: a held row is held, a row whose receiver or channel is not there
/// fails unsent.
pub fn plan(scene: &api::Scene, p: &api::ScenePreview) -> Vec<Step> {
    scene
        .rows
        .iter()
        .zip(&p.rows)
        .map(|(row, pr)| {
            if pr.held {
                Step::Hold(
                    pr.warnings
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "a name of the row is not on the network".to_owned()),
                )
            } else if pr.missing {
                Step::Fail(format!(
                    "{}: {}; not sent",
                    row.rx_device,
                    pr.warnings
                        .first()
                        .map_or("the receiver is not there", String::as_str)
                ))
            } else if pr.change {
                Step::Send
            } else {
                Step::Keep
            }
        })
        .collect()
}

/// A switch saves the way back only when it sends something.
pub fn needs_way_back(steps: &[Step]) -> bool {
    steps.contains(&Step::Send)
}

/// Runs the steps in order: each [`Step::Send`] goes to `send` (the one
/// subscription path), a failed one does not stop the rest. Gives each
/// row's action and message.
pub fn run_steps(
    scene: &api::Scene,
    steps: &[Step],
    mut send: impl FnMut(&api::SubscriptionChange) -> api::ChangeResult,
) -> Vec<(api::SceneRow, String, String)> {
    scene
        .rows
        .iter()
        .zip(steps)
        .map(|(row, step)| {
            let (action, message) = match step {
                Step::Keep => ("kept".to_owned(), "already as the scene".to_owned()),
                Step::Fail(m) => ("failed".to_owned(), m.clone()),
                Step::Hold(m) => ("held".to_owned(), m.clone()),
                Step::Send => {
                    let r = send(&api::SubscriptionChange {
                        rx_device: row.rx_device.clone(),
                        rx_channel: row.rx_channel,
                        source: row.source.clone(),
                    });
                    let action = if r.ok { "changed" } else { "failed" };
                    (action.to_owned(), r.message)
                }
            };
            info!(rx_device = %row.rx_device, rx_channel = row.rx_channel, asked = ?row.source,
                %action, %message, "scene: row step");
            (row.clone(), action, message)
        })
        .collect()
}

/// `devices` with the RX channels of `names` read live from each device
/// (the background read is up to 30 s old), and the names that did not
/// answer (listed ones keep their last read; they are reported, not used).
pub fn live(dante: &Shared, names: &[String]) -> (api::Devices, Vec<String>) {
    let mut d = dante::snapshot(dante);
    let mut unread = Vec::new();
    for n in names {
        let Some(at) = d
            .devices
            .iter()
            .position(|x| x.name.eq_ignore_ascii_case(n))
        else {
            continue;
        };
        match dante::read_rx_now(dante, n) {
            Ok(rx) => {
                let dev = &mut d.devices[at];
                match dev.channels.as_mut() {
                    Some(c) => c.rx = rx,
                    None => dev.channels = Some(api::Channels { tx: Vec::new(), rx }),
                }
            }
            Err(e) => {
                warn!(device = %n, error = %e, "scene: live read failed");
                d.devices[at].channels = None;
                unread.push(n.clone());
            }
        }
    }
    (d, unread)
}

/// The switches, one at a time, and the follow of the last one.
#[derive(Debug, Default)]
pub struct Scenes {
    lock: Mutex<()>,
    follow: Mutex<follow::Follow>,
}

/// The receivers of `scene` a switch could not set: not listed, or not
/// answering its live read (no channels in `devices`). One that answered
/// but lacks a channel does not wait: its other rows were set, and a change
/// by hand on it must hold. One surely renamed (`fates`, #251) does not wait
/// under its old name either: its rows are held.
pub fn not_set(scene: &api::Scene, devices: &api::Devices, fates: &renames::Fates) -> Vec<String> {
    scene
        .devices
        .iter()
        .filter(|d| listed(devices, d).is_none_or(|x| x.channels.is_none()) && !fates.renamed(d))
        .cloned()
        .collect()
}

/// The part of `scene` that is `device`'s rows.
pub fn part_of(scene: &api::Scene, device: &str) -> api::Scene {
    api::Scene {
        devices: vec![device.to_owned()],
        rows: scene
            .rows
            .iter()
            .filter(|r| r.rx_device.eq_ignore_ascii_case(device))
            .cloned()
            .collect(),
        ..scene.clone()
    }
}

/// The user an arrival's changes are logged with: the scene and who
/// switched to it.
pub fn arrival_user(scene: &str, by: &str) -> String {
    format!("scene {scene} ({by})")
}

fn log_scene(changes: &Changes, user: &str, what: &str, name: &str, ok: bool, message: String) {
    changes.log_made(&api::ChangeEntry {
        at: u64::try_from(unix_now()).unwrap_or(0),
        user: user.to_owned(),
        kind: "scene".to_owned(),
        what: what.to_owned(),
        rx_label: name.to_owned(),
        ok,
        message,
        ..api::ChangeEntry::default()
    });
}

fn bad(m: String) -> SceneError {
    SceneError::Bad(m)
}

impl Scenes {
    /// The switch lock, held by a carried rename for its run (#164): it
    /// moves scene rows, so a switch, save, delete, rename or arrival waits
    /// for it. All but a delete and an arrival are then refused when their
    /// turn came too late ([`Scenes::turn`]).
    pub fn hold(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// [`Scenes::hold`] for a change of a scene `asked` by a user, refused
    /// when its turn came too late ([`Asked::in_time`]).
    fn turn(
        &self,
        asked: &Asked<'_>,
        needs: Duration,
        undone: &str,
    ) -> Result<MutexGuard<'_, ()>, SceneError> {
        let held = self.hold();
        asked
            .in_time(needs, undone)
            .map_err(SceneError::Refused)
            .map(|()| held)
    }

    /// The rows a save of `req.devices` would hold, read live. Refused
    /// when the name is taken or a receiver does not answer.
    pub fn draft(
        &self,
        store: &Store,
        dante: &Shared,
        req: &api::SceneSave,
    ) -> Result<api::Scene, SceneError> {
        let name = valid_name(&req.name).map_err(bad)?;
        let names = device_names(&req.devices).map_err(bad)?;
        if store.scene(&name).map_err(SceneError::Store)?.is_some() {
            return Err(SceneError::Refused(format!(
                "a scene named {name:?} exists already"
            )));
        }
        let (now, _) = live(dante, &names);
        let d = draft(&now, &name, &names).map_err(SceneError::Refused)?;
        info!(%name, devices = ?names, rows = d.rows.len(), "scene: draft");
        Ok(d)
    }

    /// What a switch to `name` would change, against the live state.
    pub fn preview(
        &self,
        store: &Store,
        dante: &Shared,
        name: &str,
    ) -> Result<api::ScenePreview, SceneError> {
        let scene = store
            .scene(name)
            .map_err(SceneError::Store)?
            .ok_or_else(|| SceneError::NotFound(format!("no scene named {name:?}")))?;
        let (now, unread) = live(dante, &scene.devices);
        let (absent, fates) = renames::read(store, &scene, &now).map_err(SceneError::Store)?;
        let mut p = preview_with(&scene, &now, &absent, &fates);
        for u in &unread {
            push_once(
                &mut p.warnings,
                format!("{u} did not answer the read: its rows will not be sent"),
            );
        }
        info!(name = %p.name, rows = p.rows.len(), changes = p.changes,
            held = p.rows.iter().filter(|r| r.held).count(),
            renames = %renames::renames_words(&p.renames), warnings = ?p.warnings, "scene: preview");
        Ok(p)
    }

    /// The last scene switched to and what differs from it now (read
    /// live); `None` before the first switch.
    pub fn last(
        &self,
        store: &Store,
        dante: &Shared,
    ) -> Result<Option<api::LastSwitch>, SceneError> {
        let Some((name, at, user, waiting)) =
            store.last_switch_waiting().map_err(SceneError::Store)?
        else {
            return Ok(None);
        };
        let mut out = api::LastSwitch {
            name: name.clone(),
            at: u64::try_from(at).unwrap_or(0),
            user,
            waiting,
            ..api::LastSwitch::default()
        };
        // The arrivals of this switch only (a newer one has none yet).
        (_, out.arrivals) = self
            .follow
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state_of(&follow::Target {
                name: name.clone(),
                at,
            });
        match self.preview(store, dante, &name) {
            Ok(p) => {
                out.differs = drift(&p);
                out.held = p.rows.iter().filter(|r| r.held).count();
                out.warnings = p.warnings;
            }
            Err(SceneError::NotFound(_)) => out.gone = true,
            Err(e) => return Err(e),
        }
        info!(name = %out.name, gone = out.gone, differs = out.differs.len(), "scene: last switch checked");
        Ok(Some(out))
    }

    /// Saves the scene the operator confirmed: `req.rows` must be what the
    /// chosen receivers report now (read live). Logged with the user.
    pub fn save(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        asked: Asked<'_>,
        req: &api::SceneSave,
    ) -> Result<api::Scene, SceneError> {
        let user = asked.user;
        let _one = self.turn(&asked, ONE_WRITE, "nothing saved, ask again")?;
        info!(%user, name = %req.name, devices = ?req.devices, rows = req.rows.len(), "scene: save asked");
        let refuse = |e: SceneError| {
            warn!(%user, name = %req.name, error = %e, "scene: save refused");
            e
        };
        let name = valid_name(&req.name).map_err(bad).map_err(refuse)?;
        let names = device_names(&req.devices).map_err(bad).map_err(refuse)?;
        let (now, _) = live(dante, &names);
        let mut scene = draft(&now, &name, &names)
            .map_err(SceneError::Refused)
            .map_err(refuse)?;
        if !same_rows(&scene.rows, &req.rows) {
            return Err(refuse(SceneError::Refused(
                "the receivers report another state than the one shown: look at it again".into(),
            )));
        }
        scene.saved_at = u64::try_from(unix_now()).unwrap_or(0);
        scene.saved_by = user.to_owned();
        let done = store.add_scene(&scene);
        let message = match &done {
            Ok(()) => format!("saved: {} rows of {}", scene.rows.len(), names.join(", ")),
            Err(e) => format!("not saved: {e}"),
        };
        info!(%user, %name, ok = done.is_ok(), %message, "scene: save");
        log_scene(changes, user, "save", &name, done.is_ok(), message);
        done.map(|()| scene)
    }

    /// Deletes a scene the operator confirmed. Logged with the user.
    pub fn delete(
        &self,
        store: &Store,
        changes: &Changes,
        user: &str,
        name: &str,
    ) -> Result<(), SceneError> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let done = store.delete_scene(name);
        let (ok, message) = match &done {
            Ok(true) => (true, "deleted".to_owned()),
            Ok(false) => (false, "no such scene".to_owned()),
            Err(e) => (false, format!("not deleted: {e}")),
        };
        info!(%user, %name, ok, %message, "scene: delete");
        log_scene(changes, user, "delete", name, ok, message);
        match done {
            Ok(true) => Ok(()),
            Ok(false) => Err(SceneError::NotFound(format!("no scene named {name:?}"))),
            Err(e) => Err(SceneError::Store(e)),
        }
    }

    /// Switches to a scene the operator confirmed after a preview of
    /// `req.changes` changes: reads its receivers live, refuses when the
    /// live state now gives another count (preview again), saves the
    /// receivers' state first as the way back, sends each differing row,
    /// reads every receiver back. Blocking (network); one switch at a time.
    /// A manual change between two rows is allowed (each row is one change
    /// of its own); the read-back shows what the receivers hold at the end.
    pub fn apply(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        asked: Asked<'_>,
        req: &api::SceneApply,
    ) -> Result<api::SceneResult, SceneError> {
        let user = asked.user;
        let _one = self.turn(&asked, SWITCH, "nothing sent, preview again")?;
        info!(%user, name = %req.name, at = %req.at, rows = ?req.rows, "scene: switch asked");
        let scene = store
            .scene(&req.name)
            .map_err(SceneError::Store)?
            .ok_or_else(|| {
                // An answer the page shows (deleted in another tab), not an HTTP error.
                SceneError::Refused(format!("no scene named {:?}: deleted since?", req.name))
            })?;
        let (now, unread) = live(dante, &scene.devices);
        // The remembered devices too, so the switch holds the rows its
        // preview held (#251).
        let (absent, fates) = renames::read(store, &scene, &now).map_err(SceneError::Store)?;
        let p = preview_with(&scene, &now, &absent, &fates);
        info!(%user, name = %scene.name, rows = p.rows.len(), changes = p.changes, unread = ?unread,
            held = p.rows.iter().filter(|r| r.held).count(),
            renames = %renames::renames_words(&p.renames), warnings = ?p.warnings,
            "scene: switch preview, read live");
        if !same_keys(&changed_keys(&p), &req.rows) {
            let m = format!(
                "the receivers changed since the preview ({} change(s) now, {} previewed): preview again",
                p.changes,
                req.rows.len()
            );
            warn!(%user, name = %scene.name, message = %m, "scene: switch refused");
            return Err(SceneError::Refused(m));
        }
        let steps = plan(&scene, &p);
        let mut before = String::new();
        if needs_way_back(&steps) {
            // The way back: the receivers as they answered just now.
            let (rows, addresses, missing) = rows_of(&now, &scene.devices);
            if !missing.is_empty() {
                warn!(name = %scene.name, missing = ?missing, "scene: receivers not in the way back (not listed or not read)");
            }
            let taken = store.scene_names().map_err(SceneError::Store)?;
            let back = api::Scene {
                name: before_name(&scene.name, &req.at, &taken),
                saved_at: u64::try_from(unix_now()).unwrap_or(0),
                saved_by: user.to_owned(),
                devices: scene.devices.clone(),
                rows,
                addresses,
            };
            store.add_scene(&back).inspect_err(|e| {
                warn!(name = %scene.name, error = %e, "scene: the way back not saved, nothing sent");
            })?;
            info!(%user, name = %back.name, rows = back.rows.len(), "scene: way back saved");
            log_scene(
                changes,
                user,
                "save",
                &back.name,
                true,
                format!(
                    "saved before switching to {:?}: {} rows",
                    scene.name,
                    back.rows.len()
                ),
            );
            before = back.name;
        }
        let done = run_steps(&scene, &steps, |c| changes.apply(dante, user, c));
        let at = unix_now();
        let last_note = match store.set_last_switch(&scene.name, at, user) {
            Ok(()) => {
                let waiting = not_set(&scene, &now, &fates);
                info!(name = %scene.name, waiting = ?waiting, "scene: receivers waiting for their arrival");
                self.follow
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .switched(
                        follow::Target {
                            name: scene.name.clone(),
                            at,
                        },
                        &waiting,
                    );
                if let Err(e) = store.set_last_waiting(&scene.name, at, &waiting) {
                    warn!(name = %scene.name, error = %e, "scene: waiting receivers not stored (a restart forgets them)");
                }
                String::new()
            }
            Err(e) => {
                warn!(name = %scene.name, error = %e, "scene: last switch not stored");
                format!("; the last switch was not stored ({e}): its check shows an older one")
            }
        };
        let rows = self.read_back(dante, &scene, &done);
        let t = totals(&rows);
        let message = format!(
            "{} rows: {}; read back {} as the scene, {} not{}",
            t.rows,
            t.counts(),
            t.ok,
            t.not_ok,
            if before.is_empty() {
                String::new()
            } else {
                format!("; way back: {before}")
            }
        ) + &last_note;
        info!(%user, name = %scene.name, %message, "scene: switch done");
        log_scene(
            changes,
            user,
            "switch",
            &scene.name,
            t.failed == 0 && t.not_ok == 0,
            message,
        );
        Ok(api::SceneResult {
            name: scene.name.clone(),
            before,
            rows,
            totals: t,
        })
    }

    /// Reads every receiver of `scene` back, again while a row is still
    /// being set up ([`settling`]), and gives each row's result. The reads do not
    /// replace the shown state (the background read compares against it
    /// to log changes made outside dcontroller): the receivers are made
    /// due for it instead.
    fn read_back(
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
