//! The venue's readiness for an event (#294, owner 18.12.2026: "teraz som
//! zistil ze stage display nebol zapnuty, predtym ze shading nb nebol
//! zapnuty"): the box's config names every machine and screen an event
//! needs (`[[event]]`, a site fact), each with ONE read mcontrol already
//! makes. [`judge`] (pure) turns those reads into ok / off / idle with the
//! reason; `GET /api/readiness` gives it, the Map's strip says the ones not
//! ok by name, the rig test reads it first and fails on them by name.
//!
//! A thing's own verdict is its project's (the ROZHODNUTÉ on #294): a rig
//! service is judged by its contract v2 status (`health`, `state`), and the
//! event may name one field of that status that must hold (`pointer` +
//! `equals`); mcontrol never re-implements a project's "doing its job"
//! from its private endpoints. The kinds of read:
//!
//! - `service = "<id as in [[services]]>"`: ok while it answers, its
//!   health is ok or warn, it is not switched off, and its `pointer` (a
//!   JSON pointer into its status) equals `equals` (default `true`).
//! - `device = "<Dante device name>"`: ok while it is listed now.
//! - `video = "<video node name>"`: ok while it answers.
//! - `screen = "<video node name>"`: the cameraman's screen on that camera
//!   node: ok while a monitor is connected and drawing (the node's
//!   `display`, vstack#106); idle while it shows nothing.
//! - `video_line = "<video connection id>"`: ok while its node reports it
//!   (within [`LINE_FRESH_S`]) and frames arrive: the frames its newest
//!   read received (`VideoConn.received`, camera-box's `frames_received`
//!   grown since the read before: a frozen NDI input keeps being reported
//!   with the same count, the same last latency and its node answering).
//!   A counting node's first read has nothing to compare: idle until the
//!   next (a frozen input reads so too); after a timed-out ask its growth
//!   is since the last read it answered. A node that counts none is judged
//!   by its node's quality (bad: idle), then its JPEG XS window's fps, else
//!   by being reported.
//! - `link = "<address, Dante device or switch/port>"` with `mbit`:
//!   ok while the switch port it is on runs at that speed or faster
//!   ([`links`]).
//!
//! The reads are the readers' live state, never the history DB
//! (`video::live`, `Services::snapshot`, `dante::snapshot`). A change of an
//! entry's state is logged when the set is read (the Map reads it every
//! 10 s while open, the rig test before it grades).

use std::sync::Mutex;

use axum::extract::State;
use axum::http::StatusCode;
use mcontrol_api as api;
use mcontrol_api::service as svc;
use serde::Deserialize;
use serde_json::Value;
use tracing::{info, warn};

use api::{ReadKind, ReadyState};

/// How long a video connection may go unreported and still count, s: its
/// node's last [`crate::video::MISSES`] reads.
pub const LINE_FRESH_S: i64 =
    crate::video::MISSES as i64 * crate::video::READ_EVERY.as_secs() as i64;
/// The longest name an entry may carry (a place's name's limit).
pub const NAME_MAX: usize = 64;

/// One `[[event]]` entry of the box's config: the owner's word for a
/// thing the event needs and the one read that says it is on and doing its
/// job.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The owner's word, shown as it is.
    pub name: String,
    /// A rig service by its id, as `[[services]]` names it.
    #[serde(default)]
    pub service: Option<String>,
    /// A field of the service's status that must hold (a JSON pointer).
    #[serde(default)]
    pub pointer: Option<String>,
    /// What that field must equal (default `true`).
    #[serde(default)]
    pub equals: Option<Value>,
    /// A Dante device by its name.
    #[serde(default)]
    pub device: Option<String>,
    /// A video node by its name.
    #[serde(default)]
    pub video: Option<String>,
    /// A video connection by its id.
    #[serde(default)]
    pub video_line: Option<String>,
    /// The cameraman's screen of a camera, by its video node's name.
    #[serde(default)]
    pub screen: Option<String>,
    /// A wired link: the address or the Dante device on it, or the port
    /// itself (`<switch>/<port>`).
    #[serde(default)]
    pub link: Option<String>,
    /// The speed that link must run at, Mbit/s.
    #[serde(default)]
    pub mbit: Option<u32>,
    /// The entry this one hangs on, by its name: while that one is off, or
    /// its camera gives no picture, this one not working is its part and no
    /// trouble of its own (#454: a camera that is off has no shading control
    /// either).
    #[serde(default)]
    pub part_of: Option<String>,
}

