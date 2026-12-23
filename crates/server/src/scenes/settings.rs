//! The rig services' settings a scene holds (#252): each ticked service's
//! config as it was read at the save. A switch reads every such service
//! anew, builds the config that puts the saved settings back
//! (`service::restore`, by the service's own schema), and sends each
//! differing one once, all at once, through the one save path ([`Services::save_by`]:
//! `If-Match`, read back, logged). A service that did not answer at the
//! switch waits, stored with the switch, and gets its settings once when
//! it answers again; one that answered then is never set by itself, also
//! not after it goes off and on. What a value means is the service's own:
//! nothing here knows a camera or an OBS.
//!
//! Locks: a switch and an arrival take the switch lock ([`Scenes::hold`])
//! first and a service's save lock inside it; nothing that holds a
//! save lock waits for the switch lock. An arrival reads its service
//! before it takes the switch lock, so one that answers slowly holds up no
//! switch; the ETag read then refuses a config that moved since.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use dcontroller_api::service as svc;
use dcontroller_api::service::restore::{restore, title_at, values, with_unset};
use serde_json::Value;
use tracing::{info, warn};

use super::follow::{Follow, Target};
use super::{Scenes, arrival_user, device_names, log_scene, still_target};
use crate::change::Changes;
use crate::history::{Store, unix_now};
use crate::services::config::Settings as ReadSettings;
use crate::services::{ASKS_AT_ONCE, CONFIG_WAIT, Services, at_once};

/// The most services one scene holds settings of.
pub const SERVICES_MAX: usize = 32;
/// How long after its first save a switch still starts another one: they
/// run [`ASKS_AT_ONCE`] at a time, so only that many silent ones reach it.
const START_WITHIN: Duration = Duration::from_secs(10);
/// What one save takes at most: the config read, sent, read back.
const ONE_SAVE: Duration = Duration::from_secs(3 * CONFIG_WAIT.as_secs());

/// What reading `n` services takes at most: each one's config, then its
/// schema, [`ASKS_AT_ONCE`] services at a time.
pub fn read_time(n: usize) -> Duration {
    CONFIG_WAIT * 2 * u32::try_from(n.div_ceil(ASKS_AT_ONCE)).unwrap_or(u32::MAX)
}

/// What a switch needs at most for `n` services, beside its Dante rows.
pub fn switch_time(n: usize) -> Duration {
    if n == 0 {
        Duration::ZERO
    } else {
        read_time(n) + START_WITHIN + ONE_SAVE
    }
}

/// Until when a write that begins now still starts a save.
pub fn start_by() -> Instant {
    Instant::now() + START_WITHIN
}

/// The chosen receivers; none is fine for a scene of services only.
pub fn receivers(devices: &[String], services: usize) -> Result<Vec<String>, String> {
    if services > 0 && devices.iter().all(|d| d.trim().is_empty()) {
        return Ok(Vec::new());
    }
    device_names(devices)
}

/// A service as read for a scene.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// It does not answer, or its settings were not read; why.
    Silent(String),
    /// It answers and serves no settings; how it said so.
    NoSettings(String),
    Here(Here),
}

/// A service's settings as read now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Here {
    pub app: String,
    pub config: Value,
    pub etag: Option<String>,
    pub schema: Value,
}

/// One service of a scene read now: what a switch would send, and what
/// the page shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadNow {
    pub shown: api::SettingsPreview,
    /// The settings as read, when they may be written.
    now: Option<Here>,
    /// The whole config the save sends.
    target: Value,
}

