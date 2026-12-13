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
//! ([`follow`], #252). Renames, latency, clock and multicast flows are
//! never part of a scene.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use dcontroller_api as api;
use tracing::{info, warn};

use crate::change::{self, Changes};
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};

pub mod follow;
mod store;
#[cfg(test)]
mod tests;

/// How many times a switch reads its receivers back while a subscription
/// it sent is still being set up, and how long it waits between reads. A
/// new unicast flow takes a while: dstack's own device took 7.6 s to ask
/// for the flow of a subscription set 0.3 s after the same one was removed
/// (E2E, 30.11.2026), Dante hardware resolves in seconds too. One that
/// never resolves (its source is not on the network) is reported as it
/// stands after the last read; reads stop as soon as nothing is pending.
pub const SETTLE_READS: usize = 15;
pub const SETTLE_EVERY: Duration = Duration::from_secs(1);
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

/// How long ago, in words.
fn ago(s: u64) -> String {
    match s {
        0..=119 => format!("{s} s"),
        120..=7199 => format!("{} min", s / 60),
        7200..=172_799 => format!("{} h", s / 3600),
        _ => format!("{} days", s / 86_400),
    }
}

/// Why `name` cannot be reached now, when it cannot.
fn absence(devices: &api::Devices, absent: &[api::Absent], name: &str) -> Option<String> {
    if listed(devices, name).is_some() {
        return None;
    }
    Some(
        match absent
            .iter()
            .find(|a| a.device.name.eq_ignore_ascii_case(name))
        {
            Some(a) => format!("{name} is offline (last listed {} ago)", ago(a.ago_s)),
            None => format!("{name} is not on the network"),
        },
    )
}

fn push_once(v: &mut Vec<String>, s: String) {
    if !v.contains(&s) {
        v.push(s);
    }
}

/// What a switch to `scene` would change, row by row, against `devices`
/// (the live state) and `absent` (devices listed before, not now).
pub fn preview(
    scene: &api::Scene,
    devices: &api::Devices,
    absent: &[api::Absent],
) -> api::ScenePreview {
    let mut warnings = Vec::new();
    for d in &scene.devices {
        if let Some(w) = absence(devices, absent, d) {
            push_once(
                &mut warnings,
                format!("receiver {w}: its rows cannot be set"),
            );
        }
    }
    for a in &scene.addresses {
        if let Some(now) = listed(devices, &a.device)
            && now.address != a.address
        {
            push_once(
                &mut warnings,
                format!(
                    "{} answers at {} now, at {} when the scene was saved: make sure it is the \
                     same device (two devices may share a name)",
                    now.name, now.address, a.address
                ),
            );
        }
    }
    let rows: Vec<api::PreviewRow> = scene
        .rows
        .iter()
        .map(|r| {
            let mut w = Vec::new();
            let ch = listed(devices, &r.rx_device)
                .and_then(|d| d.channels.as_ref())
                .map(|c| c.rx.iter().find(|x| x.channel == r.rx_channel));
            let now = ch.flatten().and_then(|x| x.source.clone());
            match ch {
                None if listed(devices, &r.rx_device).is_some() => {
                    w.push("the receiver did not answer: this row cannot be set".to_owned())
                }
                None => {
                    w.push("the receiver is not on the network: this row cannot be set".to_owned())
                }
                Some(None) => w.push(format!(
                    "{} has no RX channel {} now",
                    r.rx_device, r.rx_channel
                )),
                Some(Some(x)) if !x.label.eq_ignore_ascii_case(&r.rx_label) => w.push(format!(
                    "the channel is labelled {:?} now, {:?} when saved",
                    x.label, r.rx_label
                )),
                Some(Some(_)) => {}
            }
            if let Some(s) = &r.source
                && let Some(a) = absence(devices, absent, &s.device)
            {
                let line = format!("source {a}: the subscription will stay unresolved");
                w.push(line.clone());
                push_once(&mut warnings, line);
            }
            let missing = !matches!(ch, Some(Some(_)));
            let change = !missing && !change::same(&now, &r.source);
            api::PreviewRow {
                rx_device: r.rx_device.clone(),
                rx_channel: r.rx_channel,
                rx_label: r.rx_label.clone(),
                now,
                scene: r.source.clone(),
                change,
                missing,
                warnings: w,
            }
        })
        .collect();
    api::ScenePreview {
        name: scene.name.clone(),
        changes: rows.iter().filter(|r| r.change).count(),
        rows,
        warnings,
        note: NOTE.to_owned(),
    }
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
        ok,
        not_ok: rows.len() - ok,
    }
}

