//! Whether the broadcast's sound fits its picture (#457, owner 30.12.2026:
//! "dcontrol by mal ukazovat info ci je lipsync do streamu ok a ak nie tak
//! kolko ms a rovno ponukat tlacitko fix it"). The lip-sync service
//! (`[lipsync]`) measures the broadcast every few minutes and says one
//! reading at a time; here the readings of the running broadcast are kept
//! and judged together ([`api::verdict`]), and the setting that moves the
//! sound is read from the program that makes the broadcast: OBS or
//! streamer, on the machine of the production's service.
//!
//! A reading says how things stood with the settings it was made under: a
//! change of the program's settings, whoever made it, drops the readings
//! before it and those made within [`SETTLE_S`] after it. So does a start of
//! mcontrol, which knows of no change before it.
//!
//! A change is offered only while the newest reading is late itself, this
//! look sees which program makes the broadcast, and that program takes the
//! change while it broadcasts: its schema says so of the field
//! (`x-live: true`, the contract's §1), with its limits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use mcontrol_api as api;
use mcontrol_api::service::{Service, ServiceSave};
use serde::Deserialize;
use serde_json::Value;
use tracing::{info, warn};

use crate::Shared;
use crate::history::unix_now;

/// How often the readings and the setting are looked at.
const EVERY: Duration = Duration::from_secs(10);
/// A reading made this long after the setting changed may still hold the
/// old one, s: the clip is recorded, then measured (mediabox's
/// `KNOB_SETTLE_S`).
pub const SETTLE_S: i64 = 240;
/// A stream gone this long is over, s: a shorter hole is the same
/// broadcast.
pub const OVER_S: i64 = 60;
/// The measuring service makes a pass about every 3 minutes, also one that
/// says nothing (no face): without one this long, s, it does not measure.
pub const STALE_S: i64 = 900;

/// `[lipsync]` in the box's config: who measures the broadcast of this
/// venue. A site fact.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The lip-sync service by its id, as `[[services]]` names it.
    pub service: String,
    /// This venue's name in its status (`/venues/<venue>`).
    pub venue: String,
    /// The programs here that take the change while they broadcast and do
    /// not say so in their schema yet, by their `app` (streamer up to
    /// 0.15.1, where the hall's setup allows it, streamer issue 30).
    #[serde(default)]
    pub live: Vec<String>,
}

/// Refuses a config that could never say anything: its service has to be
/// one of the config's, and the broadcast has to be known.
pub fn check(c: &Config, services: &[String], on_air: bool) -> Result<(), String> {
    let id = crate::services::address(&c.service).map_err(|e| format!("[lipsync] {e}"))?;
    if !services.iter().any(|s| s.eq_ignore_ascii_case(&id)) {
        return Err(format!("[lipsync] {id} is not in [[services]]"));
    }
    if c.venue.is_empty() || c.venue.contains(['/', '~']) {
        return Err(format!("[lipsync] venue {:?} is no venue's name", c.venue));
    }
    if !on_air {
        return Err("[lipsync] needs [alarms] production with on_air: \
                    that says when something is broadcast"
            .to_owned());
    }
    Ok(())
}

impl Config {
    /// The newest pass its service says. `None`: it does not answer, or made
    /// none.
    fn pass(&self, services: &[Service]) -> Option<Pass> {
        let id = crate::services::address(&self.service).ok()?;
        let s = services.iter().find(|s| s.id.eq_ignore_ascii_case(&id))?;
        if s.error.is_some() {
            return None;
        }
        let v = s.status.pointer(&format!("/venues/{}", self.venue))?;
        Some(Pass {
            at: v.get("epoch")?.as_i64()?,
            // The service's sign is picture minus sound.
            late: v.get("offset_ms").and_then(Value::as_i64).map(|ms| -ms),
        })
    }
}

/// One pass of the measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pass {
    /// Unix seconds.
    pub at: i64,
    /// How late the sound came, ms; `None`: the clip says nothing of it (no
    /// face, no stream).
    pub late: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    at: i64,
    late: i64,
}

