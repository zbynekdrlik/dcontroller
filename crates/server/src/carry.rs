//! A device rename that carries along everything naming the device (#164,
//! owner 7.12.2026): a receiver subscribes by `<TX label>@<device>`, so a
//! bare rename leaves every receiver of it unresolved, and the Map place,
//! the scenes and the history kept under the old name stay behind.
//!
//! `POST /api/rename/device/plan` reads every listed receiver live and
//! lists what would change: the receiver channels subscribed to the device,
//! the receivers not on the network that name it, the scenes, the place
//! and the history. The page shows it; on the operator's confirm, `POST
//! /api/rename/device` plans again live, refuses when that differs from
//! the confirmed plan, and runs it ([`run::run`]): rename, re-subscribe
//! each channel to the same TX label at the new name, read back until the
//! connected ones are connected again, move the stored names. A failed
//! step stops it and puts back the old name; the receivers follow the
//! name the device then reads back (old: back; new: on, with the stored
//! names; unknown: left as they are). Every Dante
//! write goes through the change log's one path (read back, logged with
//! the user); the run itself is logged too, and its restore.
//!
//! A TX channel's label is carried the same way ([`channel`], `POST
//! /api/rename/channel/plan` and `/api/rename/channel`): its receivers and
//! the scene rows naming `<label>@<device>` follow the new label. Both runs
//! are one [`run::run`] over what is renamed ([`run::Carrying`]), one at a
//! time, with the scenes' switch lock held.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use dcontroller_api as api;
use dstack::device::valid_device_name;
use dstack::discover::Device;
use tracing::{info, warn};

use crate::asked::{self, Asked};
use crate::change::{Changes, Sent, Subscribed};
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};
use crate::reroute::links;
use crate::scenes::Scenes;

pub mod channel;
#[cfg(test)]
mod fuzz;
mod rows;
pub mod run;
pub mod rxlabel;
pub mod store;
#[cfg(test)]
mod tests;

/// How long a run waits for the receivers after re-subscribing them; the
/// wait ends as soon as every row is there. Dante hardware resolves a
/// renamed source in seconds; a dstack receiver asks for a name every 10 s
/// and can miss a late answer up to v0.6.311 (dstack #637): up to 46 s at
/// SNV, 20.12.2026.
pub const WAITS: run::Waits = run::Waits {
    forward: Duration::from_secs(50),
    back: Duration::from_secs(20),
    request: asked::REQUEST,
    forward_least: Duration::from_secs(20),
    back_least: Duration::from_secs(10),
};

/// The plan of renaming `req.device` to `req.name`, from `devices` (every
/// listed receiver read just now, and the remembered ones in `absent`),
/// the saved scenes, the places and the history kept under the old name.
/// Refused when the name is not one Dante takes or is taken, or a listed
/// device did not answer its read.
pub fn plan(
    devices: &api::Devices,
    scenes: &[api::Scene],
    places: &api::Places,
    history: api::HistoryKeys,
    req: &api::DeviceRename,
) -> Result<api::RenamePlan, String> {
    let (old, new) = (req.device.trim(), req.name.trim());
    let Some(dev) = devices
        .devices
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(old))
    else {
        return Err(format!(
            "{old} is not listed (discovery off or device gone)"
        ));
    };
    if let Some(twins) = devices
        .same_names
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(old))
    {
        return Err(format!(
            "{} devices answer as {} ({}): which receiver hears which one is not known; nothing changed",
            twins.devices.len(),
            dev.name,
            twins.addresses()
        ));
    }
    if !valid_device_name(new) {
        return Err(format!(
            "not a Dante device name: {new:?} (1 to 31 of A-Z a-z 0-9 and -, no - at either end)"
        ));
    }
    if new == dev.name {
        return Err(format!("{new} is its name already"));
    }
    let unread: Vec<&str> = devices
        .devices
        .iter()
        .filter(|d| d.channels.is_none())
        .map(|d| d.name.as_str())
        .collect();
    if !unread.is_empty() {
        return Err(format!(
            "not read just now: {}; nothing changed, ask again",
            unread.join(", ")
        ));
    }
    let taken = |n: &str| n.eq_ignore_ascii_case(new) && !n.eq_ignore_ascii_case(old);
    if devices.devices.iter().any(|d| taken(&d.name)) {
        return Err(format!(
            "{new} is the name of another device on the network"
        ));
    }
    if devices.absent.iter().any(|a| taken(&a.device.name)) {
        return Err(format!(
            "{new} is the name of a device remembered as switched off: forget it on the Map first"
        ));
    }
    let names_old = |r: &api::RxChannel| {
        r.source
            .as_ref()
            .filter(|s| s.device.eq_ignore_ascii_case(old))
            .map(|s| s.channel.clone())
    };
    let subscriptions = crate::reroute::subscribed_to(&devices.devices, old);
    let not_carried = devices
        .absent
        .iter()
        .flat_map(|a| {
            a.device
                .channels
                .iter()
                .flat_map(|c| &c.rx)
                .filter(|r| names_old(r).is_some())
                .map(|r| api::chan::on(&a.device.name, r.channel, &r.label))
        })
        .collect();
    let scenes = scenes
        .iter()
        .filter(|s| store::scene_refs(s, old) > 0)
        .map(|s| api::SceneRefs {
            name: s.name.clone(),
            refs: store::scene_rows(s, old),
        })
        .collect();
    let place = places
        .places
        .iter()
        .find(|p| p.device.eq_ignore_ascii_case(old))
        .map(|p| p.place.clone());
    Ok(api::RenamePlan {
        device: dev.name.clone(),
        name: new.to_owned(),
        subscriptions,
        not_carried,
        scenes,
        place,
        show: places.show_of(old),
        machine: places.machine_of(old).map(str::to_owned),
        history,
    })
}

