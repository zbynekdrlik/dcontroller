//! What is wrong with the venue now (#259 step 5), from the readers' live
//! state: pure, one verdict per thing judged, nothing said of a thing no
//! reader can tell now (not asked yet, its reader stuck, its machine
//! silent): a silence is the alarm of the thing that is silent, never an
//! old good value and never the end of another alarm.
//!
//! One cause, one alarm: a box that does not answer has its lines, its
//! event entries and what another status says of it as its parts
//! ([`Verdict::Part`]).

use std::collections::BTreeMap;
use std::time::Duration;

use mcontrol_api as api;
use mcontrol_api::service as svc;

use super::START;
use super::store::{Lost, WINDOW_S};
use super::track::{Look, Verdict, Wrong};
use crate::dante::Listed;
use crate::readiness::{self, Entry, LINE_FRESH_S, links};

/// How old a read may get with its reader saying no error: a running
/// reader says one after three unanswered asks (about 100 s in a round
/// where everything is off), so past it the reader itself stands still.
pub const STUCK: Duration = Duration::from_secs(180);
/// How long discovery runs before a device it does not list is off.
pub const SETTLE: Duration = Duration::from_secs(60);
/// So many clocks without a lock at once, and at least half of those
/// heard, are one fault of the network's clock.
pub const CLOCKS: usize = 3;

/// The readers' state at one look, each with its own age.
#[derive(Debug, Clone, Default)]
pub struct Reads {
    /// Since when the judge runs.
    pub ran: Duration,
    pub services: Vec<svc::Service>,
    /// The switches as last read (the event's links).
    pub links: links::Links,
    pub dante: Listed,
    /// The video network live (`readiness::video_now`), with the nodes
    /// left out of the Map.
    pub video: api::VideoReport,
    /// What each line and camera lost in the Map's newest window; `None`
    /// when the history DB did not give it.
    pub losses: Option<std::collections::HashMap<String, Lost>>,
    /// What each dstack device lost of what it receives (`/api/losses`).
    pub receives: Vec<api::losses::LossNode>,
    /// The host the video node list is read from.
    pub list_host: Option<String>,
    pub clocks: api::Clocks,
    /// The age of the newest clock read of a Dante device, when two or
    /// more have been read (one alone may be off).
    pub clocks_silent: Option<Duration>,
    /// The service whose read says a production runs (its id), and for how
    /// long it has been silent since it said "yes".
    pub production_service: Option<String>,
    pub production_silent: Option<Duration>,
    /// The history DB's error, when it failed now.
    pub history: Option<String>,
    /// The wall clock's unix seconds at this look.
    pub unix: i64,
    /// The OBS boxes whose run changed at this look (OBS started again),
    /// each with when (unix) and how many times in a row, 10 minutes
    /// apart at most.
    pub restarts: Vec<(String, i64, u32)>,
    /// The boxes whose program that cuts began a run in the last minute:
    /// its pictures may still be on their way.
    pub starting: Vec<String>,
    /// The Dante devices listed earlier that are not now, each with how
    /// long ago it was last listed.
    pub dante_gone: Vec<(String, Duration)>,
    /// The address each Dante device of this run was last listed at, by its
    /// name in lower case: the PC of one that is gone.
    pub dante_at: std::collections::HashMap<String, String>,
}

/// A unix time by Bratislava's clock ([`api::clock::local`]), `HH:MM`.
pub fn local_hhmm(unix: i64) -> String {
    api::clock::local(unix).map_or_else(String::new, |t| {
        format!("{:02}:{:02}", t.hour(), t.minute())
    })
}

/// OBS started again (its run changed) during a production: an alarm of
/// its own, said at once and over 10 minutes later; one more within them
/// keeps the same row, with the count (#259: an OBS that crashed and was
/// back within 30 s was said nowhere).
fn restarts(r: &Reads, look: &mut Look) {
    for (n, app) in cutting(r).filter(|(n, _)| node_heard(n)) {
        let key = format!("restart:{}", n.name);
        let v = match r.restarts.iter().find(|(node, ..)| same(node, &n.name)) {
            Some((_, at, count)) => {
                let times = if *count > 1 {
                    format!(", {count} times in 10 min")
                } else {
                    String::new()
                };
                let words = format!(
                    "{app} on {} started again at {}{times}",
                    n.name,
                    local_hhmm(*at)
                );
                Verdict::Wrong(wrong(words, &project(Some(app)), RESTART))
            }
            None => Verdict::Over(""),
        };
        look.insert(key, v);
    }
}

/// OBS's own trouble on a box where it runs (its service answers, health
/// bad): its own alarm, which takes nothing; one about an input whose line
/// or camera has an alarm already is a part of that one (camera-box's words
/// name it: `Kamera cam2: …` or `Kamera 2: …`, `Program zo strih-snv: …`, `Vstup <name>: …`).
fn obs_trouble(r: &Reads, look: &mut Look) {
    for (node, s) in api::service::programs(Some(&r.video), &r.services) {
        let key = format!("obs:{node}");
        let gone = matches!(look.get(&format!("silent:{node}")), Some(Verdict::Wrong(_)));
        if gone || s.error.is_some() || secs(s.age_s) > STUCK {
            continue;
        }
        let Some(why) = s
            .problems
            .first()
            .filter(|_| s.health.as_deref() == Some("bad"))
        else {
            look.insert(key, Verdict::Over(""));
            continue;
        };
        let said = input_of(why, node, r).and_then(|c| {
            [
                format!("still:{}", c.id),
                format!("lost:{}", c.id),
                format!("capture:{}", c.from_name()),
            ]
            .into_iter()
            .find(|k| matches!(look.get(k), Some(Verdict::Wrong(_) | Verdict::Part(_))))
        });
        let v = said.map_or_else(
            || {
                let (app, whose) = cuts_on(node, r);
                Verdict::Wrong(Wrong {
                    read: at(api::ReadKind::Video, node),
                    ..wrong(format!("{app} on {node}: {why}"), &whose, SILENT)
                })
            },
            Verdict::Part,
        );
        look.insert(key, v);
    }
}

/// The input of `node` a problem in camera-box's words names.
fn input_of<'a>(problem: &str, node: &str, r: &'a Reads) -> Option<&'a api::VideoConn> {
    let (who, _) = problem.split_once(": ")?;
    let mut inputs = r
        .video
        .connections
        .iter()
        .filter(|c| same(&c.node, node) && c.direction == "in");
    if let Some(n) = who.strip_prefix("Kamera ") {
        inputs.find(|c| same(&c.source, n) || same(&c.source, &format!("cam{n}")))
    } else if let Some(from) = who.strip_prefix("Program zo ") {
        inputs.find(|c| same(&c.source, from))
    } else {
        let name = who.strip_prefix("Vstup ")?;
        inputs.find(|c| same(&c.sink_input, name))
    }
}

