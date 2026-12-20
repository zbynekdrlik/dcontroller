//! A TX channel rename that carries its receivers and scene rows along
//! (#164, design comment 7769779671): a receiver subscribes by
//! `<TX label>@<device>`, and a saved scene row stores that same pair, so a
//! bare label rename leaves both on the old label.
//!
//! `POST /api/rename/channel/plan` reads every listed receiver and the
//! device's TX labels live and lists what would change: the receiver
//! channels subscribed to `<label>@<device>` (case-blind, as Dante
//! matches), the receivers not on the network that name it, and each saved
//! scene's rows naming it; apart, what names the new label already
//! (`joining`: left on it by an earlier rename away from it), which hears
//! the channel once it is renamed and is never sent to nor put back. On the operator's confirm, `POST
//! /api/rename/channel` plans again live, refuses when that differs, and
//! runs the device rename's steps over the label ([`super::run::run`]):
//! rename (read back), re-subscribe, read back until the connected ones are
//! connected again, move the scene rows. The first failed step puts the old
//! label back; the receivers follow the label the channel then reads back.
//!
//! `was` (a label renamed earlier, e.g. by a reset to Dante's default):
//! when the channel reads the new label already, no rename is sent; the
//! live receivers and the scene rows naming `was` move to it. With
//! `elsewhere` too, the device may be away (its channel renamed at another
//! site, its receivers and scene rows here): nothing is sent to it or read
//! from it, and its receivers are read back as subscribed, not as
//! connected.

use std::net::Ipv4Addr;
use std::time::Instant;

use axum::extract::State;
use axum::http::StatusCode;
use dcontroller_api as api;
use dstack::device::valid_channel_name;
use dstack::discover::Device;
use rusqlite::params;
use tracing::{info, warn};

use super::{Carry, Live, Subject, in_time, live_receivers, run_live};
use crate::asked::Asked;
use crate::change::Changes;
use crate::dante::Shared;
use crate::history::{Store, unix_now};
use crate::scenes::Scenes;
use crate::scenes::follow::START_GRACE;

#[cfg(test)]
mod tests;

/// Reads the TX channels (numbers and labels) of `device` over ARC from our
/// address `ip` now.
pub fn read_tx_at(ip: Ipv4Addr, device: &Device) -> Result<Vec<api::TxChannel>, String> {
    Ok(crate::dante::read_labels_at(ip, device)?
        .tx
        .into_iter()
        .map(|(channel, label)| api::TxChannel { channel, label })
        .collect())
}

/// Whether `s` names `label` at `device` (both case aside, as Dante).
fn names(s: &api::Source, device: &str, label: &str) -> bool {
    s.device.eq_ignore_ascii_case(device) && s.channel.eq_ignore_ascii_case(label)
}

/// Every listed receiver channel subscribed to `label` at `device`.
pub fn subscribed_to(listed: &[api::Device], device: &str, label: &str) -> Vec<api::Carried> {
    listed
        .iter()
        .flat_map(|d| {
            d.channels.iter().flat_map(|c| &c.rx).filter_map(|r| {
                r.source
                    .as_ref()
                    .filter(|s| names(s, device, label))
                    .map(|s| api::Carried {
                        rx_device: d.name.clone(),
                        rx_channel: r.channel,
                        rx_label: r.label.clone(),
                        channel: s.channel.clone(),
                        state: r.state.clone(),
                    })
            })
        })
        .collect()
}

/// How many of `scene`'s rows name `label` at `device` as their source.
pub fn scene_rows(scene: &api::Scene, device: &str, label: &str) -> usize {
    scene
        .rows
        .iter()
        .filter(|r| r.source.as_ref().is_some_and(|s| names(s, device, label)))
        .count()
}

/// Every row of `scene` whose source is `old` at `device` takes `new`;
/// how many.
pub fn rename_in_scene(scene: &mut api::Scene, device: &str, old: &str, new: &str) -> usize {
    let mut n = 0;
    for s in scene.rows.iter_mut().filter_map(|r| r.source.as_mut()) {
        if names(s, device, old) {
            new.clone_into(&mut s.channel);
            n += 1;
        }
    }
    n
}

