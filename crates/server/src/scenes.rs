//! Dante patch scenes (#168): a named set of RX subscriptions of chosen
//! receivers, saved from their live state in the history DB (site data,
//! never in the repo), previewed row by row against the live state, and
//! switched to only on an operator's confirmed request. A switch first
//! saves the receivers' state as `before <scene> <time>` (the way back),
//! sends each differing row through the one subscription path
//! ([`Changes::apply`], logged with the user), skips rows already as the
//! scene asks, keeps going past a failed row, then reads every receiver
//! back and reports each row. Never on its own, never on a timer; renames,
//! latency, clock and multicast flows are never part of a scene.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU16};
use std::time::Duration;

use dcontroller_api as api;
use dstack::arc::client::{REPLY_TIMEOUT, Udp};
use dstack::arc::control;
use dstack::ctl::Requests;
use rusqlite::{OptionalExtension, params};
use tracing::{info, warn};

use crate::change::{self, Changes};
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};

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
    /// No scene of that name.
    NotFound(String),
    /// Refused before anything was sent or stored (bad input, a name in
    /// use, a state that moved since the draft).
    Refused(String),
    /// The store failed.
    Store(String),
}

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SceneError::NotFound(m) | SceneError::Refused(m) | SceneError::Store(m) => {
                f.write_str(m)
            }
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

