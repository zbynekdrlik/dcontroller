//! Tally lights' numbers (#246). A service whose status names `set_number`
//! (strih-tally) takes `SET-ID-OF <A-Z> <1-99>` as one text message on a
//! WebSocket to its own address: the light with that letter takes the
//! number and joins again showing `cam<n>`; a light that is not connected
//! takes it when it next joins; one a cambox drives refuses it.
//!
//! A set is one at a time (the services' save lock), checked against the
//! service's status read now, sent, read back from its status until the
//! number and the light agree (or [`READ_BACK`] passes), and logged as a
//! `tally` change: the light's camera before, asked and after. A refusal
//! is `ok: false` in words, never an HTTP error.

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use dcontroller_api::service as svc;
use serde_json::Value;
use tracing::{debug, info, warn};

use super::{Services, user_agent};

/// How long a set waits for the service to read back the number.
pub const READ_BACK: Duration = Duration::from_secs(15);
/// How often the status is read meanwhile.
const READ_AGAIN: Duration = Duration::from_millis(500);
/// How long the WebSocket's connect, handshake and send may each take.
pub const WS_WAIT: Duration = Duration::from_secs(5);
/// How long the close handshake is waited for once the command is out.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// The numbers a light takes.
pub const NUMBERS: std::ops::RangeInclusive<i64> = 1..=99;
/// A light's camera in the log when no light with its letter is connected.
const NOT_CONNECTED: &str = "not connected";

/// What a set asks, checked against the service's status read now: the
/// light as read (its letter upper case) and the number; `Err` the words
/// of a refusal.
pub fn check(status: &Value, letter: &str, number: i64) -> Result<(svc::TallyLight, u32), String> {
    if !svc::takes_tally(status) {
        return Err("it takes no tally numbers (its status names no set_number)".to_owned());
    }
    let Some(letter) = svc::tally_letter(letter) else {
        return Err(format!("letter {letter:?} is not one of A-Z"));
    };
    let n = u32::try_from(number)
        .ok()
        .filter(|_| NUMBERS.contains(&number))
        .ok_or_else(|| format!("number {number} is outside 1-99"))?;
    let lights = svc::tally_lights(status);
    let Some(light) = lights.iter().find(|l| l.letter == letter).cloned() else {
        let listed: Vec<&str> = lights.iter().map(|l| l.letter.as_str()).collect();
        return Err(format!(
            "it lists no light {letter} (its lights: {})",
            if listed.is_empty() {
                "none".to_owned()
            } else {
                listed.join(", ")
            }
        ));
    };
    if !light.settable() {
        return Err(format!(
            "light {letter} is driven by a cambox: it shows its cambox's camera"
        ));
    }
    Ok((light, n))
}

/// Whether a status read after the command shows it taken, and in words.
/// Taken once `wanted` holds the number and the light, when connected,
/// shows its camera. A light that was not connected takes it when it
/// joins, so the number is enough for it; one that was connected and is
/// not now is joining again: not yet.
pub fn judge(status: &Value, letter: &str, n: u32, was_connected: bool) -> (bool, String) {
    let want = svc::tally_camera(n);
    let light = svc::tally_lights(status)
        .into_iter()
        .find(|l| l.letter == letter);
    let wanted = light.as_ref().and_then(|l| l.wanted);
    if wanted != Some(n) {
        let reads = wanted.map_or_else(|| "none".to_owned(), svc::tally_camera);
        return (
            false,
            format!("{letter} wanted reads {reads}, asked {want}"),
        );
    }
    match light {
        Some(l) if l.connected => match l.camera {
            Some(c) if c.eq_ignore_ascii_case(&want) => {
                (true, format!("light {letter} shows {want}"))
            }
            c => (
                false,
                format!(
                    "light {letter} shows {}, asked {want}",
                    c.as_deref().unwrap_or("no camera")
                ),
            ),
        },
        _ if was_connected => (
            false,
            format!("light {letter} has not joined again, wanted {want}"),
        ),
        _ => (
            true,
            format!("light {letter} is {NOT_CONNECTED}: it takes {want} when it joins"),
        ),
    }
}

/// Sends `text` as one text message on a WebSocket to `ws://{id}/` (the
/// first of `addrs` that takes the connection), then closes it. `Ok` once
/// the message is out: the close is a courtesy, bounded by
/// [`CLOSE_WAIT`].
pub fn send_text(addrs: &[SocketAddr], id: &str, text: &str, wait: Duration) -> Result<(), String> {
    let mut why = format!("{id} resolves to no address");
    let mut stream = None;
    for a in addrs {
        match TcpStream::connect_timeout(a, wait) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => why = format!("connect {a}: {e}"),
        }
    }
    let stream = stream.ok_or(why)?;
    stream
        .set_read_timeout(Some(wait))
        .and_then(|()| stream.set_write_timeout(Some(wait)))
        .map_err(|e| format!("socket: {e}"))?;
    let uri: tungstenite::http::Uri = format!("ws://{id}/")
        .parse()
        .map_err(|e| format!("ws://{id}/ is no address: {e}"))?;
    let req = tungstenite::ClientRequestBuilder::new(uri).with_header("User-Agent", user_agent());
    let (mut ws, _) =
        tungstenite::client(req, stream).map_err(|e| format!("WebSocket not opened: {e}"))?;
    ws.send(tungstenite::Message::text(text))
        .map_err(|e| format!("WebSocket message not sent: {e}"))?;
    if let Err(e) = ws.get_mut().set_read_timeout(Some(CLOSE_WAIT)) {
        debug!(service = %id, error = %e, "tally: close wait not set");
    }
    match ws.close(None) {
        Ok(()) => {
            // Read until the service answers the close (or goes, or the
            // wait passes): never longer than CLOSE_WAIT past the last frame.
            let until = Instant::now() + CLOSE_WAIT;
            while Instant::now() < until && ws.read().is_ok() {}
        }
        Err(e) => debug!(service = %id, error = %e, "tally: close not sent (the command is out)"),
    }
    Ok(())
}