impl Entry {
    /// Its read: the kind and what it names (exactly one, [`check`]).
    pub fn read(&self) -> api::ReadyRead {
        let (kind, target) = [
            (ReadKind::Service, &self.service),
            (ReadKind::Device, &self.device),
            (ReadKind::Video, &self.video),
            (ReadKind::VideoLine, &self.video_line),
            (ReadKind::Screen, &self.screen),
            (ReadKind::Link, &self.link),
        ]
        .into_iter()
        .find_map(|(k, t)| Some((k, t.as_ref()?.trim().to_owned())))
        .unwrap_or_default();
        let target = match kind {
            // The id the reader keeps (`host:port`, port 80 when none).
            ReadKind::Service => crate::services::address(&target).unwrap_or(target),
            _ => target,
        };
        api::ReadyRead {
            kind,
            target,
            pointer: self.pointer.clone(),
        }
    }
}

/// Checks the config's event set against its `[[services]]` ids (from
/// `services::check`): each entry a plain name (at most [`NAME_MAX`]
/// characters, none twice, case aside) with exactly one read, a service
/// one `[[services]]` names, a `pointer` (a JSON pointer to a field, `/…`)
/// and `equals` only with a service, `equals` only with a `pointer`, a
/// `link` with its `mbit`, a `part_of` naming another entry that has none.
pub fn check(entries: &[Entry], services: &[String]) -> Result<(), String> {
    let mut names: Vec<&str> = Vec::new();
    for e in entries {
        let name = e.name.trim();
        if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control)
        {
            return Err(format!(
                "event {:?}: a name is 1 to {NAME_MAX} plain characters",
                e.name
            ));
        }
        if names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            return Err(format!("event {name:?} is named twice in [[event]]"));
        }
        names.push(name);
        let reads = [
            &e.service,
            &e.device,
            &e.video,
            &e.video_line,
            &e.screen,
            &e.link,
        ];
        if reads.iter().filter(|r| r.is_some()).count() != 1 {
            return Err(format!(
                "event {name:?}: names exactly one read: service, device, video, video_line, screen or link"
            ));
        }
        if let Some(t) = reads.into_iter().flatten().next()
            && (t.trim().is_empty() || t.chars().any(char::is_control))
        {
            return Err(format!("event {name:?}: its read names nothing"));
        }
        if let Some(s) = &e.service {
            let id = crate::services::address(s).map_err(|m| format!("event {name:?}: {m}"))?;
            if !services.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
                return Err(format!(
                    "event {name:?}: service {id} is not in [[services]]"
                ));
            }
        } else if e.pointer.is_some() || e.equals.is_some() {
            return Err(format!(
                "event {name:?}: pointer and equals read a service's status"
            ));
        }
        if e.equals.is_some() && e.pointer.is_none() {
            return Err(format!("event {name:?}: equals needs a pointer"));
        }
        if e.link.is_some() != e.mbit.is_some_and(|m| m > 0)
            || (e.link.is_none() && e.mbit.is_some())
        {
            return Err(format!(
                "event {name:?}: a link and its mbit (over 0) go together"
            ));
        }
        if let Some(Err(why)) = e.link.as_deref().map(|l| links::check(l.trim())) {
            return Err(format!("event {name:?}: link: {why}"));
        }
        // A field, never the whole status (`""` would compare all of it).
        if let Some(p) = &e.pointer
            && !(p.starts_with('/') && p.len() > 1)
        {
            return Err(format!(
                "event {name:?}: pointer {p:?} names no field (a JSON pointer, /…)"
            ));
        }
    }
    for (e, of) in entries
        .iter()
        .filter_map(|e| Some((e, e.part_of.as_deref()?)))
    {
        let name = e.name.trim();
        let Some(on) = entries
            .iter()
            .find(|x| hangs_on(of, &x.name) && !hangs_on(name, &x.name))
        else {
            return Err(format!(
                "event {name:?}: part_of {of:?} names no other entry"
            ));
        };
        if on.part_of.is_some() {
            return Err(format!(
                "event {name:?}: part_of {of:?}, which hangs on one itself"
            ));
        }
    }
    Ok(())
}