/// Most of the Dante devices vanishing within one minute, whenever that was
/// (three or more, at least as many as are still listed), is the Dante side lost (the switch
/// behind the box's card): one alarm, their event entries its parts. Those
/// of a PC whose mDNS hub is bad or silent left with it (#307).
fn dante(entries: &[Entry], r: &Reads, look: &mut Look) {
    let d = &r.dante;
    if !(d.devices.enabled && d.silent <= STUCK && d.ran >= SETTLE) {
        return;
    }
    // The most that left within one minute: one more leaving later is not
    // the end of it.
    let hubs = || heard_hubs(r);
    let with_hub = |name: &str| {
        let at = r.dante_at.get(&name.to_ascii_lowercase());
        at.is_some_and(|a| hubs().any(|h| h.state().0 == "bad" && h.on_pc(a)))
    };
    let since = |from: Duration| {
        let minute = from..=from + Duration::from_secs(60);
        let within = r.dante_gone.iter();
        let within = within.filter(|g| minute.contains(&g.1) && !with_hub(&g.0));
        within.map(|(name, _)| name.as_str()).collect::<Vec<_>>()
    };
    let gone = r.dante_gone.iter().map(|g| since(g.1));
    let gone = gone.max_by_key(Vec::len).unwrap_or_default();
    let listed = d.devices.devices.len();
    if gone.len() < CLOCKS || gone.len() < listed {
        look.insert(DANTE.to_owned(), Verdict::Over(""));
        return;
    }
    for e in entries {
        let read = e.read();
        let key = event_key(e);
        if read.kind == api::ReadKind::Device
            && gone.iter().any(|g| same(g, &read.target))
            && matches!(look.get(&key), Some(Verdict::Wrong(_)))
        {
            look.insert(key, Verdict::Part(DANTE.to_owned()));
        }
    }
    let words = format!(
        "Dante network: {} of {} devices gone",
        gone.len(),
        gone.len() + listed
    );
    look.insert(DANTE.to_owned(), Verdict::Wrong(wrong(words, OURS, SILENT)));
}

const DANTE: &str = "dante";

/// The project that can act on an app: its own name, but for those whose
/// repo is called otherwise. An app nobody heard yet is ours to look at.
fn project(app: Option<&str>) -> String {
    let app = app.unwrap_or("").trim().to_ascii_lowercase();
    match app.as_str() {
        "" => OURS,
        "vcapture" | "vdisplay" | "cambox" => "vstack",
        "intercom-hub" | "intercom-cambox" => "intercom",
        "strih-tally" | "cambox-tally" => "tally",
        "bkshading" | "bkshading-relay" => "shading",
        "dlisten" | "dsend" | svc::HUB_APP => "dstack",
        "machine" | "lipsync" => "mediabox",
        own => own,
    }
    .to_owned()
}

const OURS: &str = "dcontroller";
/// Who can act on what OBS receives, a camera's capture and a clock.
const OBS: &str = "obs";
const CAMERA: &str = "vstack";
const CLOCK: &str = "dsync";

/// The nodes that cut pictures, each with its program (OBS, or in its place
/// vswitcher, #329, or streamer, #434).
fn cutting(r: &Reads) -> impl Iterator<Item = (&api::VideoNode, &'static str)> {
    nodes(r).filter_map(|n| Some((n, n.cuts()?)))
}

/// The program that cuts on `node`, and the project that can act on it;
/// OBS where none is known.
fn cuts_on(node: &str, r: &Reads) -> (&'static str, String) {
    let n = r.video.nodes.iter().find(|n| same(&n.name, node));
    let app = n.and_then(api::VideoNode::cuts).unwrap_or("OBS");
    (app, project(Some(app)))
}

