//! A rig service's settings (#197): the form read from its config, schema
//! and picker lists, and a save: sent with the ETag it was read with, read
//! back and logged with the fields before, asked for and after.

use super::*;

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
        let config = self.get(&id, "/api/config", CONFIG_WAIT);
        let schema = self.get(&id, "/api/schema", CONFIG_WAIT);
        // Neither is there (#202): the service serves no settings, which
        // the contract allows; said once in the log, no error on the page.
        if let (Some(c), Some(s)) = (absent(&config), absent(&schema)) {
            let message = format!("serves no settings: config {c}; schema {s}");
            if self.says_no_settings(&id, true) {
                info!(service = %id, why = %message, "service: serves no settings");
            }
            return svc::ServiceForm {
                message,
                none: true,
                ..svc::ServiceForm::default()
            };
        }
        self.says_no_settings(&id, false);
        let config = json_of("config", config);
        let schema = json_of("schema", schema);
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
        match (config, schema) {
            (Ok((config, etag)), Ok((schema, _))) => svc::ServiceForm {
                ok: true,
                message: String::new(),
                config,
                etag,
                schema,
                sources,
                sources_errors,
                none: false,
            },
            (c, s) => {
                let why: Vec<String> = [c.err(), s.err()].into_iter().flatten().collect();
                warn!(service = %id, why = %why.join("; "), "service: settings not read");
                svc::ServiceForm {
                    message: why.join("; "),
                    sources,
                    sources_errors,
                    ..svc::ServiceForm::default()
                }
            }
        }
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
        let Some(id) = self.known(id) else {
            return svc::ServiceSaved {
                message: format!("{id} is not a configured service"),
                ..svc::ServiceSaved::default()
            };
        };
        let _one = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        let app = self
            .snapshot(Instant::now())
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| s.name())
            .unwrap_or_default();
        let (out, before) = self.send_save(&id, req);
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

    /// The save itself: the config before (read now, for the log), the
    /// `PUT`, and the read-back.
    fn send_save(&self, id: &str, req: &svc::ServiceSave) -> (svc::ServiceSaved, Option<Value>) {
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
            &[("If-Match", &req.etag)],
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