/// Every entry judged by its read (pure, in the config's order): the rig
/// services as last read, the Dante devices listed now, the video network
/// as its reader last saw it ([`video_now`]), the switches as last read
/// ([`links::now`]).
pub fn judge(
    entries: &[Entry],
    services: &[svc::Service],
    devices: &api::Devices,
    video: &api::VideoReport,
    links: &links::Links,
) -> Vec<api::ReadyItem> {
    let mut items: Vec<api::ReadyItem> = entries
        .iter()
        .map(|e| {
            let read = e.read();
            let (state, why) = match read.kind {
                ReadKind::Service => service(
                    &read.target,
                    e.pointer.as_deref(),
                    e.equals.as_ref(),
                    services,
                ),
                ReadKind::Device => device(&read.target, devices),
                ReadKind::Video => video_node(&read.target, video),
                ReadKind::VideoLine => video_line(&read.target, video),
                ReadKind::Screen => screen(&read.target, video),
                ReadKind::Link => {
                    let j = links::judge(&read.target, e.mbit.unwrap_or(u32::MAX), links);
                    (j.state, j.why)
                }
            };
            api::ReadyItem {
                name: e.name.trim().to_owned(),
                state,
                why,
                value: (state == ReadyState::Idle)
                    .then(|| state_word(e, &read.target, services))
                    .flatten(),
                read,
                part_of: None,
            }
        })
        .collect();
    // Only one that answers and does not work: a service that is gone is
    // nobody's part.
    let parts: Vec<Option<String>> = entries
        .iter()
        .zip(&items)
        .map(|(e, i)| {
            let of = e
                .part_of
                .as_deref()
                .filter(|_| i.state == ReadyState::Idle)?;
            let of = items.iter().find(|x| hangs_on(of, &x.name))?;
            (of.state == ReadyState::Off || dark(of, video)).then(|| of.name.clone())
        })
        .collect();
    for (i, of) in items.iter_mut().zip(parts) {
        i.part_of = of;
    }
    items
}

/// The entry `i` is a camera that is not ok while its picture is black: its
/// service's or its node's, by the video network. A camera with a picture
/// that has another trouble takes nothing with it.
fn dark(i: &api::ReadyItem, video: &api::VideoReport) -> bool {
    let target = i.read.target.as_str();
    let its = |n: &&api::VideoNode| match i.read.kind {
        ReadKind::Service => crate::services::address(target).is_ok_and(|id| {
            let port = n.port.map(|p| p.to_string());
            id.rsplit_once(':')
                .is_some_and(|(h, p)| n.host.as_deref() == Some(h) && port.as_deref() == Some(p))
        }),
        ReadKind::Video => n.name.eq_ignore_ascii_case(target),
        _ => false,
    };
    i.state != ReadyState::Ok
        && (video.nodes.iter().find(its)).is_some_and(|n| n.black == Some(true))
}

/// Whether `of`, an entry's `part_of`, names the entry `name`.
fn hangs_on(of: &str, name: &str) -> bool {
    of.trim().eq_ignore_ascii_case(name.trim())
}