/// The program that makes the broadcast, and how long it holds its sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub service: String,
    pub label: String,
    /// Its settings as read now; `None`: not read.
    pub set: Option<Set>,
    /// The values the setting takes while it broadcasts; `None`: it takes
    /// none then, or does not say so.
    pub takes: Option<(i64, i64)>,
}

/// The program's settings: how long it holds its sound, and all the others
/// (a picture that is held longer moves against the sound as well).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub ms: i64,
    pub rest: Value,
}

/// The setting of a program's config that holds its sound back, ms.
fn field(app: Option<&str>) -> Option<&'static str> {
    match app? {
        api::OBS => Some("program_audio_offset_ms"),
        api::STREAMER => Some("soundMs"),
        _ => None,
    }
}

/// `config` with the setting taken out of it.
fn set(mut config: Value, field: &str) -> Option<Set> {
    let ms = config.as_object_mut()?.remove(field)?.as_i64()?;
    Some(Set { ms, rest: config })
}

/// The limits `schema` says for `field`, when it says that the program takes
/// it while it broadcasts, or the hall's config does (`live`).
fn takes(schema: &Value, field: &str, live: bool) -> Option<(i64, i64)> {
    let f = schema.get("properties")?.get(field)?;
    let limit = |k: &str, none: i64| f.get(k).and_then(Value::as_i64).unwrap_or(none);
    let says = f.get("x-live") == Some(&Value::Bool(true));
    (live || says).then(|| (limit("minimum", i64::MIN), limit("maximum", i64::MAX)))
}

/// A change made here, until the sound fits: what one that is no better
/// goes back to.
#[derive(Debug, Clone)]
struct Fixed {
    fix: api::LipFix,
    late: i64,
}

/// The readings of one broadcast, look by look. Pure: the times are given
/// in.
#[derive(Debug, Default)]
pub struct Watch {
    readings: Vec<Reading>,
    /// Readings made before this say nothing (unix s); `None` before the
    /// first look.
    since: Option<i64>,
    /// The newest pass seen, unix s.
    pass: Option<i64>,
    /// Off the air since (unix s).
    off: Option<i64>,
    /// The program and its settings as last read.
    program: Option<Program>,
    fixed: Option<Fixed>,
    said: api::Lipsync,
}

impl Watch {
    /// One look at `now` (unix s). `program`: `None` while this look cannot
    /// tell which one makes the broadcast.
    pub fn look(
        &mut self,
        on_air: bool,
        pass: Option<Pass>,
        program: Option<Program>,
        now: i64,
    ) -> &api::Lipsync {
        // A clock set back: no time of ours lies further ahead than this.
        let ahead = now + SETTLE_S;
        self.since = self.since.map(|t| t.min(ahead));
        self.off = self.off.map(|t| t.min(now));
        self.pass = self.pass.map(|t| t.min(now));
        self.readings.retain(|r| r.at <= ahead);
        if !on_air {
            let off = *self.off.get_or_insert(now);
            if self.since.is_none() || now - off >= OVER_S {
                *self = Self {
                    off: self.off,
                    // What was measured up to here is another broadcast's.
                    since: Some(now),
                    ..Self::default()
                };
            } else {
                self.said = api::Lipsync::default();
            }
            return &self.said;
        }
        self.off = None;
        let mut since = self.since.unwrap_or(ahead);
        let told = program.is_some();
        if let Some(p) = program {
            let was = self.program.take();
            let same = was.as_ref().is_some_and(|w| w.service == p.service);
            let before = was.as_ref().and_then(|w| w.set.clone()).filter(|_| same);
            let moved = p.set.is_some() && before.is_some() && p.set != before;
            if was.is_some() && !same || moved {
                since = ahead;
                self.readings.clear();
                self.fixed = None;
            }
            // One that does not answer now keeps the settings it was read
            // with, so a change made meanwhile is seen.
            let set = p.set.or(before);
            self.program = Some(Program { set, ..p });
        }
        self.since = Some(since);
        if let Some(p) = pass {
            self.pass = Some(p.at);
            if let Some(late) = p.late
                && p.at >= since
                && self.readings.last().is_none_or(|l| p.at > l.at)
            {
                self.readings.push(Reading { at: p.at, late });
                let old = self.readings.len().saturating_sub(api::COUNTED);
                self.readings.drain(..old);
            }
        }
        // From the first pass of this broadcast on, or from its beginning.
        let last = self.pass.unwrap_or(i64::MIN).max(since - SETTLE_S);
        if now - last > STALE_S {
            self.said = api::Lipsync {
                state: api::LipState::Unmeasured,
                ..api::Lipsync::default()
            };
            return &self.said;
        }
        let late: Vec<i64> = self.readings.iter().map(|r| r.late).collect();
        let (state, says) = api::verdict(&late);
        if state == api::LipState::Fits {
            self.fixed = None;
        }
        let (fix, why_not) = match (state, says) {
            (api::LipState::Off, Some(late)) if told => self.offer(late),
            _ => (None, None),
        };
        self.said = api::Lipsync {
            state,
            late_ms: says,
            readings: late.len(),
            at: self.readings.last().map(|r| r.at),
            fix,
            why_not,
            covers: None,
        };
        &self.said
    }