/// Why the live plan is not the one the operator confirmed (`None`: the
/// same rename, rows, scenes, place, Map setting and machine; states and history
/// counts move).
pub fn changed_since(confirmed: &api::RenamePlan, live: &api::RenamePlan) -> Option<String> {
    if !confirmed.device.eq_ignore_ascii_case(&live.device) || confirmed.name != live.name {
        return Some("another rename than the plan".into());
    }
    let rows = |p: &api::RenamePlan| {
        let mut v: Vec<(String, u16, String)> = p
            .subscriptions
            .iter()
            .map(|r| {
                (
                    r.rx_device.to_ascii_lowercase(),
                    r.rx_channel,
                    r.channel.to_ascii_lowercase(),
                )
            })
            .collect();
        v.sort();
        v
    };
    if rows(confirmed) != rows(live) {
        return Some(format!(
            "the subscriptions to {} changed since the plan ({} now, {} planned)",
            live.device,
            live.subscriptions.len(),
            confirmed.subscriptions.len()
        ));
    }
    let scenes = |p: &api::RenamePlan| {
        let mut v: Vec<String> = p
            .scenes
            .iter()
            .map(|s| s.name.to_ascii_lowercase())
            .collect();
        v.sort();
        v
    };
    if scenes(confirmed) != scenes(live) {
        return Some("the scenes naming it changed since the plan".into());
    }
    if confirmed.place != live.place {
        return Some("its place on the Map changed since the plan".into());
    }
    if confirmed.show != live.show {
        return Some("its Map setting changed since the plan".into());
    }
    if confirmed.machine != live.machine {
        return Some("its machine on the Map changed since the plan".into());
    }
    if confirmed.not_carried != live.not_carried {
        return Some("the receivers off the network naming it changed since the plan".into());
    }
    None
}

/// What a run renames on the network: a device (listed under its old
/// name when the run began), or one TX channel of a device.
#[derive(Debug, Clone)]
enum Subject {
    Device { old: String, new: String },
    Tx { device: String, channel: u16 },
}

impl Subject {
    /// The change log's `what` of the run and of its restore, and the
    /// channel (0 for a device).
    fn logged(&self) -> (&'static str, &'static str, u16) {
        match self {
            Subject::Device { .. } => ("carry", "restore", 0),
            Subject::Tx { channel, .. } => ("carry tx", "restore tx", *channel),
        }
    }
}

/// The live Dante side of a run: every write through the change log
/// ([`Changes::apply_to`], [`Changes::rename_to`]: read back, logged with
/// the user), each device at its ARC as listed when the run began, a
/// renamed device under either name.
struct Live<'a> {
    dante: &'a Shared,
    changes: &'a Changes,
    asked: Asked<'a>,
    targets: BTreeMap<String, (Ipv4Addr, Device)>,
    what: Subject,
}

impl<'a> Live<'a> {
    /// A run of `what`, as `asked`, over the devices listed now.
    fn new(dante: &'a Shared, changes: &'a Changes, asked: Asked<'a>, what: Subject) -> Self {
        Live {
            dante,
            changes,
            asked,
            targets: listed_targets(dante),
            what,
        }
    }

