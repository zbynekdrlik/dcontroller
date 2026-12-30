//! A rig service's settings (#197): the form read from its config, schema
//! and picker lists, and a save: sent with the ETag it was read with, read
//! back and logged with the fields before, asked for and after.

use super::*;

/// How often a save that may wait only so long looks for its turn.
const TURN_EVERY: Duration = Duration::from_millis(20);

/// A service's settings as read now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Settings {
    Read {
        config: Value,
        etag: Option<String>,
        schema: Value,
    },
    /// It serves none (#202); how it said so.
    None(String),
    /// Not read; why.
    Unread(String),
}

/// Who asks, in a service's log (`x-client`).
const CLIENT: &str = "dcontroller";
/// Who asks in [`Services::save_live`].
const LIVE_CLIENT: &str = "dcontroller-page";

impl Services {
    /// `GET /api/services/{id}/config`: the config with its ETag, the
    /// schema and the picker lists, read from the service now.
    pub fn form(&self, id: &str) -> svc::ServiceForm {
        let Some(id) = self.known(id) else {
            return svc::ServiceForm {
                message: format!("{id} is not a configured service"),
                ..svc::ServiceForm::default()
            };
        };
        let read = self.settings(&id);
        if let Settings::None(message) = read {
            return svc::ServiceForm {
                message,
                none: true,
                ..svc::ServiceForm::default()
            };
        }
        let sources = json_of("picker lists", self.get(&id, "/api/sources", SOURCES_WAIT));
        let (sources, sources_errors) = match sources {
            Ok((v, _)) => {
                let errors = v
                    .get("errors")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(svc::text).collect())
                    .unwrap_or_default();
                (v, errors)
            }
            Err(e) => (Value::Null, vec![e]),
        };
        let form = svc::ServiceForm {
            sources,
            sources_errors,
            ..svc::ServiceForm::default()
        };
        match read {
            Settings::Read {
                config,
                etag,
                schema,
            } => svc::ServiceForm {
                ok: true,
                config,
                etag,
                schema,
                ..form
            },
            Settings::None(message) | Settings::Unread(message) => {
                svc::ServiceForm { message, ..form }
            }
        }
    }

    /// `id`'s config and schema read now, without the picker lists: the
    /// form's and the scenes' read (#252). One that does not answer the
    /// first ask is not asked the second.
    pub(crate) fn settings(&self, id: &str) -> Settings {
        let config = self.get(id, "/api/config", CONFIG_WAIT);
        if let Err(e) = &config {
            self.says_no_settings(id, false);
            let why = format!("config not read: {e}");
            warn!(service = %id, %why, "service: settings not read");
            return Settings::Unread(why);
        }
        let schema = self.get(id, "/api/schema", CONFIG_WAIT);
        // Neither is there (#202): the service serves no settings, which
        // the contract allows; said once in the log, no error on the page.
        if let (Some(c), Some(s)) = (absent(&config), absent(&schema)) {
            let message = format!("serves no settings: config {c}; schema {s}");
            if self.says_no_settings(id, true) {
                info!(service = %id, why = %message, "service: serves no settings");
            }
            return Settings::None(message);
        }
        self.says_no_settings(id, false);
        match (json_of("config", config), json_of("schema", schema)) {
            (Ok((config, etag)), Ok((schema, _))) => Settings::Read {
                config,
                etag,
                schema,
            },
            (c, s) => {
                let why: Vec<String> = [c.err(), s.err()].into_iter().flatten().collect();
                let why = why.join("; ");
                warn!(service = %id, %why, "service: settings not read");
                Settings::Unread(why)
            }
        }
    }

    /// `id`'s config alone as it is now, with its ETag: for a reader that
    /// asks again and again and says a failure itself (#457).
    pub(crate) fn config_now(&self, id: &str) -> Result<(Value, Option<String>), String> {
        json_of("config", self.get(id, "/api/config", CONFIG_WAIT))
    }

    /// `id`'s config and its schema as they are now, as [`Self::config_now`].
    pub(crate) fn settings_now(&self, id: &str) -> Result<(Value, Value), String> {
        let (config, _) = self.config_now(id)?;
        let (schema, _) = json_of("schema", self.get(id, "/api/schema", CONFIG_WAIT))?;
        Ok((config, schema))
    }

    /// Whether `id` serving no settings (`none`) is news for the log: true
    /// the first time it serves none; a read that finds settings (or an
    /// error) forgets it, so a later absence is said again.
    pub(super) fn says_no_settings(&self, id: &str, none: bool) -> bool {
        let mut said = self.no_settings.lock().unwrap_or_else(|e| e.into_inner());
        if none {
            said.insert(id.to_owned())
        } else {
            said.remove(id);
            false
        }
    }

    /// `PUT /api/services/{id}/config`: sends the whole config with
    /// `If-Match`, reads it back and logs the change (who, the fields
    /// before, asked for and after, the result).
    pub fn save(
        &self,
        id: &str,
        req: &svc::ServiceSave,
        user: &str,
        changes: &crate::change::Changes,
    ) -> svc::ServiceSaved {
        self.save_as(id, req, user, changes, None, CLIENT)
    }

    /// [`Services::save`] of the one field that a program takes while it
    /// broadcasts (`x-live`, the contract's §1): a person pressed it on the
    /// page, and it goes under the name streamer takes for a person's. No
    /// other save may have that name: under it streamer takes everything.
    pub(crate) fn save_live(
        &self,
        id: &str,
        req: &svc::ServiceSave,
        user: &str,
        changes: &crate::change::Changes,
    ) -> svc::ServiceSaved {
        self.save_as(id, req, user, changes, None, LIVE_CLIENT)
    }

    /// [`Services::save`], given up unsent when a save of `id` still runs at
    /// `by` (a scene switch's, #252: its request ends at a known time).
    pub(crate) fn save_by(
        &self,
        id: &str,
        req: &svc::ServiceSave,
        user: &str,
        changes: &crate::change::Changes,
        by: Option<Instant>,
    ) -> svc::ServiceSaved {
        self.save_as(id, req, user, changes, by, CLIENT)
    }

    fn save_as(
        &self,
        id: &str,
        req: &svc::ServiceSave,
        user: &str,
        changes: &crate::change::Changes,
        by: Option<Instant>,
        client: &str,
    ) -> svc::ServiceSaved {
        let Some(id) = self.known(id) else {
            return svc::ServiceSaved {
                message: format!("{id} is not a configured service"),
                ..svc::ServiceSaved::default()
            };
        };
        let lock = self.save_lock(&id);
        let Some(_one) = save_turn(&lock, by) else {
            warn!(service = %id, %user, "service: save not sent, another one of it still runs");
            return svc::ServiceSaved {
                message: "not sent: another save of this service still runs".to_owned(),
                ..svc::ServiceSaved::default()
            };
        };
        let app = self
            .snapshot(Instant::now())
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| s.name())
            .unwrap_or_default();
        let (out, before) = self.send_save(&id, req, client);
        let asked = before
            .as_ref()
            .map(|b| svc::diff(b, &req.config))
            .unwrap_or_default();
        let after_of = |c: &svc::Changed| {
            svc::get(&out.config, &c.keys).map_or_else(|| "none".to_owned(), svc::text)
        };
        let list = |f: &dyn Fn(&svc::Changed) -> String| {
            (!asked.is_empty()).then(|| {
                asked
                    .iter()
                    .map(|c| format!("{}: {}", c.path, f(c)))
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
        };
        changes.log_made(&api::ChangeEntry {
            at: u64::try_from(crate::history::unix_now()).unwrap_or(0),
            user: user.to_owned(),
            kind: "service".to_owned(),
            what: "config".to_owned(),
            rx_device: id.clone(),
            rx_label: app,
            name_before: list(&|c| c.before.clone()),
            name_asked: list(&|c| c.after.clone()),
            // What the service holds after a save it took, even when it
            // reads back other than asked.
            name_after: if out.sent && !out.config.is_null() {
                list(&after_of)
            } else {
                None
            },
            ok: out.ok,
            message: out.message.clone(),
            ..api::ChangeEntry::default()
        });
        out
    }

    /// The lock that runs `id`'s saves one at a time; another service's
    /// save waits for none of them.
    pub(crate) fn save_lock(&self, id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(locks.entry(id.to_owned()).or_default())
    }

    /// `s` for the eye beside others of its app: its app and the machine it
    /// runs on, else its host.
    pub(crate) fn label(&self, s: &svc::Service) -> String {
        let machine = self.machine_of(s);
        let on = if machine.is_empty() {
            &s.host
        } else {
            &machine
        };
        format!("{} · {on}", s.name())
    }

    /// The save itself: the config before (read now, for the log), the
    /// `PUT`, and the read-back.
    fn send_save(
        &self,
        id: &str,
        req: &svc::ServiceSave,
        client: &str,
    ) -> (svc::ServiceSaved, Option<Value>) {
        let refused = |message: String| svc::ServiceSaved {
            message,
            ..svc::ServiceSaved::default()
        };
        if req.etag.is_empty() {
            return (
                refused("no ETag: read the settings again before a save".to_owned()),
                None,
            );
        }
        let before = match json_of("config", self.get(id, "/api/config", CONFIG_WAIT)) {
            Ok((v, _)) => v,
            Err(e) => return (refused(format!("not sent: {e}")), None),
        };
        let body = req.config.to_string();
        let put = send(
            &self.agent,
            "PUT",
            &format!("http://{id}/api/config"),
            CONFIG_WAIT,
            // Who asks: streamer and vswitcher keep it in their log.
            &[("If-Match", &req.etag), ("x-client", client)],
            Some(&body),
        );
        let refusal_text = match put {
            Err(e) => {
                warn!(service = %id, error = %e, "service: save not sent");
                return (refused(format!("not sent: {e}")), Some(before));
            }
            Ok(a) if (200..300).contains(&a.code) => None,
            Ok(a) => Some(refusal(&a)),
        };
        // Read back either way: a refused save shows what is there now.
        let back = json_of("config", self.get(id, "/api/config", CONFIG_WAIT));
        let (config, etag) = match &back {
            Ok((v, tag)) => (v.clone(), tag.clone()),
            Err(_) => (Value::Null, None),
        };
        let out = match (refusal_text, back) {
            (Some(why), _) => {
                warn!(service = %id, why = %why, "service: save refused");
                svc::ServiceSaved {
                    ok: false,
                    sent: false,
                    message: format!("refused by the service: {why}"),
                    config,
                    etag,
                    changed: Vec::new(),
                }
            }
            (None, Err(e)) => {
                warn!(service = %id, error = %e, "service: saved, not read back");
                svc::ServiceSaved {
                    sent: true,
                    message: format!("sent, but {e}"),
                    ..svc::ServiceSaved::default()
                }
            }
            (None, Ok((back, etag))) => {
                let changed = svc::diff(&before, &back);
                let off = svc::diff(&req.config, &back);
                let message = if off.is_empty() {
                    format!(
                        "saved and read back: {} changed",
                        plural(changed.len(), "field")
                    )
                } else {
                    format!(
                        "saved; read back differs from what was asked at {}",
                        off.iter()
                            .map(|c| c.path.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                info!(service = %id, changed = changed.len(), differs = off.len(), "service: saved");
                svc::ServiceSaved {
                    ok: off.is_empty(),
                    sent: true,
                    message,
                    config: back,
                    etag,
                    changed,
                }
            }
        };
        (out, Some(before))
    }
}

/// A save lock's turn; `None` when it is still held at `by`.
fn save_turn(lock: &Mutex<()>, by: Option<Instant>) -> Option<std::sync::MutexGuard<'_, ()>> {
    use std::sync::TryLockError::{Poisoned, WouldBlock};
    let Some(by) = by else {
        return Some(lock.lock().unwrap_or_else(|e| e.into_inner()));
    };
    loop {
        match lock.try_lock() {
            Ok(held) => return Some(held),
            Err(Poisoned(e)) => return Some(e.into_inner()),
            Err(WouldBlock) if Instant::now() >= by => return None,
            Err(WouldBlock) => std::thread::sleep(TURN_EVERY),
        }
    }
}