/// `saved` against what its service answered now: the values that differ,
/// or why it is not written.
pub fn judge(saved: &api::SceneSetting, name: String, answer: Answer) -> ReadNow {
    let mut shown = api::SettingsPreview {
        service: saved.service.clone(),
        name,
        ..api::SettingsPreview::default()
    };
    let not = |mut shown: api::SettingsPreview, trouble: String, waits: bool| {
        shown.trouble = trouble;
        shown.waits = waits;
        ReadNow {
            shown,
            now: None,
            target: Value::Null,
        }
    };
    let here = match answer {
        Answer::Silent(why) => return not(shown, why, true),
        Answer::NoSettings(why) => return not(shown, why, false),
        Answer::Here(h) => h,
    };
    if !saved.app.is_empty() && here.app != saved.app {
        let why = format!("{} answers there now, {} saved", here.app, saved.app);
        return not(shown, why, false);
    }
    let restored = match restore(&here.schema, &here.config, &saved.config) {
        Ok(r) => r,
        Err(why) => return not(shown, why, false),
    };
    shown.rows = svc::diff(&here.config, &restored.config)
        .into_iter()
        .map(|c| api::SettingRow {
            service: saved.service.clone(),
            title: title_at(&here.schema, &c.keys),
            keys: c.keys,
            now: c.before,
            scene: c.after,
        })
        .collect();
    shown.kept = restored
        .kept
        .iter()
        .map(|k| title_at(&here.schema, k))
        .collect();
    ReadNow {
        shown,
        now: Some(here),
        target: restored.config,
    }
}

/// The values a switch changes, all services' in the scene's order.
pub fn rows(read: &[ReadNow]) -> Vec<api::SettingRow> {
    read.iter().flat_map(|r| r.shown.rows.clone()).collect()
}

/// The confirmed rows are the ones found now: the same fields, from the
/// same values to the same values.
pub fn same_rows(found: &[api::SettingRow], asked: &[api::SettingRow]) -> bool {
    let norm = |v: &[api::SettingRow]| {
        let mut v: Vec<_> = v
            .iter()
            .map(|r| {
                (
                    r.service.to_ascii_lowercase(),
                    r.keys.clone(),
                    r.now.clone(),
                    r.scene.clone(),
                )
            })
            .collect();
        v.sort();
        v
    };
    norm(found) == norm(asked)
}

/// The settings as they are now of the services the switch changes: the
/// "before …" scene's part.
pub fn way_back(read: &[ReadNow]) -> Vec<api::SceneSetting> {
    read.iter()
        .filter(|r| !r.shown.rows.is_empty())
        .filter_map(|r| {
            let now = r.now.as_ref()?;
            Some(api::SceneSetting {
                service: r.shown.service.clone(),
                app: now.app.clone(),
                config: with_unset(&now.schema, &now.config),
            })
        })
        .collect()
}

/// The receivers and services `old` holds and `new` does not.
pub fn gone(old: &api::Scene, new: &api::Scene) -> Vec<String> {
    let devices = old
        .devices
        .iter()
        .filter(|d| !new.devices.iter().any(|n| n.eq_ignore_ascii_case(d)))
        .cloned();
    let holds = |s: &api::SceneSetting| {
        let mut held = new.settings.iter();
        held.any(|n| n.service.eq_ignore_ascii_case(&s.service))
    };
    let services = old
        .settings
        .iter()
        .filter(|s| !holds(s))
        .map(|s| format!("{} {}", s.app, s.service));
    devices.chain(services).collect()
}

/// ` (off the network, rows as saved: strih-snv-obs)` in a save's log.
pub fn kept_words(kept: &[String]) -> String {
    if kept.is_empty() {
        return String::new();
    }
    format!(" (off the network, rows as saved: {})", kept.join(", "))
}

/// ` over the one of lan:10.0.0.5 (264 rows, 5 services)` in a save's log.
pub fn over_words(was: Option<&api::Scene>) -> String {
    was.map_or_else(String::new, |w| {
        format!(
            " over the one of {} ({} rows, {} services)",
            w.saved_by,
            w.rows.len(),
            w.settings.len()
        )
    })
}

/// `, settings of vcapture cam2:8896` after a save's rows, for the log.
pub fn saved_words(settings: &[api::SceneSetting]) -> String {
    if settings.is_empty() {
        return String::new();
    }
    let list: Vec<String> = settings
        .iter()
        .map(|s| format!("{} {}", s.app, s.service))
        .collect();
    format!(", settings of {}", list.join(", "))
}