impl Services {
    /// `POST /api/services/{id}/tally`: sets the number a lettered light
    /// shows, reads it back and logs it (#246).
    pub fn set_tally(
        &self,
        id: &str,
        req: &svc::TallySet,
        user: &str,
        changes: &crate::change::Changes,
    ) -> svc::TallySetReply {
        self.set_tally_within(id, req, user, changes, READ_BACK)
    }

    /// [`Services::set_tally`], reading back for at most `wait`.
    pub(super) fn set_tally_within(
        &self,
        id: &str,
        req: &svc::TallySet,
        user: &str,
        changes: &crate::change::Changes,
        wait: Duration,
    ) -> svc::TallySetReply {
        let Some(id) = self.known(id) else {
            return svc::TallySetReply {
                message: format!("{id} is not a configured service"),
                ..svc::TallySetReply::default()
            };
        };
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        let now = self.status_now(&id);
        let app = now
            .as_ref()
            .ok()
            .map(svc::Service::name)
            .or_else(|| {
                self.snapshot(Instant::now())
                    .into_iter()
                    .find(|s| s.id == id)
                    .map(|s| s.name())
            })
            .unwrap_or_default();
        let letter = svc::tally_letter(&req.letter).unwrap_or_else(|| req.letter.trim().to_owned());
        let asked = u32::try_from(req.number)
            .ok()
            .filter(|_| NUMBERS.contains(&req.number))
            .map_or_else(|| req.number.to_string(), svc::tally_camera);
        let camera = |l: Option<&svc::TallyLight>| match l {
            Some(l) if l.connected => l.camera.clone().unwrap_or_else(|| "none".to_owned()),
            _ => NOT_CONNECTED.to_owned(),
        };
        let log = |out: &svc::TallySetReply, before: Option<String>, after: Option<String>| {
            changes.log_made(&api::ChangeEntry {
                at: u64::try_from(crate::history::unix_now()).unwrap_or(0),
                user: user.to_owned(),
                kind: "tally".to_owned(),
                what: letter.clone(),
                rx_device: id.clone(),
                rx_label: app.clone(),
                name_before: before,
                name_asked: Some(asked.clone()),
                name_after: after,
                ok: out.ok,
                message: out.message.clone(),
                ..api::ChangeEntry::default()
            });
        };
        let refused = |message: String, light: Option<svc::TallyLight>| svc::TallySetReply {
            message,
            light,
            ..svc::TallySetReply::default()
        };
        let status = match now {
            Ok(s) => s.status,
            Err(e) => {
                warn!(service = %id, letter = %letter, error = %e, "tally: not sent, status not read");
                let out = refused(format!("not sent: status not read: {e}"), None);
                log(&out, None, None);
                return out;
            }
        };
        let (light, n) = match check(&status, &req.letter, req.number) {
            Ok(x) => x,
            Err(why) => {
                warn!(service = %id, letter = %letter, number = req.number, why = %why, "tally: refused");
                let read = svc::tally_lights(&status)
                    .into_iter()
                    .find(|l| l.letter == letter);
                let before = read.as_ref().map(|l| camera(Some(l)));
                let out = refused(format!("refused: {why}"), read);
                log(&out, before, None);
                return out;
            }
        };
        let before = camera(Some(&light));
        let text = format!("SET-ID-OF {} {n}", light.letter);
        let sent = ureq::Resolver::resolve(&self.names, &id)
            .map_err(|e| format!("{id} not resolved: {e}"))
            .and_then(|addrs| send_text(&addrs, &id, &text, WS_WAIT));
        if let Err(e) = sent {
            self.names.forget(&id);
            warn!(service = %id, command = %text, error = %e, "tally: not sent");
            let out = refused(format!("not sent: {e}"), Some(light));
            log(&out, Some(before), None);
            return out;
        }
        info!(service = %id, command = %text, before = %before, "tally: sent");
        let until = Instant::now() + wait;
        let mut last = None;
        let (done, words) = loop {
            std::thread::sleep(READ_AGAIN.min(wait));
            let judged = match self.status_now(&id) {
                Ok(s) => {
                    let j = judge(&s.status, &light.letter, n, light.connected);
                    last = Some(s);
                    j
                }
                Err(e) => (false, format!("status not read: {e}")),
            };
            if judged.0 || Instant::now() >= until {
                break judged;
            }
        };
        let after = last.as_ref().and_then(|s| {
            s.tally_lights()
                .into_iter()
                .find(|l| l.letter == light.letter)
        });
        if let Some(s) = last {
            // The page reads the services again after the answer: the
            // newest read is there already.
            self.keep(&id, s);
        }
        let out = svc::TallySetReply {
            ok: done,
            sent: true,
            message: if done {
                format!("set and read back: {words}")
            } else {
                format!(
                    "sent, not read back within {} s: {words}",
                    wait.as_secs_f32()
                )
            },
            light: after.clone(),
        };
        if done {
            info!(service = %id, command = %text, read = %words, "tally: read back");
        } else {
            warn!(service = %id, command = %text, read = %words, "tally: not read back");
        }
        log(&out, Some(before), Some(camera(after.as_ref())));
        out
    }
}

#[cfg(test)]
mod tests;