/// A row's "managed elsewhere" note as typed: trimmed, blank = none,
/// refused when too long or with control characters.
pub fn valid_elsewhere(note: Option<&str>) -> Result<Option<String>, String> {
    let Some(n) = note.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if n.chars().count() > api::ELSEWHERE_MAX {
        return Err(format!(
            "a \"managed elsewhere\" note has at most {} characters",
            api::ELSEWHERE_MAX
        ));
    }
    if n.chars().any(char::is_control) {
        return Err("a \"managed elsewhere\" note cannot hold control characters".into());
    }
    Ok(Some(n.to_owned()))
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
                elsewhere: None,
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
        } else if listed(devices, d).is_some_and(|x| x.channels.is_none()) {
            push_once(
                &mut warnings,
                format!("{d} is listed but not read yet: its rows cannot be compared"),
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
                None => w.push("the receiver is not read now".to_owned()),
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
            let differs = !(matches!(ch, Some(Some(_))) && change::same(&now, &r.source));
            if differs && let Some(note) = &r.elsewhere {
                w.push(format!(
                    "managed elsewhere ({note}): differs from the scene, not sent"
                ));
            }
            api::PreviewRow {
                rx_device: r.rx_device.clone(),
                rx_channel: r.rx_channel,
                rx_label: r.rx_label.clone(),
                now,
                scene: r.source.clone(),
                change: differs && r.elsewhere.is_none(),
                differs,
                elsewhere: r.elsewhere.clone(),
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
pub fn before_name(scene: &str, at: &str, taken: &[String]) -> String {
    let at: String = at.trim().chars().take(AT_MAX).collect();
    let base = if at.is_empty() {
        format!("before {scene} {}", unix_now())
    } else {
        format!("before {scene} {at}")
    };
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
pub fn outcome(
    row: &api::SceneRow,
    action: &str,
    message: &str,
    read: Option<&Result<Vec<api::RxChannel>, String>>,
) -> api::ApplyRow {
    let mut out = api::ApplyRow {
        rx_device: row.rx_device.clone(),
        rx_channel: row.rx_channel,
        rx_label: row.rx_label.clone(),
        asked: row.source.clone(),
        action: action.to_owned(),
        elsewhere: row.elsewhere.clone(),
        message: message.to_owned(),
        ..api::ApplyRow::default()
    };
    let back = match read {
        Some(Ok(rx)) => rx.iter().find(|c| c.channel == row.rx_channel),
        Some(Err(e)) => {
            out.message = format!("{message}; not read back: {e}");
            return out;
        }
        None => {
            out.message = format!("{message}; not read back");
            return out;
        }
    };
    let Some(back) = back else {
        out.message = format!("{message}; the channel is not there when read back");
        return out;
    };
    out.after = back.source.clone();
    out.state = back.state.clone();
    out.status = back.status.clone();
    out.ok = change::same(&out.after, &out.asked)
        && (out.asked.is_none() || out.state.as_deref() == Some("connected"));
    out
}

/// The totals of a switch's rows.
pub fn totals(rows: &[api::ApplyRow]) -> api::ApplyTotals {
    let n = |a: &str| rows.iter().filter(|r| r.action == a).count();
    let owned = rows.iter().filter(|r| r.action != "elsewhere");
    let ok = owned.clone().filter(|r| r.ok).count();
    api::ApplyTotals {
        rows: rows.len(),
        changed: n("changed"),
        kept: n("kept"),
        failed: n("failed"),
        elsewhere: n("elsewhere"),
        ok,
        not_ok: owned.count() - ok,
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

/// Reads the RX channels of the listed device `name` over ARC and puts
/// them in the shown state.
fn read_rx(dante: &Shared, name: &str) -> Result<Vec<api::RxChannel>, String> {
    let target = dante::State::target(&dante.read().unwrap_or_else(|e| e.into_inner()), name);
    let Some((ip, device)) = target else {
        return Err(format!("{name} is not listed"));
    };
    let seq = AtomicU16::new(1);
    let requests = Requests::default();
    let stop = AtomicBool::new(false);
    let mut udp = Udp::open(ip, device.arc, &seq, REPLY_TIMEOUT, &requests, &stop)
        .map_err(|e| format!("socket: {e}"))?;
    let rx = control::rx_channels(&mut udp).map_err(|e| format!("read: {e}"))?;
    let shown = dante::rx_view(&rx);
    dante
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .set_rx(&device, shown.clone());
    Ok(shown)
}

impl Store {
    /// Every saved scene, the newest first.
    pub fn scenes(&self) -> Result<Vec<api::Scene>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT name, body FROM scene ORDER BY saved_at DESC, name")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (name, body) = row.map_err(|e| e.to_string())?;
            match serde_json::from_str::<api::Scene>(&body) {
                Ok(s) => out.push(s),
                Err(e) => {
                    warn!(scene = %name, error = %e, "scenes: a stored scene does not parse, skipped")
                }
            }
        }
        Ok(out)
    }

    /// The scene named `name` (case aside).
    pub fn scene(&self, name: &str) -> Result<Option<api::Scene>, String> {
        let body: Option<String> = self
            .conn()
            .query_row(
                "SELECT body FROM scene WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        body.map(|b| serde_json::from_str(&b).map_err(|e| format!("scene {name:?}: {e}")))
            .transpose()
    }

    /// Stores a new scene; a name in use (case aside) is refused.
    pub fn add_scene(&self, s: &api::Scene) -> Result<(), SceneError> {
        let body = serde_json::to_string(s).map_err(|e| SceneError::Store(e.to_string()))?;
        let n = self
            .conn()
            .execute(
                "INSERT OR IGNORE INTO scene (name, saved_at, saved_by, body) VALUES (?1, ?2, ?3, ?4)",
                params![s.name, i64::try_from(s.saved_at).unwrap_or(0), s.saved_by, body],
            )
            .map_err(|e| SceneError::Store(e.to_string()))?;
        if n == 0 {
            return Err(SceneError::Refused(format!(
                "a scene named {:?} exists already",
                s.name
            )));
        }
        Ok(())
    }

    /// Deletes a scene. Whether it was there.
    pub fn delete_scene(&self, name: &str) -> Result<bool, String> {
        self.conn()
            .execute("DELETE FROM scene WHERE name = ?1", params![name])
            .map(|n| n > 0)
            .map_err(|e| e.to_string())
    }
}

/// The switches, one at a time.
#[derive(Debug, Default)]
pub struct Scenes {
    lock: Mutex<()>,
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

impl Scenes {
    /// Saves the scene the operator confirmed: `req.rows` must be what the
    /// chosen receivers report now. Logged with the user.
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
        let refuse = |m: String| {
            warn!(%user, name = %req.name, message = %m, "scene: save refused");
            SceneError::Refused(m)
        };
        let name = valid_name(&req.name).map_err(refuse)?;
        let names = device_names(&req.devices).map_err(refuse)?;
        let mut scene = draft(&dante::snapshot(dante), &name, &names).map_err(refuse)?;
        if !same_rows(&scene.rows, &req.rows) {
            return Err(refuse(
                "the receivers report another state than the one shown: look at it again".into(),
            ));
        }
        for (row, asked) in scene.rows.iter_mut().zip(&req.rows) {
            row.elsewhere = valid_elsewhere(asked.elsewhere.as_deref()).map_err(refuse)?;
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

    /// Switches to a scene the operator confirmed: saves the receivers'
    /// state first, sends each differing row, reads every receiver back.
    /// Blocking (network); one switch at a time.
    pub fn apply(
        &self,
        store: &Store,
        changes: &Changes,
        dante: &Shared,
        user: &str,
        req: &api::SceneApply,
    ) -> Result<api::SceneResult, SceneError> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        info!(%user, name = %req.name, at = %req.at, "scene: switch asked");
        let scene = store
            .scene(&req.name)
            .map_err(SceneError::Store)?
            .ok_or_else(|| SceneError::NotFound(format!("no scene named {:?}", req.name)))?;
        let now = dante::snapshot(dante);
        let p = preview(&scene, &now, &[]);
        info!(%user, name = %scene.name, rows = p.rows.len(), changes = p.changes,
            warnings = ?p.warnings, "scene: switch preview at the start");
        let mut before = String::new();
        if p.changes > 0 {
            // The way back: the receivers as they are now, saved first.
            let (mut rows, addresses, missing) = rows_of(&now, &scene.devices);
            // A row managed elsewhere stays so on the way back.
            for r in &mut rows {
                r.elsewhere = scene
                    .rows
                    .iter()
                    .find(|x| {
                        x.rx_device.eq_ignore_ascii_case(&r.rx_device)
                            && x.rx_channel == r.rx_channel
                    })
                    .and_then(|x| x.elsewhere.clone());
            }
            if !missing.is_empty() {
                warn!(name = %scene.name, missing = ?missing, "scene: receivers not in the way back (not listed or not read)");
            }
            let taken: Vec<String> = store
                .scenes()
                .map_err(SceneError::Store)?
                .into_iter()
                .map(|s| s.name)
                .collect();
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
        let mut done: Vec<(api::SceneRow, String, String)> = Vec::new();
        for (row, pr) in scene.rows.iter().zip(&p.rows) {
            if let Some(note) = &row.elsewhere {
                info!(rx_device = %row.rx_device, rx_channel = row.rx_channel, %note, differs = pr.differs,
                    "scene: row managed elsewhere, not sent");
                done.push((
                    row.clone(),
                    "elsewhere".into(),
                    format!("managed elsewhere: {note}"),
                ));
                continue;
            }
            if !pr.change {
                info!(rx_device = %row.rx_device, rx_channel = row.rx_channel, "scene: row kept (already as the scene)");
                done.push((row.clone(), "kept".into(), "already as the scene".into()));
                continue;
            }
            let r = changes.apply(
                dante,
                user,
                &api::SubscriptionChange {
                    rx_device: row.rx_device.clone(),
                    rx_channel: row.rx_channel,
                    source: row.source.clone(),
                },
            );
            let action = if r.ok { "changed" } else { "failed" };
            info!(rx_device = %row.rx_device, rx_channel = row.rx_channel, asked = ?row.source,
                action, message = %r.message, "scene: row sent");
            done.push((row.clone(), action.into(), r.message));
        }
        // Read back every receiver; again while a sent row is still being set up.
        let mut read: BTreeMap<String, Result<Vec<api::RxChannel>, String>> = BTreeMap::new();
        let pairs: Vec<(api::SceneRow, String)> = done
            .iter()
            .map(|(r, a, _)| (r.clone(), a.clone()))
            .collect();
        for attempt in 1..=SETTLE_READS {
            for d in &scene.devices {
                let r = read_rx(dante, d);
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
        let rows: Vec<api::ApplyRow> = done
            .iter()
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
            .collect();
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
        );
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(c: &str, d: &str) -> Option<api::Source> {
        Some(api::Source {
            channel: c.into(),
            device: d.into(),
        })
    }

    fn rx(ch: u16, label: &str, s: Option<api::Source>, state: Option<&str>) -> api::RxChannel {
        api::RxChannel {
            channel: ch,
            label: label.into(),
            status: state.map(|s| format!("status {s}")),
            state: state.map(Into::into),
            source: s,
        }
    }

    fn dev(name: &str, address: &str, rx: Vec<api::RxChannel>) -> api::Device {
        api::Device {
            name: name.into(),
            address: address.into(),
            channels: Some(api::Channels { tx: vec![], rx }),
            ..api::Device::default()
        }
    }

    fn net(devices: Vec<api::Device>) -> api::Devices {
        api::Devices {
            enabled: true,
            devices,
            ..api::Devices::default()
        }
    }

    fn row(d: &str, ch: u16, label: &str, s: Option<api::Source>) -> api::SceneRow {
        api::SceneRow {
            rx_device: d.into(),
            rx_channel: ch,
            rx_label: label.into(),
            source: s,
            elsewhere: None,
        }
    }

    fn site() -> api::Devices {
        net(vec![
            dev(
                "rx-a",
                "10.0.0.2:4440",
                vec![
                    rx(2, "R", None, None),
                    rx(1, "L", src("Out 1", "tx-a"), Some("connected")),
                ],
            ),
            dev("tx-a", "10.0.0.3:4440", vec![]),
        ])
    }

    #[test]
    fn names_are_trimmed_and_checked() {
        assert_eq!(valid_name("  snv "), Ok("snv".into()));
        assert!(valid_name("   ").is_err());
        assert!(valid_name("a\nb").is_err());
        assert!(valid_name(&"x".repeat(api::SCENE_NAME_MAX)).is_ok());
        assert!(valid_name(&"x".repeat(api::SCENE_NAME_MAX + 1)).is_err());
        assert_eq!(
            device_names(&["a".into(), " A ".into(), "".into(), "b".into()]),
            Ok(vec!["a".into(), "b".into()])
        );
        assert!(device_names(&[" ".into()]).is_err());
    }

    #[test]
    fn a_draft_holds_every_rx_channel_by_number_and_the_addresses() {
        let s = draft(&site(), "snv", &["RX-A".into()]).unwrap();
        assert_eq!(
            s.rows,
            vec![
                row("rx-a", 1, "L", src("Out 1", "tx-a")),
                row("rx-a", 2, "R", None)
            ]
        );
        assert_eq!(
            s.addresses
                .iter()
                .map(|a| (a.device.as_str(), a.address.as_str()))
                .collect::<Vec<_>>(),
            vec![("rx-a", "10.0.0.2:4440"), ("tx-a", "10.0.0.3:4440")]
        );
        let err = draft(&site(), "snv", &["rx-a".into(), "gone".into()]).unwrap_err();
        assert!(err.contains("gone"), "{err}");
        // A listed device not read yet has no rows to save.
        let mut d = site();
        d.devices[0].channels = None;
        assert!(draft(&d, "snv", &["rx-a".into()]).is_err());
    }

    #[test]
    fn rows_compare_case_aside_and_by_source() {
        let a = vec![row("rx-a", 1, "L", src("Out 1", "tx-a"))];
        let b = vec![row("RX-A", 1, "other label", src("out 1", "TX-A"))];
        assert!(same_rows(&a, &b));
        assert!(!same_rows(&a, &[row("rx-a", 1, "L", None)]));
        assert!(!same_rows(&a, &[]));
    }

    #[test]
    fn the_preview_marks_rows_to_change_and_leaves_matching_rows() {
        let scene = api::Scene {
            name: "mixed".into(),
            devices: vec!["rx-a".into()],
            rows: vec![
                row("rx-a", 1, "L", src("OUT 1", "TX-A")),
                row("rx-a", 2, "R", src("Out 2", "tx-a")),
            ],
            addresses: vec![api::SceneAddress {
                device: "rx-a".into(),
                address: "10.0.0.2:4440".into(),
            }],
            ..api::Scene::default()
        };
        let p = preview(&scene, &site(), &[]);
        assert_eq!(p.changes, 1);
        assert!(!p.rows[0].change);
        assert!(p.rows[1].change);
        assert_eq!(p.rows[1].now, None);
        assert_eq!(p.rows[1].scene, src("Out 2", "tx-a"));
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        assert!(p.rows.iter().all(|r| r.warnings.is_empty()));
        assert_eq!(p.note, NOTE);
    }

    #[test]
    fn the_preview_warns_about_missing_offline_moved_and_absent_sources() {
        let scene = api::Scene {
            name: "mixed".into(),
            devices: vec!["rx-a".into(), "rx-off".into(), "rx-new".into()],
            rows: vec![
                row("rx-a", 1, "Left", src("Out 1", "tx-gone")),
                row("rx-a", 9, "Nine", None),
                row("rx-off", 1, "In", None),
            ],
            addresses: vec![api::SceneAddress {
                device: "rx-a".into(),
                address: "10.0.0.9:4440".into(),
            }],
            ..api::Scene::default()
        };
        let absent = vec![api::Absent {
            device: api::Device {
                name: "rx-off".into(),
                ..api::Device::default()
            },
            last_seen: 1,
            ago_s: 600,
        }];
        let p = preview(&scene, &site(), &absent);
        let all = p.warnings.join(" | ");
        assert!(
            all.contains("rx-off is offline (last listed 10 min ago)"),
            "{all}"
        );
        assert!(all.contains("rx-new is not on the network"), "{all}");
        assert!(
            all.contains("rx-a answers at 10.0.0.2:4440 now, at 10.0.0.9:4440"),
            "{all}"
        );
        assert!(
            all.contains("source tx-gone is not on the network"),
            "{all}"
        );
        assert!(p.rows[0].change);
        assert!(
            p.rows[0]
                .warnings
                .iter()
                .any(|w| w.contains("labelled \"L\" now"))
        );
        assert!(
            p.rows[1]
                .warnings
                .iter()
                .any(|w| w.contains("no RX channel 9"))
        );
        assert!(p.rows[2].warnings.iter().any(|w| w.contains("not read")));
        assert_eq!(p.changes, 3);
    }

    #[test]
    fn the_way_back_gets_a_free_name() {
        assert_eq!(
            before_name("snv", " 1. 12. 2026 20:15:03 ", &[]),
            "before snv 1. 12. 2026 20:15:03"
        );
        let taken = vec![
            "BEFORE snv 20:15".to_owned(),
            "before snv 20:15 (2)".to_owned(),
        ];
        assert_eq!(before_name("snv", "20:15", &taken), "before snv 20:15 (3)");
        assert!(before_name("snv", "", &[]).starts_with("before snv "));
        let long = "9".repeat(AT_MAX + 10);
        assert_eq!(
            before_name("s", &long, &[]).len(),
            "before s ".len() + AT_MAX
        );
    }

    #[test]
    fn a_row_is_ok_only_as_the_scene_asks_and_connected() {
        let r = row("rx-a", 1, "L", src("Out 1", "tx-a"));
        let back = |s, st| Ok(vec![rx(1, "L", s, st)]);
        let ok = outcome(
            &r,
            "changed",
            "done",
            Some(&back(src("out 1", "tx-a"), Some("connected"))),
        );
        assert!(ok.ok);
        assert_eq!(ok.state.as_deref(), Some("connected"));
        assert_eq!(ok.status.as_deref(), Some("status connected"));
        let pending = outcome(
            &r,
            "changed",
            "done",
            Some(&back(src("Out 1", "tx-a"), Some("pending"))),
        );
        assert!(!pending.ok);
        let wrong = outcome(
            &r,
            "kept",
            "already",
            Some(&back(src("Out 2", "tx-a"), Some("connected"))),
        );
        assert!(!wrong.ok);
        assert_eq!(wrong.after, src("Out 2", "tx-a"));
        // A row asking for no subscription is ok when none is read back.
        let none = outcome(
            &row("rx-a", 1, "L", None),
            "changed",
            "done",
            Some(&back(None, None)),
        );
        assert!(none.ok);
        let unread = outcome(&r, "failed", "refused", Some(&Err("timeout".into())));
        assert!(!unread.ok);
        assert_eq!(unread.message, "refused; not read back: timeout");
        let gone = outcome(
            &row("rx-a", 7, "x", None),
            "kept",
            "already",
            Some(&back(None, None)),
        );
        assert!(!gone.ok);
        assert!(gone.message.contains("not there"));
    }

    #[test]
    fn totals_count_actions_and_results() {
        let mk = |action: &str, ok: bool| api::ApplyRow {
            action: action.into(),
            ok,
            ..api::ApplyRow::default()
        };
        let t = totals(&[
            mk("changed", true),
            mk("changed", false),
            mk("kept", true),
            mk("failed", false),
        ]);
        assert_eq!(
            t,
            api::ApplyTotals {
                rows: 4,
                changed: 2,
                kept: 1,
                failed: 1,
                elsewhere: 0,
                ok: 2,
                not_ok: 2
            }
        );
    }

    #[test]
    fn a_row_waits_only_while_sent_to_a_listed_source_and_pending() {
        let d = site();
        let sent = vec![(
            row("rx-a", 2, "R", src("Out 2", "tx-a")),
            "changed".to_owned(),
        )];
        let read = |st: &str| {
            BTreeMap::from([(
                "rx-a".to_owned(),
                Ok(vec![rx(2, "R", src("Out 2", "tx-a"), Some(st))]),
            )])
        };
        assert!(settling(&sent, &d, &read("pending")));
        assert!(!settling(&sent, &d, &read("connected")));
        let kept = vec![(sent[0].0.clone(), "kept".to_owned())];
        assert!(!settling(&kept, &d, &read("pending")));
        let gone = vec![(
            row("rx-a", 2, "R", src("Out 2", "tx-gone")),
            "changed".to_owned(),
        )];
        assert!(!settling(&gone, &d, &read("pending")));
    }

    #[test]
    fn the_store_keeps_scenes_newest_first_and_refuses_a_name_in_use() {
        let st = Store::memory().unwrap();
        let mk = |name: &str, at: u64| api::Scene {
            name: name.into(),
            saved_at: at,
            saved_by: "local".into(),
            devices: vec!["rx-a".into()],
            rows: vec![row("rx-a", 1, "L", src("Out 1", "tx-a"))],
            addresses: vec![],
        };
        st.add_scene(&mk("snv", 10)).unwrap();
        st.add_scene(&mk("mixed", 20)).unwrap();
        assert!(matches!(
            st.add_scene(&mk("SNV", 30)),
            Err(SceneError::Refused(_))
        ));
        let names: Vec<String> = st.scenes().unwrap().into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["mixed", "snv"]);
        assert_eq!(st.scene("Snv").unwrap(), Some(mk("snv", 10)));
        assert!(st.delete_scene("SNV").unwrap());
        assert!(!st.delete_scene("snv").unwrap());
        assert_eq!(st.scene("snv").unwrap(), None);
    }

    #[test]
    fn a_row_managed_elsewhere_is_compared_never_sent_and_counted_apart() {
        let mut far = row("rx-a", 2, "R", src("Out 2", "tx-a"));
        far.elsewhere = Some("switched by camera-box's config".into());
        let scene = api::Scene {
            name: "mixed".into(),
            devices: vec!["rx-a".into()],
            rows: vec![row("rx-a", 1, "L", None), far.clone()],
            ..api::Scene::default()
        };
        let p = preview(&scene, &site(), &[]);
        assert_eq!(p.changes, 1);
        assert!(p.rows[0].change && p.rows[0].differs);
        assert!(!p.rows[1].change);
        assert!(p.rows[1].differs);
        assert_eq!(
            p.rows[1].elsewhere.as_deref(),
            Some("switched by camera-box's config")
        );
        assert!(
            p.rows[1]
                .warnings
                .iter()
                .any(|w| w.contains("managed elsewhere"))
        );
        // As the scene asks: no warning, still not sent.
        let mut same = site();
        same.devices[0].channels.as_mut().unwrap().rx[0].source = src("Out 2", "tx-a");
        let q = preview(&scene, &same, &[]);
        assert!(!q.rows[1].differs && !q.rows[1].change && q.rows[1].warnings.is_empty());
        // Read back and compared, but outside the switch's ok / not ok.
        let back = Ok(vec![rx(2, "R", None, None)]);
        let r = outcome(&far, "elsewhere", "managed elsewhere", Some(&back));
        assert!(!r.ok);
        assert_eq!(r.elsewhere, far.elsewhere);
        let t = totals(&[
            r,
            outcome(&row("rx-a", 1, "L", None), "kept", "x", Some(&back)),
        ]);
        assert_eq!((t.elsewhere, t.ok, t.not_ok, t.rows), (1, 0, 1, 2));
        assert_eq!(valid_elsewhere(Some("  ")), Ok(None));
        assert_eq!(valid_elsewhere(Some(" cam ")), Ok(Some("cam".into())));
        assert!(valid_elsewhere(Some(&"x".repeat(api::ELSEWHERE_MAX + 1))).is_err());
        assert!(valid_elsewhere(Some("a\nb")).is_err());
    }
}
