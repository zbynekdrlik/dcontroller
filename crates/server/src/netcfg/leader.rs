//! A Dante device's "preferred leader" setting, set from the Map panel
//! (#334, dstack v0.6.330 / dstack issue 668): a device that has it on
//! leads the network's clock before one that has not. All protocol work is
//! dstack's (`info::client::set_preferred_leader`: it refuses another
//! device at the address and one without the setting, writes once and reads
//! the setting back); this is the confirmed, logged action around it, as
//! [`super::ports`] is for the port mode.
//!
//! It runs at once, with no reboot, and the network may take another
//! leader for it: every receiver is then silent for some seconds.

use dcontroller_api::netcfg as napi;
use dstack::info::client::{self as info_client, ClockStatus};
use tracing::{info, warn};

use super::{Done, Live, NetCfg, READ_WAIT, SET_WAIT, info_words, listed_name, log};
use crate::change::Changes;
use crate::dante;

#[cfg(test)]
mod tests;

/// A device whose clock status is read and whose setting is written.
pub trait ClockDevice {
    /// Its clock status now, at the address discovery lists for it.
    fn clock(&mut self) -> Result<ClockStatus, String>;
    /// dstack's `set_preferred_leader` to the device whose clock id is
    /// `clock`: the status read back, or what came back instead in words.
    fn set_leader(&mut self, clock: [u8; 6], on: bool) -> Result<ClockStatus, String>;
}

impl ClockDevice for Live<'_> {
    fn clock(&mut self) -> Result<ClockStatus, String> {
        let (our, d) = self.target()?;
        info_client::clock_status(our, *d.arc.ip(), d.device_id, READ_WAIT)
            .map_err(|e| e.to_string())
    }

    fn set_leader(&mut self, clock: [u8; 6], on: bool) -> Result<ClockStatus, String> {
        let (our, d) = self
            .target()
            .map_err(|e| format!("refused: {e}: nothing sent"))?;
        info_client::set_preferred_leader(our, *d.arc.ip(), clock, on, SET_WAIT)
            .map_err(|e| info_words(&e))
    }
}

/// `preferred leader on`: what a set asks, in the log's words.
pub fn asked_words(on: bool) -> String {
    format!("preferred leader {}", if on { "on" } else { "off" })
}

/// A clock status in the log's words: the setting, the role, the
/// grandmaster's clock id.
fn words(c: &ClockStatus) -> String {
    let v = dante::clock_view(c);
    let set = v
        .preferred
        .map_or_else(|| "no preferred leader setting".to_owned(), asked_words);
    let role = if v.leader { "leads" } else { "follows" };
    format!("{set}, {role}, grandmaster {}", v.grandmaster_id)
}

/// Sets the setting of the device behind `dev` to `on`: its clock status
/// read fresh, refused with nothing sent when it does not answer or has no
/// such setting; no write when it is set so already; else dstack's write
/// and the status read back. Also what the setting is now, when it reads.
pub fn set_with(dev: &mut impl ClockDevice, on: bool) -> (Done, Option<bool>) {
    let asked = asked_words(on);
    let done = |ok, message, before: Option<&ClockStatus>, after: Option<&ClockStatus>| {
        let d = Done {
            ok,
            message,
            before: before.map(words),
            asked: Some(asked.clone()),
            after: after.map(words),
            read: None,
        };
        (d, after.or(before).and_then(|c| c.preferred_leader))
    };
    let before = match dev.clock() {
        Ok(c) => c,
        Err(e) => {
            let why =
                format!("refused: the device does not answer its clock status ({e}): nothing sent");
            return done(false, why, None, None);
        }
    };
    match before.preferred_leader {
        None => {
            let why = "refused: the device has no preferred leader setting: nothing sent";
            return done(false, why.to_owned(), Some(&before), None);
        }
        Some(now) if now == on => {
            let why = format!("{asked}: set so already, nothing sent");
            return done(true, why, Some(&before), Some(&before));
        }
        Some(_) => {}
    }
    match dev.set_leader(before.device, on) {
        Ok(after) => done(true, format!("set: {asked}"), Some(&before), Some(&after)),
        // A write not confirmed may still show later: the log's after is
        // what the device says now.
        Err(e) => {
            let after = dev.clock().ok();
            done(false, e, Some(&before), after.as_ref())
        }
    }
}

impl NetCfg {
    /// One confirmed set of the preferred leader by `user`, logged; the
    /// device is read again soon so `/api/devices` shows it.
    pub fn set_leader(
        &self,
        dante: &dante::Shared,
        changes: &Changes,
        user: &str,
        req: &napi::SetLeader,
    ) -> napi::LeaderReply {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let device = listed_name(dante, req.device.trim());
        info!(%user, %device, on = req.on, "clock: preferred leader asked");
        let (done, value) = if self.rebooting(&device) {
            let why =
                format!("refused: {device} is rebooting (its return is followed): nothing sent");
            let refused = Done {
                asked: Some(asked_words(req.on)),
                ..Done::refused(why, None)
            };
            (refused, None)
        } else {
            let name = &device;
            set_with(&mut Live { dante, name }, req.on)
        };
        if done.ok {
            info!(%user, %device, message = %done.message, before = ?done.before, after = ?done.after, "clock: preferred leader set");
        } else {
            warn!(%user, %device, message = %done.message, before = ?done.before, after = ?done.after, "clock: preferred leader not set");
        }
        log(changes, user, "leader", &device, "", &done);
        dante::mark_all_due(dante, std::slice::from_ref(&device));
        dcontroller_api::SceneReply {
            ok: done.ok,
            message: done.message,
            value,
        }
    }
}

/// `POST /api/leader`: one confirmed set of the preferred leader (#334).
pub async fn route(
    axum::extract::State(s): axum::extract::State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<napi::SetLeader>,
) -> Result<axum::Json<napi::LeaderReply>, axum::http::StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || s.netcfg.set_leader(&s.dante, &s.changes, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "preferred leader: task failed");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        })
}