fn secs(age: Option<i64>) -> Duration {
    Duration::from_secs(age.map_or(0, |a| u64::try_from(a).unwrap_or(0)))
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn wrong(words: String, project: &str, (confirm, clear): (u64, u64)) -> Wrong {
    Wrong {
        words,
        project: project.to_owned(),
        read: None,
        confirm: Duration::from_secs(confirm),
        clear: Duration::from_secs(clear),
    }
}

fn at(kind: api::ReadKind, target: &str) -> Option<api::ReadyRead> {
    Some(api::ReadyRead {
        kind,
        target: target.to_owned(),
        pointer: None,
    })
}

/// How long each kind has to hold and to be over, seconds. The readers
/// wait too: a service, a node and a clock are silent after three
/// unanswered asks, a line's loss counts for the Map's 5 minutes.
const READER: (u64, u64) = (10, 30);
const SILENT: (u64, u64) = (15, 30);
const ENTRY: (u64, u64) = (60, 60);
const PRODUCTION: (u64, u64) = (30, 30);
const STILL: (u64, u64) = (30, 30);
const LOST: (u64, u64) = (10, 60);
/// The check itself has both ends read twice before it flags a connection.
const UNFED: (u64, u64) = (10, 30);
const CAPTURE: (u64, u64) = (30, 60);
const UNLOCKED: (u64, u64) = (20, 60);
/// How long a clock is without its lock before that is an alarm when no
/// production runs: a PC that starts finds it within minutes.
const ALONE: Duration = Duration::from_secs(600);
const RESTART: (u64, u64) = (0, 600);

/// A box that does not answer, and the alarm that says so.
struct Gone {
    key: String,
    /// The video node's name: its PC's, by the rig's naming. Empty for the
    /// node list itself, which names every node.
    name: String,
    host: Option<String>,
    /// Only the program that cuts does not run (the box answers): its
    /// service's id (empty: none); then only its own is its part.
    program: Option<String>,
    /// That program's Dante device, after the box's name.
    device: &'static str,
    /// Known only by its inputs, all of them standing still.
    still: bool,
}

impl Gone {
    /// The line ends at it or comes from it.
    fn line(&self, c: &api::VideoConn) -> bool {
        same(&self.name, &c.node) || same(&self.name, c.from_name())
    }

    /// A service that runs on it.
    fn service(&self, s: &svc::Service) -> bool {
        if let Some(id) = &self.program {
            return same(id, &s.id);
        }
        let here = |a: &str| self.host.as_deref().is_some_and(|h| same(h, a));
        here(&s.host)
            || svc::host_names(&s.host, &self.name)
            || s.machine
                .as_ref()
                .is_some_and(|m| same(&m.name, &self.name) || m.addresses.iter().any(|a| here(a)))
    }

    /// The Dante device `name` is of it (`<box>` or `<box>-…`, the rig's
    /// naming); of the program alone, its own (`<box>-obs`).
    fn device(&self, name: &str) -> bool {
        let own = |rest: &str| match &self.program {
            Some(_) => rest == self.device,
            None => rest.is_empty() || rest.starts_with('-'),
        };
        name.to_ascii_lowercase()
            .strip_prefix(&self.name.to_ascii_lowercase())
            .is_some_and(|rest| !self.name.is_empty() && own(rest))
    }

    /// The event's entry reads something of it: what runs on it, its Dante
    /// device (`<box>-…`), a line of it, or what another machine's status
    /// says under its name (`/cameras/cam2/control`).
    fn entry(&self, read: &api::ReadyRead, r: &Reads) -> bool {
        let t = read.target.as_str();
        match read.kind {
            api::ReadKind::Service => {
                r.services.iter().any(|s| same(&s.id, t) && self.service(s))
                    || (!self.name.is_empty()
                        && self.program.is_none()
                        && read
                            .pointer
                            .iter()
                            .flat_map(|p| p.split('/'))
                            .any(|step| same(step, &self.name)))
            }
            api::ReadKind::Video | api::ReadKind::Screen => {
                self.name.is_empty() || same(t, &self.name)
            }
            api::ReadKind::Device => self.device(t),
            api::ReadKind::VideoLine => match r.video.connections.iter().find(|c| c.id == t) {
                Some(c) => self.line(c),
                // Not reported: its id names the node (`jxs:<node>:…`).
                None => {
                    self.name.is_empty() || t.split(':').nth(1).is_some_and(|n| same(n, &self.name))
                }
            },
            // By the machine's address or its Dante device; of OBS alone, no
            // link is.
            api::ReadKind::Link => {
                self.program.is_none()
                    && (self.host.as_deref().is_some_and(|h| same(h, t)) || self.device(t))
            }
        }
    }
}

/// A video node the Map leaves out is no part of the rig (#182).
fn nodes(r: &Reads) -> impl Iterator<Item = &api::VideoNode> {
    r.video.nodes.iter().filter(|n| !r.video.left_out(&n.name))
}

/// Its error, when it was asked and did not answer.
fn node_gone(n: &api::VideoNode) -> Option<&str> {
    n.error.as_deref().filter(|e| *e != svc::NOT_ASKED)
}

/// It answered, and its reader still asks.
fn node_heard(n: &api::VideoNode) -> bool {
    n.error.is_none() && secs(n.age_s) <= STUCK
}

/// The video network was read once: the list, and every node it names.
fn video_read(r: &Reads) -> bool {
    let v = &r.video;
    !v.nodes.is_empty()
        && v.nodes
            .iter()
            .all(|n| n.error.as_deref() != Some(svc::NOT_ASKED))
}

/// Everything judged at one look; `open` the open alarms' keys, so one
/// whose thing is no longer there is said over.
pub fn judge(entries: &[Entry], r: &Reads, open: &[String]) -> Look {
    let mut look = Look::new();
    readers(r, &mut look);
    let mut gone = boxes(r, open, &mut look);
    event(entries, r, &mut gone, &mut look);
    hubs(entries, r, &gone, open, &mut look);
    let unstored = captures(r, &gone, &mut look) | lines(entries, r, &gone, &mut look);
    obs_trouble(r, &mut look);
    restarts(r, &mut look);
    clocks(r, &mut look);
    receives::receives(r, &mut look);
    unfed::unfed(r, &mut look);
    dante(entries, r, &mut look);
    production(entries, r, &mut look);
    history(r, unstored, &mut look);
    network(entries, r, &mut look);
    for key in open {
        if !look.contains_key(key)
            && let Some(why) = no_longer(key, entries, r)
        {
            look.insert(key.clone(), Verdict::Over(why));
        }
    }
    roots(&mut look);
    look
}

/// The clocks alone, without a production: the same rule and keys, with
/// [`ALONE`] to hold. An `open` one that nothing is heard of ends: its PC
/// may be switched off, and no production's end would ever close it.
pub fn clocks_alone(r: &Reads, open: &[String]) -> Look {
    let mut look = Look::new();
    clocks(r, &mut look);
    for v in look.values_mut() {
        if let Verdict::Wrong(w) = v {
            w.confirm = ALONE;
        }
    }
    for key in open {
        if r.ran >= START && !look.contains_key(key) {
            let why = no_longer(key, &[], r).unwrap_or("does not answer any more");
            look.insert(key.clone(), Verdict::Over(why));
        }
    }
    look
}

/// A part of a part is a part of its root.
fn roots(look: &mut Look) {
    let root = |look: &Look, mut key: String| {
        for _ in 0..8 {
            match look.get(&key) {
                Some(Verdict::Part(of)) => key = of.clone(),
                _ => break,
            }
        }
        key
    };
    let parts: Vec<(String, String)> = look
        .iter()
        .filter_map(|(k, v)| match v {
            Verdict::Part(of) => Some((k.clone(), of.clone())),
            _ => None,
        })
        .collect();
    for (key, of) in parts {
        let top = root(look, of);
        look.insert(key, Verdict::Part(top));
    }
}

/// The history DB: an error now, or reads of now it did not store (a line
/// or camera read a moment ago with no row since): what it lost cannot be
/// told, and that is the alarm.
fn history(r: &Reads, unstored: bool, look: &mut Look) {
    let words = match &r.history {
        Some(e) => Some(format!("history DB: {e}")),
        None => unstored.then(|| "history DB: video reads not stored".to_owned()),
    };
    let v = words.map_or(Verdict::Over(""), |w| {
        Verdict::Wrong(wrong(w, OURS, READER))
    });
    look.insert("reader:history".to_owned(), v);
}

/// How long its service may be silent after a "yes", s.
const SILENT_AFTER_YES_S: u64 = super::production::SILENT_AFTER_YES.as_secs();

/// The service that says a production runs, during one: its own health in
/// trouble (stream OBS not streaming, #259: restreamer said it, nothing
/// read it), or silent [`SILENT_AFTER_YES_S`] after its "yes". Silent and
/// an event entry of it already said: a part of that.
fn production(entries: &[Entry], r: &Reads, look: &mut Look) {
    let Some(id) = &r.production_service else {
        return;
    };
    let Some(s) = r.services.iter().find(|s| same(&s.id, id)) else {
        return;
    };
    let key = format!("production:{}", s.id);
    let name = s.app.clone().unwrap_or_else(|| s.id.clone());
    let who = project(s.app.as_deref());
    let v = match s.error.as_deref() {
        Some(e) if e == svc::NOT_ASKED => return,
        Some(_) => {
            let silent = r.production_silent.unwrap_or_default().as_secs();
            if silent <= SILENT_AFTER_YES_S {
                return;
            }
            let said = entries
                .iter()
                .filter(|e| {
                    e.read().kind == api::ReadKind::Service && same(&e.read().target, &s.id)
                })
                .map(event_key)
                .find(|k| matches!(look.get(k), Some(Verdict::Wrong(_) | Verdict::Part(_))));
            match said {
                Some(k) => Verdict::Part(k),
                None => Verdict::Wrong(wrong(
                    format!("{name}: production not read for {} min", silent / 60),
                    &who,
                    PRODUCTION,
                )),
            }
        }
        None if secs(s.age_s) > STUCK => return,
        None => {
            let trouble = match s.health.as_deref() {
                Some("bad") => Some(
                    s.problems
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "health bad".to_owned()),
                ),
                Some("warn") => s.problems.first().cloned(),
                _ => None,
            };
            trouble.map_or(Verdict::Over(""), |t| {
                Verdict::Wrong(wrong(format!("{name}: {t}"), &who, PRODUCTION))
            })
        }
    };
    look.insert(key, v);
}

