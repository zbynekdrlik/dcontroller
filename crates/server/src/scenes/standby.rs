//! A scene's way back by itself (#375, owner 26.12.2026: the stream goes
//! back to Ableton Live without a person when smixer drops out during a
//! service). `[standby]` in the box's config names a scene and the one to
//! go to when the scene's source falls silent; without it nothing here
//! runs. It is the only switch nobody asked for, so it is narrow: only
//! while the scene is the last one switched to and its receiver holds the
//! scene's rows, only after its source was heard, once (the last switch is
//! then the other scene), never the way there again, and not later than
//! [`GIVE_UP`] after the silence began.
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
use crate::change::{self, Changes};
use crate::dante::{self, Shared};
use crate::history::{Store, unix_now};
use crate::latency::Pulse;

/// The user its switch is logged with.
pub const USER: &str = "standby";
/// The heartbeats without the source before it goes back, when the config
/// names none, and the fewest and most it may name.
const AFTER: u32 = 3;
const AFTER_MOST: u32 = 30;
/// A receiver silent this long itself started again: its flows come back
/// one by one, so its source has to be heard anew. Also how old the newest
/// heartbeat may be for a switch.
const GAP: Duration = Duration::from_secs(4);
/// So many heartbeats after the source fell silent it is given up: a rig
/// that is switched off, or a PC that starts again, must not end in a
/// switch once the other source is there first.
const GIVE_UP: u32 = 60;
/// How many times the switch is sent when a row of it failed (one lost
/// answer fails a row).
const SENDS: u32 = 3;
/// How often the scenes are read again (saved over, a device renamed).
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// What the page is told is as old as this at most, else nobody listens.
const TOLD: Duration = Duration::from_secs(15);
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
    if same(&c.scene, &c.back) {
        return Err(format!("[standby]: {:?} is its own way back", c.scene));
    }
    if !(AFTER..=AFTER_MOST).contains(&c.after_s) {
        return Err(format!("[standby] after_s: {AFTER} to {AFTER_MOST}"));
    }
    Ok(())
}

/// Scene and device names are the same case aside, as the store has them.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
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
    sources.dedup_by(|a, b| same(a, b));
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

/// What is listened to, when both scenes are there and fit each other: the
/// same receiver, another source. `Err` says why not.
pub fn pair(
    scene: Option<&api::Scene>,
    back: Option<&api::Scene>,
    c: &Config,
) -> Result<Watched, String> {
    let there = |s: Option<&api::Scene>, name: &str| {
        s.map_or_else(|| Err(format!("no scene named {name:?}")), watched)
    };
    let (w, b) = (there(scene, &c.scene)?, there(back, &c.back)?);
    if !same(&w.receiver, &b.receiver) || same(&w.source, &b.source) {
        return Err(format!(
            "{:?} is no way back of {:?}: {} from {}, {} from {}",
            c.back, c.scene, b.receiver, b.source, w.receiver, w.source
        ));
    }
    Ok(w)
}

/// The source as the receiver's heartbeats tell it.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    /// Heard since the receiver came on, or since the last [`Watch::reset`].
    heard: bool,
    /// Heartbeats in a row with nothing on any flow since then.
    silent: u32,
    last: Option<Instant>,
}

impl Watch {
    /// The next heartbeat of the receiver: for how many in a row it has got
    /// nothing at all, once `source` was heard. The receiver takes one
    /// source only, so any sound is its: what a flow is known to carry can
    /// be a minute old, and decides only whether the source was heard.
    pub fn beat(&mut self, p: &Pulse, source: &str) -> u32 {
        if self.stale(p.at) {
            self.reset();
        }
        self.last = Some(p.at);
        let mut alive = p.flows.iter().filter(|f| f.lateness > 0).peekable();
        if alive.peek().is_some() {
            self.silent = 0;
            self.heard |= alive.any(|f| f.sources.iter().any(|n| same(n, source)));
        } else if self.heard {
            self.silent += 1;
        }
        self.silent
    }