/// `device n · label`, as every page says a channel.
fn on(device: &str, channel: u16, label: &str) -> String {
    api::chan::on(device, channel, label)
}

/// What a plan renames, before what it carries along.
struct Renaming {
    device: String,
    /// The label the receivers and the scene rows name.
    label: String,
    /// The label the channel has.
    reads: String,
    renamed: bool,
    absent: bool,
}

/// The channel of `dev`, listed and read just now.
fn listed(
    dev: &api::Device,
    req: &api::ChannelRename,
    was: Option<&str>,
) -> Result<Renaming, String> {
    let (n, name) = (req.channel, req.name.trim());
    let tx = dev.channels.as_ref().map_or(&[][..], |c| &c.tx[..]);
    let Some(now) = tx.iter().find(|t| t.channel == n) else {
        return Err(format!("{} has no TX channel {n}", dev.name));
    };
    let other = |label: &str| {
        tx.iter()
            .find(|t| t.channel != n && t.label.eq_ignore_ascii_case(label))
    };
    if let Some(t) = other(name).filter(|_| !req.reset) {
        return Err(format!(
            "{name:?} is the label of {} already (Dante matches labels case aside)",
            on(&dev.name, t.channel, &t.label)
        ));
    }
    let (label, renamed) = match was {
        _ if req.reset => (now.label.clone(), false),
        // It reads the new label (exactly: renamed earlier, nothing to
        // send; in another case: the case-only rename is sent) while the
        // rows name `was`.
        Some(w) if now.label.eq_ignore_ascii_case(name) => {
            if let Some(t) = other(w) {
                return Err(format!(
                    "{w:?} is the label of {} now: its receivers hear that channel",
                    on(&dev.name, t.channel, &t.label)
                ));
            }
            (w.to_owned(), now.label == name)
        }
        Some(w) if !now.label.eq_ignore_ascii_case(w) => {
            return Err(format!(
                "{} reads neither {name:?} nor {w:?}",
                on(&dev.name, n, &now.label)
            ));
        }
        None if now.label == name => {
            return Err(format!("{name:?} is its label already"));
        }
        _ => (now.label.clone(), false),
    };
    Ok(Renaming {
        device: dev.name.clone(),
        label,
        reads: now.label.clone(),
        renamed,
        absent: false,
    })
}

/// Whether a request for `device`, which is not listed, can be planned: it
/// says that the channel was renamed elsewhere, and from which label. A
/// device that is only switched off comes back with the label it had.
fn not_here(
    devices: &api::Devices,
    device: &str,
    req: &api::ChannelRename,
    was: Option<&str>,
) -> Result<(), String> {
    let why = if !devices.enabled {
        return Err(format!(
            "{device} is not listed (discovery off or device gone)"
        ));
    } else if !req.elsewhere {
        "turn it on first; if its channel was renamed on another network, ask with \"elsewhere\": true and \"was\""
    } else if req.reset {
        "a reset is sent to the device"
    } else if was.is_none() {
        "\"was\" must say which label its channel had here"
    } else {
        return Ok(());
    };
    Err(format!("{device} is not on this network now: {why}"))
}

/// The channel of `device`, which is not on this network (renamed where it
/// is, e.g. at another site): nothing of it is read, the request says both
/// labels.
fn absent(devices: &api::Devices, device: &str, req: &api::ChannelRename, was: &str) -> Renaming {
    let seen = devices
        .absent
        .iter()
        .map(|a| &a.device.name)
        .find(|n| n.eq_ignore_ascii_case(device));
    Renaming {
        device: seen.map_or_else(|| device.to_owned(), Clone::clone),
        label: was.to_owned(),
        reads: req.name.trim().to_owned(),
        renamed: true,
        absent: true,
    }
}

