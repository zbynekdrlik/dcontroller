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
//!   the user's "Rename and re-route", logged as `far:<sender>`.
//! - **A rename made outside** (Dante Controller, dtray's "Rename only"):
//!   `/api/devices` lists it as [`api::Renamed`] (the same device seen
//!   under a new name, `known::renamed`) and the page offers the re-route;
//!   `POST /api/reroute` runs it on the operator's confirm.
//!
//! Each plan and run reads the receivers live ([`crate::carry::live_receivers`]).
//! A run re-routes exactly the receivers confirmed: when the receivers on
//! the old name are not that list now, it is refused and nothing moves
//! ([`changed_since`]). Each re-subscription goes through the change
//! log's one path ([`Changes::apply`]: read back, logged with the user),
//! and the run is logged too.

use std::sync::Mutex;

use axum::extract::State;
use axum::http::StatusCode;
use dcontroller_api as api;
use dstack::device::valid_device_name;
use tracing::{info, warn};

use crate::change::Changes;
use crate::dante;
use crate::history::unix_now;

#[cfg(test)]
mod tests;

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
/// back): its RX channel, `repraciky-zbor 1 · RX 1`.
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
    /// Sets one subscription (read back, logged).
    fn subscribe(&mut self, change: &api::SubscriptionChange) -> api::ChangeResult;
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The receivers re-routed (read back at the new name).
    pub rerouted: Vec<String>,
    /// The receivers that were not, and why.
    pub failed: Vec<(String, String)>,
}

/// Why `old` to `new` is no rename to re-route, if it is not.
fn refusal(old: &str, new: &str) -> Option<String> {
    if !valid_device_name(new) {
        return Some(format!("not a Dante device name: {new:?}"));
    }
    if old.eq_ignore_ascii_case(new) {
        return Some(format!("{old} and {new} are one name"));
    }
    None
}

/// The receivers a rename of `old` to `new` would re-route, from `listed`
/// (read just now; an error: it could not be).
pub fn plan_of(
    listed: Result<Vec<api::Device>, String>,
    old: &str,
    new: &str,
) -> Result<Vec<String>, String> {
    if let Some(why) = refusal(old, new) {
        return Err(why);
    }
    Ok(subscribed_to(&listed?, old).iter().map(receiver).collect())
}