    /// The change that puts a sound `late` ms late right, or why there is
    /// none.
    fn offer(&self, late: i64) -> (Option<api::LipFix>, Option<String>) {
        let Some((p, set)) = (self.program.as_ref()).and_then(|p| Some((p, p.set.as_ref()?)))
        else {
            return (None, None);
        };
        let Some((least, most)) = p.takes else {
            let why = format!("{} takes no change while it broadcasts", p.label);
            return (None, Some(why));
        };
        let no_better = |f: &&Fixed| late.abs() >= f.late.abs();
        let back = self.fixed.as_ref().filter(no_better);
        let after = back.map_or(set.ms - late, |f| f.fix.before_ms);
        if !(least..=most).contains(&after) {
            let end = if after < least { least } else { most };
            let why = format!("{} is at {} ms and ends at {end} ms", p.label, set.ms);
            return (None, Some(why));
        }
        let fix = api::LipFix {
            service: p.service.clone(),
            program: p.label.clone(),
            before_ms: set.ms,
            after_ms: after,
            back: back.is_some(),
        };
        (Some(fix), None)
    }

    /// `fix` was made at `now` for a sound `late` ms late: the readings up to
    /// here are of the setting before it.
    fn made(&mut self, fix: &api::LipFix, late: i64, now: i64) {
        self.fixed = (!fix.back).then(|| Fixed {
            fix: fix.clone(),
            late,
        });
        if let Some(set) = self.program.as_mut().and_then(|p| p.set.as_mut()) {
            set.ms = fix.after_ms;
        }
        self.readings.clear();
        self.since = Some(now + SETTLE_S);
        self.said = api::Lipsync {
            state: api::LipState::Measuring,
            ..api::Lipsync::default()
        };
    }
}

/// The box's `[lipsync]` and its watch.
#[derive(Debug, Default)]
pub struct Lipsync {
    config: Option<Config>,
    watch: Mutex<Watch>,
    /// Held over a whole look and over a whole fix: a look between a save
    /// and its note would take the change for somebody else's.
    turn: Mutex<()>,
}

impl Lipsync {
    pub fn new(config: Option<Config>) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    fn watch(&self) -> MutexGuard<'_, Watch> {
        self.watch.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the last look said.
    pub fn now(&self) -> api::Lipsync {
        self.watch().said.clone()
    }

    /// One look at the live state at `unix`; the program's settings are
    /// asked with the page's answer free.
    pub fn look(&self, s: &Shared, unix: i64) {
        let (Some(cfg), Some(production)) = (&self.config, s.alarms.production_read()) else {
            return;
        };
        let services = s.services.snapshot(Instant::now());
        // Right after a start nobody knows yet whether it is on the air.
        if !production.asked(&services) {
            return;
        }
        let _turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        let on_air = production.on_air(&services) == Some(true);
        let program = on_air
            .then(|| production.program(&services))
            .flatten()
            .and_then(|p| program_now(s, p, &cfg.live));
        let pass = cfg.pass(&services);
        let mut watch = self.watch();
        let was = watch.said.clone();
        watch.look(on_air, pass, program, unix);
        // What the measuring service calls wrong now is the lateness.
        let late = |p: &Pass| p.late.is_some_and(|ms| ms.abs() >= api::BAND_MS);
        watch.said.covers = pass
            .filter(|p| on_air && unix - p.at <= STALE_S && late(p))
            .and_then(|_| crate::services::address(&cfg.service).ok());
        let now = &watch.said;
        if (now.state, now.late_ms, &now.why_not) != (was.state, was.late_ms, &was.why_not) {
            info!(state = ?now.state, late_ms = ?now.late_ms, readings = now.readings,
                fix = ?now.fix, why_not = ?now.why_not, was = ?was.state, "lip-sync of the broadcast");
        }
    }