/// The plan of renaming TX channel `req.channel` of `req.device` to
/// `req.name`, from `devices` (every listed receiver read just now, the
/// renamed device's TX labels too, and the remembered ones in `absent`)
/// and the saved scenes. Refused when the name is not one Dante takes or
/// is another TX channel's of the device, when the channel reads neither
/// its label to rename nor (with `was`) the new one, or a listed device
/// did not answer its read. A device that is not listed is planned only
/// with `elsewhere` and `was`, while discovery runs, when something here
/// names that label.
pub fn plan(
    devices: &api::Devices,
    scenes: &[api::Scene],
    req: &api::ChannelRename,
) -> Result<api::ChannelPlan, String> {
    let (device, n, name) = (req.device.trim(), req.channel, req.name.trim());
    let was = req.was.as_deref().map(str::trim).filter(|w| !w.is_empty());
    if req.reset && (!name.is_empty() || was.is_some()) {
        return Err("a reset to the default takes no new label and no was".into());
    }
    let dev = devices
        .devices
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(device));
    if dev.is_none() {
        not_here(devices, device, req, was)?;
    }
    if let Some(twins) = devices
        .same_names
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(device))
    {
        return Err(format!(
            "{} devices answer as {} ({}): which receiver hears which one is not known; nothing changed",
            twins.devices.len(),
            dev.map_or(device, |d| d.name.as_str()),
            twins.addresses()
        ));
    }
    if n == 0 {
        return Err("channel numbers start at 1".into());
    }
    // A reset names no label: the device gives its default.
    let named = (!req.reset).then_some(name);
    for (what, label) in [("", named), ("was ", was)] {
        if let Some(l) = label.filter(|l| !valid_channel_name(l)) {
            return Err(format!(
                "not a Dante channel name: {what}{l:?} (1 to 31 characters, none of = . @)"
            ));
        }
    }
    if was == Some(name) {
        return Err(format!("was and the new label are one: {name:?}"));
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
    let r = match dev {
        Some(dev) => listed(dev, req, was)?,
        None => absent(devices, device, req, was.unwrap_or_default()),
    };
    let not_carried = devices
        .absent
        .iter()
        .flat_map(|a| {
            a.device
                .channels
                .iter()
                .flat_map(|c| &c.rx)
                .filter(|rx| {
                    rx.source
                        .as_ref()
                        .is_some_and(|s| names(s, device, &r.label))
                })
                .map(|rx| on(&a.device.name, rx.channel, &rx.label))
        })
        .collect();
    let refs = |l: &str| -> Vec<api::SceneRefs> {
        scenes
            .iter()
            .map(|s| api::SceneRefs {
                name: s.name.clone(),
                refs: scene_rows(s, device, l),
            })
            .filter(|s| s.refs > 0)
            .collect()
    };
    let (subscriptions, scenes_on) = (
        subscribed_to(&devices.devices, device, &r.label),
        refs(&r.label),
    );
    if r.absent && subscriptions.is_empty() && scenes_on.is_empty() {
        // A mistyped device or label reads the same.
        return Err(format!(
            "nothing here names {:?} at {}, which is not on the network",
            r.label, r.device
        ));
    }
    // What names the new label already and hears the channel only once it
    // is renamed: none while the channel reads it (case aside), and a
    // case-only rename's rows name both labels (carried, not joining).
    let apart = !req.reset && !r.reads.eq_ignore_ascii_case(name);
    let (joining, joining_scenes) = if apart {
        (subscribed_to(&devices.devices, device, name), refs(name))
    } else {
        (Vec::new(), Vec::new())
    };
    Ok(api::ChannelPlan {
        device: r.device,
        channel: n,
        subscriptions,
        scenes: scenes_on,
        label: r.label,
        reads: r.reads,
        name: name.to_owned(),
        renamed: r.renamed,
        absent: r.absent,
        elsewhere: req.elsewhere,
        not_carried,
        joining,
        joining_scenes,
        reset: req.reset,
    })
}

/// Why a device that is not listed is not taken as away yet: discovery
/// started at `started` (unix seconds) and has had less than
/// [`START_GRACE`] at `now`.
fn not_listed_yet(device: &str, started: u64, now: u64) -> Option<String> {
    let had = now.saturating_sub(started);
    (had < START_GRACE.as_secs()).then(|| {
        format!(
            "{device} is not listed yet: discovery started {had} s ago; nothing changed, ask again in a minute"
        )
    })
}