/// The first problem the part of a status that has the field `pointer` says
/// itself (`/cameras/cam2/control` beside `/cameras/cam2/problems`, #457,
/// #454): words for an operator, where the field has only its value. `None`
/// for a field of the whole status: its problems may be about another part.
fn own_problem<'a>(status: &'a Value, pointer: &str) -> Option<&'a str> {
    let (part, field) = pointer.rsplit_once('/')?;
    if part.is_empty() && field != "health" {
        return None;
    }
    let said = status.pointer(part)?.get("problems")?.get(0)?.as_str()?;
    Some(said).filter(|w| !w.trim().is_empty())
}

/// The state's word an entry's field holds in place of the `ok` the event
/// wants ([`api::ReadyItem::value`]).
fn state_word(e: &Entry, id: &str, all: &[svc::Service]) -> Option<String> {
    let wants_ok = e.equals.as_ref().is_some_and(|w| w == "ok");
    let pointer = e.pointer.as_deref().filter(|_| wants_ok)?;
    let s = all.iter().find(|s| s.id.eq_ignore_ascii_case(id))?;
    let word = s.status.pointer(pointer)?.as_str()?;
    (word != "ok").then(|| word.to_owned())
}

/// A rig service: off while it does not answer or is switched off; idle
/// while its own health is bad (or names none) or the field the event
/// needs does not hold; else ok.
fn service(
    id: &str,
    pointer: Option<&str>,
    equals: Option<&Value>,
    all: &[svc::Service],
) -> (ReadyState, String) {
    let Some(s) = all.iter().find(|s| s.id.eq_ignore_ascii_case(id)) else {
        return (
            ReadyState::Off,
            "not among the rig services read".to_owned(),
        );
    };
    let (health, words) = s.state();
    if s.error.is_some() {
        // "no answer: …", or "not asked yet" right after the start.
        return (ReadyState::Off, words);
    }
    if s.off() {
        return (ReadyState::Off, "switched off".to_owned());
    }
    // With a field the event names, the field decides: the service's own
    // health may be about another part (a presenter's other TV).
    match health {
        _ if pointer.is_some() => {}
        "ok" | "warn" => {}
        "bad" => {
            return (
                ReadyState::Idle,
                s.problems
                    .first()
                    .map_or_else(|| "health bad".to_owned(), |p| format!("health bad: {p}")),
            );
        }
        // Its status names no health, or one the contract has no word for.
        _ => return (ReadyState::Idle, words),
    }
    if let Some(p) = pointer {
        let want = equals.cloned().unwrap_or(Value::Bool(true));
        match s.status.pointer(p) {
            None => return (ReadyState::Idle, format!("{p} is not in its status")),
            Some(v) if !same(v, &want) => {
                let words = own_problem(&s.status, p)
                    .map_or_else(|| format!("{p} is {v}, wanted {want}"), str::to_owned);
                return (ReadyState::Idle, words);
            }
            Some(_) => {}
        }
    }
    let why = match (health, s.problems.first()) {
        ("warn", Some(p)) => format!("answers, warn: {p}"),
        ("warn", None) => "answers, warn".to_owned(),
        _ => "answers, health ok".to_owned(),
    };
    (ReadyState::Ok, why)
}

/// Two JSON values alike: numbers by their value (`1` and `1.0`), the rest
/// exactly.
pub(crate) fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// A Dante device: ok while it is listed now.
fn device(name: &str, devices: &api::Devices) -> (ReadyState, String) {
    if devices
        .devices
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case(name))
    {
        return (ReadyState::Ok, "on the Dante network".to_owned());
    }
    let why = if devices.enabled {
        "not on the Dante network".to_owned()
    } else {
        // No discovery on this box: nothing can be listed.
        format!(
            "Dante discovery does not run: {}",
            devices.error.as_deref().unwrap_or("no Dante interface")
        )
    };
    (ReadyState::Off, why)
}

/// A video node: ok while it answers.
fn video_node(name: &str, v: &api::VideoReport) -> (ReadyState, String) {
    let Some(n) = v.nodes.iter().find(|n| n.name.eq_ignore_ascii_case(name)) else {
        let why = match &v.discovery_error {
            Some(e) => format!("not in the video node list (the list did not read: {e})"),
            None => "not in the video node list".to_owned(),
        };
        return (ReadyState::Off, why);
    };
    match &n.error {
        Some(e) if e == svc::NOT_ASKED => (ReadyState::Off, e.clone()),
        Some(e) => (ReadyState::Off, format!("not read: {e}")),
        None => (ReadyState::Ok, "answers".to_owned()),
    }
}

