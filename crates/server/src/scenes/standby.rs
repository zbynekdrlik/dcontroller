//! A scene's way back by itself (#375, owner 26.12.2026: the stream goes
//! back to Ableton Live without a person when smixer drops out during a
//! service). `[standby]` in the box's config names a scene and the one to
//! go to when the scene's source falls silent; without it nothing here
//! runs. It is the only switch nobody asked for, so it is narrow: only
//! while the scene is the last one switched to and its receiver holds the
//! scene's rows, only after its source was heard, once (the last switch is
//! then the other scene), never the way there again.
//!
//! What it hears: a receiver's own heartbeat, once a second, says how late
//! the packets of each of its flows were, and 0 for a flow nothing came on.
//! A source that stopped reads 0 from the next heartbeat on; over a day of
//! this rig only a source that really stood read 0 for more than two in a
//! row. A source that sends silence is heard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dcontroller_api as api;
use serde::Deserialize;
use tracing::{info, warn};

use super::{Scenes, changed_keys, listed, log_scene, valid_name};
use crate::asked::Asked;
use crate::change::Changes;
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};
use crate::latency::Pulse;

/// The user its switch is logged with.
pub const USER: &str = "standby";
/// The heartbeats without the source before it goes back, when the config
/// names none, and the fewest and most it may name.
const AFTER: u32 = 3;
const AFTER_MOST: u32 = 60;
/// A receiver silent this long itself started again: its flows come back
/// one by one, so its source has to be heard anew.
const GAP: Duration = Duration::from_secs(4);
/// How often the scene is read again (saved over, a device renamed).
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// How long the thread waits for a heartbeat before it looks around.
const TICK: Duration = Duration::from_millis(500);

/// `[standby]` in the box's config.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The scene whose source is listened to.
    pub scene: String,
    /// The scene to go to when it falls silent.
    pub back: String,
    /// After so many heartbeats (one a second) without it.
    #[serde(default = "after")]
    pub after_s: u32,
}

fn after() -> u32 {
    AFTER
}

/// Whether `[standby]` can be meant so.
pub fn check(c: &Config) -> Result<(), String> {
    for name in [&c.scene, &c.back] {
        if valid_name(name)? != *name {
            return Err(format!("[standby] {name:?}: no scene is named so"));
        }
    }
    if c.scene == c.back {
        return Err(format!("[standby]: {:?} is its own way back", c.scene));
    }
    if !(AFTER..=AFTER_MOST).contains(&c.after_s) {
        return Err(format!("[standby] after_s: {AFTER} to {AFTER_MOST}"));
    }
    Ok(())
}

/// The one receiver of a scene and the one source it takes there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watched {
    pub receiver: String,
    pub source: String,
}

/// What of `scene` can be listened to. A scene with more receivers or
/// sources has no single "it fell silent".
pub fn watched(scene: &api::Scene) -> Result<Watched, String> {
    let mut sources: Vec<&str> = (scene.rows.iter())
        .filter_map(|r| r.source.as_ref())
        .map(|s| s.device.as_str())
        .collect();
    sources.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    match (scene.devices.as_slice(), sources.as_slice()) {
        ([receiver], [source]) if scene.settings.is_empty() => Ok(Watched {
            receiver: receiver.clone(),
            source: (*source).to_owned(),
        }),
        (devices, sources) => Err(format!(
            "scene {:?} has {} receiver(s), {} source(s) and {} service(s): one receiver and one source are needed",
            scene.name,
            devices.len(),
            sources.len(),
            scene.settings.len()
        )),
    }
}

/// The source as the receiver's heartbeats tell it.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    /// Heard since the receiver came on, or since the last [`Watch::reset`].
    heard: bool,
    /// Heartbeats in a row without it since then.
    silent: u32,
    last: Option<Instant>,
}

impl Watch {
    /// The next heartbeat of the receiver: for how many in a row `source`,
    /// heard before, has not been heard now.
    pub fn beat(&mut self, p: &Pulse, source: &str) -> u32 {
        if self.last.is_some_and(|t| p.at.duration_since(t) >= GAP) {
            self.reset();
        }
        self.last = Some(p.at);
        let mut alive = p.flows.iter().filter(|f| f.lateness > 0);
        let from = |names: &[String]| names.iter().any(|n| n.eq_ignore_ascii_case(source));
        if alive
            .clone()
            .any(|f| f.sources.as_deref().is_some_and(from))
        {
            self.heard = true;
            self.silent = 0;
        } else if alive.any(|f| f.sources.is_none()) {
            // Something comes on a flow not read yet (a new one, for up to
            // a minute): it may be the source.
            self.silent = 0;
        } else if self.heard {
            self.silent += 1;
        }
        self.silent
    }