/// A row still being set up: sent, its source on the network, pending.
fn settling(
    rows: &[(api::SceneRow, String)],
    devices: &api::Devices,
    read: &BTreeMap<String, Result<Vec<api::RxChannel>, String>>,
) -> bool {
    rows.iter().any(|(r, action)| {
        action == "changed"
            && r.source
                .as_ref()
                .is_some_and(|s| listed(devices, &s.device).is_some())
            && read
                .get(&r.rx_device.to_ascii_lowercase())
                .and_then(|x| x.as_ref().ok())
                .and_then(|rx| rx.iter().find(|c| c.channel == r.rx_channel))
                .is_some_and(|c| c.state.as_deref() == Some("pending"))
    })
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
}

/// The steps of a switch to `scene`, from its preview against the live
/// state: a row whose receiver or channel is not there fails unsent.
pub fn plan(scene: &api::Scene, p: &api::ScenePreview) -> Vec<Step> {
    scene
        .rows
        .iter()
        .zip(&p.rows)
        .map(|(row, pr)| {
            if pr.missing {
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

/// The last switch is still `target`'s (not switched since, not deleted).
pub fn still_target(store: &Store, target: &follow::Target) -> Result<bool, String> {
    Ok(store
        .last_switch()?
        .is_some_and(|(n, at, _)| n == target.name && at == target.at))
}

/// What one follow pass found: the target's scene, the target, who
/// switched to it and the receivers due now.
#[derive(Debug, Default)]
pub struct FollowStep {
    pub scene: Option<api::Scene>,
    pub target: Option<follow::Target>,
    pub by: String,
    pub due: Vec<String>,
}

/// One pass of `follow` against the store's last switch and `devices` (the
/// list now): the stored waiting set goes in, and the set after the pass is
/// stored again when it changed.
pub fn follow_step(
    store: &Store,
    follow: &mut follow::Follow,
    devices: &api::Devices,
    settled: bool,
) -> Result<FollowStep, String> {
    let last = store.last_switch_waiting()?;
    let scene = match &last {
        Some((name, ..)) => store.scene(name)?,
        None => None,
    };
    let (target, by, stored) = match (last, &scene) {
        (Some((name, at, user, waiting)), Some(_)) => {
            (Some(follow::Target { name, at }), user, waiting)
        }
        _ => (None, String::new(), Vec::new()),
    };
    let receivers = scene
        .as_ref()
        .map(|s| s.devices.clone())
        .unwrap_or_default();
    let due = follow.pass(
        target.clone(),
        &receivers,
        |n| listed(devices, n).is_some(),
        &stored,
        settled,
    );
    let after = follow.waiting_names();
    if let Some(t) = &target
        && after != stored
    {
        info!(name = %t.name, waiting = ?after, "scene follow: waiting receivers stored");
        store.set_last_waiting(&t.name, t.at, &after)?;
    }
    Ok(FollowStep {
        scene,
        target,
        by,
        due,
    })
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
/// by hand on it must hold.
pub fn not_set(scene: &api::Scene, devices: &api::Devices) -> Vec<String> {
    scene
        .devices
        .iter()
        .filter(|d| listed(devices, d).is_none_or(|x| x.channels.is_none()))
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
        let absent = crate::known::absent(store, &now.devices, unix_now());
        let mut p = preview(&scene, &now, &absent);
        for u in &unread {
            push_once(
                &mut p.warnings,
                format!("{u} did not answer the read: its rows will not be sent"),
            );
        }
        info!(name = %p.name, rows = p.rows.len(), changes = p.changes,
            warnings = ?p.warnings, "scene: preview");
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
        user: &str,
        req: &api::SceneSave,
    ) -> Result<api::Scene, SceneError> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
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
        user: &str,
        req: &api::SceneApply,
    ) -> Result<api::SceneResult, SceneError> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, name = %req.name, at = %req.at, rows = ?req.rows, "scene: switch asked");
        let scene = store
            .scene(&req.name)
            .map_err(SceneError::Store)?
            .ok_or_else(|| {
                // An answer the page shows (deleted in another tab), not an HTTP error.
                SceneError::Refused(format!("no scene named {:?}: deleted since?", req.name))
            })?;
        let (now, unread) = live(dante, &scene.devices);
        let p = preview(&scene, &now, &[]);
        info!(%user, name = %scene.name, rows = p.rows.len(), changes = p.changes, unread = ?unread,
            warnings = ?p.warnings, "scene: switch preview, read live");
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
                let waiting = not_set(&scene, &now);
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
            "{} rows: {} changed, {} kept, {} failed; read back {} as the scene, {} not{}",
            t.rows,
            t.changed,
            t.kept,
            t.failed,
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

    /// One pass of the follow (#252): the receivers of the last switch that
    /// came online get their rows that differ from the scene, read live,
    /// sent through the one subscription path and read back, each arrival
    /// one `scene`/`arrival` entry in Changes. `settled`: discovery has had
    /// its start grace. Each arrival holds the switch lock (a switch waits
    /// for it, and one made since stops the rest).
    pub fn follow_pass(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        settled: bool,
    ) -> Result<(), String> {
        let FollowStep {
            scene,
            target,
            by,
            due,
        } = {
            let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            let now = dante::snapshot(dante);
            let mut f = self.follow.lock().unwrap_or_else(|e| e.into_inner());
            follow_step(store, &mut f, &now, settled)?
        };
        let (Some(scene), Some(target)) = (scene, target) else {
            return Ok(());
        };
        for device in due {
            let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            if !still_target(store, &target)? {
                info!(name = %target.name, %device, "scene follow: switched since, the arrival is left to the new target");
                return Ok(());
            }
            self.arrival(store, changes, dante, &scene, &target, &device, &by);
        }
        Ok(())
    }

    /// Sets the rows of `device`, which came online, as `scene` asks.
    #[allow(clippy::too_many_arguments)]
    fn arrival(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        scene: &api::Scene,
        target: &follow::Target,
        device: &str,
        by: &str,
    ) {
        let part = part_of(scene, device);
        let (now, unread) = live(dante, &part.devices);
        if !unread.is_empty() {
            warn!(name = %scene.name, %device, "scene follow: came online but did not answer the read, tried again");
            self.follow
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .not_read(device);
            return;
        }
        let user = arrival_user(&scene.name, by);
        let p = preview(&part, &now, &[]);
        let steps = plan(&part, &p);
        info!(name = %scene.name, %device, rows = part.rows.len(), changes = p.changes, "scene follow: receiver came online");
        let done = run_steps(&part, &steps, |c| changes.apply(dante, &user, c));
        let rows = self.read_back(dante, &part, &done);
        let t = totals(&rows);
        let message = format!(
            "{device} came online: {} rows: {} changed, {} kept, {} failed; read back {} as the scene, {} not",
            t.rows, t.changed, t.kept, t.failed, t.ok, t.not_ok
        );
        // Sent first, stored after: a crash or a failed write in between
        // sets it again on the next start (at least once, never lost).
        let ok = t.failed == 0 && t.not_ok == 0;
        let failed = follow::arrival_failed(&t);
        let (again, waiting) = {
            let mut f = self.follow.lock().unwrap_or_else(|e| e.into_inner());
            // The switch lock is held, so no switch lands during the send;
            // checked again so an arrival never touches another target.
            if !f.is_target(target) {
                warn!(name = %scene.name, %device, "scene follow: the target moved during the arrival, its result is not kept");
                log_scene(changes, &user, "arrival", &scene.name, ok, message);
                return;
            }
            let again = f.arrival_done(
                api::SceneArrival {
                    device: device.to_owned(),
                    at: u64::try_from(unix_now()).unwrap_or(0),
                    totals: t,
                    message: message.clone(),
                },
                failed,
            );
            (again, f.waiting_names())
        };
        let mut message = message;
        if failed {
            message.push_str(if again {
                "; tried again on the next pass"
            } else {
                "; given up until it goes off and on"
            });
        }
        match store.set_last_waiting(&target.name, target.at, &waiting) {
            Ok(true) => {}
            Ok(false) => {
                warn!(name = %scene.name, %device, "scene follow: waiting receivers not stored, the last switch moved");
                message.push_str("; the waiting receivers were not stored: the last switch moved");
            }
            Err(e) => {
                warn!(name = %scene.name, %device, error = %e, "scene follow: waiting receivers not stored");
                message.push_str(&format!("; the waiting receivers were not stored: {e}"));
            }
        }
        info!(name = %scene.name, %device, %message, again, "scene follow: arrival done");
        log_scene(changes, &user, "arrival", &scene.name, ok, message);
    }

    /// Reads every receiver of `scene` back, again while a sent row is
    /// still being set up, and gives each row's result. The reads do not
    /// replace the shown state (the background read compares against it
    /// to log changes made outside dcontroller): the receivers are made
    /// due for it instead.
    fn read_back(
        &self,
        dante: &Shared,
        scene: &api::Scene,
        done: &[(api::SceneRow, String, String)],
    ) -> Vec<api::ApplyRow> {
        let mut read: BTreeMap<String, Result<Vec<api::RxChannel>, String>> = BTreeMap::new();
        let pairs: Vec<(api::SceneRow, String)> = done
            .iter()
            .map(|(r, a, _)| (r.clone(), a.clone()))
            .collect();
        for attempt in 1..=SETTLE_READS {
            for d in &scene.devices {
                let r = dante::read_rx_now(dante, d);
                if let Err(e) = &r {
                    warn!(device = %d, attempt, error = %e, "scene: read back failed");
                }
                read.insert(d.to_ascii_lowercase(), r);
            }
            if !settling(&pairs, &dante::snapshot(dante), &read) {
                info!(name = %scene.name, attempt, "scene: read back settled");
                break;
            }
            if attempt == SETTLE_READS {
                warn!(name = %scene.name, attempt, "scene: rows still being set up after the last read back");
            } else {
                std::thread::sleep(SETTLE_EVERY);
            }
        }
        dante::mark_all_due(dante, &scene.devices);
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
}