    fn target(&self, name: &str) -> Option<(Ipv4Addr, Device)> {
        let key = match &self.what {
            Subject::Device { old, new } if name.eq_ignore_ascii_case(new) => old.as_str(),
            _ => name,
        };
        self.targets.get(&key.to_ascii_lowercase()).cloned()
    }
}

impl run::Dante for Live<'_> {
    fn read_rx(&mut self, device: &str) -> Result<Vec<api::RxChannel>, String> {
        let (ip, d) = self
            .target(device)
            .ok_or_else(|| format!("{device} was not listed when the run began"))?;
        dante::read_rx_at(ip, &d)
    }

    fn name(&mut self, current: &str) -> Option<String> {
        match self.what.clone() {
            Subject::Device { .. } => {
                let (ip, d) = self.target(current)?;
                dante::read_name_at(ip, &d)
                    .inspect_err(|e| warn!(device = %current, error = %e, "carry: name not read"))
                    .ok()
            }
            Subject::Tx { device, channel } => {
                let (ip, d) = self.target(&device)?;
                channel::read_tx_at(ip, &d)
                    .and_then(|tx| {
                        tx.into_iter()
                            .find(|t| t.channel == channel)
                            .map(|t| t.label)
                            .ok_or_else(|| format!("no TX channel {channel}"))
                    })
                    .inspect_err(|e| {
                        warn!(%device, channel, error = %e, "carry: TX label not read");
                    })
                    .ok()
            }
        }
    }

    fn labels(&mut self) -> Result<Vec<String>, String> {
        let Subject::Tx { device, .. } = self.what.clone() else {
            return Err("a device has one name, no labels".into());
        };
        let (ip, d) = self
            .target(&device)
            .ok_or_else(|| format!("{device} was not listed when the run began"))?;
        dante::read_labels_at(ip, &d).map(dante::all_labels)
    }

    fn rename(&mut self, from: &str, to: &str) -> Sent {
        let (device, target) = match &self.what {
            Subject::Device { .. } => (from.to_owned(), api::RenameTarget::Device),
            Subject::Tx { device, channel } => (device.clone(), api::RenameTarget::Tx(*channel)),
        };
        info!(%device, ?target, %from, %to, "carry: rename sent");
        let req = api::Rename {
            device,
            target,
            name: Some(to.to_owned()),
        };
        let at = self.target(&req.device);
        self.changes
            .rename_to(self.dante, self.asked.user, &req, at)
    }

    fn subscribe(&mut self, change: &api::SubscriptionChange) -> Subscribed {
        let target = self.target(&change.rx_device);
        self.changes
            .apply_to(self.dante, self.asked.user, change, target)
    }

    fn wait(&mut self) {
        std::thread::sleep(crate::scenes::SETTLE_EVERY);
    }

    fn elapsed(&mut self) -> Duration {
        self.asked.since.elapsed()
    }
}

/// The run's log line: what was asked, how it ended, the restore apart.
fn log(
    changes: &Changes,
    user: &str,
    what: &Subject,
    plan: &impl run::Carrying,
    r: &api::RenameResult,
) {
    let (carried, restored, channel) = what.logged();
    let first_failed = r
        .steps
        .iter()
        .find(|s| !s.ok)
        .map(|s| format!("{}: {}", s.what, s.message));
    let message = match (&first_failed, r.ok) {
        (_, true) => format!(
            "{}; {} subscription(s) at {} read back{}",
            if plan.absent() {
                "no rename sent"
            } else if plan.renamed() {
                "renamed earlier"
            } else {
                "renamed"
            },
            r.rows.len(),
            plan.said(plan.new_name()),
            r.steps
                .iter()
                .find(|s| s.what == "store")
                .map(|s| format!("; {}", s.message))
                .unwrap_or_default()
        ),
        (Some(f), false) => format!("stopped at {f}"),
        (None, false) => "stopped".into(),
    };
    // A `was` run: the rows named another label than the channel read; the
    // entry keeps it (a run whose channel read `name` already says `LEAD`
    // twice otherwise).
    let message = if plan.old_name() == plan.reads() {
        message
    } else {
        format!("rows named {}; {message}", plan.old_name())
    };
    let mut message = if plan.absent() {
        format!("{} was not on the network; {message}", plan.device())
    } else {
        message
    };
    // The inputs somebody re-patched during the run.
    for left in r.steps.iter().filter(|s| s.what == "left") {
        message = format!("{message}; {}", left.message);
    }
    let entry =
        |what: &str, before: &str, asked: &str, ok: bool, message: String| api::ChangeEntry {
            at: u64::try_from(unix_now()).unwrap_or(0),
            user: user.to_owned(),
            kind: "rename".to_owned(),
            what: what.to_owned(),
            rx_device: plan.device().to_owned(),
            rx_channel: channel,
            // A TX label's entry says the label it renamed, as a bare one does.
            rx_label: if channel > 0 {
                before.to_owned()
            } else {
                String::new()
            },
            name_before: Some(before.to_owned()),
            name_asked: Some(asked.to_owned()),
            name_after: Some(r.name.clone()),
            ok,
            message,
            ..api::ChangeEntry::default()
        };
    changes.log_made(&entry(
        carried,
        plan.reads(),
        plan.new_name(),
        r.ok,
        message,
    ));
    if r.restored {
        let steps: Vec<&api::RenameStep> = r
            .steps
            .iter()
            .filter(|s| s.what.starts_with("restore"))
            .collect();
        let ok = steps.iter().all(|s| s.ok);
        let message = steps
            .iter()
            .map(|s| format!("{}: {}", s.what, s.message))
            .collect::<Vec<_>>()
            .join("; ");
        changes.log_made(&entry(restored, plan.new_name(), plan.reads(), ok, message));
    }
}