    /// Not to be heard any more until it is heard again.
    pub fn reset(&mut self) {
        self.heard = false;
        self.silent = 0;
    }

    pub fn heard(&self) -> bool {
        self.heard
    }
}

/// What the page is told, and who is asked by the alarms.
#[derive(Debug, Default)]
pub struct State {
    config: Option<Config>,
    said: Mutex<Said>,
}

#[derive(Debug, Default)]
struct Said {
    watched: Option<Watched>,
    heard: bool,
}

impl State {
    fn say(&self, watched: Option<&Watched>, heard: bool) {
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        said.watched = watched.cloned();
        said.heard = heard;
    }

    /// The way back of `scene`, when `[standby]` names one for it.
    pub fn of(&self, scene: &str) -> Option<api::Standby> {
        let c = self.config.as_ref().filter(|c| c.scene == scene)?;
        let said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        Some(api::Standby {
            back: c.back.clone(),
            after_s: c.after_s,
            source: (said.watched.as_ref()).map_or_else(String::new, |w| w.source.clone()),
            heard: said.heard,
        })
    }
}

/// What came of a source that fell silent.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Went {
    /// Switched: what the switch said.
    Back(String),
    /// Nothing to do any more, with why.
    Over(&'static str),
    /// Not now, with why: tried again at the next heartbeat.
    Later(String),
}

impl Scenes {
    pub fn with_standby(mut self, config: Option<Config>) -> Self {
        self.standby.config = config;
        self
    }

    /// The words of the alarm while the last switch is the one made here.
    pub fn went_back(&self, store: &Store) -> Result<Option<String>, String> {
        let Some(c) = &self.standby.config else {
            return Ok(None);
        };
        Ok(store
            .last_switch()?
            .filter(|(name, _, user)| user == USER && *name == c.back)
            .map(|(_, at, _)| {
                format!(
                    "{:?} fell silent: {:?} since {} by itself",
                    c.scene,
                    c.back,
                    crate::alarms::judge::local_hhmm(at)
                )
            }))
    }

    /// The source of `c.scene` is silent: the switch to `c.back`, when
    /// `c.scene` is still what the receiver is meant to have and has. Looked
    /// at and switched under one hold of the switch lock: a person's switch
    /// lands before it and ends this, or after it.
    pub(super) fn go_back(
        &self,
        (store, changes, dante): (&Store, &Changes, &Shared),
        c: &Config,
        w: &Watched,
    ) -> Result<Went, String> {
        let _one = self.hold();
        if !(store.last_switch()?).is_some_and(|(name, _, _)| name == c.scene) {
            return Ok(Went::Over("another scene was switched to"));
        }
        let words = |e: super::SceneError| e.to_string();
        let held = self.preview(store, dante, &c.scene).map_err(words)?;
        if held.changes > 0 {
            return Ok(Went::Over("the receiver was changed by hand"));
        }
        let p = self.preview(store, dante, &c.back).map_err(words)?;
        if p.changes == 0 {
            return Ok(Went::Later(format!(
                "nothing to send: {}",
                p.warnings.join("; ")
            )));
        }
        let on = dante::snapshot(dante);
        let off = (p.rows.iter())
            .filter_map(|r| r.scene.as_ref())
            .find(|s| listed(&on, &s.device).is_none());
        if let Some(s) = off {
            return Ok(Went::Later(format!("{} is not on the network", s.device)));
        }
        let message = format!(
            "nothing came from {} to {} for {} s: {:?} by itself",
            w.source, w.receiver, c.after_s, c.back
        );
        warn!(scene = %c.scene, back = %c.back, %message, "standby");
        log_scene(changes, USER, "standby", &c.scene, true, message);
        let asked = Asked {
            user: USER,
            since: Instant::now(),
        };
        let req = api::SceneApply {
            name: c.back.clone(),
            at: label(unix_now()),
            rows: changed_keys(&p),
            ..api::SceneApply::default()
        };
        let r = (self.apply_held(store, changes, dante, asked, &req)).map_err(words)?;
        Ok(Went::Back(format!(
            "{} of {} rows as the scene",
            r.totals.ok, r.totals.rows
        )))
    }
}