/// The switch was not stored, so no arrival follows it: a silent service
/// is not set, now or later.
pub fn none_waits(results: &mut [api::SettingsResult]) {
    for r in results.iter_mut().filter(|r| r.action == "waiting") {
        r.action = "failed".to_owned();
        r.message.push_str("; not waited for");
    }
}

/// The services' part of a switch's log entry: the counts, then each one
/// not as the scene with why.
pub fn result_words(results: &[api::SettingsResult]) -> String {
    if results.is_empty() {
        return String::new();
    }
    let not: String = results
        .iter()
        .filter(|r| !r.ok)
        .map(|r| format!("; {}: {}", r.name, r.message))
        .collect();
    format!("; {}{not}", api::settings_counts(results))
}

/// The services' part of the scenes: whom to read, and the ones waiting
/// for their arrival since the last switch.
#[derive(Debug, Default)]
pub struct Settings {
    services: Arc<Services>,
    follow: Mutex<Follow>,
}

/// What a follow pass finds due: the switch, who made it, and the settings
/// of the services that answer again.
#[derive(Debug, Default, PartialEq)]
pub struct Due {
    pub target: Option<Target>,
    pub by: String,
    pub settings: Vec<api::SceneSetting>,
}

impl Settings {
    pub fn new(services: Arc<Services>) -> Self {
        Settings {
            services,
            follow: Mutex::default(),
        }
    }