    /// Whether the newest heartbeat is too old at `now` to say anything.
    pub fn stale(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|t| now.saturating_duration_since(t) >= GAP)
    }

    /// Not to be missed any more until it is heard again.
    pub fn reset(&mut self) {
        self.heard = false;
        self.silent = 0;
    }

    pub fn heard(&self) -> bool {
        self.heard
    }
}

/// What the page is told, and what the alarms ask for.
#[derive(Debug, Default)]
pub struct State {
    config: Option<Config>,
    said: Mutex<Said>,
}

#[derive(Debug, Default)]
pub(super) struct Said {
    at: Option<Instant>,
    watched: Option<Watched>,
    pub(super) heard: bool,
    /// Why nothing could go back, while it stands so.
    pub(super) cannot: String,
    /// The source fell silent and nothing could be switched: when (unix)
    /// and why, until it is heard again.
    pub(super) stuck: Option<(i64, String)>,
    /// What of the last switch made here did not take, else empty.
    pub(super) partly: String,
}

impl State {
    pub(super) fn say(&self, f: impl FnOnce(&mut Said)) {
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        said.at = Some(Instant::now());
        f(&mut said);
    }

    /// The way back of `scene` at `now`, when `[standby]` names one for it.
    pub fn of(&self, scene: &str, now: Instant) -> Option<api::Standby> {
        let c = self.config.as_ref().filter(|c| same(&c.scene, scene))?;
        let said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        let told = (said.at).is_some_and(|t| now.saturating_duration_since(t) < TOLD);
        Some(api::Standby {
            back: c.back.clone(),
            after_s: c.after_s,
            source: (said.watched.as_ref()).map_or_else(String::new, |w| w.source.clone()),
            heard: told && said.heard,
            cannot: if told || !said.cannot.is_empty() {
                said.cannot.clone()
            } else {
                "nobody listens".to_owned()
            },
        })
    }
}

/// The last switch: its scene and when (unix).
type LastSwitch = Option<(String, i64)>;

/// What came of a source that fell silent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Went {
    /// Switched, every row of it.
    Back,
    /// Switched, and rows of it did not take: said, nothing more is tried.
    Partly(String),
    /// Nothing to do any more, with why.
    Over(&'static str),
    /// Not now, with why: tried again at the next heartbeat.
    Later(String),
}

/// Why the switch from the scene (previewed as `now`) to the other one
/// (`back`) is not made, with the devices `on` the network; `None` when it
/// is to be made. What could not be read says nothing: tried again.
pub(super) fn hindrance(
    now: &api::ScenePreview,
    back: &api::ScenePreview,
    on: &api::Devices,
) -> Option<Went> {
    let unread = |p: &api::ScenePreview| {
        (p.rows.iter().find(|r| r.missing))
            .map(|r| Went::Later(format!("{} does not answer", r.rx_device)))
    };
    if let Some(later) = unread(now) {
        return Some(later);
    }
    if !(now.rows.iter()).all(|r| change::same(&r.now, &r.scene)) {
        return Some(Went::Over("the receiver was changed by hand"));
    }
    if let Some(later) = unread(back) {
        return Some(later);
    }
    if let Some(r) = back.rows.iter().find(|r| r.held) {
        return Some(Went::Later(r.warnings.first().cloned().unwrap_or_default()));
    }
    (back.rows.iter())
        .filter_map(|r| r.scene.as_ref())
        .find(|s| listed(on, &s.device).is_none())
        .map(|s| Went::Later(format!("{} is not on the network", s.device)))
}

/// Whether a channel has now, on the way from the scene (previewed as
/// `from`) to the other one (`p`), what neither of them asks.
pub(super) fn by_hand(from: &api::ScenePreview, p: &api::ScenePreview) -> bool {
    let was = |r: &api::PreviewRow| {
        (from.rows.iter()).any(|f| f.rx_channel == r.rx_channel && change::same(&r.now, &f.scene))
    };
    (p.rows.iter()).any(|r| !r.missing && !change::same(&r.now, &r.scene) && !was(r))
}

impl Scenes {
    pub fn with_standby(mut self, config: Option<Config>) -> Self {
        self.standby.config = config;
        self
    }