/// Re-routes exactly `planned` from `old` to `new` on `net`: refused,
/// nothing sent, when the receivers on `old` are not that list now; else
/// each one re-subscribed to its TX channel at `new`.
pub fn run_with(
    net: &mut impl Net,
    old: &str,
    new: &str,
    planned: &[String],
) -> Result<Outcome, String> {
    if let Some(why) = refusal(old, new) {
        return Err(why);
    }
    let listed = net.read()?;
    let live = subscribed_to(&listed, old);
    if let Some(why) = changed_since(old, planned, &live) {
        return Err(why);
    }
    let mut out = Outcome::default();
    for c in &live {
        let change = api::SubscriptionChange {
            rx_device: c.rx_device.clone(),
            rx_channel: c.rx_channel,
            source: Some(api::Source {
                channel: c.channel.clone(),
                device: new.to_owned(),
            }),
        };
        let r = net.subscribe(&change);
        if r.ok {
            out.rerouted.push(receiver(c));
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

/// The live network: the receivers read over ARC now, every write through
/// the change log by `user`.
struct Live<'a> {
    dante: &'a dante::Shared,
    changes: &'a Changes,
    user: &'a str,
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

impl Net for Live<'_> {
    fn read(&mut self) -> Result<Vec<api::Device>, String> {
        read_live(self.dante)
    }

    fn subscribe(&mut self, change: &api::SubscriptionChange) -> api::ChangeResult {
        self.changes.apply(self.dante, self.user, change)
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

    /// Re-routes exactly `planned` from `old` to `new` for `user`, logged;
    /// the receivers re-routed, or why nothing was.
    pub fn run(
        &self,
        dante: &dante::Shared,
        changes: &Changes,
        user: &str,
        req: &api::Reroute,
    ) -> Result<Outcome, String> {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let (old, new) = (req.old.trim(), req.new.trim());
        info!(%user, %old, %new, receivers = ?req.receivers, "reroute: asked");
        let mut net = Live {
            dante,
            changes,
            user,
        };
        let r = run_with(&mut net, old, new, &req.receivers);
        let mut due: Vec<String> = match &r {
            Ok(o) => subscribed_names(&o.rerouted),
            Err(_) => Vec::new(),
        };
        due.push(new.to_owned());
        dante::mark_all_due(dante, &due);
        let (ok, message) = summary(old, new, &r);
        if ok {
            info!(%user, %old, %new, %message, "reroute: done");
        } else {
            warn!(%user, %old, %new, %message, "reroute: not done");
        }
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
        r
    }
}

/// The receiving devices of receivers named as [`receiver`] names them
/// (a Dante device name has no space).
fn subscribed_names(receivers: &[String]) -> Vec<String> {
    let mut v: Vec<String> = receivers
        .iter()
        .filter_map(|r| r.split(' ').next().map(str::to_owned))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn reply<T>(r: Result<T, String>) -> api::RenameReply<T> {
    match r {
        Ok(v) => api::RenameReply {
            ok: true,
            message: String::new(),
            value: Some(v),
        },
        Err(message) => api::RenameReply {
            ok: false,
            message,
            value: None,
        },
    }
}

/// Why a far bridge host's request may not run: it comes through Access
/// (only the bridge on this box asks it), or names no configured sender.
fn far_refusal(s: &crate::Shared, user: &str, sender: &str) -> Option<String> {
    if user != "local" {
        return Some("only a far bridge on this box asks this".to_owned());
    }
    (!s.far.bridges.iter().any(|b| b.sender == sender))
        .then(|| format!("{sender} is not a configured far sender"))
}

/// `POST /api/far/plan`: a far bridge's host asks which receivers its
/// rename would re-route (#217).
pub async fn far_plan_route(
    State(s): State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::FarPlan>,
) -> Result<axum::Json<api::RenameReply<Vec<String>>>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || {
        if let Some(why) = far_refusal(&s, &who, &req.sender) {
            warn!(sender = %req.sender, %who, %why, "reroute: far plan refused");
            return reply(Err(why));
        }
        reply(s.reroute.plan(&s.dante, req.old.trim(), req.new.trim()))
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "far plan: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// `POST /api/far/reroute`: a far bridge renamed itself; its host asks to
/// re-route the receivers of its plan, logged as `far:<sender>` (#217).
pub async fn far_reroute_route(
    State(s): State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::FarReroute>,
) -> Result<axum::Json<api::RenameReply<Vec<String>>>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || {
        if let Some(why) = far_refusal(&s, &who, &req.sender) {
            warn!(sender = %req.sender, %who, %why, "reroute: far re-route refused");
            return reply(Err(why));
        }
        let ask = api::Reroute {
            old: req.old,
            new: req.new,
            receivers: req.receivers,
        };
        let user = format!("far:{}", req.sender);
        reply(
            s.reroute
                .run(&s.dante, &s.changes, &user, &ask)
                .map(|o| o.rerouted),
        )
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "far re-route: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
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
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::Reroute>,
) -> Result<axum::Json<api::RenameReply<Vec<String>>>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || {
        let listed = dante::snapshot(&s.dante).devices;
        let renamed = crate::known::renamed(&s.history, &listed);
        if !seen_renamed(&renamed, req.old.trim(), req.new.trim()) {
            let why = format!(
                "{} is not seen renamed to {} now: nothing re-routed",
                req.old.trim(),
                req.new.trim()
            );
            warn!(%who, old = %req.old, new = %req.new, %why, "reroute: refused");
            s.changes.log_made(&api::ChangeEntry {
                at: u64::try_from(unix_now()).unwrap_or(0),
                user: who,
                kind: "rename".to_owned(),
                what: "reroute".to_owned(),
                rx_device: req.new.trim().to_owned(),
                name_before: Some(req.old.trim().to_owned()),
                name_asked: Some(req.new.trim().to_owned()),
                name_after: Some(req.new.trim().to_owned()),
                ok: false,
                message: format!("refused: {why}"),
                ..api::ChangeEntry::default()
            });
            return reply(Err(why));
        }
        reply(
            s.reroute
                .run(&s.dante, &s.changes, &who, &req)
                .map(|o| o.rerouted),
        )
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "re-route: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}