    /// Makes `fix`, the change the page showed: refused when it is no longer
    /// the one offered, or the program's setting is no longer the one it
    /// starts from; else saved, read back and logged as every save of a
    /// service is.
    fn fix(&self, s: &Shared, fix: &api::LipFix, user: &str) -> api::LipFixed {
        let refused = |message: &str| {
            warn!(%user, ?fix, message, "lip-sync: fix refused");
            api::LipFixed {
                ok: false,
                message: message.to_owned(),
            }
        };
        let _turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        let offered = self.now();
        if offered.fix.as_ref() != Some(fix) {
            return refused("not sent: this change is no longer the one offered");
        }
        let app = s
            .services
            .snapshot(Instant::now())
            .into_iter()
            .find(|x| x.id == fix.service)
            .and_then(|x| x.app);
        let Some(field) = field(app.as_deref()) else {
            return refused("not sent: the program that makes the broadcast is gone");
        };
        let (mut config, etag) = match s.services.config_now(&fix.service) {
            Ok(read) => read,
            Err(e) => return refused(&format!("not sent: {e}")),
        };
        if config.get(field).and_then(Value::as_i64) != Some(fix.before_ms) {
            return refused("not sent: the sound was moved meanwhile");
        }
        config[field] = fix.after_ms.into();
        let req = ServiceSave {
            config,
            etag: etag.unwrap_or_default(),
        };
        let saved = s.services.save_live(&fix.service, &req, user, &s.changes);
        // Taken, even when it reads back other than asked: the next look
        // reads what it holds, and takes that for a change of its own.
        if saved.sent {
            let late = offered.late_ms.unwrap_or(0);
            self.watch().made(fix, late, unix_now());
        }
        api::LipFixed {
            ok: saved.ok,
            message: saved.message,
        }
    }
}

/// What `p`, the program that broadcasts, holds and takes now; `None` for a
/// program whose sound has no such setting.
fn program_now(s: &Shared, p: &Service, live: &[String]) -> Option<Program> {
    let field = field(p.app.as_deref())?;
    let live = live.iter().any(|a| p.app.as_ref() == Some(a));
    let (set, takes) = match s.services.settings_now(&p.id) {
        Ok((config, schema)) => (set(config, field), takes(&schema, field, live)),
        Err(e) => {
            tracing::debug!(service = %p.id, error = %e, "lip-sync: settings not read");
            (None, None)
        }
    };
    Some(Program {
        service: p.id.clone(),
        label: s.services.label(p),
        set,
        takes,
    })
}

/// Starts the looks; nothing runs without `[lipsync]`.
pub fn start(s: Shared, stop: Arc<AtomicBool>) {
    let Some(cfg) = &s.lipsync.config else {
        info!("lip-sync: none configured (`[lipsync]`), nothing said");
        return;
    };
    info!(service = %cfg.service, venue = %cfg.venue, "lip-sync: judging the broadcast's sound");
    std::thread::Builder::new()
        .name("lipsync".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                s.lipsync.look(&s, unix_now());
                let until = Instant::now() + EVERY;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("spawn the lip-sync looks");
}

/// `GET /api/lipsync`.
pub async fn route(State(s): State<Shared>) -> axum::Json<api::Lipsync> {
    axum::Json(s.lipsync.now())
}

/// `POST /api/lipsync/fix`: the confirmed change.
pub async fn fix(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::LipFix>,
) -> Result<axum::Json<api::LipFixed>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || s.lipsync.fix(&s, &req, &who))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "lip-sync fix: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[cfg(test)]
mod tests;