/// The cameraman's screen on a camera node: off while the node does not
/// answer ([`video_node`]), says nothing about a screen or has no monitor
/// connected; idle while the monitor shows nothing; else ok.
fn screen(name: &str, v: &api::VideoReport) -> (ReadyState, String) {
    let (state, why) = video_node(name, v);
    if state != ReadyState::Ok {
        return (state, why);
    }
    let screen = v
        .nodes
        .iter()
        .find(|n| n.name.eq_ignore_ascii_case(name))
        .and_then(|n| n.screen.as_ref());
    match screen {
        None => (
            ReadyState::Off,
            "the camera says nothing about a screen".to_owned(),
        ),
        Some(s) if !s.connected => (ReadyState::Off, "no monitor connected".to_owned()),
        Some(s) if !s.drawing => (
            ReadyState::Idle,
            "a monitor is connected but shows nothing".to_owned(),
        ),
        Some(s) => (
            ReadyState::Ok,
            match s.source.as_deref() {
                Some("local") => "shows its own camera".to_owned(),
                Some(x) => format!("shows {x}"),
                None => "shows a picture".to_owned(),
            },
        ),
    }
}

/// A video connection: off while no node reports it (or not for longer
/// than [`LINE_FRESH_S`]); idle while no frames arrive, or while a node
/// that counts them has read it once (nothing to compare yet); else ok.
pub(crate) fn video_line(id: &str, v: &api::VideoReport) -> (ReadyState, String) {
    let Some(c) = v.connections.iter().find(|c| c.id == id) else {
        return (ReadyState::Off, "no video node reports it".to_owned());
    };
    let age = c.age_s.unwrap_or(i64::MAX);
    if age > LINE_FRESH_S {
        return (ReadyState::Off, format!("not reported for {age} s"));
    }
    match (
        c.received,
        c.counts_received,
        c.fps.filter(|f| f.is_finite()),
    ) {
        (Some(0), ..) => (
            ReadyState::Idle,
            "no frames received in the newest read".to_owned(),
        ),
        (Some(n), ..) => (
            ReadyState::Ok,
            format!("{n} frames received in the newest read"),
        ),
        // Its node counts frames but this read has no earlier one to
        // compare (its first): a frozen input reads so too, so no ok
        // before the next read.
        (None, true, _) => (
            ReadyState::Idle,
            "frames not compared yet: no earlier read".to_owned(),
        ),
        // Its node judges its newest window bad (no picture: camera-box
        // keeps the last fps), whatever the fps says.
        (None, false, _) if c.quality_health.as_deref() == Some("bad") => (
            ReadyState::Idle,
            c.quality_problems.first().map_or_else(
                || "its node judges it bad".to_owned(),
                |p| format!("its node judges it bad: {p}"),
            ),
        ),
        (None, false, Some(f)) if f > 0.0 => (
            ReadyState::Ok,
            format!("{} fps", svc::figure(&Value::from(f))),
        ),
        (None, false, Some(_)) => (ReadyState::Idle, "0 fps in its newest window".to_owned()),
        (None, false, None) => (
            ReadyState::Ok,
            format!("reported {age} s ago; its node counts no frames received"),
        ),
    }
}

/// The event set from the box's config, and each entry's state as the
/// log last said it.
#[derive(Debug, Default)]
pub struct Event {
    pub entries: Vec<Entry>,
    /// Each entry's state as last said; `None` before the first answer.
    said: Mutex<Vec<Option<ReadyState>>>,
}

impl Event {
    pub fn new(entries: Vec<Entry>) -> Self {
        let said = Mutex::new(vec![None; entries.len()]);
        Self { entries, said }
    }

