//! Tally lights' numbers (#246). A service whose status names `set_number`
//! (strih-tally) takes `SET-ID-OF <A-Z> <1-99>` as one text message on a
//! WebSocket to its own address: the light with that letter takes the
//! number and joins again showing `cam<n>`; a light that is not connected
//! takes it when it next joins; one a cambox drives refuses it.
//!
//! A set is one at a time (the services' tally lock, never a config
//! save's), checked against the service's status read now and the drivers
//! last seen per letter (a cambox's light switched off is still a
//! cambox's), sent, read back from its status until the number and the
//! light agree (or [`READ_BACK`] passes), and logged as a `tally` change:
//! the light's camera before, asked and after. A refusal is `ok: false` in
//! words, never an HTTP error.

use std::collections::BTreeMap;
use std::io::{Read, Write};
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
/// How long the WebSocket may take in all: connect, then handshake, send
/// and close together (one deadline, so a slow peer cannot hold a set).
pub const WS_WAIT: Duration = Duration::from_secs(5);
/// The numbers a light takes.
pub const NUMBERS: std::ops::RangeInclusive<i64> = 1..=99;
/// A light's camera in the log when no light with its letter is connected.
const NOT_CONNECTED: &str = "not connected";
/// The most of a letter that is not one said anywhere (the log, the
/// answer, the journal), as `history.rs` bounds `USAGE_TEXT`.
pub const LETTER_TEXT: usize = 8;

/// A letter as asked, safe to say: its first [`LETTER_TEXT`] characters,
/// control characters and quotes escaped, `…` when it was longer.
pub fn said(letter: &str) -> String {
    let cut: String = letter.chars().take(LETTER_TEXT).collect();
    let more = letter.chars().nth(LETTER_TEXT).is_some();
    format!("{}{}", cut.escape_debug(), if more { "…" } else { "" })
}

/// What a set asks, checked against the service's status read now and the
/// drivers `seen` last per letter: the light as read (its letter upper
/// case) and the number; `Err` the words of a refusal.
pub fn check(
    status: &Value,
    seen: &BTreeMap<String, String>,
    letter: &str,
    number: i64,
) -> Result<(svc::TallyLight, u32), String> {
    if !svc::takes_tally(status) {
        return Err("it takes no tally numbers (its status names no set_number)".to_owned());
    }
    let Some(letter) = svc::tally_letter(letter) else {
        return Err(format!("letter \"{}\" is not one of A-Z", said(letter)));
    };
    let n = u32::try_from(number)
        .ok()
        .filter(|_| NUMBERS.contains(&number))
        .ok_or_else(|| format!("number {number} is outside 1-99"))?;
    let lights = svc::tally_lights_with(status, seen);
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
        let is = if light.remembered {
            "was last seen driven"
        } else {
            "is driven"
        };
        return Err(format!(
            "light {letter} {is} by a cambox: it shows its cambox's camera"
        ));
    }
    Ok((light, n))
}

/// What a status read after the command says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judged {
    /// The light shows the number's camera.
    Shown(String),
    /// No light with the letter is connected (none was when it was sent):
    /// the number is stored as wanted; the light takes it when it joins.
    Stored(String),
    /// Not taken (yet): what was read.
    Not(String),
}

impl Judged {
    /// Whether the service took it, shown or stored.
    pub fn taken(&self) -> bool {
        !matches!(self, Judged::Not(_))
    }

    /// The answer's words: what it was, never "set" for a number only
    /// stored.
    pub fn message(&self, wait: Duration) -> String {
        match self {
            Judged::Shown(w) => format!("set and read back: {w}"),
            Judged::Stored(w) => format!("stored as wanted: {w}"),
            Judged::Not(w) => format!("sent, not read back within {} s: {w}", wait.as_secs_f32()),
        }
    }
}

/// Whether a status read after the command shows it taken, and in words.
/// Shown once `wanted` holds the number and the connected light shows its
/// camera. A light that was not connected takes it when it joins: the
/// number in `wanted` is all there is to read (stored, never "set"); one
/// that was connected and is not now is joining again: not yet.
pub fn judge(status: &Value, letter: &str, n: u32, was_connected: bool) -> Judged {
    let want = svc::tally_camera(n);
    let light = svc::tally_lights(status)
        .into_iter()
        .find(|l| l.letter == letter);
    let wanted = light.as_ref().and_then(|l| l.wanted);
    if wanted != Some(n) {
        let reads = wanted.map_or_else(|| "none".to_owned(), svc::tally_camera);
        return Judged::Not(format!("{letter} wanted reads {reads}, asked {want}"));
    }
    match light {
        Some(l) if l.connected => match l.camera {
            Some(c) if c.eq_ignore_ascii_case(&want) => {
                Judged::Shown(format!("light {letter} shows {want}"))
            }
            c => Judged::Not(format!(
                "light {letter} shows {}, asked {want}",
                c.as_deref().unwrap_or("no camera")
            )),
        },
        _ if was_connected => Judged::Not(format!(
            "light {letter} has not joined again, wanted {want}"
        )),
        _ => Judged::Stored(format!("light {letter} takes {want} when it joins")),
    }
}

/// A stream that gives up at its deadline: each read or write waits at
/// most the time left, so a peer that trickles a byte at a time cannot
/// stretch the exchange past it.
struct Deadline {
    stream: TcpStream,
    until: Instant,
}