/// The time a way back is named with, as the page writes it.
pub(super) fn label(unix: i64) -> String {
    crate::alarms::judge::local(unix).map_or_else(
        || unix.to_string(),
        |t| {
            let (h, m, s) = t.to_hms();
            format!("{} {h:02}:{m:02}:{s:02}", t.date())
        },
    )
}

/// Listens until `stop`; nothing runs without `[standby]`.
pub fn start(
    scenes: Arc<Scenes>,
    store: Arc<Store>,
    changes: Arc<Changes>,
    dante: Shared,
    pulses: Receiver<Pulse>,
    stop: Arc<AtomicBool>,
) {
    let Some(c) = scenes.standby.config.clone() else {
        info!("standby: none configured (`[standby]`)");
        return;
    };
    info!(scene = %c.scene, back = %c.back, after_s = c.after_s, "standby: listening");
    std::thread::Builder::new()
        .name("standby".into())
        .spawn(move || {
            let mut l = Listening::default();
            while !stop.load(Ordering::Relaxed) {
                l.look(&scenes, &store, &c);
                match pulses.recv_timeout(TICK) {
                    Ok(p) => l.hear(&scenes, (&store, &changes, &dante), &c, &p),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        warn!("standby: no heartbeats any more, nothing goes back by itself");
                        scenes.standby.say(None, false);
                        return;
                    }
                }
            }
        })
        .expect("spawn the standby thread");
}

/// The thread's own state.
#[derive(Default)]
struct Listening {
    looked: Option<Instant>,
    watched: Option<Watched>,
    watch: Watch,
    /// Why nothing is watched, or nothing was switched, as last said.
    why: String,
}

impl Listening {
    /// Reads the scene again when it is time.
    fn look(&mut self, scenes: &Scenes, store: &Store, c: &Config) {
        if self.looked.is_some_and(|t| t.elapsed() < LOOK_EVERY) {
            return;
        }
        self.looked = Some(Instant::now());
        let now = match store.scene(&c.scene) {
            Ok(Some(s)) => watched(&s),
            Ok(None) => Err(format!("no scene named {:?}", c.scene)),
            Err(e) => Err(e),
        };
        match now {
            Ok(w) => {
                if self.watched.as_ref() != Some(&w) {
                    info!(receiver = %w.receiver, source = %w.source, "standby: watched");
                    self.watch.reset();
                    self.why.clear();
                    self.watched = Some(w);
                }
            }
            Err(e) => {
                self.said(e);
                self.watch.reset();
                self.watched = None;
            }
        }
        scenes
            .standby
            .say(self.watched.as_ref(), self.watch.heard());
    }

    /// One heartbeat; the switch when it is due.
    fn hear(&mut self, scenes: &Scenes, site: (&Store, &Changes, &Shared), c: &Config, p: &Pulse) {
        let Some(w) = self
            .watched
            .clone()
            .filter(|w| w.receiver.eq_ignore_ascii_case(&p.receiver))
        else {
            return;
        };
        let before = self.watch.heard();
        let silent = self.watch.beat(p, &w.source);
        if silent >= c.after_s {
            match scenes.go_back(site, c, &w) {
                Ok(Went::Back(m)) => {
                    warn!(back = %c.back, message = %m, "standby: went back");
                    self.watch.reset();
                    self.why.clear();
                }
                Ok(Went::Over(m)) => {
                    info!(source = %w.source, why = m, "standby: silent, nothing to do");
                    self.watch.reset();
                    self.why.clear();
                }
                Ok(Went::Later(m)) | Err(m) => self.said(m),
            }
        }
        if self.watch.heard() != before {
            info!(source = %w.source, heard = !before, "standby: the source");
            scenes.standby.say(Some(&w), self.watch.heard());
        }
    }

    /// Says `why` in the log, once for as long as it stays so.
    fn said(&mut self, why: String) {
        if self.why != why {
            warn!(%why, "standby: cannot go back by itself");
            self.why = why;
        }
    }
}