    /// The words of the alarm: the last switch is the one made here, or the
    /// source fell silent and nothing could be switched.
    pub fn went_back(&self, store: &Store) -> Result<Option<String>, String> {
        let Some(c) = &self.standby.config else {
            return Ok(None);
        };
        let Some((name, at, user)) = store.last_switch()? else {
            return Ok(None);
        };
        let said = (self.standby.said.lock()).unwrap_or_else(|e| e.into_inner());
        if user == USER && same(&name, &c.back) {
            let at = crate::alarms::judge::local_hhmm(at);
            let mut words = format!(
                "{:?} fell silent: {:?} since {at} by itself",
                c.scene, c.back
            );
            if !said.partly.is_empty() {
                words = format!("{words}, {}", said.partly);
            }
            return Ok(Some(words));
        }
        if !same(&name, &c.scene) {
            return Ok(None);
        }
        Ok(match &said.stuck {
            Some((since, why)) if at < *since => {
                Some(format!("{:?} fell silent, not switched: {why}", c.scene))
            }
            _ if !said.cannot.is_empty() => Some(format!(
                "{:?} cannot go back by itself: {}",
                c.scene, said.cannot
            )),
            _ => None,
        })
    }

    /// The source of `c.scene` is silent: the switch to `c.back`, when the
    /// last switch is still `under` (the one to `c.scene` the source was
    /// heard after), the receiver has its rows and it is `still` silent.
    /// Looked at and switched under one hold of the switch lock: a person's
    /// switch lands before it and ends this, or after it.
    pub(super) fn go_back(
        &self,
        (store, changes, dante): (&Store, &Changes, &Shared),
        c: &Config,
        w: &Watched,
        under: &LastSwitch,
        still: impl FnOnce() -> bool,
    ) -> Result<Went, String> {
        let _one = self.hold();
        // The lock may have been held for long: by a switch to this very
        // scene, or while the source came back.
        let last = store.last_switch()?.map(|(name, at, _)| (name, at));
        if !(last.as_ref()).is_some_and(|(name, _)| same(name, &c.scene)) {
            return Ok(Went::Over("another scene was switched to"));
        }
        if last != *under {
            return Ok(Went::Over("switched to again since it was heard"));
        }
        if !still() {
            return Ok(Went::Over("heard again"));
        }
        let words = |e: super::SceneError| e.to_string();
        let now = self.preview(store, dante, &c.scene).map_err(words)?;
        let mut p = self.preview(store, dante, &c.back).map_err(words)?;
        if let Some(went) = hindrance(&now, &p, &dante::snapshot(dante)) {
            return Ok(went);
        }
        let message = format!(
            "nothing came from {} to {} for {} s: {:?} by itself",
            w.source, w.receiver, c.after_s, c.back
        );
        warn!(scene = %c.scene, back = %c.back, %message, "standby");
        log_scene(changes, USER, "standby", &c.scene, true, message);
        let (mut left, mut switched) = (String::new(), false);
        for n in 1..=SENDS {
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
            left = match self.apply_held(store, changes, dante, asked, &req) {
                Ok(r) if r.totals.not_ok == 0 => return Ok(Went::Back),
                Ok(r) => {
                    switched = true;
                    let t = r.totals;
                    format!("{} of {} channels came right", t.ok, t.rows)
                }
                Err(e) => {
                    warn!(error = %e, "standby: refused");
                    "nothing was sent".to_owned()
                }
            };
            warn!(back = %c.back, try_ = n, %left, "standby: not every row took");
            match self.preview(store, dante, &c.back) {
                Ok(again) => p = again,
                Err(e) => warn!(error = %e, "standby: not read again"),
            }
            // They hold it, or a person set one meanwhile: nothing to send.
            let holds = p.changes == 0 && p.rows.iter().all(|r| !r.missing);
            if holds || by_hand(&now, &p) {
                break;
            }
        }
        Ok(if switched {
            Went::Partly(left)
        } else {
            Went::Later(left)
        })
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
                    Ok(p) => {
                        if l.hear(&p) {
                            l.act(&scenes, (&store, &changes, &dante), &c, &pulses);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        warn!("standby: no heartbeats any more, nothing goes back by itself");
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
    /// The last switch as last looked at.
    switched: LastSwitch,
    watched: Option<Watched>,
    watch: Watch,
    /// What was last said in the log, so it is said once.
    logged: String,
}

impl Listening {
    /// Reads the scenes again when it is time, and tells the page.
    fn look(&mut self, scenes: &Scenes, store: &Store, c: &Config) {
        if self.looked.is_some_and(|t| t.elapsed() < LOOK_EVERY) {
            return;
        }
        self.looked = Some(Instant::now());
        let read = store
            .scene(&c.scene)
            .and_then(|s| store.scene(&c.back).map(|b| (s, b)));
        let mut cannot = String::new();
        match read.map(|(s, b)| pair(s.as_ref(), b.as_ref(), c)) {
            Ok(Ok(w)) => {
                if self.watched.as_ref() != Some(&w) {
                    info!(receiver = %w.receiver, source = %w.source, "standby: watched");
                    self.watch.reset();
                    self.logged.clear();
                    self.watched = Some(w);
                }
            }
            Ok(Err(e)) => {
                self.log(&e);
                self.watch.reset();
                self.watched = None;
                cannot = e;
            }
            // The store does not answer now: what is watched stands.
            Err(e) => self.log(&e),
        }
        // After any switch the source has to be heard anew: until the flows
        // are read again, one of another source passes for it.
        if let Ok(last) = store.last_switch() {
            let last = last.map(|(name, at, _)| (name, at));
            if self.switched != last {
                self.watch.reset();
                self.switched = last;
            }
        }
        let heard = self.watch.heard() && !self.watch.stale(Instant::now());
        let sounds = heard && self.watch.silent == 0;
        scenes.standby.say(|said| {
            if sounds {
                said.stuck = None;
            }
            said.watched.clone_from(&self.watched);
            said.heard = heard;
            said.cannot = cannot;
        });
    }

    /// One heartbeat of any receiver: whether it was the one watched.
    fn hear(&mut self, p: &Pulse) -> bool {
        let Some(w) = &self.watched else {
            return false;
        };
        if !same(&w.receiver, &p.receiver) {
            return false;
        }
        let before = self.watch.heard();
        self.watch.beat(p, &w.source);
        if self.watch.heard() != before {
            info!(source = %w.source, heard = !before, "standby: the source");
            self.logged.clear();
            // The page is told at once.
            self.looked = None;
        }
        true
    }

    /// The switch, when it is due.
    fn act(
        &mut self,
        scenes: &Scenes,
        site: (&Store, &Changes, &Shared),
        c: &Config,
        pulses: &Receiver<Pulse>,
    ) {
        let Some(w) = self
            .watched
            .clone()
            .filter(|_| self.watch.silent >= c.after_s)
        else {
            return;
        };
        let under = self.switched.clone();
        let went = scenes.go_back(site, c, &w, &under, || {
            // What came while the lock was waited for.
            while let Ok(p) = pulses.try_recv() {
                self.hear(&p);
            }
            self.watch.silent >= c.after_s && !self.watch.stale(Instant::now())
        });
        let mut stuck = None;
        match went {
            Ok(Went::Back) => {
                warn!(back = %c.back, "standby: went back");
                scenes.standby.say(|said| said.partly.clear());
            }
            Ok(Went::Partly(m)) => scenes.standby.say(|said| said.partly = m),
            Ok(Went::Over(why)) => {
                info!(source = %w.source, why, "standby: silent, nothing to do");
            }
            Ok(Went::Later(m)) | Err(m) => {
                self.log(&m);
                if self.watch.silent >= GIVE_UP {
                    warn!(source = %w.source, "standby: given up until it is heard again");
                }
                stuck = Some((unix_now(), m));
            }
        }
        if stuck.is_none() || self.watch.silent >= GIVE_UP {
            self.watch.reset();
            self.looked = None;
        }
        scenes.standby.say(|said| said.stuck = stuck);
    }

    /// Says why nothing goes back in the log, once for as long as it is so.
    fn log(&mut self, why: &str) {
        if self.logged != why {
            warn!(%why, "standby: cannot go back by itself");
            why.clone_into(&mut self.logged);
        }
    }
}