/// Most of what answered falling silent at once is the box's own link, or
/// the network between: one alarm, the silence of each its part. Silent are
/// those asked with no answer whose last answer came within a minute of the
/// newest such; [`CLOCKS`] of them or more, at least as many as answer.
fn network(entries: &[Entry], r: &Reads, look: &mut Look) {
    let all = r
        .services
        .iter()
        .map(|s| (s.id.as_str(), s.error.as_deref(), s.age_s))
        .chain(nodes(r).map(|n| (n.name.as_str(), n.error.as_deref(), n.age_s)))
        .chain(
            r.clocks
                .services
                .iter()
                .filter(|n| !n.may_be_off)
                .map(|n| (n.node.as_str(), n.error.as_deref(), n.age_s)),
        );
    let mut heard = 0;
    let mut silent: Vec<(&str, Duration)> = Vec::new();
    for (id, error, age) in all {
        match error {
            None if secs(age) <= STUCK => heard += 1,
            Some(e) if e != svc::NOT_ASKED && age.is_some() => silent.push((id, secs(age))),
            _ => {}
        }
    }
    if heard == 0 && silent.is_empty() {
        // Nothing asked yet, or every reader stands still: nobody can tell.
        return;
    }
    let newest = silent.iter().map(|(_, a)| *a).min();
    let deaf: Vec<&str> = silent
        .iter()
        .filter(|(_, a)| newest.is_some_and(|n| *a <= n + Duration::from_secs(60)))
        .map(|(id, _)| *id)
        .collect();
    if deaf.len() < CLOCKS || deaf.len() < heard {
        look.insert(NETWORK.to_owned(), Verdict::Over(""));
        return;
    }
    let words = format!(
        "mcontrol hears nothing from {} of {}",
        deaf.len(),
        deaf.len() + heard
    );
    let is = |id: &str| deaf.iter().any(|d| same(d, id));
    let node_of = |id: &str| {
        r.video
            .connections
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.node.clone())
            .or_else(|| id.split(':').nth(1).map(str::to_owned))
    };
    let mut parts: Vec<String> = Vec::new();
    for (key, v) in look.iter() {
        if !matches!(v, Verdict::Wrong(_)) {
            continue;
        }
        let ours =
            match key.split_once(':') {
                Some(("silent", n)) => r
                    .video
                    .nodes
                    .iter()
                    .any(|x| same(&x.name, n) && node_gone(x).is_some() && is(n)),
                Some(("production" | "mdns-hub", id)) => is(id),
                Some(("event", name)) => entries
                    .iter()
                    .find(|e| e.name.trim() == name)
                    .is_some_and(|e| {
                        let read = e.read();
                        match read.kind {
                            api::ReadKind::Service
                            | api::ReadKind::Video
                            | api::ReadKind::Screen => is(&read.target),
                            api::ReadKind::VideoLine => {
                                node_of(&read.target).is_some_and(|n| is(&n))
                            }
                            api::ReadKind::Device | api::ReadKind::Link => false,
                        }
                    }),
                _ => key == "list",
            };
        if ours {
            parts.push(key.clone());
        }
    }
    for key in parts {
        look.insert(key, Verdict::Part(NETWORK.to_owned()));
    }
    look.insert(
        NETWORK.to_owned(),
        Verdict::Wrong(wrong(words, OURS, SILENT)),
    );
}

const NETWORK: &str = "network";

/// A reader that stands still: what it last read says nothing of now.
fn readers(r: &Reads, look: &mut Look) {
    let stuck = |reads: &mut dyn Iterator<Item = (Option<&str>, Option<i64>)>| {
        let mut asked = false;
        let mut any = false;
        for (error, age) in reads {
            any = true;
            if error.is_none() && secs(age) > STUCK {
                return true;
            }
            asked |= error != Some(svc::NOT_ASKED);
        }
        any && !asked && r.ran > STUCK
    };
    let services = stuck(&mut r.services.iter().map(|s| (s.error.as_deref(), s.age_s)));
    let video = stuck(&mut r.video.nodes.iter().map(|n| (n.error.as_deref(), n.age_s)));
    let dsync = stuck(
        &mut r
            .clocks
            .services
            .iter()
            .map(|n| (n.error.as_deref(), n.age_s)),
    );
    let d = &r.dante.devices;
    let dante = if d.interface.is_none() || (d.enabled && r.dante.silent <= STUCK) {
        None
    } else if d.enabled {
        Some("Dante network: not read".to_owned())
    } else {
        let why = d.error.as_deref().unwrap_or("not started");
        Some(format!("Dante discovery does not run: {why}"))
    };
    let clocks = r.clocks_silent.is_some_and(|s| s > STUCK);
    for (key, words) in [
        (
            "services",
            services.then(|| "rig services: not read".to_owned()),
        ),
        ("video", video.then(|| "video network: not read".to_owned())),
        (
            "dsync",
            dsync.then(|| "dsync services: not read".to_owned()),
        ),
        (
            "clocks",
            clocks.then(|| "device clocks: not read".to_owned()),
        ),
        ("dante", dante),
        (
            "switches",
            r.links
                .switches
                .iter()
                .any(|s| s.stuck)
                .then(|| "switch ports: not read".to_owned()),
        ),
    ] {
        let v = words.map_or(Verdict::Over(""), |w| {
            Verdict::Wrong(wrong(w, OURS, READER))
        });
        look.insert(format!("reader:{key}"), v);
    }
}

/// The OBS boxes, and the node list itself while it was never read (its
/// nodes are not known then); the silent ones are given back.
fn boxes(r: &Reads, open: &[String], look: &mut Look) -> Vec<Gone> {
    let mut gone = Vec::new();
    for (n, app) in cutting(r) {
        let whose = project(Some(app));
        let key = format!("silent:{}", n.name);
        let device = match app {
            api::VSWITCHER => "-vswitcher",
            api::STREAMER => "-streamer",
            _ => "-obs",
        };
        let down = match node_gone(n) {
            Some(e) => program_alone(n, app, e, r),
            None if node_heard(n) => obs_down(n, app, r),
            None => None,
        };
        if let Some(Down {
            words,
            program,
            still,
        }) = down
        {
            let mut w = wrong(words, &whose, SILENT);
            w.read = at(api::ReadKind::Video, &n.name);
            look.insert(key.clone(), Verdict::Wrong(w));
            gone.push(Gone {
                key,
                name: n.name.clone(),
                host: None,
                program: Some(program),
                device,
                still,
            });
        } else if let Some(e) = node_gone(n) {
            let mut w = wrong(format!("{}: no answer: {e}", n.name), &whose, SILENT);
            w.read = at(api::ReadKind::Video, &n.name);
            look.insert(key.clone(), Verdict::Wrong(w));
            gone.push(Gone {
                key,
                name: n.name.clone(),
                host: n.host.clone(),
                program: None,
                device: "",
                still: false,
            });
        } else if node_heard(n) {
            look.insert(key, Verdict::Over(""));
        }
    }
    // An OBS known only by its still inputs, every one of them from another
    // box that is gone or starts again, is no fault of its own (strih's OBS
    // off took both of stream's, #259), unless it was said before that. One
    // by one, so of two boxes that take from each other one stays.
    let mut i = 0;
    while i < gone.len() {
        let g: &Gone = &gone[i];
        let taken = g.still
            && !open.contains(&g.key)
            && source_of(&g.name, r).is_some_and(|s| {
                gone.iter().any(|x| same(&x.name, s)) || r.starting.iter().any(|x| same(x, s))
            });
        if taken {
            look.insert(g.key.clone(), Verdict::Over(""));
            gone.remove(i);
        } else {
            i += 1;
        }
    }
    let unread = r.video.discovery_error.as_ref();
    match unread.filter(|_| r.video.nodes.is_empty()) {
        Some(e) => {
            let key = "list".to_owned();
            let words = format!("video node list: not read: {e}");
            look.insert(key.clone(), Verdict::Wrong(wrong(words, OBS, SILENT)));
            gone.push(Gone {
                key,
                name: String::new(),
                host: r.list_host.clone(),
                program: None,
                device: "",
                still: false,
            });
        }
        None if !r.video.nodes.is_empty() => {
            look.insert("list".to_owned(), Verdict::Over(""));
        }
        None => {}
    }
    gone
}