    fn follow(&self) -> MutexGuard<'_, Follow> {
        self.follow.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `id`'s last status, when it answers.
    fn answering<'a>(seen: &'a [svc::Service], id: &str) -> Result<&'a svc::Service, String> {
        let s = seen
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(id))
            .ok_or("not read here now")?;
        match &s.error {
            Some(e) => Err(format!("no answer: {e}")),
            None => Ok(s),
        }
    }

    /// What `saved`'s service is called: as its status says now, else by
    /// the app and address it was saved with.
    fn name(&self, seen: &[svc::Service], saved: &api::SceneSetting) -> String {
        seen.iter()
            .find(|s| s.id.eq_ignore_ascii_case(&saved.service) && s.app.is_some())
            .map_or_else(
                || format!("{} · {}", saved.app, saved.service),
                |s| self.services.label(s),
            )
    }

    /// `id`'s settings read now; one whose status does not answer is not
    /// asked.
    fn ask(&self, seen: &[svc::Service], id: &str) -> Answer {
        let s = match Self::answering(seen, id) {
            Ok(s) => s,
            Err(why) => return Answer::Silent(why),
        };
        match self.services.settings(&s.id) {
            ReadSettings::Read {
                config,
                etag,
                schema,
            } => Answer::Here(Here {
                app: s.app.clone().unwrap_or_default(),
                config,
                etag,
                schema,
            }),
            ReadSettings::None(why) => Answer::NoSettings(why),
            ReadSettings::Unread(why) => Answer::Silent(why),
        }
    }

    /// Every service of `saved` read now, all at once, in their order.
    pub fn read(&self, saved: &[api::SceneSetting]) -> Vec<ReadNow> {
        let seen = self.services.snapshot(Instant::now());
        let ids: Vec<String> = saved.iter().map(|s| s.service.clone()).collect();
        let read: Vec<ReadNow> = at_once(&ids, |id| self.ask(&seen, id))
            .into_iter()
            .zip(saved)
            .map(|((_, answer), s)| judge(s, self.name(&seen, s), answer))
            .collect();
        for r in &read {
            info!(service = %r.shown.service, changes = r.shown.rows.len(), kept = ?r.shown.kept,
                trouble = %r.shown.trouble, waits = r.shown.waits, "scene: service settings read");
        }
        read
    }

    /// The services a scene can hold: the ones that serve settings now.
    pub fn offered(&self) -> Vec<api::SceneService> {
        let seen = self.services.snapshot(Instant::now());
        let ids: Vec<String> = seen.iter().map(|s| s.id.clone()).collect();
        at_once(&ids, |id| self.ask(&seen, id))
            .into_iter()
            .zip(&seen)
            .filter(|((_, a), _)| matches!(a, Answer::Here(_)))
            .map(|(_, s)| api::SceneService {
                service: s.id.clone(),
                name: self.services.label(s),
            })
            .collect()
    }

    /// The settings of the ticked services `ids` as they are now; `Err`
    /// names the ones not read.
    pub fn take(&self, ids: &[String]) -> Result<Vec<(api::SceneSetting, Value)>, String> {
        let mut want: Vec<String> = Vec::new();
        for id in ids.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
            if !want.iter().any(|w| w.eq_ignore_ascii_case(id)) {
                want.push(id.to_owned());
            }
        }
        if want.len() > SERVICES_MAX {
            return Err(format!("a scene holds at most {SERVICES_MAX} services"));
        }
        let seen = self.services.snapshot(Instant::now());
        let (mut out, mut unread) = (Vec::new(), Vec::new());
        for (id, answer) in at_once(&want, |id| self.ask(&seen, id)) {
            match answer {
                Answer::Here(h) => out.push((
                    api::SceneSetting {
                        service: id.to_owned(),
                        app: h.app,
                        config: with_unset(&h.schema, &h.config),
                    },
                    h.schema,
                )),
                Answer::Silent(why) | Answer::NoSettings(why) => {
                    unread.push(format!("{id}: {why}"));
                }
            }
        }
        if unread.is_empty() {
            Ok(out)
        } else {
            Err(format!("settings not read: {}", unread.join("; ")))
        }
    }

    /// A draft's settings, and each one's values for the page.
    pub fn draft(
        &self,
        ids: &[String],
    ) -> Result<(Vec<api::SceneSetting>, Vec<api::SettingsPreview>), String> {
        let seen = self.services.snapshot(Instant::now());
        Ok(self
            .take(ids)?
            .into_iter()
            .map(|(s, schema)| {
                let shown = api::SettingsPreview {
                    service: s.service.clone(),
                    name: self.name(&seen, &s),
                    rows: values(&s.config)
                        .into_iter()
                        .map(|c| api::SettingRow {
                            service: s.service.clone(),
                            title: title_at(&schema, &c.keys),
                            keys: c.keys,
                            now: c.after.clone(),
                            scene: c.after,
                        })
                        .collect(),
                    ..api::SettingsPreview::default()
                };
                (s, shown)
            })
            .unzip())
    }

    /// The settings the operator confirmed, when the services still hold
    /// them (read now).
    pub fn confirmed(&self, asked: &[api::SceneSetting]) -> Result<Vec<api::SceneSetting>, String> {
        let ids: Vec<String> = asked.iter().map(|s| s.service.clone()).collect();
        let now: Vec<api::SceneSetting> = self.take(&ids)?.into_iter().map(|(s, _)| s).collect();
        let same = now.len() == asked.len()
            && now
                .iter()
                .zip(asked)
                .all(|(n, a)| n.app == a.app && svc::diff(&n.config, &a.config).is_empty());
        if !same {
            return Err(
                "the services report other settings than the ones shown: look at them again".into(),
            );
        }
        Ok(now)
    }

    /// Sends each service of `read` its settings, all at once, so neither
    /// a refusal nor a slow one stops another; the results are in the
    /// order of `read`. None is started after `by`.
    pub fn write(
        &self,
        changes: &Changes,
        user: &str,
        read: &[ReadNow],
        by: Instant,
    ) -> Vec<api::SettingsResult> {
        let nth: Vec<String> = (0..read.len()).map(|i| i.to_string()).collect();
        let done = at_once(&nth, |i| {
            let r = i.parse().ok().and_then(|i: usize| read.get(i))?;
            Some(self.write_one(changes, user, r, by))
        });
        read.iter()
            .zip(done)
            .filter_map(|(r, (_, done))| Some((r, done?)))
            .map(|(r, (action, ok, message))| {
                info!(%user, service = %r.shown.service, %action, ok, %message, "scene: service settings");
                api::SettingsResult {
                    service: r.shown.service.clone(),
                    name: r.shown.name.clone(),
                    action: action.to_owned(),
                    ok,
                    message,
                }
            })
            .collect()
    }

    fn write_one(
        &self,
        changes: &Changes,
        user: &str,
        r: &ReadNow,
        by: Instant,
    ) -> (&'static str, bool, String) {
        let Some(now) = &r.now else {
            let action = if r.shown.waits { "waiting" } else { "held" };
            return (action, false, r.shown.trouble.clone());
        };
        if r.shown.rows.is_empty() {
            return ("kept", true, "already as the scene".to_owned());
        }
        if Instant::now() >= by {
            return (
                "failed",
                false,
                "not sent: the services before it took too long".to_owned(),
            );
        }
        let ask = svc::ServiceSave {
            config: r.target.clone(),
            etag: now.etag.clone().unwrap_or_default(),
        };
        let saved = self
            .services
            .save_by(&r.shown.service, &ask, user, changes, Some(by));
        let action = if saved.sent { "changed" } else { "failed" };
        (action, saved.ok, saved.message)
    }

    /// A switch was stored as `target`: the services of `read` that did not
    /// answer wait for their arrival, stored with it.
    pub fn switched(&self, store: &Store, target: Target, read: &[ReadNow]) {
        let waiting: Vec<String> = read
            .iter()
            .filter(|r| r.shown.waits)
            .map(|r| r.shown.service.clone())
            .collect();
        if let Err(e) = store.set_settings_waiting(&target.name, target.at, &waiting) {
            warn!(name = %target.name, error = %e, "scene: waiting services not stored (a restart forgets them)");
        }
        self.follow().switched(target, &waiting);
    }

    /// The services of the last switch still waiting (by name) and the
    /// arrivals since it.
    pub fn waiting(
        &self,
        store: &Store,
        scene: Option<&api::Scene>,
        target: &Target,
    ) -> Result<(Vec<String>, Vec<api::SceneArrival>), String> {
        let ids = store.settings_waiting(&target.name, target.at)?;
        let seen = self.services.snapshot(Instant::now());
        let names = scene
            .iter()
            .flat_map(|s| &s.settings)
            .filter(|s| ids.iter().any(|i| i.eq_ignore_ascii_case(&s.service)))
            .map(|s| self.name(&seen, s))
            .collect();
        Ok((names, self.follow().state_of(target).1))
    }

    /// One pass over the services waiting since the last switch: the ones
    /// that answered their status in two passes in a row are due.
    pub fn step(&self, store: &Store) -> Result<Due, String> {
        let Some((name, at, by)) = store.last_switch()? else {
            self.follow().pass(None, &[], |_| false, &[], false);
            return Ok(Due::default());
        };
        let settings = store.scene(&name)?.map(|s| s.settings).unwrap_or_default();
        // Only a service of the scene as it is saved now waits.
        let ours = |id: &String| settings.iter().any(|s| s.service.eq_ignore_ascii_case(id));
        let mut stored = store.settings_waiting(&name, at)?;
        let all = stored.len();
        stored.retain(ours);
        if stored.len() < all {
            info!(%name, waiting = ?stored, "scene follow: saved again without a waiting service");
            store.set_settings_waiting(&name, at, &stored)?;
        }
        let target = Target { name, at };
        let mut follow = self.follow();
        let gone: Vec<String> = follow
            .waiting_names()
            .into_iter()
            .filter(|n| !ours(n))
            .collect();
        follow.drop_waiting(&gone);
        // The ones waiting in this run; after a start, the ones stored.
        let waiting = if follow.is_target(&target) {
            follow.waiting_names()
        } else {
            stored.clone()
        };
        let seen = self.services.snapshot(Instant::now());
        // Not `settled`: only a service that waits already is followed.
        let due = follow.pass(
            Some(target.clone()),
            &waiting,
            |id| Self::answering(&seen, id).is_ok(),
            &stored,
            false,
        );
        drop(follow);
        if due.is_empty() {
            return Ok(Due::default());
        }
        let settings = settings
            .into_iter()
            .filter(|s| due.iter().any(|d| d.eq_ignore_ascii_case(&s.service)))
            .collect();
        Ok(Due {
            target: Some(target),
            by,
            settings,
        })
    }

    /// Sets the service `read` just now, which answers again after the
    /// switch `target` missed it, and logs it as one arrival. The switch
    /// lock is held and `target` is still the last switch.
    fn arrive(&self, store: &Store, changes: &Changes, target: &Target, by: &str, read: ReadNow) {
        let user = arrival_user(&target.name, by);
        for r in self.write(changes, &user, std::slice::from_ref(&read), start_by()) {
            let failed = r.action == "failed";
            let mut message = format!("{} answers again: {}: {}", r.name, r.action, r.message);
            let (again, waiting) = {
                let mut f = self.follow();
                let again = f.arrival_done(
                    api::SceneArrival {
                        device: r.service.clone(),
                        at: u64::try_from(unix_now()).unwrap_or(0),
                        message: message.clone(),
                        ..api::SceneArrival::default()
                    },
                    failed,
                );
                (again, f.waiting_names())
            };
            if failed {
                message.push_str(if again {
                    "; tried again on the next pass"
                } else {
                    "; given up"
                });
            }
            // Sent first, stored after: a crash in between sets it again on
            // the next start (at least once, never lost).
            match store.set_settings_waiting(&target.name, target.at, &waiting) {
                Ok(true) => {}
                Ok(false) => message.push_str("; not stored: the last switch moved"),
                Err(e) => message.push_str(&format!("; the waiting services were not stored: {e}")),
            }
            log_scene(changes, &user, "arrival", &target.name, r.ok, message);
        }
    }
}

