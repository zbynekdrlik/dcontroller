//! The venue's box judges by itself and keeps its alarms (#259 step 5,
//! design comment 7892129919). A loop of its own takes the readers' live
//! state every [`EVERY`] (no page open, no request to any machine); while
//! a production runs ([`production`]) [`judge`] says what is wrong, without
//! one only which clock has lost its lock for ten minutes, and
//! one tracker ([`track`]) makes of it alarms with a start and an end, a
//! row each in the history DB ([`store`]). `GET /api/alarms` gives the
//! open ones and those of the last days; every page shows the open ones.
//! Nothing here tells anybody.
//!
//! Locks: each reader's state is copied out under its own lock and let go
//! before the next is taken, the DB is asked with no reader's lock held
//! (the video reader writes the DB under its own), and what the page reads
//! is put there last.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use mcontrol_api as api;
use serde::Deserialize;
use tracing::{debug, error, info, warn};

use crate::history::{Store, unix_now};
use crate::{Shared, clocks, dante, dsync, readiness};

pub mod judge;
pub mod production;
pub mod store;
pub mod track;

use store::{After, WINDOW_S};
use track::{At, Look, Step, Tracker, Verdict};

/// How often the judge looks.
pub const EVERY: Duration = Duration::from_secs(5);
/// How long after the start a reader may take for its first answer: what
/// no reader has said by then counts as it stands.
pub const START: Duration = Duration::from_secs(120);
/// Why the alarms of a production that is over end.
pub const PRODUCTION_OVER: &str = "the production ended";
/// How long after a line was part of another alarm its reads still carry
/// what that one lost it: two reads.
const AFTERMATH: Duration = Duration::from_secs(2 * crate::video::READ_EVERY.as_secs());
/// A program that cuts has its pictures this long after its run began, s
/// (camera-box counts an OBS as settled after as long).
const STARTS_S: i64 = 60;
/// Restarts of one OBS at most this far apart, s, are one row.
const RESTARTS_APART_S: i64 = 600;
/// The production's read said nothing this long, or longer, is said.
const UNREAD_FROM: Duration = Duration::from_secs(10);
/// How often the time of a look is written while an alarm is open.
const JUDGED_EVERY: Duration = Duration::from_secs(60);
/// The starts and ends kept for a DB that takes none now.
const QUEUE_MOST: usize = 1000;

/// `[alarms]` in the box's config. Without it nothing is judged.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub production: production::Read,
}

/// The Dante devices listed in this run, and when each was last listed:
/// those gone go to the judge with how long ago (#259).
#[derive(Debug, Default)]
pub struct Vanished {
    last: HashMap<String, Duration>,
}

impl Vanished {
    /// The devices listed at `up`; those listed before and not now, each
    /// with how long ago it was last listed.
    pub fn look(&mut self, listed: &[String], up: Duration) -> Vec<(String, Duration)> {
        let now: Vec<String> = listed.iter().map(|n| n.to_ascii_lowercase()).collect();
        for n in &now {
            self.last.insert(n.clone(), up);
        }
        self.last
            .iter()
            .filter(|(n, _)| !now.contains(n))
            .map(|(n, at)| (n.clone(), up.saturating_sub(*at)))
            .collect()
    }
}

/// What the judge last said, for the page.
#[derive(Debug, Default)]
struct Said {
    looked: Option<Instant>,
    production: Option<api::Production>,
    /// How long the production's read has said nothing.
    unread: Option<Duration>,
    /// Whether the stream's service says now that it is on the air; `None`:
    /// the config names nothing that says it.
    on_air: Option<bool>,
    open: Vec<api::Alarm>,
}

/// The box's `[alarms]` and what the judge last said.
#[derive(Debug, Default)]
pub struct Alarms {
    config: Option<Config>,
    /// The host the video node list is read from: the box that serves it
    /// off is one fault with what runs on it.
    list_host: Option<String>,
    said: RwLock<Said>,
}

impl Alarms {
    pub fn new(config: Option<Config>, video_nodes_url: Option<&str>) -> Self {
        Self {
            config,
            list_host: video_nodes_url
                .and_then(crate::video::url_host)
                .map(str::to_owned),
            said: RwLock::default(),
        }
    }

