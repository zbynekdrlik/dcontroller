//! Switching a rig service on or off (#260 step 3,
//! `docs/rig-service-contract.md` §3, §5): `POST
//! /api/services/{id}/state` {state} → the status read now (it must say
//! its state, and not `switchable: false`) → `PUT /api/state` on the
//! service with the bearer token of its `[[services]]` entry → the status
//! read back (the 202's body, else asked again, also when no answer came:
//! the state it holds then says whether it switched) → a `service` change in
//! Changes (who, machine, service, state before, asked, read back). One
//! switch at a time. A refusal (400, 409 `{"error"}`) reaches the page in
//! the service's own words as `ok: false`, never as an HTTP error the
//! browser would log. The token is read from its file at each switch and
//! goes only into the request's `Authorization` header: never logged,
//! never in an answer.

use std::path::Path;

use super::*;

/// How long a switch's `PUT` waits: a service answers after the change
/// (contract §3), and a program that starts takes its time, OBS with its
/// broadcast up to a minute (#449). With the status read before and after
/// it stays under the 100 s after which the tunnel in front of the page
/// gives up.
pub const STATE_WAIT: Duration = Duration::from_secs(85);
/// The longest token accepted.
pub const MAX_TOKEN_LEN: usize = 256;

/// A bearer token from a `token_file`. Its `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// The value, for the `Authorization` header only.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

/// The token in `path`: one line of at most [`MAX_TOKEN_LEN`] printable
/// characters, no space, in a file others may not read (`root:mcontrol
/// 0640`). An error names the file, never its content.
pub fn load_token(path: &Path) -> Result<Token, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("token file {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o007 != 0 {
            return Err(format!(
                "token file {} may be read by others (keep it root:mcontrol 0640)",
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("token file {}: {e}", path.display()))?;
    let token = text.trim();
    if token.is_empty()
        || token.len() > MAX_TOKEN_LEN
        || !token.chars().all(|c| c.is_ascii_graphic())
    {
        return Err(format!(
            "token file {} holds no token (one line of 1 to {MAX_TOKEN_LEN} printable characters)",
            path.display()
        ));
    }
    Ok(Token(token.to_owned()))
}

/// What the switch's answer says, from how the `PUT` went, the state asked
/// and the one read back.
pub fn done_words(went: &str, asked: &str, back: Option<&str>) -> (bool, String) {
    match back {
        Some(b) if b == asked => (true, format!("switched {asked}, read back {b}")),
        Some(b) => (false, format!("{went}; read back {b}, not {asked}")),
        None => (false, format!("{went}; its state not read back")),
    }
}

/// A switch that runs: what is being switched, and since when.
#[derive(Debug)]
pub(super) struct Running {
    /// The service with its machine, and the state asked.
    what: (String, String),
    since: Instant,
}

/// Ends the switch that runs, however it ends.
struct Turn<'a>(&'a Services);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.switching.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Whether `e` ([`crate::noanswer::words`]) says that nobody took the
/// connection, so nothing went out.
fn never_went(e: &str) -> bool {
    [ureq::ErrorKind::ConnectionFailed, ureq::ErrorKind::Dns]
        .iter()
        .any(|k| e.starts_with(&k.to_string()))
}