impl Deadline {
    /// The time left, or `TimedOut` once it is spent.
    fn left(&self) -> std::io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left < Duration::from_millis(1) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the WebSocket's time is spent",
            ));
        }
        Ok(left)
    }
}

impl Read for Deadline {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.left()?;
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

impl Write for Deadline {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let left = self.left()?;
        self.stream.set_write_timeout(Some(left))?;
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// Sends `text` as one text message on a WebSocket to `ws://{id}/` (the
/// first of `addrs` that takes the connection within `wait`), then closes
/// it the WebSocket way: the close frame, then reading (and dropping)
/// whatever the service sends until its close. strih-tally sends its state
/// to a new client before it reads and closes a client its send fails on,
/// so a sender gone at once lost its command (12.12.2026). The handshake,
/// the message and the close share one deadline, `wait` from the
/// connection. `Ok` once the message is out.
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
    let stream = Deadline {
        stream: stream.ok_or(why)?,
        until: Instant::now() + wait,
    };
    let uri: tungstenite::http::Uri = format!("ws://{id}/")
        .parse()
        .map_err(|e| format!("ws://{id}/ is no address: {e}"))?;
    let req = tungstenite::ClientRequestBuilder::new(uri).with_header("User-Agent", user_agent());
    let (mut ws, _) = tungstenite::client(req, stream).map_err(|e| handshake(&e, wait))?;
    ws.send(tungstenite::Message::text(text))
        .map_err(|e| format!("WebSocket message not sent: {e}"))?;
    // The command is out: the close frame goes, then what the service
    // sends is read until its close (or the deadline: the command stays
    // out either way, the status read judges it).
    if let Err(e) = ws.close(None) {
        debug!(service = %id, error = %e, "tally: close not sent (the command is out)");
        return Ok(());
    }
    loop {
        match ws.read() {
            Ok(_) => {}
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => break,
            Err(e) => {
                debug!(service = %id, error = %e, "tally: the service's close not read (the command is out)");
                break;
            }
        }
    }
    Ok(())
}

/// A failed handshake in words: a socket that timed out (tungstenite says
/// `Interrupted` for a blocking socket's read timeout) says so with the
/// wait, never "interrupted handshake (WouldBlock)".
fn handshake<R: tungstenite::handshake::HandshakeRole>(
    e: &tungstenite::HandshakeError<R>,
    wait: Duration,
) -> String {
    let timed_out = |k: std::io::ErrorKind| {
        matches!(
            k,
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        )
    };
    match e {
        tungstenite::HandshakeError::Interrupted(_) => format!(
            "the WebSocket handshake timed out after {} s",
            wait.as_secs_f32()
        ),
        tungstenite::HandshakeError::Failure(tungstenite::Error::Io(io))
            if timed_out(io.kind()) =>
        {
            format!(
                "the WebSocket handshake timed out after {} s",
                wait.as_secs_f32()
            )
        }
        tungstenite::HandshakeError::Failure(e) => format!("WebSocket not opened: {e}"),
    }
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
        let _one = self.tallying.lock().unwrap_or_else(|e| e.into_inner());
        let started = Instant::now();
        let now = self.status_now(&id);
        if let Ok(s) = &now {
            // The drivers it names now join the memory before the check.
            self.keep(&id, started, s.clone());
        }
        let seen = self.drivers_of(&id);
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
        // A letter that is no letter is said cut and escaped, in the log,
        // the answer and the journal alike.
        let letter = svc::tally_letter(&req.letter).unwrap_or_else(|| said(req.letter.trim()));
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
        let (light, n) = match check(&status, &seen, &req.letter, req.number) {
            Ok(x) => x,
            Err(why) => {
                warn!(service = %id, letter = %letter, number = req.number, why = %why, "tally: refused");
                let read = svc::tally_lights_with(&status, &seen)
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
        let judged = loop {
            std::thread::sleep(READ_AGAIN.min(wait));
            let started = Instant::now();
            let judged = match self.status_now(&id) {
                Ok(s) => {
                    let j = judge(&s.status, &light.letter, n, light.connected);
                    last = Some((started, s));
                    j
                }
                Err(e) => Judged::Not(format!("status not read: {e}")),
            };
            if judged.taken() || Instant::now() >= until {
                break judged;
            }
        };
        if let Some((started, s)) = &last {
            // The page reads the services again after the answer: the
            // newest read is there already.
            self.keep(&id, *started, s.clone());
        }
        let seen = self.drivers_of(&id);
        let after = last.as_ref().and_then(|(_, s)| {
            svc::tally_lights_with(&s.status, &seen)
                .into_iter()
                .find(|l| l.letter == light.letter)
        });
        let out = svc::TallySetReply {
            ok: judged.taken(),
            sent: true,
            message: judged.message(wait),
            light: after.clone(),
        };
        match &judged {
            Judged::Shown(w) => {
                info!(service = %id, command = %text, read = %w, "tally: read back")
            }
            Judged::Stored(w) => {
                info!(service = %id, command = %text, read = %w, "tally: stored as wanted")
            }
            Judged::Not(w) => {
                warn!(service = %id, command = %text, read = %w, "tally: not read back")
            }
        }
        // Nothing read back at all: nothing to say of after.
        let after_words = last.as_ref().map(|_| camera(after.as_ref()));
        log(&out, Some(before), after_words);
        out
    }
}

#[cfg(test)]
mod tests;
