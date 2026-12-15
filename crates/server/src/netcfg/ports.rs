//! A Dante device's port mode, set from the Map panel (#268, dstack
//! v0.6.294 / dstack issue 607): Dante Controller's Switch Configuration,
//! redundant (the secondary a network of its own) or switched (the
//! secondary one more port of the primary's network). All protocol work is
//! dstack's (`info::client::set_port_mode`: it reads the device first,
//! refuses another device at the address or a mode word it does not know,
//! writes once and confirms the configured mode by reading back); this is
//! the confirmed, logged action around it, as [`super::set_with`] is for
//! the addressing.
//!
//! The new mode runs after the device's reboot: the existing reboot
//! ([`super::reboot_with`]) applies a pending port mode, and its return
//! ([`super::back_with`]) waits for the mode to run.

use dcontroller_api::netcfg as napi;
use dstack::info::client::PortMode;
use tracing::{info, warn};

use super::{Done, Live, NetCfg, NetDevice, listed_name, log, mode_of, mode_view, net_words};
use crate::change::Changes;
use crate::dante;

#[cfg(test)]
mod tests;

/// `ports switched`: what a set asks, in the log's words.
pub fn asked_words(mode: PortMode) -> String {
    format!("ports {}", mode_view(mode).word())
}

/// Sets the port mode `mode` on the device behind `dev`: its network info
/// read fresh (the log's before, its primary MAC), refused with nothing
/// sent when it does not answer, lists one interface (no choice) or its
/// mode does not read; no write when it is configured so already; else
/// dstack's `set_port_mode` and the device read back.
pub fn set_with(dev: &mut impl NetDevice, mode: PortMode) -> Done {
    let asked = asked_words(mode);
    let refused = |why: &str, read| Done {
        asked: Some(asked.clone()),
        ..Done::refused(format!("refused: {why}: nothing sent"), read)
    };
    let before = match dev.read() {
        Ok(n) => n,
        Err(e) => {
            return refused(
                &format!("the device does not answer its network info ({e})"),
                None,
            );
        }
    };
    let Some(mac) = before.list.first().map(|p| p.mac) else {
        return refused("the device lists no interface", Some(before));
    };
    if before.list.len() < 2 {
        return refused("the device has one interface, no port mode", Some(before));
    }
    let Some(now) = before.modes else {
        return refused("the device's port mode does not read", Some(before));
    };
    if now.configured == mode {
        let words = net_words(&before);
        return Done {
            ok: true,
            message: format!("{asked}: configured so already, nothing sent"),
            before: Some(words.clone()),
            asked: Some(asked),
            after: Some(words),
            read: Some(before),
        };
    }
    let sent = dev.set_mode(mac, mode);
    // Read again whatever the set answered: a write not confirmed may
    // still show later, and the log's after is what the device says now.
    let read = dev.read().ok();
    let (ok, message) = match &sent {
        Ok(m) if m.reboot_needed() => (
            true,
            format!("set: {asked}; it takes effect at the device's reboot"),
        ),
        Ok(_) => (true, format!("set: {asked}; the device runs it already")),
        Err(e) => (false, e.clone()),
    };
    Done {
        ok,
        message,
        before: Some(net_words(&before)),
        asked: Some(asked),
        after: read.as_ref().map(net_words),
        read,
    }
}

impl NetCfg {
    /// One confirmed port-mode set by `user`, logged; the device is read
    /// again soon so `/api/devices` shows it.
    pub fn set_ports(
        &self,
        dante: &dante::Shared,
        changes: &Changes,
        user: &str,
        req: &napi::SetPortMode,
    ) -> napi::PortsReply {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let device = listed_name(dante, req.device.trim());
        let mode = mode_of(req.mode);
        info!(%user, %device, mode = req.mode.word(), "addressing: port mode asked");
        let done = if self.rebooting(&device) {
            Done {
                asked: Some(asked_words(mode)),
                ..Done::refused(
                    format!(
                        "refused: {device} is rebooting (its return is followed): nothing sent"
                    ),
                    None,
                )
            }
        } else {
            set_with(
                &mut Live {
                    dante,
                    name: &device,
                },
                mode,
            )
        };
        if done.ok {
            info!(%user, %device, message = %done.message, after = ?done.after, "addressing: port mode set");
        } else {
            warn!(%user, %device, message = %done.message, after = ?done.after, "addressing: port mode not set");
        }
        log(changes, user, "ports", &device, "", &done);
        dante::mark_all_due(dante, std::slice::from_ref(&device));
        api_reply(done)
    }
}

/// The answer: the modes read last, when the device offers them.
fn api_reply(d: Done) -> napi::PortsReply {
    dcontroller_api::SceneReply {
        ok: d.ok,
        message: d.message,
        value: d
            .read
            .as_ref()
            .and_then(super::Net::offered)
            .map(super::modes_view),
    }
}

/// `POST /api/ports`: one confirmed port-mode set (#268).
pub async fn route(
    axum::extract::State(s): axum::extract::State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<napi::SetPortMode>,
) -> Result<axum::Json<napi::PortsReply>, axum::http::StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || s.netcfg.set_ports(&s.dante, &s.changes, &who, &req))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "port mode: task failed");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        })
}