/// The listed devices with every receiver (a device with RX channels, or
/// not read yet) read just now, and those that did not answer
/// ([`crate::scenes::live`]).
pub fn live_receivers(dante: &Shared) -> (api::Devices, Vec<String>) {
    let names: Vec<String> = dante::snapshot(dante)
        .devices
        .iter()
        .filter(|d| d.channels.as_ref().is_none_or(|c| !c.rx.is_empty()))
        .map(|d| d.name.clone())
        .collect();
    crate::scenes::live(dante, &names)
}

/// Every listed device's ARC target, by its name in lower case, as listed
/// now (the run sends to each where it was listed when it began).
fn listed_targets(dante: &Shared) -> BTreeMap<String, (Ipv4Addr, Device)> {
    let listed: Vec<String> = dante::snapshot(dante)
        .devices
        .into_iter()
        .map(|d| d.name)
        .collect();
    let st = dante.read().unwrap_or_else(|e| e.into_inner());
    listed
        .iter()
        .filter_map(|n| st.target(n).map(|t| (n.to_ascii_lowercase(), t)))
        .collect()
}

/// Runs a plan confirmed and planned again live ([`run::run`] over the
/// live network `d`), makes `due` read again, and logs the run.
fn run_live(
    mut d: Live<'_>,
    plan: &impl run::Carrying,
    due: &[String],
    store: impl FnOnce() -> Result<String, String>,
) -> api::RenameResult {
    let result = run::run(&mut d, plan, WAITS, store);
    dante::mark_all_due(d.dante, due);
    info!(user = %d.asked.user, device = %plan.device(), old = %plan.said(plan.old_name()), new = %plan.said(plan.new_name()),
        ok = result.ok, restored = result.restored, kept_new = result.kept_new, now = %result.name,
        "carry: done");
    log(d.changes, d.asked.user, &d.what, plan, &result);
    result
}

/// Refuses a run whose turn came too late in its request for its waits.
fn in_time(asked: &Asked<'_>) -> Result<(), String> {
    asked.in_time(WAITS.forward + WAITS.back, "nothing changed, ask again")
}

/// Carried renames, one at a time.
#[derive(Debug, Default)]
pub struct Carry {
    lock: Mutex<()>,
}

