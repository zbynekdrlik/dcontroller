//! Switching one resend link on or off (#219): only on a user's confirmed
//! click, one at a time, logged in Changes. The receiver must answer its
//! resend state first (the log's "before"); the switch (`resend_switch`,
//! `d5 b9`) is answered with what it came to; a fresh state read follows
//! before anything shows the new state (a late copy of an earlier switch
//! could set the link back, dstack's doc). A refusal (`low_latency`,
//! `no_endpoint`, `too_many`, `not_saved`, `bad_request`) is an answer
//! with `ok: false`, never an HTTP error.

use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use dcontroller_api as dapi;
use dcontroller_api::resend as api;
use dstack::device::valid_device_name;
use dstack::info::client;
use dstack::info::resend_links::{Outcome, ResendState, Switched};
use tracing::{info, warn};

use super::{Latest, WAIT, automatic_links, listed};
use crate::change::Changes;
use crate::dante;
use crate::history::unix_now;

/// How long the switch waits for its answer (resent meanwhile: a switch
/// is idempotent).
pub const SWITCH_WAIT: Duration = Duration::from_secs(2);

/// One receiver's resend links, as a switch reads and writes them.
pub trait Link {
    /// The receiver's resend state now.
    fn read(&mut self) -> Result<ResendState, String>;
    /// Switches its link from the source on or off.
    fn switch(&mut self, on: bool) -> Result<Switched, String>;
}

/// What a switch did, for the answer and the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// The link before and after (read), `None` when not read.
    pub before: Option<bool>,
    pub after: Option<bool>,
    pub ok: bool,
    pub message: String,
    /// The state read after the switch, to show at once.
    pub read: Option<ResendState>,
    /// The device says its link was so already: nothing changed.
    pub unchanged: bool,
}

/// What an outcome says, and whether the link is as asked.
pub fn outcome(o: Outcome, on: bool) -> (bool, String) {
    let word = if on { "on" } else { "off" };
    match o {
        Outcome::Done => (true, format!("switched {word}")),
        Outcome::Unchanged => (true, format!("already {word}")),
        Outcome::LowLatency => (
            false,
            "refused: low_latency (a low-latency device never asks again)".to_owned(),
        ),
        Outcome::NoEndpoint => (
            false,
            "refused: no_endpoint (no resend endpoint asks on the device)".to_owned(),
        ),
        Outcome::TooMany => (
            false,
            // Up to dstack v0.6.312 the links on are kept, 8 at most; from
            // v0.6.313 those switched off, 64 at most.
            if on {
                "refused: too_many (8 links are on already)"
            } else {
                "refused: too_many (64 links are switched off already)"
            }
            .to_owned(),
        ),
        Outcome::BadRequest => (
            false,
            "refused: bad_request (the device did not take the names)".to_owned(),
        ),
        Outcome::NotSaved => (
            false,
            "refused: not_saved (the device could not save it, nothing changed)".to_owned(),
        ),
    }
}