/// The request a run plans again with, live, from the plan the operator
/// confirmed: with `was` whenever the plan was made with one (the rows'
/// label is not the one the channel read, or it read the new one).
pub fn ask_again(confirmed: &api::ChannelPlan) -> api::ChannelRename {
    let was = confirmed.renamed || confirmed.label != confirmed.reads;
    api::ChannelRename {
        device: confirmed.device.clone(),
        channel: confirmed.channel,
        name: confirmed.name.clone(),
        was: was.then(|| confirmed.label.clone()),
        reset: confirmed.reset,
        elsewhere: confirmed.elsewhere,
    }
}

/// Why the live plan is not the one the operator confirmed (`None`: the
/// same rename, rows, scenes, receivers off the network and what names the
/// new label already; states move).
pub fn changed_since(confirmed: &api::ChannelPlan, live: &api::ChannelPlan) -> Option<String> {
    if !confirmed.device.eq_ignore_ascii_case(&live.device)
        || confirmed.channel != live.channel
        || confirmed.name != live.name
        || confirmed.reset != live.reset
    {
        return Some("another rename than the plan".into());
    }
    if confirmed.absent != live.absent {
        return Some(format!(
            "{} is {} the network now",
            live.device,
            if live.absent { "not on" } else { "on" }
        ));
    }
    if confirmed.label != live.label
        || confirmed.reads != live.reads
        || confirmed.renamed != live.renamed
    {
        return Some(format!(
            "{} reads another label since the plan",
            on(&live.device, live.channel, &live.label)
        ));
    }
    let rows = |rows: &[api::Carried]| {
        let mut v: Vec<(String, u16, String)> = rows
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
    if rows(&confirmed.subscriptions) != rows(&live.subscriptions) {
        return Some(format!(
            "the subscriptions to {} changed since the plan ({} now, {} planned)",
            on(&live.device, live.channel, &live.label),
            live.subscriptions.len(),
            confirmed.subscriptions.len()
        ));
    }
    let scenes = |scenes: &[api::SceneRefs]| {
        let mut v: Vec<(String, usize)> = scenes
            .iter()
            .map(|s| (s.name.to_ascii_lowercase(), s.refs))
            .collect();
        v.sort();
        v
    };
    if scenes(&confirmed.scenes) != scenes(&live.scenes) {
        return Some("the scene rows naming it changed since the plan".into());
    }
    let new = on(&live.device, live.channel, &live.name);
    if rows(&confirmed.joining) != rows(&live.joining) {
        return Some(format!(
            "the subscriptions already on {new} changed since the plan ({} now, {} planned)",
            live.joining.len(),
            confirmed.joining.len()
        ));
    }
    if scenes(&confirmed.joining_scenes) != scenes(&live.joining_scenes) {
        return Some(format!(
            "the scene rows already naming {new} changed since the plan"
        ));
    }
    if confirmed.not_carried != live.not_carried {
        return Some("the receivers off the network naming it changed since the plan".into());
    }
    None
}

impl Store {
    /// Every saved scene's rows naming `old` at `device` take `new`, all or
    /// nothing; the scenes moved and how many rows each.
    pub fn carry_label(
        &self,
        device: &str,
        old: &str,
        new: &str,
    ) -> Result<Vec<(String, usize)>, String> {
        let e = |err: rusqlite::Error| err.to_string();
        let mut db = self.conn();
        let tx = db.transaction().map_err(e)?;
        let bodies: Vec<(String, String)> = {
            let mut q = tx.prepare("SELECT name, body FROM scene").map_err(e)?;
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(e)?
                .collect::<Result<_, _>>()
                .map_err(e)?
        };
        let mut moved = Vec::new();
        for (name, body) in bodies {
            let mut scene = match serde_json::from_str::<api::Scene>(&body) {
                Ok(s) => s,
                Err(err) => {
                    warn!(scene = %name, error = %err, "carry: a stored scene does not parse, left as it is");
                    continue;
                }
            };
            let n = rename_in_scene(&mut scene, device, old, new);
            if n == 0 {
                continue;
            }
            let body = serde_json::to_string(&scene).map_err(|err| err.to_string())?;
            tx.execute(
                "UPDATE scene SET body = ?2 WHERE name = ?1",
                params![name, body],
            )
            .map_err(e)?;
            moved.push((name, n));
        }
        tx.commit().map_err(e)?;
        info!(%device, %old, %new, ?moved, "carry: the scene rows moved to the new label");
        Ok(moved)
    }
}

/// The scene rows moved, for the step and the log: `scene rows snv 2,
/// mixed 2`, or `none`.
pub fn moved_text(moved: &[(String, usize)]) -> String {
    if moved.is_empty() {
        return "scene rows none".into();
    }
    let each: Vec<String> = moved.iter().map(|(s, n)| format!("{s} {n}")).collect();
    format!("scene rows {}", each.join(", "))
}

impl Carry {
    /// Plans a TX channel rename from the live state: every listed device
    /// that has RX channels (or was not read yet) is read now, and the
    /// renamed device's TX labels.
    pub fn plan_channel(
        &self,
        store: &Store,
        dante: &Shared,
        req: &api::ChannelRename,
    ) -> Result<api::ChannelPlan, String> {
        let (mut devices, unread) = live_receivers(dante);
        let refuse = |m: String| {
            warn!(device = %req.device, channel = req.channel, name = %req.name, was = ?req.was,
                unread = ?unread, message = %m, "carry: channel plan refused");
            m
        };
        // Its TX labels read now (a device that did not answer its RX read
        // stays unread: the plan refuses it).
        if let Some((name, c)) = devices
            .devices
            .iter_mut()
            .filter(|d| d.name.eq_ignore_ascii_case(req.device.trim()))
            .find_map(|d| d.channels.as_mut().map(|c| (d.name.clone(), c)))
        {
            let target = dante
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .target(&name);
            c.tx = match target {
                Some((ip, dev)) => read_tx_at(ip, &dev),
                None => Err("not listed".into()),
            }
            .map_err(|e| format!("{name}'s TX labels not read just now: {e}; nothing changed"))
            .map_err(refuse)?;
        }
        devices.absent = crate::known::absent(store, &devices.devices, unix_now());
        let scenes = store
            .scenes()
            .map_err(|e| format!("scenes not read: {e}"))
            .map_err(refuse)?;
        let p = plan(&devices, &scenes, req).map_err(refuse)?;
        let now = u64::try_from(unix_now()).unwrap_or(0);
        if let Some(m) = not_listed_yet(&p.device, devices.started_at, now).filter(|_| p.absent) {
            return Err(refuse(m));
        }
        info!(device = %p.device, channel = p.channel, label = %p.label, name = %p.name,
            renamed = p.renamed, absent = p.absent, rows = p.subscriptions.len(), not_carried = p.not_carried.len(),
            scenes = ?p.scenes, joining = p.joining.len(), joining_scenes = ?p.joining_scenes,
            "carry: channel planned");
        Ok(p)
    }

    /// Runs the TX channel rename the operator confirmed, after planning
    /// again live: a plan that moved since is refused (`Err`, nothing
    /// changed).
    pub fn run_channel(
        &self,
        store: &Store,
        scenes: &Scenes,
        changes: &Changes,
        dante: &Shared,
        asked: Asked<'_>,
        confirmed: &api::ChannelPlan,
    ) -> Result<api::RenameResult, String> {
        let user = asked.user;
        let _one = self.one(scenes);
        info!(%user, device = %confirmed.device, channel = confirmed.channel,
            label = %confirmed.label, name = %confirmed.name, renamed = confirmed.renamed,
            rows = confirmed.subscriptions.len(), "carry: channel asked");
        let mut live = self.plan_channel(store, dante, &ask_again(confirmed))?;
        if let Some(why) = changed_since(confirmed, &live) {
            warn!(%user, device = %live.device, channel = live.channel, %why,
                "carry: channel refused, the plan moved");
            return Err(format!("{why}: look at it again; nothing changed"));
        }
        in_time(&asked)?;
        // A reset (#164): the reset itself, the default read back, then the
        // plan of carrying the old label's rows to it.
        let mut first = None;
        if live.reset {
            match reset_then_plan(changes, dante, user, &live) {
                Reset::Done(result) => {
                    crate::dante::mark_all_due(dante, std::slice::from_ref(&live.device));
                    let what = Subject::Tx {
                        device: live.device.clone(),
                        channel: live.channel,
                    };
                    // The run's own line when it stopped, so the Changes
                    // page says why nothing was carried (a default it had
                    // already is the reset's own line alone).
                    if !result.ok {
                        super::log(changes, user, &what, &live, &result);
                    }
                    return Ok(result);
                }
                Reset::Carry(step, carried) => {
                    first = Some(step);
                    live = carried;
                }
            }
        }
        let mut due: Vec<String> = live
            .subscriptions
            .iter()
            .map(|r| r.rx_device.clone())
            .collect();
        due.push(live.device.clone());
        let what = Subject::Tx {
            device: live.device.clone(),
            channel: live.channel,
        };
        let d = Live::new(dante, changes, asked, what);
        let mut result = run_live(d, &live, &due, || {
            store
                .carry_label(&live.device, &live.label, &live.name)
                .map(|m| moved_text(&m))
        });
        if let Some(step) = first {
            result.steps.insert(0, step);
        }
        Ok(result)
    }
}

/// What a reset's first part left to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reset {
    /// Nothing more: the reset failed, read back nothing, read back the
    /// old label (case aside: Dante matches labels so), or its default's
    /// carry was refused.
    Done(api::RenameResult),
    /// The reset's step, and the plan of carrying the old label's rows to
    /// the default it read back (no rename sent: the channel reads it).
    Carry(api::RenameStep, api::ChannelPlan),
}

