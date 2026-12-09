//! Re-routing the receivers of a renamed device (#217, owner ruling
//! 8.12.2026: never an automatic re-route, only on a user's
//! confirmation). Dante routes by name: a receiver subscribed to
//! `L@old` keeps that subscription when `old` is renamed and has no
//! source until a controller re-subscribes it to `L@new`.
//!
//! Two ways in, one run:
//!
//! - **A far bridge renamed from its sender** (dtray's Rename… dialog,
//!   dstack v0.6.268): the bridge renames itself and asks its host, the
//!   `dcontroller far-bridge` process ([`crate::far::host`]), which asks
//!   this server: `POST /api/far/plan` lists the receivers on the old
//!   name (dtray shows them), `POST /api/far/reroute` re-routes them after
//!   the user's "Rename and re-route", logged as `far:<sender>`, within
//!   [`FAR_RUN_LIMIT`] (the bridge waits no longer).
//! - **A rename made outside** (Dante Controller, dtray's "Rename only"):
//!   `/api/devices` lists it as [`api::Renamed`] (the same device seen
//!   under a new name, `known::renames`) and the page offers the re-route;
//!   `POST /api/reroute` runs it on the operator's confirm.
//!
//! Each plan and run reads the receivers live ([`crate::carry::live_receivers`]).
//! A run re-routes exactly the receivers confirmed: when the receivers on
//! the old name are not that list now, it is refused and nothing moves
//! ([`changed_since`]). Each re-subscription goes through the change
//! log's one path ([`Changes::apply_expecting`]: sent only while the
//! channel still names the old device, read back, logged with the user),
//! and the run is logged too.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use dcontroller_api as api;
use dstack::device::valid_device_name;
use tracing::{info, warn};

use crate::change::Changes;
use crate::dante;
use crate::history::unix_now;

pub mod links;
#[cfg(test)]
mod tests;

/// How long a far bridge's re-route may run on the server: under the
/// host's own wait for the answer (`far::host::ASK_WAIT`), so nothing is
/// re-routed after the bridge told its sender it got no answer.
pub const FAR_RUN_LIMIT: Duration = Duration::from_secs(12);