/// A box read from its vswitcher (#329) or streamer (#434) falls silent with
/// that program, where the follower of OBS's log answers on: while another
/// service of that PC answers, the program alone is gone; while its own
/// status does, only what comes to it is not read (`e`: why). As [`obs_down`].
fn program_alone(n: &api::VideoNode, app: &str, e: &str, r: &Reads) -> Option<Down> {
    if n.kind.eq_ignore_ascii_case(api::OBS) {
        return None;
    }
    let here = |s: &&svc::Service| {
        n.host.as_deref().is_some_and(|h| same(h, &s.host))
            || s.machine.as_ref().is_some_and(|m| same(&m.name, &n.name))
    };
    let own = |s: &&svc::Service| s.app.as_deref().is_some_and(|a| same(a, app));
    let up = |s: &svc::Service| s.error.is_none() && secs(s.age_s) <= STUCK;
    let there = || r.services.iter().filter(here);
    let words = if there().any(|s| own(&s) && up(s)) {
        format!("{app} on {}: what comes to it is not read: {e}", n.name)
    } else if there().any(up) {
        format!("{app} on {} does not run", n.name)
    } else {
        return None;
    };
    Some(Down {
        words,
        program: there().find(own).map(|s| s.id.clone()).unwrap_or_default(),
        still: false,
    })
}

/// A program that cuts and does not run, on a box that answers.
struct Down {
    words: String,
    /// Its service's id (empty: none).
    program: String,
    /// Known only by its inputs, all of them standing still.
    still: bool,
}

/// OBS on an OBS box whose node answers (#259: the node's port is
/// camera-box's follower, which answers on while OBS is down, and serves
/// OBS's own status too): that status (`app: obs`, `service::programs`)
/// silent, or saying OBS is off (`off` and `bad` is one that runs though it
/// is switched off), or every input of it that counts frames
/// ([`STILL_INPUTS`] or more) standing still, whatever the status says: a
/// crash is in it only once OBS's log was silent for 30 s. Any other trouble
/// it says is said apart and takes nothing (`obs_trouble`).
fn obs_down(n: &api::VideoNode, app: &str, r: &Reads) -> Option<Down> {
    let program = api::service::programs(Some(&r.video), &r.services)
        .into_iter()
        .find(|(node, _)| same(node, &n.name))
        .map(|(_, s)| s);
    if let Some(s) = program {
        let how = match s.error.as_deref() {
            Some(e) if e != svc::NOT_ASKED => Some("does not answer"),
            None if s.off() && s.health.as_deref() != Some("bad") && secs(s.age_s) <= STUCK => {
                Some("is off")
            }
            _ => None,
        };
        if let Some(how) = how {
            return Some(Down {
                words: format!("{app} on {} {how}", n.name),
                program: s.id.clone(),
                still: false,
            });
        }
    }
    let inputs: Vec<&api::VideoConn> = pictures_into(&n.name, r)
        .filter(|c| c.counts_received && line_told(c, r))
        .collect();
    (inputs.len() >= STILL_INPUTS && inputs.iter().all(|c| c.received == Some(0))).then(|| Down {
        words: format!("{app} on {}: no input receives frames", n.name),
        program: program.map(|s| s.id.clone()).unwrap_or_default(),
        still: true,
    })
}

/// The video inputs of the box `node`.
fn pictures_into<'a>(node: &str, r: &'a Reads) -> impl Iterator<Item = &'a api::VideoConn> {
    let node = node.to_owned();
    let of = r.video.connections.iter();
    of.filter(move |c| same(&c.node, &node) && c.direction == "in" && c.kind != "dante")
}

/// The one other box that cuts and that every input of `node` naming its
/// source comes from, while each of those stands still. An input that names
/// none (an NDI one) tells nothing.
fn source_of<'a>(node: &str, r: &'a Reads) -> Option<&'a str> {
    let mut whose: Option<&str> = None;
    for c in pictures_into(node, r).filter(|c| !c.source.is_empty()) {
        if c.received != Some(0) || whose.is_some_and(|w| !same(w, &c.source)) {
            return None;
        }
        whose = Some(&c.source);
    }
    whose.filter(|w| !same(w, node) && cutting(r).any(|(n, _)| same(&n.name, w)))
}

/// So many inputs of one OBS standing still at once are its own fault.
const STILL_INPUTS: usize = 2;

/// Whether the entry's reader can tell its state now.
fn told(read: &api::ReadyRead, r: &Reads) -> bool {
    let node = |name: &str| r.video.nodes.iter().find(|n| same(&n.name, name));
    let asked = |n: &api::VideoNode| node_heard(n) || node_gone(n).is_some();
    let listed = || video_read(r) || (r.video.nodes.is_empty() && r.ran >= START);
    match read.kind {
        api::ReadKind::Service => r
            .services
            .iter()
            .find(|s| same(&s.id, &read.target))
            .is_none_or(|s| match s.error.as_deref() {
                Some(e) => e != svc::NOT_ASKED,
                None => secs(s.age_s) <= STUCK,
            }),
        api::ReadKind::Device => {
            let d = &r.dante.devices;
            d.interface.is_none()
                || (d.enabled && r.dante.silent <= STUCK && r.dante.ran >= SETTLE)
                || d.devices.iter().any(|x| same(&x.name, &read.target))
        }
        api::ReadKind::Video | api::ReadKind::Screen => {
            node(&read.target).map_or_else(listed, asked)
        }
        api::ReadKind::VideoLine => {
            match r.video.connections.iter().find(|c| c.id == read.target) {
                Some(c) => line_told(c, r),
                None => listed(),
            }
        }
        api::ReadKind::Link => links::judge(&read.target, 0, &r.links).told,
    }
}

/// The line's newest read is of now, and has one before it to compare.
fn line_told(c: &api::VideoConn, r: &Reads) -> bool {
    c.age_s.is_some_and(|a| a <= LINE_FRESH_S)
        && (c.received.is_some() || !c.counts_received)
        && r.video
            .nodes
            .iter()
            .any(|n| same(&n.name, &c.node) && node_heard(n))
}