/// After a reset of `planned`'s channel: what was sent (`sent`), the
/// label read back (`back`) and the device's TX labels read after it
/// (`tx`). Pure. A reset whose answer failed but whose label reads the
/// default counts as done (the device applied it). The rows to carry are
/// the plan's own, with their states from before the reset (a receiver
/// that read connected must read connected again); the scene rows too.
pub fn after_reset(
    planned: &api::ChannelPlan,
    sent: &api::ChangeResult,
    back: Option<&str>,
    tx: Result<&[api::TxChannel], String>,
) -> Reset {
    let said = |l: &str| on(&planned.device, planned.channel, l);
    let step = |what: &str, ok: bool, message: String| api::RenameStep {
        what: what.into(),
        ok,
        message,
    };
    let done = |ok: bool, name: &str, steps: Vec<api::RenameStep>| {
        Reset::Done(api::RenameResult {
            name: name.to_owned(),
            ok,
            steps,
            ..api::RenameResult::default()
        })
    };
    let back = back.map(str::trim).filter(|b| !b.is_empty());
    let applied = back.is_some_and(|b| !b.eq_ignore_ascii_case(&planned.label));
    if !sent.ok && !applied {
        return done(
            false,
            back.unwrap_or(&planned.label),
            vec![step("reset", false, sent.message.clone())],
        );
    }
    let Some(default) = back else {
        return done(
            false,
            &planned.label,
            vec![step(
                "reset",
                false,
                "reset sent, its label not read back; the receivers stay on the old label".into(),
            )],
        );
    };
    let reset = step(
        "reset",
        true,
        format!("{} reset, reads {}", said(&planned.label), said(default)),
    );
    if default.eq_ignore_ascii_case(&planned.label) {
        // Its default already (Dante matches labels case aside): every
        // receiver hears it as before.
        return done(true, default, vec![reset]);
    }
    let stay = |why: String| {
        done(
            false,
            default,
            vec![
                reset.clone(),
                step(
                    "carry",
                    false,
                    format!(
                        "reset to {}; the receivers and scene rows stay on \u{201c}{}\u{201d}: {why}",
                        said(default),
                        planned.label
                    ),
                ),
            ],
        )
    };
    let tx = match tx {
        Ok(tx) => tx,
        Err(e) => return stay(format!("its TX labels not read after the reset: {e}")),
    };
    if let Some(t) = tx
        .iter()
        .find(|t| t.channel != planned.channel && t.label.eq_ignore_ascii_case(default))
    {
        return stay(format!(
            "{default:?} is the label of {} too: its receivers would hear that channel",
            on(&planned.device, t.channel, &t.label)
        ));
    }
    Reset::Carry(
        reset,
        api::ChannelPlan {
            reads: default.to_owned(),
            name: default.to_owned(),
            renamed: true,
            joining: Vec::new(),
            joining_scenes: Vec::new(),
            reset: false,
            ..planned.clone()
        },
    )
}