/// The RX channels of `listed` subscribed to `old` (case aside), each with
/// its TX channel (it stays) and its state.
pub fn subscribed_to(listed: &[api::Device], old: &str) -> Vec<api::Carried> {
    listed
        .iter()
        .flat_map(|d| {
            d.channels.iter().flat_map(|c| &c.rx).filter_map(|r| {
                r.source
                    .as_ref()
                    .filter(|s| s.device.eq_ignore_ascii_case(old))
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

/// A receiver as a plan names it (dtray shows it; the run is given it
/// back): its RX channel, `stage-rx 1 · In 1`.
pub fn receiver(c: &api::Carried) -> String {
    api::chan::on(&c.rx_device, c.rx_channel, &c.rx_label)
}

/// Why the receivers on `old` now (`live`) are not the ones confirmed
/// (`planned`); `None` when they are the same list.
pub fn changed_since(old: &str, planned: &[String], live: &[api::Carried]) -> Option<String> {
    let mut now: Vec<String> = live.iter().map(receiver).collect();
    let mut asked = planned.to_vec();
    now.sort();
    asked.sort();
    (now != asked).then(|| {
        format!(
            "the receivers on {old} changed since the plan ({} now, {} planned): nothing re-routed",
            now.len(),
            asked.len()
        )
    })
}

/// The live network a plan and a run read and write.
pub trait Net {
    /// Every listed device, its receivers read just now; an error when one
    /// did not answer (who is on the old name cannot be told).
    fn read(&mut self) -> Result<Vec<api::Device>, String>;
    /// Sets one subscription, sent only while the channel's source is still
    /// `expect` (read back, logged).
    fn subscribe(
        &mut self,
        change: &api::SubscriptionChange,
        expect: &api::Source,
    ) -> api::ChangeResult;
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The receivers re-routed (read back at the new name).
    pub rerouted: Vec<String>,
    /// The receivers that were not, and why.
    pub failed: Vec<(String, String)>,
    /// The receiving devices a subscription was asked of, sent or refused
    /// before sending (read again).
    pub touched: Vec<String>,
    /// The receiving devices with a channel re-routed (their resend links
    /// follow, [`links`]).
    pub moved: Vec<String>,
}

/// What `old` to `new` is: no rename to re-route (`Err`), one in letter
/// case only (`Ok(false)`: a name resolves case aside, nobody lost a
/// source), or a rename (`Ok(true)`).
fn renames_to(old: &str, new: &str) -> Result<bool, String> {
    if !valid_device_name(new) {
        return Err(format!("not a Dante device name: {new:?}"));
    }
    Ok(!old.eq_ignore_ascii_case(new))
}

/// The receivers a rename of `old` to `new` would re-route, from `listed`
/// (read just now; an error: it could not be).
pub fn plan_of(
    listed: Result<Vec<api::Device>, String>,
    old: &str,
    new: &str,
) -> Result<Vec<String>, String> {
    if !renames_to(old, new)? {
        return Ok(Vec::new());
    }
    Ok(subscribed_to(&listed?, old).iter().map(receiver).collect())
}

/// Re-routes exactly `planned` from `old` to `new` on `net`: refused,
/// nothing sent, when the receivers on `old` are not that list now; else
/// each one re-subscribed to its TX channel at `new`. Once `expired` says
/// so (the far bridge's wait), the rest is not asked: named in `failed`,
/// or the run is an error when no receiver was asked yet.
pub fn run_with(
    net: &mut impl Net,
    old: &str,
    new: &str,
    planned: &[String],
    expired: impl Fn() -> bool,
) -> Result<Outcome, String> {
    if !renames_to(old, new)? {
        return Ok(Outcome::default());
    }
    let listed = net.read()?;
    let live = subscribed_to(&listed, old);
    if let Some(why) = changed_since(old, planned, &live) {
        return Err(why);
    }
    let mut out = Outcome::default();
    for (i, c) in live.iter().enumerate() {
        if expired() {
            let late = crate::change::NOT_IN_TIME;
            if out.touched.is_empty() {
                return Err(format!(
                    "{late} before the first receiver; nothing re-routed (re-route them on the page)"
                ));
            }
            out.failed
                .extend(live[i..].iter().map(|c| (receiver(c), late.to_owned())));
            break;
        }
        let change = api::SubscriptionChange {
            rx_device: c.rx_device.clone(),
            rx_channel: c.rx_channel,
            source: Some(api::Source {
                channel: c.channel.clone(),
                device: new.to_owned(),
            }),
        };
        let was = api::Source {
            channel: c.channel.clone(),
            device: old.to_owned(),
        };
        let r = net.subscribe(&change, &was);
        if !out.touched.contains(&c.rx_device) {
            out.touched.push(c.rx_device.clone());
        }
        if r.ok {
            out.rerouted.push(receiver(c));
            if !out.moved.contains(&c.rx_device) {
                out.moved.push(c.rx_device.clone());
            }
        } else {
            out.failed.push((receiver(c), r.message));
        }
    }
    Ok(out)
}

/// The run's words for the changes log.
pub fn summary(old: &str, new: &str, r: &Result<Outcome, String>) -> (bool, String) {
    match r {
        Err(why) => (false, format!("refused: {why}")),
        Ok(o) if o.failed.is_empty() => (
            true,
            format!(
                "re-routed {} receiver(s) from {old} to {new}",
                o.rerouted.len()
            ),
        ),
        Ok(o) => (
            false,
            format!(
                "re-routed {} of {} receiver(s) from {old} to {new}; not: {}",
                o.rerouted.len(),
                o.rerouted.len() + o.failed.len(),
                o.failed
                    .iter()
                    .map(|(r, why)| format!("{r} ({why})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
    }
}

/// Every listed device, its receivers read over ARC now; an error when
/// discovery is off or a receiver did not answer.
fn read_live(dante: &dante::Shared) -> Result<Vec<api::Device>, String> {
    if !dante::snapshot(dante).enabled {
        return Err("Dante discovery is off: the receivers cannot be read".to_owned());
    }
    let (devices, unread) = crate::carry::live_receivers(dante);
    if !unread.is_empty() {
        return Err(format!(
            "not read just now: {}; ask again",
            unread.join(", ")
        ));
    }
    Ok(devices.devices)
}

/// The live network: the receivers read over ARC now, every write through
/// the change log by `user`.
struct Live<'a> {
    dante: &'a dante::Shared,
    changes: &'a Changes,
    user: &'a str,
    /// Nothing is sent past it (the far bridge's wait), even after waiting
    /// for the change path's lock.
    deadline: Option<Instant>,
}

impl Net for Live<'_> {
    fn read(&mut self) -> Result<Vec<api::Device>, String> {
        read_live(self.dante)
    }

    fn subscribe(
        &mut self,
        change: &api::SubscriptionChange,
        expect: &api::Source,
    ) -> api::ChangeResult {
        self.changes
            .apply_expecting(self.dante, self.user, change, expect, self.deadline)
    }
}

/// Re-routes, one at a time.
#[derive(Debug, Default)]
pub struct Reroute {
    lock: Mutex<()>,
}

impl Reroute {
    /// The receivers a rename of `old` to `new` would re-route, read live.
    pub fn plan(&self, dante: &dante::Shared, old: &str, new: &str) -> Result<Vec<String>, String> {
        let p = plan_of(read_live(dante), old, new);
        match &p {
            Ok(r) => info!(%old, %new, receivers = ?r, "reroute: planned"),
            Err(why) => warn!(%old, %new, %why, "reroute: plan refused"),
        }
        p
    }

    /// Re-routes exactly `req.receivers` from `req.old` to `req.new` for
    /// `user`, logged, sending nothing past `deadline`; the receivers
    /// re-routed, or why nothing was.
    pub fn run(
        &self,
        dante: &dante::Shared,
        store: &crate::history::Store,
        changes: &Changes,
        user: &str,
        req: &api::Reroute,
        deadline: Option<Instant>,
    ) -> Result<Outcome, String> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let (old, new) = (req.old.trim(), req.new.trim());
        info!(%user, %old, %new, receivers = ?req.receivers, "reroute: asked");
        let mut net = Live {
            dante,
            changes,
            user,
            deadline,
        };
        let expired = || deadline.is_some_and(|d| Instant::now() >= d);
        let r = run_with(&mut net, old, new, &req.receivers, expired);
        let scenes = scenes_after(store, old, new, &r);
        let mut due: Vec<String> = match &r {
            Ok(o) => o.touched.clone(),
            Err(_) => Vec::new(),
        };
        due.push(new.to_owned());
        dante::mark_all_due(dante, &due);
        let (ok, mut message) = summary(old, new, &r);
        if let Some(moved) = scenes.filter(|m| !m.is_empty()) {
            message.push_str(&format!("; scenes moved: {}", moved.join(", ")));
        }
        if ok {
            info!(%user, %old, %new, %message, "reroute: done");
        } else {
            warn!(%user, %old, %new, %message, "reroute: not done");
        }
        log(changes, user, old, new, ok, message);
        r
    }
}

/// After a confirmed re-route that ran (#217, decided 9.12.2026: a scene
/// is routing), the saved scenes' rows naming `old` move to `new`; the
/// scenes moved, `None` when nothing moves (refused, every receiver
/// failed, or a case-only rename). The place and the history moved already when the rename was
/// seen (`known::follows`).
pub fn scenes_after(
    store: &crate::history::Store,
    old: &str,
    new: &str,
    r: &Result<Outcome, String>,
) -> Option<Vec<String>> {
    // A run that ran: not refused, and not one where every receiver
    // failed (nothing moved to the new name; a run with none to move,
    // dtray's "Rename and re-route" of a bridge nobody listens to, did).
    let ran = r
        .as_ref()
        .is_ok_and(|o| o.failed.is_empty() || !o.rerouted.is_empty());
    if !ran || old.eq_ignore_ascii_case(new) {
        return None;
    }
    match store.move_scene_names(old, new) {
        Ok(moved) => Some(moved),
        Err(e) => {
            warn!(%old, %new, error = %e, "reroute: the scenes did not move to the new name");
            None
        }
    }
}

/// The re-route's entry in the changes log.
fn log(changes: &Changes, user: &str, old: &str, new: &str, ok: bool, message: String) {
    changes.log_made(&api::ChangeEntry {
        at: u64::try_from(unix_now()).unwrap_or(0),
        user: user.to_owned(),
        kind: "rename".to_owned(),
        what: "reroute".to_owned(),
        rx_device: new.to_owned(),
        name_before: Some(old.to_owned()),
        name_asked: Some(new.to_owned()),
        name_after: Some(new.to_owned()),
        ok,
        message,
        ..api::ChangeEntry::default()
    });
}

/// Whether a request comes from this box itself: no Access user, and none
/// of the headers cloudflared adds to whatever it forwards (a service
/// token or a bypass policy has no user either).
pub fn from_box(headers: &HeaderMap) -> bool {
    [
        "cf-access-authenticated-user-email",
        "cf-ray",
        "cf-connecting-ip",
    ]
    .iter()
    .all(|h| !headers.contains_key(*h))
}

/// Why a far bridge host's request may not run: it does not come from the
/// box (only the bridge on this box asks it), or names no configured
/// sender.
fn far_refusal(s: &crate::Shared, headers: &HeaderMap, sender: &str) -> Option<String> {
    if !from_box(headers) {
        return Some("only a far bridge on this box asks this".to_owned());
    }
    (!s.far.bridges.iter().any(|b| b.sender == sender))
        .then(|| format!("{sender} is not a configured far sender"))
}

/// `POST /api/far/plan`: a far bridge's host asks which receivers its
/// rename would re-route (#217).
pub async fn far_plan_route(
    State(s): State<crate::Shared>,
    headers: HeaderMap,
    axum::Json(req): axum::Json<api::FarPlan>,
) -> Result<axum::Json<api::RenameReply<Vec<String>>>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        if let Some(why) = far_refusal(&s, &headers, &req.sender) {
            warn!(sender = %req.sender, %why, "reroute: far plan refused");
            return Err(why).into();
        }
        s.reroute
            .plan(&s.dante, req.old.trim(), req.new.trim())
            .into()
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "far plan: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// `POST /api/far/reroute`: a far bridge renamed itself; its host asks to
/// re-route the receivers of its plan, logged as `far:<sender>`, within
/// [`FAR_RUN_LIMIT`] (#217).
pub async fn far_reroute_route(
    State(s): State<crate::Shared>,
    headers: HeaderMap,
    axum::Json(req): axum::Json<api::FarReroute>,
) -> Result<axum::Json<api::RenameReply<Vec<String>>>, StatusCode> {
    let deadline = Instant::now() + FAR_RUN_LIMIT;
    tokio::task::spawn_blocking(move || {
        if let Some(why) = far_refusal(&s, &headers, &req.sender) {
            warn!(sender = %req.sender, %why, "reroute: far re-route refused");
            return Err(why).into();
        }
        let ask = api::Reroute {
            old: req.old,
            new: req.new,
            receivers: req.receivers,
        };
        let user = format!("far:{}", req.sender);
        let r = s.reroute.run(
            &s.dante,
            &s.history,
            &s.changes,
            &user,
            &ask,
            Some(deadline),
        );
        // The receivers' resend links follow (#217), after the answer: the
        // bridge waits only for the re-route.
        if let Some(moved) = links::due(&r) {
            let (s, moved) = (s.clone(), moved.to_vec());
            let (old, new) = (ask.old.trim().to_owned(), ask.new.trim().to_owned());
            let spawned = std::thread::Builder::new()
                .name("reroute-links".into())
                .spawn(move || links::after(&s, &user, &old, &new, &moved));
            if let Err(e) = spawned {
                warn!(sender = %req.sender, error = %e, "reroute: the resend links cannot be moved");
            }
        }
        far_reply(&ask.old, &ask.new, r)
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "far re-route: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// A far re-route's reply for the bridge's host (dstack issue 577): a
/// refusal (`ok: false`, the host's `HostError::Refused`: refused, or none
/// of the planned re-routed), or the receivers re-routed with, when not
/// all of them, why (`message`, the host's `Rerouted::reason`).
pub fn far_reply(
    old: &str,
    new: &str,
    r: Result<Outcome, String>,
) -> api::RenameReply<Vec<String>> {
    match r {
        Err(why) => Err(why).into(),
        // Reached and re-routed none of the planned (each tried): refused
        // with why (dstack's NOT_REROUTED).
        Ok(o) if o.rerouted.is_empty() && !o.failed.is_empty() => {
            Err(summary(old, new, &Ok(o)).1).into()
        }
        Ok(o) => {
            let why = if o.failed.is_empty() {
                String::new()
            } else {
                summary(old, new, &Ok(o.clone())).1
            };
            api::RenameReply {
                ok: true,
                message: why,
                value: Some(o.rerouted),
            }
        }
    }
}

/// Whether the server sees `old` renamed to `new` now (`renamed`, as
/// `/api/devices` lists it).
pub fn seen_renamed(renamed: &[api::Renamed], old: &str, new: &str) -> bool {
    renamed
        .iter()
        .any(|r| r.old.eq_ignore_ascii_case(old) && r.new.eq_ignore_ascii_case(new))
}

/// `POST /api/reroute`: the operator confirmed re-routing the receivers of
/// a device renamed outside dcontroller (#217); refused unless the server
/// still sees that rename.
pub async fn reroute_route(
    State(s): State<crate::Shared>,
    headers: HeaderMap,
    axum::Json(req): axum::Json<api::Reroute>,
) -> Result<axum::Json<api::RenameReply<Vec<String>>>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || {
        let (old, new) = (req.old.trim(), req.new.trim());
        let listed = dante::snapshot(&s.dante).devices;
        let renamed = crate::known::renamed(&s.history, &listed);
        if !seen_renamed(&renamed, old, new) {
            let why = format!("{old} is not seen renamed to {new} now: nothing re-routed");
            warn!(%who, %old, %new, %why, "reroute: refused");
            log(&s.changes, &who, old, new, false, format!("refused: {why}"));
            return Err(why).into();
        }
        let r = s
            .reroute
            .run(&s.dante, &s.history, &s.changes, &who, &req, None);
        // The receivers' resend links follow (#217) before the answer, so
        // the page's next read shows them on the new name; the answer says
        // what they came to.
        let moves = links::due(&r)
            .map(|m| links::after(&s, &who, old, new, m))
            .unwrap_or_default();
        match r {
            Ok(o) => api::RenameReply {
                ok: true,
                message: links::summary(&moves, new).unwrap_or_default(),
                value: Some(o.rerouted),
            },
            Err(why) => Err(why).into(),
        }
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "re-route: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}