fn event_key(e: &Entry) -> String {
    format!("event:{}", e.name.trim())
}

/// The event set's entries (#294), judged by its own judge. A camera that
/// does not answer is said by its entry, and joins the silent boxes.
fn event(entries: &[Entry], r: &Reads, gone: &mut Vec<Gone>, look: &mut Look) {
    let items = readiness::judge(entries, &r.services, &r.dante.devices, &r.video, &r.links);
    let off = |i: &api::ReadyItem| i.state == api::ReadyState::Off && told(&i.read, r);
    let all = || entries.iter().zip(&items);
    for n in nodes(r).filter(|n| n.cuts().is_none() && node_gone(n).is_some()) {
        let mut camera = Gone {
            key: String::new(),
            name: n.name.clone(),
            host: n.host.clone(),
            program: None,
            device: "",
            still: false,
        };
        // The service on the node's own port is the camera's own.
        let own = |id: &str| {
            let port = id.rsplit_once(':').and_then(|(_, p)| p.parse().ok());
            port.is_some() && port == n.port
        };
        let its = |(_, i): &(&Entry, &api::ReadyItem)| {
            off(i)
                && i.read.pointer.is_none()
                && i.read.kind != api::ReadKind::Link
                && camera.entry(&i.read, r)
        };
        let own = all()
            .filter(its)
            .find(|(_, i)| i.read.kind == api::ReadKind::Service && own(&i.read.target))
            .or_else(|| all().find(its));
        if let Some((e, _)) = own {
            camera.key = event_key(e);
            gone.push(camera);
        }
    }
    let left_out = left_out(r);
    let mut hung = Vec::new();
    for (e, i) in all() {
        let key = event_key(e);
        if left_out.iter().any(|g| g.entry(&i.read, r)) {
            look.insert(key, Verdict::Over("left out of the Map"));
            continue;
        }
        if !told(&i.read, r) {
            // Discovery that does not run is the alarm of all its devices.
            if i.read.kind == api::ReadKind::Device
                && matches!(look.get("reader:dante"), Some(Verdict::Wrong(_)))
            {
                look.insert(key, Verdict::Part("reader:dante".to_owned()));
            } else if let Some(g) = gone.iter().find(|g| g.entry(&i.read, r)) {
                look.insert(key, Verdict::Part(g.key.clone()));
            }
            continue;
        }
        if i.state == api::ReadyState::Ok {
            look.insert(key, Verdict::Over(""));
            continue;
        }
        let of = gone
            .iter()
            .find(|g| g.key != key && g.entry(&i.read, r))
            .map(|g| g.key.clone())
            // Entries of one service that is off are one alarm: that of
            // the service itself, else the first.
            .or_else(|| {
                let its = |(_, x): &(&Entry, &api::ReadyItem)| {
                    off(x)
                        && x.read.kind == api::ReadKind::Service
                        && same(&x.read.target, &i.read.target)
                };
                if !its(&(e, i)) {
                    return None;
                }
                let first = all()
                    .filter(its)
                    .find(|(_, x)| x.read.pointer.is_none())
                    .or_else(|| all().find(its))
                    .map(|(x, _)| event_key(x))?;
                (first != key).then_some(first)
            })
            // What hangs on a camera that is off is its part (#454).
            .or_else(|| {
                let of = i.part_of.as_ref()?;
                let of = all().find(|(_, x)| x.name == *of)?;
                hung.push((key.clone(), event_key(of.0), entry_wrong(i, r)));
                Some(event_key(of.0))
            });
        let v = of.map_or_else(|| Verdict::Wrong(entry_wrong(i, r)), Verdict::Part);
        look.insert(key, v);
    }
    // One whose camera has no alarm to be a part of is its own.
    for (key, of, own) in hung {
        if !matches!(look.get(&of), Some(Verdict::Wrong(_) | Verdict::Part(_))) {
            look.insert(key, Verdict::Wrong(own));
        }
    }
}

/// What a node left out of the Map names (#182: not today): the node, what
/// runs on it, what another status says of it.
fn left_out(r: &Reads) -> Vec<Gone> {
    r.video
        .nodes
        .iter()
        .filter(|n| r.video.left_out(&n.name))
        .map(|n| Gone {
            key: String::new(),
            name: n.name.clone(),
            host: n.host.clone(),
            program: None,
            device: "",
            still: false,
        })
        .collect()
}

/// The PCs' mDNS hubs somebody vouches for in this run: it answered, or its
/// machine service lists it and it was asked. One known only by its last
/// word of an earlier run (#345) gets no verdict (what left the network with
/// it is not known, `Reads::dante_at` is this run's), and an alarm of it
/// open from before stays.
fn heard_hubs(r: &Reads) -> impl Iterator<Item = &svc::Service> {
    r.services.iter().filter(|s| {
        let listed = s.listed_by.is_some() && s.error.as_deref() != Some(svc::NOT_ASKED);
        s.mdns_hub() && (s.age_s.is_some() || listed)
    })
}

/// The PCs' mDNS hubs (#307): one that answered and no longer does, or
/// reads bad, takes its PC's Dante devices off the network, so their
/// entries are its parts. On a PC that is off as a whole (its video node,
/// or every other service of it, silent too) the alarm that says so takes
/// the hub and the PC's other entries; the hub's own stands when none does,
/// unless the event needs nothing of that PC. A device whose own alarm was
/// open before is not the hub's doing.
fn hubs(entries: &[Entry], r: &Reads, gone: &[Gone], open: &[String], look: &mut Look) {
    let left_out = left_out(r);
    for hub in heard_hubs(r) {
        let key = format!("mdns-hub:{}", hub.id);
        if left_out.iter().any(|g| g.service(hub)) {
            look.insert(key, Verdict::Over("left out of the Map"));
            continue;
        }
        if hub.error.is_none() && secs(hub.age_s) > STUCK {
            continue;
        }
        if hub.state().0 != "bad" {
            look.insert(key, Verdict::Over(""));
            continue;
        }
        let silent = hub.error.is_some();
        let mut others = r
            .services
            .iter()
            .filter(|s| s.id != hub.id && hub.same_pc(s))
            .peekable();
        let off = silent && others.peek().is_some() && others.all(svc::Service::unreachable);
        let on_pc = |e: &Entry| {
            let read = e.read();
            match read.kind {
                api::ReadKind::Service => {
                    same(&read.target, &hub.id)
                        || (off
                            && r.services
                                .iter()
                                .any(|s| same(&s.id, &read.target) && hub.same_pc(s)))
                }
                api::ReadKind::Device => {
                    let listed = &r.dante.devices.devices;
                    !listed.iter().any(|d| same(&d.name, &read.target))
                        && r.dante_at
                            .get(&read.target.to_ascii_lowercase())
                            .is_some_and(|a| hub.on_pc(a))
                }
                _ => false,
            }
        };
        let said = |e: &&Entry| {
            e.read().kind == api::ReadKind::Service
                && on_pc(e)
                && matches!(look.get(&event_key(e)), Some(Verdict::Wrong(_)))
        };
        let of = gone
            .iter()
            .find(|g| silent && g.service(hub))
            .map(|g| g.key.clone())
            .or_else(|| entries.iter().find(said).map(event_key))
            .unwrap_or_else(|| key.clone());
        let parts: Vec<String> = entries
            .iter()
            .filter(|e| on_pc(e))
            .map(event_key)
            .filter(|k| *k != of && matches!(look.get(k), Some(Verdict::Wrong(_))))
            .filter(|k| !open.contains(k))
            .collect();
        for part in parts {
            look.insert(part, Verdict::Part(of.clone()));
        }
        let v = if of == key && off && !entries.iter().any(on_pc) {
            Verdict::Over("")
        } else if of == key {
            let pc = hub.machine.as_ref().map_or(&hub.host, |m| &m.name);
            let words = if off {
                format!("{pc} does not answer")
            } else if silent {
                format!("mDNS hub on {pc} does not answer")
            } else {
                format!("mDNS hub on {pc}: {}", hub.state().1)
            };
            let mut w = wrong(words, &project(hub.app.as_deref()), ENTRY);
            w.read = at(api::ReadKind::Service, &hub.id);
            Verdict::Wrong(w)
        } else {
            Verdict::Part(of)
        };
        look.insert(key, v);
    }
}