/// How many times a reset's TX labels are read before its rows are left.
const TX_TRIES: usize = 3;

/// The reset of `planned`'s channel through the change log (read back),
/// its TX labels read after it, then [`after_reset`].
fn reset_then_plan(
    changes: &Changes,
    dante: &Shared,
    user: &str,
    planned: &api::ChannelPlan,
) -> Reset {
    let target = dante
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .target(&planned.device);
    let req = api::Rename {
        device: planned.device.clone(),
        target: api::RenameTarget::Tx(planned.channel),
        name: None,
    };
    let crate::change::Sent {
        result: sent, back, ..
    } = changes.rename_to(dante, user, &req, target.clone());
    // Its TX labels after the reset, a few tries apart (one missed
    // answer must not leave the rows behind); none for a reset that changed
    // nothing: the scenes' switch lock is held meanwhile.
    let applied = back
        .as_deref()
        .is_some_and(|b| !b.trim().is_empty() && !b.trim().eq_ignore_ascii_case(&planned.label));
    let mut tx = Err("not listed".to_owned());
    if let (true, Some((ip, dev))) = (applied, &target) {
        for left in (0..TX_TRIES).rev() {
            tx = read_tx_at(*ip, dev);
            if tx.is_ok() || left == 0 {
                break;
            }
            std::thread::sleep(crate::scenes::SETTLE_EVERY);
        }
    }
    let next = after_reset(
        planned,
        &sent,
        back.as_deref(),
        tx.as_deref().map_err(Clone::clone),
    );
    match &next {
        Reset::Done(r) => warn!(%user, device = %planned.device, channel = planned.channel,
            ok = r.ok, now = %r.name, steps = ?r.steps, "carry: reset done, nothing carried"),
        Reset::Carry(_, p) => {
            info!(%user, device = %p.device, channel = p.channel, from = %p.label,
            to = %p.name, rows = p.subscriptions.len(), scenes = ?p.scenes, "carry: reset read back, carrying its rows")
        }
    }
    next
}

/// `POST /api/rename/channel/plan`: what the TX channel rename would
/// change, read live.
pub async fn plan_route(
    State(s): State<crate::Shared>,
    axum::Json(req): axum::Json<api::ChannelRename>,
) -> Result<axum::Json<api::RenameReply<api::ChannelPlan>>, StatusCode> {
    tokio::task::spawn_blocking(move || s.carry.plan_channel(&s.history, &s.dante, &req))
        .await
        .map(|r| axum::Json(api::RenameReply::from(r)))
        .map_err(|e| {
            tracing::error!(error = %e, "carry channel plan: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `POST /api/rename/channel`: runs the plan the operator confirmed.
pub async fn run_route(
    State(s): State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::ChannelPlan>,
) -> Result<axum::Json<api::RenameReply<api::RenameResult>>, StatusCode> {
    let (who, since) = (crate::user(&headers), Instant::now());
    tokio::task::spawn_blocking(move || {
        let asked = Asked { user: &who, since };
        s.carry
            .run_channel(&s.history, &s.scenes, &s.changes, &s.dante, asked, &req)
    })
    .await
    .map(|r| axum::Json(api::RenameReply::from(r)))
    .map_err(|e| {
        tracing::error!(error = %e, "carry channel run: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}