    /// The production as the judge last said it; `None` without `[alarms]`
    /// and before its first look.
    pub fn production(&self) -> Option<api::Production> {
        self.said
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .production
    }

    /// The read that says a production runs, as the config names it.
    pub(crate) fn production_read(&self) -> Option<&production::Read> {
        self.config.as_ref().map(|c| &c.production)
    }

    /// A production is to be read here and was not looked at since the
    /// start: nobody can say yet that none runs (#406).
    pub fn not_looked(&self) -> bool {
        self.config.is_some() && self.production().is_none()
    }

    /// The answer of `GET /api/alarms` at `now`, the ended ones apart.
    fn answer(&self, now: Instant) -> api::Alarms {
        let said = self.said.read().unwrap_or_else(|e| e.into_inner());
        api::Alarms {
            production: said.production,
            on_air: said.on_air,
            judged_s: said
                .looked
                .map(|t| now.saturating_duration_since(t).as_secs()),
            open: said.open.clone(),
            // Its own reads every 2 s: a few missed are no silence.
            unread_s: said
                .unread
                .filter(|d| *d >= UNREAD_FROM)
                .map(|d| d.as_secs()),
            ..api::Alarms::default()
        }
    }
}

/// Starts the judge; nothing runs without `[alarms]`.
pub fn start(s: Shared, stop: Arc<AtomicBool>) {
    let Some(cfg) = s.alarms.config.clone() else {
        info!("alarms: none configured (`[alarms]`), nothing judged");
        return;
    };
    info!(production = ?cfg.production, "alarms: judging");
    // Its age grows from here even when it never gets to look.
    s.alarms
        .said
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .looked = Some(Instant::now());
    std::thread::Builder::new()
        .name("alarms".into())
        .spawn(move || {
            let mut judge = Judge::new(cfg, Instant::now());
            while !stop.load(Ordering::Relaxed) {
                judge.look(&s, Instant::now(), unix_now());
                let until = Instant::now() + EVERY;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    // Right after a start: the locks answer nothing until the
                    // production is known, and a program that works under one
                    // stops without an answer (#406).
                    if judge.can_tell_now(&s, Instant::now(), unix_now()) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("spawn the alarms' judge");
}

/// The judge between two looks.
pub struct Judge {
    cfg: Config,
    begun: Instant,
    /// `None` until the open alarms of the server before were read.
    track: Option<(production::Watch, Tracker)>,
    production: Option<api::Production>,
    /// Whether the stream is on the air (`on_air`, #422).
    stream: production::Stream,
    /// When the production was seen to begin, and when each line and
    /// camera was last part of another alarm: what it lost up to then is
    /// no alarm of its own. Kept for the window a loss counts in.
    began: Option<At>,
    parts: HashMap<String, At>,
    /// The video nodes left out of the Map (#182), as last read.
    left_out: Vec<String>,
    /// When the DB last got the time of this look, while alarms are open.
    judged: Option<Duration>,
    /// Each box's program that cuts and its run, as last read.
    runs: HashMap<String, (&'static str, String)>,
    /// When (unix) a new run of it was first read.
    started: HashMap<String, i64>,
    /// Its restarts in a row within 10 minutes of each other (the newest's
    /// unix time, how many).
    restarted: HashMap<String, (i64, u32)>,
    /// The Dante devices listed in this run, and where each was last.
    vanished: Vanished,
    dante_at: HashMap<String, String>,
    /// Starts and ends the DB has not taken yet, oldest first.
    unstored: VecDeque<Step>,
    /// The DB's error as last said in the log, and whether this look met
    /// one.
    failing: Option<String>,
    failed: bool,
}

impl Judge {
    pub fn new(cfg: Config, begun: Instant) -> Self {
        Self {
            cfg,
            begun,
            track: None,
            production: None,
            stream: production::Stream::default(),
            began: None,
            parts: HashMap::new(),
            left_out: Vec::new(),
            judged: None,
            runs: HashMap::new(),
            started: HashMap::new(),
            restarted: HashMap::new(),
            vanished: Vanished::default(),
            dante_at: HashMap::new(),
            unstored: VecDeque::new(),
            failing: None,
            failed: false,
        }
    }

    /// The production is not known yet and what says it has answered.
    fn can_tell_now(&self, s: &Shared, now: Instant, unix: i64) -> bool {
        if self.production.is_some() || self.track.is_none() {
            return false;
        }
        let services = s.services.snapshot(now);
        let up = now.saturating_duration_since(self.begun);
        (self.says(self.stream, s, &services, up, unix).1).is_some()
    }

    /// What is known of the `stream` now, and what the production's service
    /// says and how old that is: an event outside the plan is a production
    /// only while the stream is on the air (`on_air`, #422). What nobody can
    /// say hides none, but right after the start it is waited for.
    fn says(
        &self,
        mut stream: production::Stream,
        s: &Shared,
        services: &[api::service::Service],
        up: Duration,
        unix: i64,
    ) -> (production::Stream, Option<(bool, Duration)>) {
        let read = &self.cfg.production;
        let answer = read.answer(services);
        // Until it answered, an event of before the start may still run.
        let event = answer.is_none_or(|(says, _)| says);
        let obs = read.obs(services);
        let known = stream.look(read.streams(services), event, obs, up);
        if !event || read.on_air.is_none() || crate::events::runs(s, unix) {
            return (stream, answer);
        }
        let on_air = match known {
            None if obs == production::Obs::Untold && up < START => None,
            known => Some(known.unwrap_or(true)),
        };
        (stream, answer.zip(on_air).map(|((_, age), on)| (on, age)))
    }

    /// One look at `now` (`unix` by the wall clock): the readers' state
    /// judged, what started and ended said in the log, stored, and the
    /// open alarms put where the page reads them.
    pub fn look(&mut self, s: &Shared, now: Instant, unix: i64) {
        let up = now.saturating_duration_since(self.begun);
        if self.track.is_none() {
            let open = s.history.open_alarms();
            let Some(open) = self.kept(open) else { return };
            let Some(judged) = self.kept(s.history.last_judged()) else {
                return;
            };
            if !open.is_empty() {
                info!(
                    open = open.len(),
                    judged, "alarms: open from before the start"
                );
            }
            // A clock's alarm of a time without a production says nothing
            // of one.
            let ran = open.iter().any(|a| a.production == api::Production::On);
            let watch = production::Watch::new(ran);
            self.stream = production::Stream::new(ran);
            self.track = Some((watch, Tracker::restored(open).judged(judged)));
        }
        let Some((mut watch, mut tracker)) = self.track.take() else {
            return;
        };
        let services = s.services.snapshot(now);
        if let Some(names) = self.kept(s.history.left_out()) {
            self.left_out = names;
        }
        let mut video = readiness::video_now(&s.video);
        video.left_out.clone_from(&self.left_out);
        let (stream, answer) = self.says(self.stream, s, &services, up, unix);
        self.stream = stream;
        let production = watch.look(answer, up);
        if production != self.production {
            let was = self
                .production
                .map_or("not known yet", api::Production::word);
            let is = production.map_or("not known yet", api::Production::word);
            info!(production = is, was, "alarms: production");
            // Begun now: what was lost before is no loss of it. A first
            // answer after the start says nothing of when it began.
            let was_off = matches!(
                self.production,
                Some(api::Production::Off | api::Production::Unknown)
            );
            if production == Some(api::Production::On) && was_off {
                self.began = Some(At { up, unix });
            }
            self.production = production;
        }
        let restarts = self.restarts(&video, production, unix);
        let starting = self.starting(unix);
        let on_air = self.cfg.production.on_air(&services);
        let listed = dante::listed(&s.dante, now);
        let names: Vec<String> = listed
            .devices
            .devices
            .iter()
            .map(|d| d.name.clone())
            .collect();
        let dante_gone = self.vanished.look(&names, up);
        for d in &listed.devices.devices {
            self.dante_at
                .insert(d.name.to_ascii_lowercase(), d.address.clone());
        }
        // While a "no" waits to end the production nothing new starts: the
        // crew switches the rig off after the event.
        tracker.set_starts(!watch.ending());
        let steps = match production {
            // Not known yet, right after the start: no look.
            None => Vec::new(),
            Some(p) => {
                // Without a production (or with a service that never said,
                // #259) only the clocks are judged.
                let on = p == api::Production::On;
                let (losses, history) = if on {
                    let losses = s.history.losses(unix, &self.after(up));
                    let history = losses
                        .as_ref()
                        .err()
                        .cloned()
                        .or_else(|| self.failing.clone());
                    (self.kept(losses), history)
                } else {
                    (None, None)
                };
                let reads = judge::Reads {
                    ran: up,
                    services,
                    links: readiness::links::now(&s.switches),
                    dante: listed,
                    video,
                    losses,
                    receives: crate::losses::snapshot(&s.losses, now).nodes,
                    list_host: s.alarms.list_host.clone(),
                    clocks: api::Clocks {
                        services: dsync::snapshot(&s.dsync, now),
                        ..clocks::snapshot(&s.clocks, now)
                    },
                    clocks_silent: clocks::silent(&s.clocks, now),
                    production_service: crate::services::address(&self.cfg.production.service).ok(),
                    production_silent: watch.silent(up),
                    history,
                    unix,
                    restarts,
                    starting,
                    dante_gone,
                    dante_at: self.dante_at.clone(),
                };
                let at = At { up, unix };
                let mut steps = if on {
                    Vec::new()
                } else {
                    tracker.end_production(PRODUCTION_OVER, unix)
                };
                let open: Vec<String> = tracker.open().into_iter().map(|a| a.key).collect();
                let look = if on {
                    judge::judge(&s.readiness.entries, &reads, &open)
                } else {
                    judge::clocks_alone(&reads, &open)
                };
                steps.extend(tracker.look(&look, at, p));
                if on {
                    self.remember_parts(&look, &tracker, at);
                }
                steps
            }
        };
        for step in steps {
            match &step {
                Step::Started(a) => warn!(key = %a.key, project = %a.project, since = a.start,
                    production = a.production.word(), "alarm started: {}", a.words),
                Step::Ended(a) => info!(key = %a.key, project = %a.project, since = a.start,
                    end = a.end, reason = a.reason.as_deref(), "alarm ended: {}", a.last),
            }
            self.unstored.push_back(step);
        }
        self.store(&s.history);
        // When it last looked at what is open, once a minute: the end of
        // what is over by the next start (#259).
        // A new row carries its start as judged.
        let open = tracker.open();
        if open.is_empty() {
            self.judged = None;
        } else if self.judged.is_none() {
            self.judged = Some(up);
        } else if self
            .judged
            .is_some_and(|t| up.saturating_sub(t) >= JUDGED_EVERY)
        {
            let done = s.history.judged(unix);
            if self.kept(done).is_some() {
                self.judged = Some(up);
            }
        }
        if !std::mem::take(&mut self.failed) && self.failing.take().is_some() {
            info!("alarms: the history DB answers again");
        }
        let mut said = s.alarms.said.write().unwrap_or_else(|e| e.into_inner());
        *said = Said {
            looked: Some(now),
            production,
            unread: watch.unread(up),
            on_air,
            open,
        };
        drop(said);
        self.track = Some((watch, tracker));
        debug!(ms = now.elapsed().as_millis() as u64, "alarms: looked");
    }

    /// The reads whose losses count at `up`: those of this production, and
    /// of a line or a camera those after it was part of another alarm. A
    /// time is kept for the window alone, by the monotonic clock, so a wall
    /// clock set back hides nothing for longer.
    fn after(&mut self, up: Duration) -> After {
        let window = Duration::from_secs(WINDOW_S.unsigned_abs()) + AFTERMATH;
        let counts = |at: &At| up.saturating_sub(at.up) <= window;
        self.began = self.began.filter(counts);
        self.parts.retain(|_, at| counts(at));
        let aftermath = i64::try_from(AFTERMATH.as_secs()).unwrap_or(0);
        After {
            all: self.began.map_or(0, |at| at.unix),
            of: self
                .parts
                .iter()
                .map(|(conn, at)| (conn.clone(), at.unix + aftermath))
                .collect(),
        }
    }

    /// Keeps when each line's and camera's loss was part of another open
    /// alarm, by the name its reads are stored under. Part of a fault too
    /// short to be an alarm, the loss is still its own.
    fn remember_parts(&mut self, look: &Look, tracker: &Tracker, at: At) {
        for (key, v) in look {
            let conn = match key.split_once(':') {
                Some(("lost", id)) => id.to_owned(),
                Some(("capture", node)) => crate::video::capture_id(node),
                _ => continue,
            };
            if matches!(v, Verdict::Part(of) if tracker.is_open(of)) {
                self.parts.insert(conn, at);
            }
        }
    }

    /// The OBS boxes whose run changed since the last look, during a
    /// production, each with when and how many in a row 10 minutes apart at
    /// most; every box's run is kept, a production or not.
    fn restarts(
        &mut self,
        video: &api::VideoReport,
        production: Option<api::Production>,
        unix: i64,
    ) -> Vec<(String, i64, u32)> {
        let mut out = Vec::new();
        for (n, app) in video.nodes.iter().filter_map(|n| Some((n, n.cuts()?))) {
            let Some(run) = &n.run_id else { continue };
            let was = self.runs.insert(n.name.clone(), (app, run.clone()));
            if was.as_ref().is_some_and(|w| *w != (app, run.clone())) {
                self.started.insert(n.name.clone(), unix);
            }
            // A strih that goes from OBS to vswitcher or back (#329) started
            // neither again, though each comes with a new run.
            if was.as_ref().is_some_and(|w| w.0 != app) {
                self.restarted.remove(&n.name);
                continue;
            }
            if was.is_none_or(|w| w.1 == *run) || production != Some(api::Production::On) {
                continue;
            }
            let count = match self.restarted.get(&n.name) {
                Some((at, count)) if unix - at <= RESTARTS_APART_S => count + 1,
                _ => 1,
            };
            self.restarted.insert(n.name.clone(), (unix, count));
            info!(node = %n.name, run = %run, count, app, "alarms: started again");
            out.push((n.name.clone(), unix, count));
        }
        out
    }

    /// The boxes whose program that cuts began a run in the last minute.
    fn starting(&self, unix: i64) -> Vec<String> {
        let new = self
            .started
            .iter()
            .filter(|(_, at)| unix - **at <= STARTS_S);
        new.map(|(node, _)| node.clone()).collect()
    }

    /// Writes what is not stored yet, in its order; what the DB does not
    /// take is tried again at the next look.
    fn store(&mut self, history: &Store) {
        while let Some(step) = self.unstored.front() {
            let done = match step {
                Step::Started(a) => history.open_alarm(a),
                Step::Ended(a) => history.end_alarm(a),
            };
            if self.kept(done).is_none() {
                break;
            }
            self.unstored.pop_front();
        }
        while self.unstored.len() > QUEUE_MOST {
            error!(step = ?self.unstored.pop_front(), "alarms: never stored, dropped");
        }
    }

    /// A DB answer, its error said once while it stays the same.
    fn kept<T>(&mut self, r: Result<T, String>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.failed = true;
                if self.failing.as_ref() != Some(&e) {
                    error!(error = %e, "alarms: the history DB failed");
                    self.failing = Some(e);
                }
                None
            }
        }
    }
}

/// `GET /api/alarms`: the open alarms as the judge last said them, and
/// those that ended in the last [`api::ALARMS_DAYS`] days from the DB,
/// whose error never hides the open ones.
pub async fn route(State(s): State<Shared>) -> Result<axum::Json<api::Alarms>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let mut all = s.alarms.answer(Instant::now());
        if s.alarms.config.is_none() {
            return all;
        }
        let since = unix_now() - api::ALARMS_DAYS * 86_400;
        match s.history.ended_alarms(since, api::ALARMS_MOST) {
            Ok(ended) => all.ended = ended,
            Err(e) => {
                error!(error = %e, "alarms: the ended ones not read");
                all.error = Some(e);
            }
        }
        all
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        error!(error = %e, "alarms: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

#[cfg(test)]
mod tests;