/// An entry's alarm: its name, its state and why, as the Map's tile says
/// it; who can act by what its read names.
fn entry_wrong(i: &api::ReadyItem, r: &Reads) -> Wrong {
    let state = if i.state == api::ReadyState::Off {
        "off"
    } else {
        "not working"
    };
    let t = i.read.target.as_str();
    let node = r.video.nodes.iter().find(|n| same(&n.name, t));
    let who = match i.read.kind {
        api::ReadKind::Service => {
            let s = r.services.iter().find(|s| same(&s.id, t));
            project(s.and_then(|s| s.app.as_deref()))
        }
        api::ReadKind::Device | api::ReadKind::Link => OURS.to_owned(),
        api::ReadKind::Video => project(node.map(|n| n.kind.as_str())),
        api::ReadKind::Screen => CAMERA.to_owned(),
        api::ReadKind::VideoLine => {
            let line = r.video.connections.iter().find(|c| c.id == t);
            line.map_or_else(|| OBS.to_owned(), |c| cuts_on(&c.node, r).1)
        }
    };
    let times = if i.read.kind == api::ReadKind::VideoLine {
        STILL
    } else {
        ENTRY
    };
    let mut w = wrong(format!("{} {state}: {}", i.name, i.why), &who, times);
    w.read = Some(i.read.clone());
    w
}

/// The video lines and OBS's Dante inputs: frames that stand still, and
/// pictures lost by the Map's red rule ([`api::video_state`]). A line the
/// event names is said by its entry.
fn lines(entries: &[Entry], r: &Reads, gone: &[Gone], look: &mut Look) -> bool {
    let mut unstored = false;
    let v = &r.video;
    let sound = v.connections.iter().filter(|c| {
        c.kind == "dante" && c.direction == "in" && !v.left_out(&c.node) && !v.left_out(&c.sink)
    });
    for c in v.drawn().chain(sound) {
        let (still, lost) = (format!("still:{}", c.id), format!("lost:{}", c.id));
        // An input that names no source, still with all the others of its
        // box, whose one source is gone, went with them (#259).
        let unnamed = c.kind != "dante" && c.source.is_empty() && c.received == Some(0);
        let its = || gone.iter().find(|g| g.line(c));
        let with_others = || {
            let source = unnamed.then(|| source_of(&c.node, r)).flatten()?;
            gone.iter().find(|g| same(&g.name, source))
        };
        if let Some(g) = its().or_else(with_others) {
            look.insert(still, Verdict::Part(g.key.clone()));
            look.insert(lost, Verdict::Part(g.key.clone()));
            continue;
        }
        if !line_told(c, r) {
            continue;
        }
        let name = if c.kind == "dante" {
            format!("{} Dante audio", c.node)
        } else {
            let to = if c.sink.is_empty() { &c.node } else { &c.sink };
            format!("{} → {to}", c.from_name())
        };
        let read = at(api::ReadKind::VideoLine, &c.id);
        let entry = entries
            .iter()
            .find(|e| e.video_line.as_deref().is_some_and(|l| l.trim() == c.id))
            .map(event_key)
            .filter(|k| !matches!(look.get(k), Some(Verdict::Over(_)) | None));
        let mut cause = entry;
        if c.kind != "dante" {
            let (state, why) = readiness::video_line(&c.id, v);
            let verdict = match &cause {
                Some(k) => Verdict::Part(k.clone()),
                None if state == api::ReadyState::Ok => Verdict::Over(""),
                None => {
                    cause = Some(still.clone());
                    Verdict::Wrong(Wrong {
                        read: read.clone(),
                        ..wrong(format!("{name}: {why}"), &cuts_on(&c.node, r).1, STILL)
                    })
                }
            };
            look.insert(still, verdict);
        }
        let Some(l) = recent(r, &c.id, &mut unstored) else {
            continue;
        };
        let unlost = l.duplicated + l.skipped;
        let window = WINDOW_S.unsigned_abs();
        let missing = api::Missing {
            lost: l.lost,
            late: l.late,
            nothing: l.nothing,
        };
        let red = api::video_state(missing.total(), unlost, window, c.latency_ms.is_some());
        // A camera losing them at its capture: that alarm (#259), unless the
        // line misses far more than the camera lost.
        let capture = format!("capture:{}", c.from_name());
        let cause = cause.or_else(|| {
            let losses = r.losses.as_ref()?;
            let taken = losses.get(&crate::video::capture_id(c.from_name()))?.lost;
            let its = missing.total() <= 2 * taken + 10;
            (its && matches!(look.get(&capture), Some(Verdict::Wrong(_)))).then_some(capture)
        });
        let verdict = match cause {
            Some(k) => Verdict::Part(k),
            None if red != api::State::Bad => Verdict::Over(""),
            None => {
                let what = match c.kind.as_str() {
                    "dante" => format!("{} samples lost", l.lost),
                    "jxs" => missing.words("damaged"),
                    _ => missing.words("lost"),
                };
                Verdict::Wrong(Wrong {
                    read,
                    ..wrong(
                        format!("{name}: {what} in {} min", WINDOW_S / 60),
                        &cuts_on(&c.node, r).1,
                        LOST,
                    )
                })
            }
        };
        look.insert(lost, verdict);
    }
    unstored
}

/// How long a read of now may wait for its row, s: a slow round of the
/// video reader is half a minute.
const ROW_WAITS_S: i64 = 60;

/// What `id` lost in the window, when a read of it of now is stored; else
/// nobody can tell (`unstored` once the DB answered without it).
fn recent(r: &Reads, id: &str, unstored: &mut bool) -> Option<Lost> {
    let losses = r.losses.as_ref()?;
    let l = losses.get(id).filter(|l| l.newest >= r.unix - ROW_WAITS_S);
    *unstored |= l.is_none();
    l.copied()
}