impl Services {
    /// The one switch that may run now: a second one is told what runs, and
    /// never sent later than its page thinks (#449: pressed again after a
    /// reload, or on another phone).
    fn turn(&self, id: &str, asked: &str) -> Result<Turn<'_>, String> {
        let (app, machine) = self.called(id);
        let name = match (app.as_str(), machine.as_str()) {
            ("", _) => id.to_owned(),
            (a, "") => a.to_owned(),
            (a, m) => format!("{a} on {m}"),
        };
        let mut running = self.switching.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = &*running {
            return Err(format!(
                "{} is being switched {}, for {} s",
                r.what.0,
                r.what.1,
                r.since.elapsed().as_secs()
            ));
        }
        *running = Some(Running {
            what: (name, asked.to_owned()),
            since: Instant::now(),
        });
        Ok(Turn(self))
    }

    /// The app of `id` and its machine as last read; empty when not known.
    fn called(&self, id: &str) -> (String, String) {
        let last = self
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|s| s.service.id == id)
            .map(|s| s.service.clone());
        last.map_or_else(Default::default, |s| {
            (s.app.clone().unwrap_or_default(), self.machine_of(&s))
        })
    }

    /// Whether a switch runs.
    #[cfg(test)]
    pub(crate) fn switches(&self) -> bool {
        self.switching.lock().unwrap().is_some()
    }

    /// The machine `s` runs on, as its status says, else as the machine
    /// service that lists it says; empty when neither says.
    pub(super) fn machine_of(&self, s: &svc::Service) -> String {
        if let Some(m) = &s.machine {
            return m.name.clone();
        }
        let Some(by) = s.listed_by.as_deref() else {
            return String::new();
        };
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|x| x.service.id.eq_ignore_ascii_case(by))
            .and_then(|x| x.service.machine.as_ref().map(|m| m.name.clone()))
            .unwrap_or_default()
    }

    /// `id`'s token file, if its slot has one.
    fn token_of(&self, id: &str) -> Option<std::path::PathBuf> {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|s| s.service.id == id)
            .and_then(|s| s.token.clone())
    }

    /// `POST /api/services/{id}/state`: switches `id` to `req.state`, reads
    /// it back and logs the change (module doc).
    pub fn set_state(
        &self,
        id: &str,
        req: &svc::StateSet,
        user: &str,
        changes: &crate::change::Changes,
    ) -> svc::StateReply {
        let Some(id) = self.known(id) else {
            return svc::StateReply {
                message: format!("{id} is not a service read here"),
                ..svc::StateReply::default()
            };
        };
        let asked = req.state.as_str();
        if !matches!(asked, "on" | "off") {
            return svc::StateReply {
                message: format!("a state is on or off, not {asked:?}"),
                ..svc::StateReply::default()
            };
        }
        let turn = self.turn(&id, asked);
        let started = Instant::now();
        let read = match &turn {
            Ok(_) => self
                .status_now(&id)
                .map_err(|e| format!("its status not read: {e}")),
            Err(runs) => Err(runs.clone()),
        };
        let (out, before, app, machine) = match read {
            Err(e) => {
                let (app, machine) = self.called(&id);
                let out = svc::StateReply {
                    message: format!("not sent: {e}"),
                    ..svc::StateReply::default()
                };
                (out, None, app, machine)
            }
            Ok(now) => {
                let (app, machine) = (now.name(), self.machine_of(&now));
                let before = now.state.clone();
                self.keep(&id, started, now.clone());
                (self.switch(&id, &now, asked), before, app, machine)
            }
        };
        changes.log_made(&api::ChangeEntry {
            at: u64::try_from(crate::history::unix_now()).unwrap_or(0),
            user: user.to_owned(),
            kind: "service".to_owned(),
            what: "state".to_owned(),
            rx_device: id.clone(),
            rx_label: if machine.is_empty() {
                app
            } else {
                format!("{app} · {machine}")
            },
            name_before: before,
            name_asked: Some(asked.to_owned()),
            // What it holds after the try: read back, or read again after a
            // refusal (none when nothing was read).
            name_after: out.state.clone(),
            ok: out.ok,
            message: out.message.clone(),
            ..api::ChangeEntry::default()
        });
        out
    }

    /// The `PUT` got no answer (`e`): it may have reached the service all the
    /// same, so what it holds now says whether it switched.
    fn unanswered(&self, id: &str, asked: &str, e: &str) -> svc::StateReply {
        let started = Instant::now();
        let state = match self.status_now(id) {
            Ok(s) => {
                let st = s.state.clone();
                self.keep(id, started, s);
                st
            }
            Err(again) => {
                warn!(service = %id, error = %again, "service: not read again after a switch without an answer");
                None
            }
        };
        warn!(service = %id, asked = %asked, back = ?state, error = %e, "service: no answer to a switch");
        let went = format!("no answer: {e}");
        let (ok, mut message) = done_words(&went, asked, state.as_deref());
        if ok {
            message = format!("{message}; {went}");
        }
        svc::StateReply {
            ok,
            sent: ok,
            message,
            state,
        }
    }

    /// The switch itself, `now` being its status read just before: refused
    /// unsent when it takes none, the `PUT`, and the read-back.
    fn switch(&self, id: &str, now: &svc::Service, asked: &str) -> svc::StateReply {
        let unsent = |message: String| svc::StateReply {
            message,
            state: now.state.clone(),
            ..svc::StateReply::default()
        };
        if !now.switchable() {
            let why = if now.state.is_none() {
                "its status says no state (an older service: always on)"
            } else {
                "its status says switchable: false"
            };
            info!(service = %id, why = %why, "service: no switch sent");
            return unsent(format!("not sent: {why}"));
        }
        let token = match self.token_of(id).map(|f| load_token(&f)).transpose() {
            Ok(t) => t,
            Err(e) => {
                warn!(service = %id, error = %e, "service: no switch sent");
                return unsent(format!("not sent: {e}"));
            }
        };
        let bearer = token.map(|t| format!("Bearer {}", t.expose()));
        let headers: Vec<(&str, &str)> = bearer
            .as_deref()
            .map(|b| ("Authorization", b))
            .into_iter()
            .collect();
        let body = serde_json::json!({ "state": asked }).to_string();
        info!(service = %id, from = ?now.state, asked = %asked, token = bearer.is_some(), "service: switching");
        let put = send(
            &self.agent,
            "PUT",
            &format!("http://{id}/api/state"),
            STATE_WAIT,
            &headers,
            Some(&body),
        );
        let answer = match put {
            Err(e) if never_went(&e) => {
                warn!(service = %id, error = %e, "service: switch not sent");
                return unsent(format!("not sent: {e}"));
            }
            Err(e) => return self.unanswered(id, asked, &e),
            Ok(a) => a,
        };
        // What is read from here on is newer than what the reader read while
        // the switch ran.
        let started = Instant::now();
        if !(200..300).contains(&answer.code) {
            let why = refusal(&answer);
            warn!(service = %id, asked = %asked, why = %why, "service: switch refused");
            // What it holds now, read again; none when that read fails
            // (the state before is no read-back).
            let state = match self.status_now(id) {
                Ok(s) => {
                    let st = s.state.clone();
                    self.keep(id, started, s);
                    st
                }
                Err(e) => {
                    warn!(service = %id, error = %e, "service: not read again after a refused switch");
                    None
                }
            };
            return svc::StateReply {
                message: format!("refused by the service: {why}"),
                state,
                ..svc::StateReply::default()
            };
        }
        // The 202's body is the status read back; else (no status, or one
        // that says no state) it is asked again.
        let back = parse(id, &answer.body)
            .ok()
            .filter(|s| s.state.is_some())
            .map_or_else(|| self.status_now(id), Ok);
        let state = match back {
            Ok(s) => {
                let st = s.state.clone();
                self.keep(id, started, s);
                st
            }
            Err(e) => {
                warn!(service = %id, error = %e, "service: switched, not read back");
                None
            }
        };
        let (ok, message) = done_words("sent", asked, state.as_deref());
        if ok {
            info!(service = %id, state = %asked, "service: switched and read back");
        } else {
            warn!(service = %id, asked = %asked, back = ?state, "service: switched, read back otherwise");
        }
        svc::StateReply {
            ok,
            sent: true,
            message,
            state,
        }
    }
}

#[cfg(test)]
mod tests;