/// Switches the link from `source` of the receiver behind `link` to `on`:
/// read, switch, read again. A receiver that does not answer its state
/// is not switched. An `automatic` receiver lists a source only while a
/// flow comes from it: else its answer says what the link was and is.
pub fn switch_with(link: &mut impl Link, source: &str, on: bool, automatic: bool) -> Done {
    let before = match link.read() {
        Ok(s) => listed(&s, source, automatic),
        Err(e) => {
            return Done {
                before: None,
                after: None,
                ok: false,
                message: format!(
                    "refused: the receiver does not answer its resend state ({e}): nothing switched"
                ),
                read: None,
                unchanged: false,
            };
        }
    };
    let sent = link.switch(on);
    // Read again whatever the switch answered: a switch that seemed to get
    // no answer may still have been taken.
    let read = link.read().ok();
    let read_back = read.as_ref().and_then(|s| listed(s, source, automatic));
    let before = before.or(match &sent {
        Ok(sw) if sw.outcome == Outcome::Done => Some(!on),
        Ok(sw) if sw.outcome == Outcome::Unchanged => Some(on),
        _ => None,
    });
    let unchanged = matches!(&sent, Ok(sw) if sw.outcome == Outcome::Unchanged);
    let on_off = |b: bool| if b { "on" } else { "off" };
    let (ok, message, after) = match sent {
        Err(e) => (false, format!("no answer to the switch ({e})"), read_back),
        Ok(sw) => {
            let (taken, words) = outcome(sw.outcome, on);
            // The fresh read; without one, what the switch's own answer
            // read back.
            let after = read_back.unwrap_or(sw.linked);
            if automatic && sw.outcome == Outcome::Unchanged && on && !after {
                // Not among the links switched off, and listed off all the
                // same: a slot with counts left of another source.
                (
                    false,
                    "refused: no dstack source (it serves no resends)".to_owned(),
                    Some(after),
                )
            } else if taken && after != on {
                (
                    false,
                    format!("{words}, but it reads back {}", on_off(after)),
                    Some(after),
                )
            } else {
                (taken, words, Some(after))
            }
        }
    };
    Done {
        before,
        after,
        ok,
        message,
        read,
        unchanged,
    }
}

/// The live receiver: its address and id from discovery, asked from the
/// Dante leg.
struct Live<'a> {
    sock: &'a std::net::UdpSocket,
    ip: Ipv4Addr,
    id: [u8; 8],
    receiver: &'a str,
    source: &'a str,
}

impl Link for Live<'_> {
    fn read(&mut self) -> Result<ResendState, String> {
        client::resend_state(self.sock, self.ip, self.id, WAIT).map_err(|e| e.to_string())
    }

    fn switch(&mut self, on: bool) -> Result<Switched, String> {
        client::resend_switch(
            self.sock,
            self.ip,
            Some(self.id),
            self.receiver,
            self.source,
            on,
            SWITCH_WAIT,
        )
        .map_err(|e| e.to_string())
    }
}

/// A switch's words in the log: what it came to, and why it was asked
/// when it was part of another confirmed change (a re-route, #217).
pub fn logged(message: &str, because: &str) -> String {
    if because.is_empty() {
        message.to_owned()
    } else {
        format!("{message} ({because})")
    }
}

/// Which switches go to Changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Log {
    /// Every one: a user asked for it.
    Every,
    /// Not one that found the link as asked: it only asked how it is.
    Changed,
}

/// The switches, one at a time.
#[derive(Debug, Default)]
pub struct Switcher {
    lock: Mutex<()>,
}

impl Switcher {
    /// Runs one confirmed switch by `user` and logs it; the fresh read goes
    /// to `latest`, so `/api/links` shows the new state at once.
    pub fn switch(
        &self,
        dante: &dante::Shared,
        latest: &Latest,
        changes: &Changes,
        user: &str,
        req: &api::ResendSwitch,
    ) -> api::ResendReply {
        self.switch_for(dante, latest, changes, user, req, "")
    }

    /// [`Switcher::switch`] as part of another confirmed change (a
    /// re-route, #217): its log line says `because` after its words.
    pub fn switch_for(
        &self,
        dante: &dante::Shared,
        latest: &Latest,
        changes: &Changes,
        user: &str,
        req: &api::ResendSwitch,
        because: &str,
    ) -> api::ResendReply {
        let done = self.logged(dante, latest, changes, user, req, because, Log::Every);
        if done.ok {
            dapi::SceneReply {
                ok: true,
                message: done.message,
                value: done.after,
            }
        } else {
            Err(done.message).into()
        }
    }