impl Carry {
    /// Whether a carried rename runs now (#217: the known devices then
    /// leave the stored names to it).
    pub fn busy(&self) -> bool {
        matches!(
            self.lock.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    }

    /// Plans a rename from the live state: every listed device that has RX
    /// channels (or was not read yet) is read now.
    pub fn plan(
        &self,
        store: &Store,
        dante: &Shared,
        req: &api::DeviceRename,
    ) -> Result<api::RenamePlan, String> {
        let (mut devices, unread) = live_receivers(dante);
        devices.absent = crate::known::absent(store, &devices.devices, unix_now());
        let scenes = store
            .scenes()
            .map_err(|e| format!("scenes not read: {e}"))?;
        let places = store
            .places()
            .map_err(|e| format!("places not read: {e}"))?;
        let history = store
            .history_keys(req.device.trim())
            .map_err(|e| format!("history not read: {e}"))?;
        let p = plan(&devices, &scenes, &places, history, req);
        match &p {
            Ok(p) => info!(device = %p.device, name = %p.name, rows = p.subscriptions.len(),
                not_carried = p.not_carried.len(), scenes = p.scenes.len(), place = ?p.place,
                history = ?p.history, "carry: planned"),
            Err(m) => warn!(device = %req.device, name = %req.name, unread = ?unread, message = %m,
                "carry: plan refused"),
        }
        p
    }

    /// The scenes' switch lock for a run's whole length (it moves scene
    /// rows: an arrival or a scene's delete asked meanwhile starts after it,
    /// and so does a switch, save or scene rename unless its turn comes too
    /// late in its request, [`Asked::in_time`]; #168, #252), then one
    /// carried rename at a time. The switch lock first: a rename waiting on a switch or an
    /// arrival is not [`Carry::busy`] yet (#217's follow of the known
    /// devices runs meanwhile).
    fn one<'a>(&'a self, scenes: &'a Scenes) -> (MutexGuard<'a, ()>, MutexGuard<'a, ()>) {
        let switch = scenes.hold();
        (switch, self.lock.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Runs the plan the operator confirmed, after planning again live: a
    /// plan that moved since is refused (`Err`, nothing changed).
    pub fn run(
        &self,
        store: &Store,
        scenes: &Scenes,
        changes: &Changes,
        dante: &Shared,
        asked: Asked<'_>,
        confirmed: &api::RenamePlan,
    ) -> Result<api::RenameResult, String> {
        let user = asked.user;
        let _one = self.one(scenes);
        info!(%user, device = %confirmed.device, name = %confirmed.name,
            rows = confirmed.subscriptions.len(), "carry: asked");
        let ask = api::DeviceRename {
            device: confirmed.device.clone(),
            name: confirmed.name.clone(),
        };
        let live = self.plan(store, dante, &ask)?;
        if let Some(why) = changed_since(confirmed, &live) {
            warn!(%user, device = %live.device, %why, "carry: refused, the plan moved");
            return Err(format!("{why}: look at it again; nothing changed"));
        }
        in_time(&asked)?;
        let mut due: Vec<String> = live
            .subscriptions
            .iter()
            .map(|r| r.rx_device.clone())
            .collect();
        due.push(live.device.clone());
        due.push(live.name.clone());
        let what = Subject::Device {
            old: live.device.clone(),
            new: live.name.clone(),
        };
        let d = Live::new(dante, changes, asked, what);
        Ok(run_live(d, &live, &due, || {
            store.carry_name(&live.device, &live.name).map(|m| m.text())
        }))
    }
}

/// `POST /api/rename/device/plan`: what the rename would change, read live.
pub async fn plan_route(
    State(s): State<crate::Shared>,
    axum::Json(req): axum::Json<api::DeviceRename>,
) -> Result<axum::Json<api::RenameReply<api::RenamePlan>>, StatusCode> {
    tokio::task::spawn_blocking(move || s.carry.plan(&s.history, &s.dante, &req))
        .await
        .map(|r| axum::Json(api::RenameReply::from(r)))
        .map_err(|e| {
            tracing::error!(error = %e, "carry plan: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// The receivers a device's rename left on its new name, each once: their
/// resend links are kept by the source's name and follow (#164).
fn on_new_name(r: &api::RenameResult) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for row in r.rows.iter().filter(|_| r.ok || r.kept_new) {
        if !out.iter().any(|d| d.eq_ignore_ascii_case(&row.rx_device)) {
            out.push(row.rx_device.clone());
        }
    }
    out
}

/// `POST /api/rename/device`: runs the plan the operator confirmed. The
/// receivers' resend links follow after the answer, as after a far
/// bridge's re-route.
pub async fn run_route(
    State(s): State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::RenamePlan>,
) -> Result<axum::Json<api::RenameReply<api::RenameResult>>, StatusCode> {
    let (who, since) = (crate::user(&headers), Instant::now());
    tokio::task::spawn_blocking(move || {
        let asked = Asked { user: &who, since };
        let r = s
            .carry
            .run(&s.history, &s.scenes, &s.changes, &s.dante, asked, &req);
        if let Ok(done) = &r {
            let moved = Ok(crate::reroute::Outcome {
                moved: on_new_name(done),
                ..crate::reroute::Outcome::default()
            });
            let (old, new) = (req.device.clone(), req.name.clone());
            let (s2, who) = (s.clone(), who.clone());
            links::spawn_if_due(&moved, &format!("{old} to {new} by {who}"), move |rx| {
                links::after(&s2, &who, &old, &new, &rx);
            });
        }
        r
    })
    .await
    .map(|r| axum::Json(api::RenameReply::from(r)))
    .map_err(|e| {
        tracing::error!(error = %e, "carry run: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}