/// The cameras' loss at their own capture, by the Map's red rule
/// ([`api::capture_state`]).
fn captures(r: &Reads, gone: &[Gone], look: &mut Look) -> bool {
    let mut unstored = false;
    for n in nodes(r) {
        let key = format!("capture:{}", n.name);
        if let Some(g) = gone.iter().find(|g| same(&g.name, &n.name)) {
            look.insert(key, Verdict::Part(g.key.clone()));
            continue;
        }
        if !node_heard(n) || n.capture.is_none() {
            continue;
        }
        let Some(l) = recent(r, &crate::video::capture_id(&n.name), &mut unstored) else {
            continue;
        };
        let red = api::capture_state(l.lost, l.covered, WINDOW_S.unsigned_abs());
        let v = if red == api::State::Bad {
            Verdict::Wrong(Wrong {
                read: at(api::ReadKind::Video, &n.name),
                ..wrong(
                    format!(
                        "{} capture: {} pictures lost in {} min",
                        n.name,
                        l.lost,
                        WINDOW_S / 60
                    ),
                    CAMERA,
                    CAPTURE,
                )
            })
        } else {
            Verdict::Over("")
        };
        look.insert(key, v);
    }
    unstored
}

const ALL_CLOCKS: &str = "clocks";

/// The clocks that lost their lock ([`api::lost_clocks`], the page's
/// rule), each its own alarm; [`CLOCKS`] or more at once (those in a short
/// holdover too), at least half of those that answer, are parts of one.
fn clocks(r: &Reads, look: &mut Look) {
    let key = |device: bool, node: &str| {
        let kind = if device { "clock" } else { "clock-service" };
        format!("{kind}:{node}")
    };
    // Only what is read now: a node silent or whose reader stands still
    // says nothing. One that refuses says so now, however old its answer.
    let heard = api::Clocks {
        now: r.clocks.now,
        nodes: r.clocks.nodes.clone(),
        services: r
            .clocks
            .services
            .iter()
            .filter(|n| n.stopped() || (n.error.is_none() && secs(n.age_s) <= STUCK))
            .cloned()
            .collect(),
    };
    let lost = api::lost_clocks(&heard);
    let mut judged: BTreeMap<String, Verdict> = heard
        .nodes
        .iter()
        .map(|n| key(true, &n.device))
        .chain(heard.services.iter().map(|n| key(false, &n.node)))
        .map(|k| (k, Verdict::Over("")))
        .collect();
    let many = lost.len() >= CLOCKS && lost.len() * 2 >= judged.len();
    if many {
        let names: Vec<&str> = lost.iter().map(|l| clock_name(l, r)).collect();
        let words = format!(
            "{} clocks lost their lock: {}",
            lost.len(),
            names.join(", ")
        );
        look.insert(
            ALL_CLOCKS.to_owned(),
            Verdict::Wrong(wrong(words, CLOCK, UNLOCKED)),
        );
    } else if !judged.is_empty() {
        look.insert(ALL_CLOCKS.to_owned(), Verdict::Over(""));
    }
    for l in &lost {
        let v = if many {
            Verdict::Part(ALL_CLOCKS.to_owned())
        } else if l.brief {
            // A short holdover alone: no lost lock yet.
            continue;
        } else {
            let own = l.device.then(|| pc_dsync(l.node, &lost, r)).flatten();
            own.map_or_else(
                || {
                    let words = format!("{} clock: {}", clock_name(l, r), l.why);
                    Verdict::Wrong(wrong(words, CLOCK, UNLOCKED))
                },
                |node| Verdict::Part(key(false, node)),
            )
        };
        judged.insert(key(l.device, l.node), v);
    }
    look.append(&mut judged);
}

/// What a lost clock is called: a PC's by its machine, as a service there
/// says it, else as the page names the node.
fn clock_name<'a>(l: &'a api::LostClock, r: &'a Reads) -> &'a str {
    let there = r.services.iter().filter(|s| !l.device && s.on_pc(l.node));
    there
        .filter_map(|s| s.machine.as_ref().map(|m| m.name.trim()))
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| l.name())
}

/// The dsync service in `lost` that the Dante device `device` keeps its time
/// by: the one of its PC, by what a service there says of its machine.
fn pc_dsync<'a>(device: &str, lost: &[api::LostClock<'a>], r: &Reads) -> Option<&'a str> {
    let of = r.clocks.nodes.iter().find(|n| n.device == device)?;
    let at = r.dante_at.get(&device.to_ascii_lowercase())?;
    let there = |node: &str| {
        let host = node.rsplit_once(':').map_or(node, |(host, _)| host);
        r.services.iter().any(|s| {
            let named = s.machine.as_ref();
            s.on_pc(at) && (s.on_pc(node) || named.is_some_and(|m| svc::host_names(host, &m.name)))
        })
    };
    let mut own = lost.iter().filter(|l| !l.device && there(l.node));
    (of.source == "service").then(|| own.next().map(|l| l.node))?
}

/// Why the thing of an open alarm is no longer there to judge; `None`
/// while it is, or while nobody can tell.
fn no_longer(key: &str, entries: &[Entry], r: &Reads) -> Option<&'static str> {
    let (kind, name) = key.split_once(':')?;
    let v = &r.video;
    let (left_out, listed) = (
        v.left_out(name),
        v.nodes.iter().find(|n| same(&n.name, name)),
    );
    match kind {
        "event" => match entries.iter().find(|e| e.name.trim() == name) {
            None => Some("no longer in the event set"),
            // The switches are found one by one after a start: until then one
            // not found yet may be the one it is on.
            Some(e) => e
                .link
                .as_deref()
                .is_some_and(|l| r.ran >= START && links::unplugged(l.trim(), &r.links))
                .then_some("no longer on a switch port"),
        },
        "silent" | "capture" if left_out => Some("left out of the Map"),
        "silent" | "capture" => match listed {
            None => video_read(r).then_some("no longer in the video node list"),
            Some(n) => (kind == "capture" && node_heard(n) && n.capture.is_none())
                .then_some("no longer counted"),
        },
        "still" | "lost" => match v.connections.iter().find(|c| c.id == name) {
            None => video_read(r).then_some("no longer reported"),
            Some(c) => [c.node.as_str(), c.from_name(), c.sink.as_str()]
                .iter()
                .any(|n| v.left_out(n))
                .then_some("left out of the Map"),
        },
        "clock" | "losing" | "unfed" => {
            let d = &r.dante;
            let heard = d.devices.enabled && d.silent <= STUCK && d.ran >= SETTLE;
            (heard && !d.devices.devices.iter().any(|x| same(&x.name, name)))
                .then_some("no longer on the network")
        }
        "mdns-hub" => (r.ran >= START && !r.services.iter().any(|s| same(&s.id, name)))
            .then_some("no longer asked"),
        "clock-service" => match r.clocks.services.iter().find(|n| n.node == name) {
            None => (r.ran >= START).then_some("no longer asked"),
            Some(n) => (n.may_be_off
                && !n.stopped()
                && n.error.as_deref().is_some_and(|e| e != svc::NOT_ASKED))
            .then_some("not there"),
        },
        _ => None,
    }
}

mod receives;
mod unfed;

#[cfg(test)]
mod tests;