    /// Switches the link on as part of another confirmed change (a
    /// re-route) and logs it only when it was off, or was not switched.
    pub fn clear_off(
        &self,
        dante: &dante::Shared,
        latest: &Latest,
        changes: &Changes,
        user: &str,
        (receiver, source): (&str, &str),
        because: &str,
    ) -> Done {
        let req = api::ResendSwitch {
            receiver: receiver.to_owned(),
            source: source.to_owned(),
            on: true,
        };
        self.logged(dante, latest, changes, user, &req, because, Log::Changed)
    }

    #[allow(clippy::too_many_arguments)]
    fn logged(
        &self,
        dante: &dante::Shared,
        latest: &Latest,
        changes: &Changes,
        user: &str,
        req: &api::ResendSwitch,
        because: &str,
        log: Log,
    ) -> Done {
        let _one = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let (receiver, source) = (req.receiver.trim(), req.source.trim());
        info!(%user, %receiver, %source, on = req.on, %because, "resend: switch asked");
        // The receiver as discovery names it (the log, the kept read).
        let (mut done, receiver, automatic) = self.run(dante, receiver, source, req.on);
        let receiver = receiver.as_str();
        let named = |b: Option<bool>| b.map(|on| if on { "on" } else { "off" }.to_owned());
        if done.ok {
            info!(%user, %receiver, %source, on = req.on, message = %done.message, "resend: switched");
        } else {
            warn!(%user, %receiver, %source, on = req.on, message = %done.message, "resend: not switched");
        }
        let entry = dapi::ChangeEntry {
            at: u64::try_from(unix_now()).unwrap_or(0),
            user: user.to_owned(),
            kind: "resend".to_owned(),
            what: "link".to_owned(),
            rx_device: receiver.to_owned(),
            rx_label: source.to_owned(),
            name_before: named(done.before),
            name_asked: named(Some(req.on)),
            name_after: named(done.after),
            ok: done.ok,
            message: logged(&done.message, because),
            ..dapi::ChangeEntry::default()
        };
        if log == Log::Every || !done.unchanged {
            changes.log_made(&entry);
        }
        if let Some(s) = done.read.take() {
            // The newest read: shown at once (and its change logged).
            super::keep(latest, receiver, s, automatic, Instant::now());
        }
        done
    }

    /// The switch, the receiver as discovery names it, and whether its
    /// links are automatic.
    fn run(
        &self,
        dante: &dante::Shared,
        receiver: &str,
        source: &str,
        on: bool,
    ) -> (Done, String, bool) {
        let refused = |message: String| {
            (
                Done {
                    before: None,
                    after: None,
                    ok: false,
                    message,
                    read: None,
                    unchanged: false,
                },
                receiver.to_owned(),
                false,
            )
        };
        for name in [receiver, source] {
            if !valid_device_name(name) {
                return refused(format!("refused: not a Dante device name: {name:?}"));
            }
        }
        let target =
            dante::State::target(&dante.read().unwrap_or_else(|e| e.into_inner()), receiver);
        let Some((ip, dev)) = target else {
            return refused(format!(
                "refused: {receiver} is not listed (or discovery does not run)"
            ));
        };
        let Some(id) = dev.device_id else {
            return refused(format!("refused: {receiver} has no device id read yet"));
        };
        let sock = match client::unicast_socket(ip) {
            Ok(s) => s,
            Err(e) => return refused(format!("refused: no socket on {ip}: {e}")),
        };
        let mut live = Live {
            sock: &sock,
            ip: *dev.arc.ip(),
            id,
            receiver: &dev.name,
            source,
        };
        let automatic = automatic_links(&dev);
        (
            switch_with(&mut live, source, on, automatic),
            dev.name.clone(),
            automatic,
        )
    }
}

/// `POST /api/resend`: one confirmed switch (#219).
pub async fn switch_route(
    State(s): State<crate::Shared>,
    headers: HeaderMap,
    axum::Json(req): axum::Json<api::ResendSwitch>,
) -> Result<axum::Json<api::ResendReply>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || {
        s.resend_switch
            .switch(&s.dante, &s.resend, &s.changes, &who, &req)
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "resend switch: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}
