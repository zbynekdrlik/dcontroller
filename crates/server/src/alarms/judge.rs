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

use dcontroller_api as api;
use dcontroller_api::service as svc;

use super::START;
use super::store::{Lost, WINDOW_S};
use super::track::{Look, Verdict, Wrong};
use crate::dante::Listed;
use crate::readiness::{self, Entry, LINE_FRESH_S};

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
    pub dante: Listed,
    /// The video network live (`readiness::video_now`), with the nodes
    /// left out of the Map.
    pub video: api::VideoReport,
    /// What each line and camera lost in the Map's newest window; `None`
    /// when the history DB did not give it.
    pub losses: Option<std::collections::HashMap<String, Lost>>,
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
}

/// The project that can act on an app: its own name, but for those whose
/// repo is called otherwise. An app nobody heard yet is ours to look at.
fn project(app: Option<&str>) -> String {
    let app = app.unwrap_or("").trim().to_ascii_lowercase();
    match app.as_str() {
        "" => OURS,
        "vcapture" | "vdisplay" | "cambox" => "vstack",
        "intercom-hub" | "intercom-cambox" => "intercom",
        "strih-tally" => "tally",
        "bkshading" => "shading",
        "dlisten" | "dsend" => "dstack",
        "machine" => "camera-box",
        own => own,
    }
    .to_owned()
}

const OURS: &str = "dcontroller";
/// Who can act on what OBS receives, a camera's capture and a clock.
const OBS: &str = "obs";
const CAMERA: &str = "vstack";
const CLOCK: &str = "dsync";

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
const STILL: (u64, u64) = (30, 30);
const LOST: (u64, u64) = (10, 60);
const CAPTURE: (u64, u64) = (30, 60);
const UNLOCKED: (u64, u64) = (20, 60);

/// A box that does not answer, and the alarm that says so.
struct Gone {
    key: String,
    /// The video node's name: its PC's, by the rig's naming. Empty for the
    /// node list itself, which names every node.
    name: String,
    host: Option<String>,
}

impl Gone {
    /// The line ends at it or comes from it.
    fn line(&self, c: &api::VideoConn) -> bool {
        same(&self.name, &c.node) || same(&self.name, c.from_name())
    }

    /// A service that runs on it.
    fn service(&self, s: &svc::Service) -> bool {
        let here = |a: &str| self.host.as_deref().is_some_and(|h| same(h, a));
        here(&s.host)
            || s.machine
                .as_ref()
                .is_some_and(|m| same(&m.name, &self.name) || m.addresses.iter().any(|a| here(a)))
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
                        && read
                            .pointer
                            .iter()
                            .flat_map(|p| p.split('/'))
                            .any(|step| same(step, &self.name)))
            }
            api::ReadKind::Video | api::ReadKind::Screen => {
                self.name.is_empty() || same(t, &self.name)
            }
            api::ReadKind::Device => {
                let t = t.to_ascii_lowercase();
                t.strip_prefix(&self.name.to_ascii_lowercase())
                    .is_some_and(|rest| {
                        !self.name.is_empty() && (rest.is_empty() || rest.starts_with('-'))
                    })
            }
            api::ReadKind::VideoLine => match r.video.connections.iter().find(|c| c.id == t) {
                Some(c) => self.line(c),
                // Not reported: its id names the node (`jxs:<node>:…`).
                None => {
                    self.name.is_empty() || t.split(':').nth(1).is_some_and(|n| same(n, &self.name))
                }
            },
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

/// An OBS box answers, or nobody can tell (no node list on this box): the
/// rig is not switched off.
pub fn rig_on(video: &api::VideoReport) -> bool {
    let no_list = video.nodes.is_empty() && video.discovery_error.is_none();
    no_list
        || video
            .nodes
            .iter()
            .any(|n| same(&n.kind, "obs") && node_heard(n) && !video.left_out(&n.name))
}

/// Everything judged at one look; `open` the open alarms' keys, so one
/// whose thing is no longer there is said over.
pub fn judge(entries: &[Entry], r: &Reads, open: &[String]) -> Look {
    let mut look = Look::new();
    readers(r, &mut look);
    let mut gone = boxes(r, &mut look);
    event(entries, r, &mut gone, &mut look);
    lines(entries, r, &gone, &mut look);
    captures(r, &gone, &mut look);
    clocks(r, &mut look);
    for key in open {
        if !look.contains_key(key)
            && let Some(why) = no_longer(key, entries, r)
        {
            look.insert(key.clone(), Verdict::Over(why));
        }
    }
    look
}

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
    ] {
        let v = words.map_or(Verdict::Over(""), |w| {
            Verdict::Wrong(wrong(w, OURS, READER))
        });
        look.insert(format!("reader:{key}"), v);
    }
}