impl Scenes {
    /// The services a save can tick ([`Settings::offered`]).
    pub fn services(&self) -> Vec<api::SceneService> {
        self.settings.offered()
    }

    /// `scene`'s services against what they hold now.
    pub(super) fn preview_settings(&self, scene: &api::Scene) -> Vec<api::SettingsPreview> {
        self.settings
            .read(&scene.settings)
            .into_iter()
            .map(|r| r.shown)
            .collect()
    }

    /// The scenes over the box's rig services, whose settings they hold.
    pub fn with_services(services: Arc<Services>) -> Self {
        Scenes {
            settings: Settings::new(services),
            ..Scenes::default()
        }
    }

    /// One pass of the services' follow (module doc): each service that
    /// did not answer at the last switch and answers now gets its settings.
    pub fn follow_settings(&self, store: &Store, changes: &Changes) -> Result<(), String> {
        let due = {
            let _one = self.hold();
            self.settings.step(store)?
        };
        let Some(target) = due.target else {
            return Ok(());
        };
        for read in self.settings.read(&due.settings) {
            if read.shown.waits {
                info!(name = %target.name, service = %read.shown.service, why = %read.shown.trouble,
                    "scene follow: service answers, its settings do not, tried again");
                self.settings.follow().unread(&read.shown.service);
                continue;
            }
            self.settings.follow().read(&read.shown.service);
            let of = |s: &&api::SceneSetting| s.service == read.shown.service;
            let Some(saved) = due.settings.iter().find(of) else {
                continue;
            };
            if !self.arrive_at(store, changes, &target, &due.by, saved, read)? {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Sets the service `read` against `saved` before the switch lock was
    /// taken, while `target` is still the last switch and its scene still
    /// holds `saved`; `false`: switched since, nothing sent.
    pub(super) fn arrive_at(
        &self,
        store: &Store,
        changes: &Changes,
        target: &Target,
        by: &str,
        saved: &api::SceneSetting,
        read: ReadNow,
    ) -> Result<bool, String> {
        let _one = self.hold();
        if !still_target(store, target)? {
            info!(name = %target.name, "scene follow: switched since, the services are left to the new target");
            return Ok(false);
        }
        // Saved again since the read: the next pass reads what it holds now.
        let scene = store.scene(&target.name)?;
        if !scene.is_some_and(|s| s.settings.contains(saved)) {
            info!(name = %target.name, service = %saved.service, "scene follow: the scene was saved again, read once more");
            return Ok(true);
        }
        self.settings.arrive(store, changes, target, by, read);
        Ok(true)
    }
}
