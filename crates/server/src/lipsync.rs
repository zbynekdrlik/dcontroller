//! Whether the broadcast's sound fits its picture (#457, owner 30.12.2026:
//! "dcontrol by mal ukazovat info ci je lipsync do streamu ok a ak nie tak
//! kolko ms a rovno ponukat tlacitko fix it"). The lip-sync service
//! (`[lipsync]`) measures the broadcast every few minutes and says one
//! reading at a time; here the readings of the running broadcast are kept
//! and judged together ([`api::verdict`]), and the setting that moves the
//! sound is read from the program that makes the broadcast: OBS or
//! streamer, on the machine of the production's service.
//!
//! A reading says how things stood with the setting it was made under: a
//! change of the setting, whoever made it, drops the readings before it and
//! those made within [`SETTLE_S`] after it.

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
/// How old the reading found at the start may be, s: two passes.
const FIRST_S: i64 = 400;

/// `[lipsync]` in the box's config: who measures the broadcast of this
/// venue. A site fact.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The lip-sync service by its id, as `[[services]]` names it.
    pub service: String,
    /// This venue's name in its status (`/venues/<venue>`).
    pub venue: String,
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
    /// The newest reading its service says: when it was made and how late
    /// the sound came, ms. `None`: no answer, or a clip that says nothing
    /// (no face, no stream).
    fn reading(&self, services: &[Service]) -> Option<Reading> {
        let id = crate::services::address(&self.service).ok()?;
        let s = services.iter().find(|s| s.id.eq_ignore_ascii_case(&id))?;
        if s.error.is_some() {
            return None;
        }
        let v = s.status.pointer(&format!("/venues/{}", self.venue))?;
        Some(Reading {
            at: v.get("epoch")?.as_i64()?,
            // The service's sign is picture minus sound.
            late: -v.get("offset_ms")?.as_i64()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// Unix seconds.
    pub at: i64,
    /// How late the sound came, ms.
    pub late: i64,
}

/// The program that makes the broadcast, and how long it holds its sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub service: String,
    pub label: String,
    /// `None`: not read now.
    pub ms: Option<i64>,
}

/// The setting of a program's config that holds its sound back, ms.
fn field(app: Option<&str>) -> Option<&'static str> {
    match app? {
        api::OBS => Some("program_audio_offset_ms"),
        api::STREAMER => Some("soundMs"),
        _ => None,
    }
}

/// A change made here: what a worse sound after it goes back to.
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
    /// first look on the air.
    since: Option<i64>,
    /// Off the air since (unix s).
    off: Option<i64>,
    /// The program and its setting as last read.
    program: Option<Program>,
    fixed: Option<Fixed>,
    said: api::Lipsync,
}

impl Watch {
    /// One look at `now` (unix s).
    pub fn look(
        &mut self,
        on_air: bool,
        reading: Option<Reading>,
        program: Option<Program>,
        now: i64,
    ) -> &api::Lipsync {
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
        let mut since = self.since.unwrap_or(now - FIRST_S);
        if let Some(p) = program {
            let other = self.program.as_ref().filter(|was| was.service != p.service);
            let was = self.program.as_ref().and_then(|w| w.ms);
            let moved = p.ms.is_some() && was.is_some() && p.ms != was;
            if other.is_some() || moved {
                since = now + SETTLE_S;
                self.readings.clear();
                let ours = |f: &Fixed| f.fix.service == p.service && Some(f.fix.after_ms) == p.ms;
                self.fixed = self.fixed.take().filter(ours);
            }
            // One that does not answer now keeps the value it was read with,
            // so a change made meanwhile is seen.
            let ms = p.ms.or(was.filter(|_| other.is_none()));
            self.program = Some(Program { ms, ..p });
        }
        self.since = Some(since);
        if let Some(r) = reading
            && r.at >= since
            && self.readings.last().is_none_or(|l| r.at > l.at)
        {
            self.readings.push(r);
            let old = self.readings.len().saturating_sub(api::COUNTED);
            self.readings.drain(..old);
        }
        let late: Vec<i64> = self.readings.iter().map(|r| r.late).collect();
        let (state, median) = api::verdict(&late);
        self.said = api::Lipsync {
            state,
            late_ms: median,
            readings: late.len(),
            at: self.readings.last().map(|r| r.at),
            fix: median
                .filter(|_| state == api::LipState::Off)
                .and_then(|late| self.offer(late)),
            covers: None,
        };
        &self.said
    }

    /// The change that puts a sound `late` ms late right.
    fn offer(&self, late: i64) -> Option<api::LipFix> {
        let p = self.program.as_ref()?;
        let before = p.ms?;
        let worse = |f: &&Fixed| late.abs() > f.late.abs();
        let back = self.fixed.as_ref().filter(worse);
        Some(api::LipFix {
            service: p.service.clone(),
            program: p.label.clone(),
            before_ms: before,
            after_ms: back.map_or(before - late, |f| f.fix.before_ms),
            back: back.is_some(),
        })
    }

    /// `fix` was made at `now`: the readings up to here are of the setting
    /// before it.
    fn made(&mut self, fix: &api::LipFix, now: i64) {
        let late = self.said.late_ms.unwrap_or(0);
        self.fixed = (!fix.back).then(|| Fixed {
            fix: fix.clone(),
            late,
        });
        if let Some(p) = &mut self.program {
            p.ms = Some(fix.after_ms);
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
}

impl Lipsync {
    pub fn new(config: Option<Config>) -> Self {
        Self {
            config,
            watch: Mutex::default(),
        }
    }

    fn watch(&self) -> MutexGuard<'_, Watch> {
        self.watch.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the last look said.
    pub fn now(&self) -> api::Lipsync {
        self.watch().said.clone()
    }

    /// One look at the live state at `unix`; the program's setting is asked
    /// with no lock held.
    pub fn look(&self, s: &Shared, unix: i64) {
        let (Some(cfg), Some(production)) = (&self.config, s.alarms.production_read()) else {
            return;
        };
        let services = s.services.snapshot(Instant::now());
        // Right after a start nobody knows yet whether it is on the air.
        if !production.asked(&services) {
            return;
        }
        let on_air = production.on_air(&services) == Some(true);
        let program = on_air
            .then(|| production.program(&services))
            .flatten()
            .and_then(|p| {
                let field = field(p.app.as_deref())?;
                let ms = match s.services.config_now(&p.id) {
                    Ok((config, _)) => config.get(field).and_then(Value::as_i64),
                    Err(e) => {
                        tracing::debug!(service = %p.id, error = %e, "lip-sync: setting not read");
                        None
                    }
                };
                Some(Program {
                    service: p.id.clone(),
                    label: s.services.label(p),
                    ms,
                })
            });
        let mut watch = self.watch();
        let was = watch.said.clone();
        let reading = cfg.reading(&services);
        watch.look(on_air, reading, program, unix);
        watch.said.covers = reading
            .filter(|_| on_air)
            .and_then(|_| crate::services::address(&cfg.service).ok());
        let now = &watch.said;
        if (now.state, now.late_ms) != (was.state, was.late_ms) {
            info!(state = ?now.state, late_ms = ?now.late_ms, readings = now.readings,
                fix = ?now.fix, was = ?was.state, "lip-sync of the broadcast");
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
        if self.now().fix.as_ref() != Some(fix) {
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
        let saved = s.services.save(&fix.service, &req, user, &s.changes);
        // Taken, even when it reads back other than asked: the next look
        // reads what it holds.
        if saved.sent {
            self.watch().made(fix, unix_now());
        }
        api::LipFixed {
            ok: saved.ok,
            message: saved.message,
        }
    }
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