/// The OBS boxes, and the node list itself while it was never read (its
/// nodes are not known then); the silent ones are given back.
fn boxes(r: &Reads, look: &mut Look) -> Vec<Gone> {
    let mut gone = Vec::new();
    for n in nodes(r).filter(|n| same(&n.kind, "obs")) {
        let key = format!("silent:{}", n.name);
        if let Some(e) = node_gone(n) {
            let mut w = wrong(format!("{}: no answer: {e}", n.name), OBS, SILENT);
            w.read = at(api::ReadKind::Video, &n.name);
            look.insert(key.clone(), Verdict::Wrong(w));
            gone.push(Gone {
                key,
                name: n.name.clone(),
                host: n.host.clone(),
            });
        } else if node_heard(n) {
            look.insert(key, Verdict::Over(""));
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
            });
        }
        None if !r.video.nodes.is_empty() => {
            look.insert("list".to_owned(), Verdict::Over(""));
        }
        None => {}
    }
    gone
}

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
    let items = readiness::judge(entries, &r.services, &r.dante.devices, &r.video);
    let off = |i: &api::ReadyItem| i.state == api::ReadyState::Off && told(&i.read, r);
    let all = || entries.iter().zip(&items);
    for n in nodes(r).filter(|n| !same(&n.kind, "obs") && node_gone(n).is_some()) {
        let mut camera = Gone {
            key: String::new(),
            name: n.name.clone(),
            host: n.host.clone(),
        };
        // The service on the node's own port is the camera's own.
        let own = n.host.as_ref().zip(n.port).map(|(h, p)| format!("{h}:{p}"));
        let its = |(_, i): &(&Entry, &api::ReadyItem)| {
            off(i) && i.read.pointer.is_none() && camera.entry(&i.read, r)
        };
        let own = all()
            .filter(its)
            .find(|(_, i)| own.as_deref().is_some_and(|o| same(o, &i.read.target)))
            .or_else(|| all().find(its));
        if let Some((e, _)) = own {
            camera.key = event_key(e);
            gone.push(camera);
        }
    }
    for (e, i) in all() {
        let key = event_key(e);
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
            });
        let v = of.map_or_else(|| Verdict::Wrong(entry_wrong(i, r)), Verdict::Part);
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
        api::ReadKind::Device => OURS.to_owned(),
        api::ReadKind::Video => project(node.map(|n| n.kind.as_str())),
        api::ReadKind::Screen => CAMERA.to_owned(),
        api::ReadKind::VideoLine => OBS.to_owned(),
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
fn lines(entries: &[Entry], r: &Reads, gone: &[Gone], look: &mut Look) {
    let v = &r.video;
    let sound = v.connections.iter().filter(|c| {
        c.kind == "dante" && c.direction == "in" && !v.left_out(&c.node) && !v.left_out(&c.sink)
    });
    for c in v.drawn().chain(sound) {
        let (still, lost) = (format!("still:{}", c.id), format!("lost:{}", c.id));
        if let Some(g) = gone.iter().find(|g| g.line(c)) {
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
                        ..wrong(format!("{name}: {why}"), OBS, STILL)
                    })
                }
            };
            look.insert(still, verdict);
        }
        let Some(losses) = &r.losses else { continue };
        let l = losses.get(&c.id).copied().unwrap_or_default();
        let unlost = l.duplicated + l.skipped;
        let window = WINDOW_S.unsigned_abs();
        let missing = api::Missing {
            lost: l.lost,
            late: l.late,
            nothing: l.nothing,
        };
        let red = api::video_state(missing.total(), unlost, window, c.latency_ms.is_some());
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
                        OBS,
                        LOST,
                    )
                })
            }
        };
        look.insert(lost, verdict);
    }
}

/// The cameras' loss at their own capture, by the Map's red rule
/// ([`api::capture_state`]).
fn captures(r: &Reads, gone: &[Gone], look: &mut Look) {
    for n in nodes(r) {
        let key = format!("capture:{}", n.name);
        if let Some(g) = gone.iter().find(|g| same(&g.name, &n.name)) {
            look.insert(key, Verdict::Part(g.key.clone()));
            continue;
        }
        let (true, Some(_), Some(losses)) = (node_heard(n), &n.capture, &r.losses) else {
            continue;
        };
        let l = losses
            .get(&crate::video::capture_id(&n.name))
            .copied()
            .unwrap_or_default();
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
    // says nothing.
    let heard = api::Clocks {
        now: r.clocks.now,
        nodes: r.clocks.nodes.clone(),
        services: r
            .clocks
            .services
            .iter()
            .filter(|n| n.error.is_none() && secs(n.age_s) <= STUCK)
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
        let names: Vec<&str> = lost.iter().map(api::LostClock::name).collect();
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
            let words = format!("{} clock: {}", l.name(), l.why);
            Verdict::Wrong(wrong(words, CLOCK, UNLOCKED))
        };
        judged.insert(key(l.device, l.node), v);
    }
    look.append(&mut judged);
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
        "event" => {
            (!entries.iter().any(|e| e.name.trim() == name)).then_some("no longer in the event set")
        }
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
        "clock" => {
            let d = &r.dante;
            let heard = d.devices.enabled && d.silent <= STUCK && d.ran >= SETTLE;
            (heard && !d.devices.devices.iter().any(|x| same(&x.name, name)))
                .then_some("no longer on the network")
        }
        "clock-service" => match r.clocks.services.iter().find(|n| n.node == name) {
            None => (r.ran >= START).then_some("no longer asked"),
            Some(n) => (n.may_be_off && n.error.as_deref().is_some_and(|e| e != svc::NOT_ASKED))
                .then_some("not there"),
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests;