    /// The set judged by `judged` (a call of [`judge`] on
    /// [`Self::entries`]), with the lines it logged, each with whether it
    /// is a warning: an entry not ok at the first answer, and every change
    /// of an entry's state after it, once. One answer at a time, logged
    /// before the next is judged, so two reads at once never log an older
    /// answer after a newer one.
    pub fn judged(
        &self,
        judged: impl FnOnce() -> Vec<api::ReadyItem>,
    ) -> (Vec<api::ReadyItem>, Vec<(bool, String)>) {
        let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        let items = judged();
        said.resize(items.len(), None);
        let mut lines = Vec::new();
        for (was, i) in said.iter_mut().zip(&items) {
            let was_word = match *was {
                Some(w) if w == i.state => None,
                Some(w) => Some(format!(" (was {})", w.word())),
                None if i.state == ReadyState::Ok => None,
                None => Some(String::new()),
            };
            if let Some(was_word) = was_word {
                lines.push((
                    i.state != ReadyState::Ok,
                    format!(
                        "readiness: {} {}{was_word}: {}",
                        i.name,
                        i.state.word(),
                        i.why
                    ),
                ));
            }
            *was = Some(i.state);
        }
        for (bad, line) in &lines {
            if *bad {
                warn!("{line}");
            } else {
                info!("{line}");
            }
        }
        (items, lines)
    }
}

/// The video network as its reader last saw it ([`crate::video::live`]),
/// with what [`judge`] and the alarms read of a connection: its id, its
/// node, its ends, its age, the frames its newest read received and whether
/// its node counts them, its JPEG XS window's fps. No windows: never the
/// history DB, so a DB that fails turns no entry off and costs the Map's
/// reads nothing.
pub fn video_now(latest: &crate::video::Latest) -> api::VideoReport {
    let (discovery_error, nodes, seen) = crate::video::live(latest);
    let connections = seen
        .into_iter()
        .map(|s| {
            let quality = crate::video::Quality::of(&s.conn).0;
            api::VideoConn {
                age_s: Some(i64::try_from(s.at.elapsed().as_secs()).unwrap_or(i64::MAX)),
                fps: quality.fps,
                quality_health: quality.health,
                quality_problems: quality.problems,
                received: s.received,
                counts_received: s.conn.frames_received.as_u64().is_some(),
                id: s.conn.id,
                node: s.node,
                // Its ends: the alarms (#259) name it by them.
                source: s.conn.source,
                sink: s.conn.sink,
                sink_input: s.conn.sink_input,
                kind: s.conn.kind,
                direction: s.conn.direction,
                latency_ms: s.conn.latency_ms,
                ..api::VideoConn::default()
            }
        })
        .collect();
    api::VideoReport {
        discovery_error,
        nodes,
        connections,
        ..api::VideoReport::default()
    }
}

/// The event set judged now from the readers' live state (no DB, no
/// request to any machine); an empty set reads nothing.
pub fn now(s: &crate::Shared) -> Vec<api::ReadyItem> {
    let entries = &s.readiness.entries;
    if entries.is_empty() {
        return Vec::new();
    }
    let video = video_now(&s.video);
    let devices = crate::dante::snapshot(&s.dante);
    let services = s.services.snapshot(std::time::Instant::now());
    let links = links::now(&s.switches);
    judge(entries, &services, &devices, &video, &links)
}

/// `GET /api/readiness`: the event set judged now (#294) and whether it is
/// due now: a production runs, or an event of the plan is near or runs
/// (#386, #454). Each change of an entry's state is logged once, when the set
/// is read.
pub async fn route(
    State(s): State<crate::Shared>,
) -> Result<axum::Json<api::Readiness>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let (items, _logged) = s.readiness.judged(|| now(&s));
        api::Readiness {
            items,
            due: s.alarms.production() == Some(api::Production::On)
                || crate::events::due(&s, crate::history::unix_now()),
        }
    })
    .await
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "readiness: task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

pub mod links;
#[cfg(test)]
mod tests;
