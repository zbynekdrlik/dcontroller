//! The video network reader (dcontroller #124 phase 1): camera-box's video
//! nodes (camboxes, the OBS boxes), found through the discovery URL the
//! box's config names (`video_nodes_url`, a site fact), each asked its
//! `GET` every [`READ_EVERY`]. The contract is camera-box's (#1540,
//! schema 1): every connection's counters are cumulative since its
//! `counters_since` within the node's `run_id`; the reader stores what each
//! read added ([`summed`]): within a run only growth, a reconnect moving
//! `counters_since` alone counts nothing again (#259), and a new run counts
//! nothing in its first minute.
//! A loss is lost frames, a JPEG XS link's damaged pictures
//! (`slices_concealed`) and Dante receive holes; lost slices are parts of a
//! picture and counted apart, as is what a link's resend did (#281).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use mcontrol_api as api;
use serde::Deserialize;
use tracing::{info, warn};

mod received;
mod streamer;
mod vswitcher;
pub use received::delta_received;

/// How often every node is asked (and its connections stored).
pub const READ_EVERY: Duration = Duration::from_secs(10);
/// How often the node list is read again.
pub const DISCOVER_EVERY: Duration = Duration::from_secs(60);
/// How long one ask waits.
pub const WAIT: Duration = Duration::from_secs(2);
/// Unanswered asks in a row after which a node is taken as silent.
pub const MISSES: u32 = 3;

/// How far a node's `read_at` may be from the read, seconds: it samples
/// every 10 s.
pub const CLOCK_OFF_S: i64 = 30;
/// How far past a range its losses are given, seconds ([`api::LOSS_NEAR_S`]).
pub const NEAR_S: i64 = api::LOSS_NEAR_S;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Listed {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    pub url: String,
}

#[derive(Deserialize)]
struct Discovery {
    #[serde(default)]
    schema: Option<u64>,
    #[serde(default)]
    nodes: Vec<Listed>,
}

/// A text field; `null` reads as empty, as a missing field does
/// (camera-box gives an NDI output's `sink` as `null`).
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// One connection as a node's read gives it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ConnRead {
    pub id: String,
    #[serde(default, deserialize_with = "text")]
    pub source: String,
    #[serde(default, deserialize_with = "text")]
    pub sink: String,
    #[serde(default, deserialize_with = "text")]
    pub sink_input: String,
    #[serde(default, deserialize_with = "text")]
    pub kind: String,
    #[serde(default, deserialize_with = "text")]
    pub direction: String,
    #[serde(default)]
    pub latency_ms: Option<f64>,
    /// The frames its node received since `counters_since` (camera-box's
    /// OBS inputs, cumulative; #294: a frozen NDI input keeps answering
    /// with the same count). As read: absent while the node counts none,
    /// and one of the wrong type never refuses the node's read.
    #[serde(default)]
    pub frames_received: serde_json::Value,
    #[serde(default)]
    pub frames_lost: u64,
    /// JPEG XS slices lost on the way (camera-box's OBS reads).
    #[serde(default)]
    pub slices_lost: u64,
    /// Dante receive holes (camera-box's OBS reads).
    #[serde(default)]
    pub rx_holes: u64,
    #[serde(default)]
    pub frames_duplicated: u64,
    #[serde(default)]
    pub frames_skipped: u64,
    /// Pictures with at least one slice concealed: damaged ones.
    #[serde(default)]
    pub slices_concealed: u64,
    /// The receiver's reserve for a resend, ms, and what the resend did
    /// since `counters_since` (#281, camera-box issue 1553). As read: a
    /// key is absent while the node names no number (never 0), and one of
    /// the wrong type never refuses the node's read.
    #[serde(default)]
    pub resend_hold_ms: serde_json::Value,
    #[serde(default)]
    pub jxs_asked_datagrams: serde_json::Value,
    #[serde(default)]
    pub jxs_asked_slices: serde_json::Value,
    #[serde(default)]
    pub jxs_recovered: serde_json::Value,
    #[serde(default)]
    pub jxs_too_late: serde_json::Value,
    /// Pictures that arrived and OBS took too late, and those nothing of
    /// arrived (#283), read as the ones above.
    #[serde(default)]
    pub jxs_dropped_unread: serde_json::Value,
    #[serde(default)]
    pub jxs_frames_skipped: serde_json::Value,
    /// The sender has no picture to send: a camera that is off or is being
    /// switched on. Only a strih's vswitcher says so (#452).
    #[serde(skip)]
    pub dark: bool,
    /// Pictures that came too broken to decode: damaged ones too.
    #[serde(default)]
    pub jxs_undecodable: serde_json::Value,
    #[serde(default, deserialize_with = "text")]
    pub counters_since: String,
    /// A JPEG XS link's quality in its node's newest 5 s window (#245,
    /// camera-box issue 1589), as the read gives it: [`Quality::of`] keeps
    /// what fits, so a field of the wrong type never refuses the node's
    /// read. Absent (`null`) on other links and older nodes.
    #[serde(default)]
    pub bpp: serde_json::Value,
    #[serde(default)]
    pub fps: serde_json::Value,
    #[serde(default)]
    pub quality_detail: serde_json::Value,
    #[serde(default)]
    pub quality_health: serde_json::Value,
    #[serde(default)]
    pub quality_problems: serde_json::Value,
}

impl ConnRead {
    /// Its resend counts, when the read carries all four as numbers.
    pub fn resend(&self) -> Option<api::VideoResend> {
        Some(api::VideoResend {
            asked_packets: self.jxs_asked_datagrams.as_u64()?,
            asked_slices: self.jxs_asked_slices.as_u64()?,
            recovered: self.jxs_recovered.as_u64()?,
            too_late: self.jxs_too_late.as_u64()?,
        })
    }
}

/// A JPEG XS link's quality as read (#245): bits per pixel and frames per
/// second (finite numbers), its node's own line, its health word and what
/// it finds wrong (texts; an empty text and a `null` item are none).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quality {
    pub bpp: Option<f64>,
    pub fps: Option<f64>,
    pub detail: Option<String>,
    pub health: Option<String>,
    pub problems: Vec<String>,
}

impl Quality {
    /// The quality a connection's read gives, and what in it does not fit
    /// (a field of the wrong type, an item of the problems that is no
    /// text), each said as `<field> <its JSON>`: left out, never a refused
    /// read.
    pub fn of(c: &ConnRead) -> (Self, Vec<String>) {
        use serde_json::Value;
        let mut misfits = Vec::new();
        let mut miss = |field: &str, v: &Value| misfits.push(format!("{field} {v}"));
        let mut number = |field: &str, v: &Value| match v {
            Value::Null => None,
            Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => n.as_f64(),
            other => {
                miss(field, other);
                None
            }
        };
        let bpp = number("bpp", &c.bpp);
        let fps = number("fps", &c.fps);
        let mut text = |field: &str, v: &Value| match v {
            Value::Null => None,
            Value::String(t) => (!t.trim().is_empty()).then(|| t.clone()),
            other => {
                miss(field, other);
                None
            }
        };
        let detail = text("quality_detail", &c.quality_detail);
        let health = text("quality_health", &c.quality_health);
        let problems = match &c.quality_problems {
            Value::Null => Vec::new(),
            Value::Array(items) => items
                .iter()
                .filter_map(|v| match v {
                    Value::Null => None,
                    Value::String(t) => (!t.trim().is_empty()).then(|| t.clone()),
                    other => {
                        miss("quality_problems item", other);
                        None
                    }
                })
                .collect(),
            other => {
                miss("quality_problems", other);
                Vec::new()
            }
        };
        (
            Quality {
                bpp,
                fps,
                detail,
                health,
                problems,
            },
            misfits,
        )
    }

    /// Whether it says anything: a link with none is no JPEG XS link of a
    /// node that judges it.
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// The quality a report gives of a link its node has not reported for
    /// `age_s` (#245): from [`api::HELD_MS`] on (#345: a trouble counts on
    /// the page once it lasts), `bad`, "not read for N s",
    /// whatever its node last said (the node is silent; its last window is
    /// no reading of now). A link with no quality keeps none.
    pub fn at_age(self, age_s: u64) -> Self {
        if self.is_none() || age_s.saturating_mul(1000) < api::HELD_MS {
            return self;
        }
        Quality {
            health: Some(api::QualityHealth::Bad.word().to_owned()),
            problems: vec![format!("not read for {age_s} s")],
            ..self
        }
    }
}

/// What the log last said of a link's quality (#245), and a different
/// health word read once: a change of the word is said once two reads in
/// a row agree on it, so a link flapping around 27 fps is not logged every
/// read. Only the word counts: camera-box's problems carry measured
/// numbers ("25.3 fps, below 27", "7 slices lost in the last 5 s window",
/// "no window line for 35 s") that move from read to read; the line says
/// the newest. The Map follows every read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QualityLog {
    said: Option<Said>,
    seen: Option<Option<String>>,
}

/// A link's quality as its log says it: its health word and its problems.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub health: Option<String>,
    pub problems: Vec<String>,
}

impl QualityLog {
    /// A read's quality; `Some((was, now))` when the log says it now: `was`
    /// the line said before, `now` this read's, its problems the newest. A
    /// link that never had a quality (an NDI link) is never said.
    pub fn read(&mut self, now: Said) -> Option<(Option<Said>, Said)> {
        let word = &now.health;
        if self.said.as_ref().map(|s| &s.health) == Some(word) {
            self.seen = None;
            return None;
        }
        if self.seen.as_ref() != Some(word) {
            self.seen = Some(word.clone());
            return None;
        }
        self.seen = None;
        let was = self.said.replace(now.clone());
        if was.is_none() && now.health.is_none() {
            return None;
        }
        Some((was, now))
    }
}

impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let health = self.health.as_deref().unwrap_or("none");
        if self.problems.is_empty() {
            write!(f, "{health}")
        } else {
            write!(f, "{health}: {}", self.problems.join("; "))
        }
    }
}

/// How the log says a link's quality (#245), by the one reading of its
/// health word ([`api::QualityHealth`]): `true` for a warning.
pub fn quality_note(health: Option<&str>) -> (bool, &'static str) {
    match health.map(api::QualityHealth::of) {
        None => (false, "video: quality none"),
        Some(Some(api::QualityHealth::Ok)) => (false, "video: quality ok"),
        Some(Some(api::QualityHealth::Warn | api::QualityHealth::Bad)) => {
            (true, "video: quality in trouble")
        }
        Some(None) => (true, "video: quality health word not known"),
    }
}

/// A node's read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct NodeRead {
    #[serde(default)]
    pub schema: Option<u64>,
    #[serde(default, deserialize_with = "text")]
    pub run_id: String,
    /// When its run began (RFC 3339), as the node says.
    #[serde(default, deserialize_with = "text")]
    pub run_start: String,
    /// A camera node's own counters (camera-box 1.8.19 on, cambox only),
    /// since `counters_since`: grid repeats (vcapture 1.9.x; lost frames
    /// before it), dropped and corrupted at its capture.
    #[serde(default)]
    pub capture_lost: Option<u64>,
    #[serde(default)]
    pub capture_dropped: Option<u64>,
    #[serde(default)]
    pub capture_corrupted: Option<u64>,
    /// The pictures the device never delivered (vstack#93, vcapture
    /// 1.9.x): `capture_dropped` + `capture_gap_pictures`. When a camera
    /// says it, its loss is this and its corrupted pictures:
    /// `capture_lost` is then the emit grid's repeats, no picture lost.
    #[serde(default)]
    pub capture_lost_pictures: Option<u64>,
    /// The camera's picture is black (vcapture 2.x): it is off, or gives no
    /// signal. Kept as sent: a value of another type never refuses the read.
    #[serde(default)]
    pub black: serde_json::Value,
    #[serde(default, deserialize_with = "text")]
    pub counters_since: String,
    #[serde(default)]
    pub connections: Vec<ConnRead>,
    /// Where the node's PC loses packets (#283, camera-box issue 1553);
    /// read by [`Stages::of`], so what does not fit never refuses the read.
    #[serde(default)]
    pub loss_stages: serde_json::Value,
    /// The cameraman's screen (vstack#106); read by [`screen_of`], so what
    /// does not fit never refuses the read.
    #[serde(default)]
    pub display: serde_json::Value,
}

/// A node's `display`, or `None` when it publishes none (an OBS box, a
/// vcapture before 1.9.12) or one that does not say whether a monitor is
/// connected.
pub fn screen_of(display: &serde_json::Value) -> Option<api::VideoScreen> {
    Some(api::VideoScreen {
        connected: display.get("connected")?.as_bool()?,
        drawing: display.get("drawing").and_then(serde_json::Value::as_bool) == Some(true),
        source: display
            .get("source")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned),
    })
}

/// A node's `loss_stages`: its timed losses, the counters it could not
/// read, and the span it counted (its `since` to its `read_at`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stages {
    pub unread: Vec<String>,
    pub events: Vec<api::VideoLoss>,
    pub span: Option<(i64, i64)>,
    /// From when on every read of it had every counter ([`Stages::after`]).
    pub from: Option<i64>,
}

impl Stages {
    /// `None` when the node publishes none. An event without a readable
    /// time is left out; a stage it does not name lost nothing then.
    pub fn of(v: &serde_json::Value) -> Option<Self> {
        let o = v.as_object()?;
        let texts = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t.as_str().map(str::to_owned))
                .collect()
        };
        let time = |v: Option<&serde_json::Value>| {
            time::OffsetDateTime::parse(
                v?.as_str()?,
                &time::format_description::well_known::Rfc3339,
            )
            .ok()
            .map(time::OffsetDateTime::unix_timestamp)
        };
        let events = o
            .get("events")
            .and_then(|e| e.as_array())
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let n = |k: &str| e.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
                Some(api::VideoLoss {
                    t: time(e.get("at"))?,
                    card: n("card"),
                    kernel: n("kernel"),
                    queue: n("queue"),
                    queue_video: n("queue_video"),
                    busy_pct: e.get("busy_pct").and_then(serde_json::Value::as_f64),
                    top: e.get("top").map(texts).unwrap_or_default(),
                })
            })
            .collect();
        Some(Stages {
            unread: o.get("unread").map(texts).unwrap_or_default(),
            events,
            span: time(o.get("since")).zip(time(o.get("read_at"))),
            from: None,
        })
    }

    /// The losses not in `was`, the node's read before: it gives its last
    /// ones again at every read.
    pub fn new_since(&self, was: Option<&Self>) -> Vec<api::VideoLoss> {
        self.events
            .iter()
            .filter(|e| !was.is_some_and(|w| w.events.contains(e)))
            .cloned()
            .collect()
    }

    /// This read after `was`, the one before it. It is known to have
    /// counted only since the first read mcontrol saw with every counter
    /// there and the node's clock at this one's (`at`, the read's time);
    /// a read with one missing or off, or a new count, starts that over.
    pub fn after(mut self, was: Option<&Self>, at: i64) -> Self {
        let on_time = |s: &(i64, i64)| (at - s.1).abs() <= CLOCK_OFF_S;
        self.from = self
            .span
            .filter(|s| self.unread.is_empty() && on_time(s))
            .map(|now| {
                was.filter(|w| w.span.is_some_and(|s| s.0 == now.0))
                    .and_then(|w| w.from)
                    .unwrap_or(now.1)
            });
        self
    }

    /// The span it counted every loss in.
    pub fn measured(&self) -> Option<(i64, i64)> {
        self.from.zip(self.span).map(|(from, (_, to))| (from, to))
    }
}

/// The id a camera node's own loss is stored under, next to its
/// connections in the history's `video` table (#124): one row per read,
/// as a connection's, so a cambox adds one row per read to its outputs'.
pub fn capture_id(node: &str) -> String {
    format!("capture:{node}")
}

/// A camera node's capture counters as one loss, or `None` when the node
/// counts none (an OBS box): the pictures it never delivered and those it
/// delivered corrupted (vstack#93, dcontroller#292); a camera before
/// `capture_lost_pictures` by its three counters.
pub fn capture_of(n: &NodeRead) -> Option<Counters> {
    let all = match n.capture_lost_pictures {
        Some(pictures) => [Some(pictures), n.capture_corrupted, None],
        None => [n.capture_lost, n.capture_dropped, n.capture_corrupted],
    };
    if all.iter().all(Option::is_none) {
        return None;
    }
    Some(Counters {
        run_id: n.run_id.clone(),
        since: n.counters_since.clone(),
        lost: all.iter().map(|c| c.unwrap_or(0)).sum(),
        dark: n.black == serde_json::json!(true),
        ..Counters::default()
    })
}

fn schema_ok(schema: Option<u64>) -> Result<(), String> {
    match schema {
        Some(n) if n > u64::from(api::VIDEO_SCHEMA) => Err(format!(
            "its read is schema {n}, newer than this mcontrol reads ({}): update mcontrol",
            api::VIDEO_SCHEMA
        )),
        _ => Ok(()),
    }
}

/// The node list; a newer schema is refused, not misread.
pub fn parse_discovery(body: &str) -> Result<Vec<Listed>, String> {
    let d: Discovery =
        serde_json::from_str(body).map_err(|e| format!("node list is no JSON: {e}"))?;
    schema_ok(d.schema)?;
    Ok(d.nodes)
}

/// A node's read; a newer schema is refused, not misread.
pub fn parse_node(body: &str) -> Result<NodeRead, String> {
    let n: NodeRead = serde_json::from_str(body).map_err(|e| format!("read is no JSON: {e}"))?;
    schema_ok(n.schema)?;
    Ok(n)
}

/// A connection's counters at a read, with what they count from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counters {
    pub run_id: String,
    pub since: String,
    pub lost: u64,
    pub duplicated: u64,
    pub skipped: u64,
    pub concealed: u64,
    pub slices: u64,
    pub resend: Option<api::VideoResend>,
    /// Pictures taken too late, pictures nothing of arrived.
    pub late: Option<u64>,
    pub nothing: Option<u64>,
    /// The sender had no picture to send ([`ConnRead::dark`]), or the
    /// camera's own is black ([`NodeRead::black`]); since which read, unix
    /// seconds (0: it has one); and until when its signal settles after it
    /// was off (0: it was not).
    pub dark: bool,
    pub dark_from: i64,
    pub settles_until: i64,
    /// The frames received (#294); `None` while the node counts none.
    pub received: Option<u64>,
    /// When it was read, and when its run began (the node's `run_start`,
    /// else the first read mcontrol saw of the run), unix seconds.
    pub at: i64,
    pub run_since: i64,
}

impl Counters {
    pub fn of(run_id: &str, c: &ConnRead) -> Self {
        Counters {
            run_id: run_id.to_owned(),
            since: c.counters_since.clone(),
            lost: c.frames_lost + c.rx_holes,
            duplicated: c.frames_duplicated,
            skipped: c.frames_skipped,
            concealed: c.slices_concealed + c.jxs_undecodable.as_u64().unwrap_or(0),
            slices: c.slices_lost,
            resend: c.resend(),
            late: c.jxs_dropped_unread.as_u64(),
            nothing: c.jxs_frames_skipped.as_u64(),
            dark: c.dark,
            received: c.frames_received.as_u64(),
            ..Counters::default()
        }
    }

    /// This read at `at` (unix), with when its run began: the run's start
    /// the node says (`run_start`), else the first read of the run (the one
    /// `before`, when it is of the same run).
    pub fn in_run(self, before: Option<&Counters>, run_start: Option<i64>, at: i64) -> Self {
        let same = before
            .filter(|b| b.run_id == self.run_id && b.run_since > 0)
            .map(|b| b.run_since);
        let was_dark = before.filter(|b| b.dark);
        let came = !self.dark && was_dark.is_some_and(Counters::off);
        Counters {
            at,
            run_since: same.or(run_start).unwrap_or(at),
            dark_from: match was_dark {
                _ if !self.dark => 0,
                Some(b) => b.dark_from,
                None => at,
            },
            settles_until: if came {
                at + SIGNAL_SETTLES_S
            } else {
                before.map_or(0, |b| b.settles_until)
            },
            ..self
        }
    }

    /// Dark for so long that its camera is off, not one whose signal fails
    /// for a moment: such losses count (#454).
    fn off(&self) -> bool {
        self.dark && self.at.saturating_sub(self.dark_from) >= OFF_S
    }

    /// Kept as the next read's base: a read without resend counts keeps
    /// the run's last ones, so their return adds only what is new.
    fn keeping(self, before: Option<&Counters>) -> Self {
        let last = before.filter(|b| b.run_id == self.run_id);
        Counters {
            resend: self.resend.or(last.and_then(|b| b.resend)),
            late: self.late.or(last.and_then(|b| b.late)),
            nothing: self.nothing.or(last.and_then(|b| b.nothing)),
            ..self
        }
    }
}

/// How long after a camera's signal came its box may still leave out
/// pictures without a loss, s: its input locks on in steps while the camera
/// is being switched on (PP's cam4 on 30.12.2026: 79 s, #452).
const SIGNAL_SETTLES_S: i64 = 120;

/// How long a camera is dark before it is off, s ([`Counters::off`]).
const OFF_S: i64 = 60;

/// How long a new run counts nothing, s: what a program loses while it
/// starts is no loss of the program (#259; camera-box's own pager counts it
/// so too).
pub const RUN_SETTLES_S: i64 = 60;

/// A line without a frame for longer than this was said by its own alarm
/// (it stands still, 30 s), or was switched off: the burst on its return is
/// no loss, s.
const OUTAGE_S: i64 = 60;

/// How much of a line's highest rate stays from read to read: an outage
/// must not lower what a read may count, a camera set slower does in time.
const RATE_STAYS: f64 = 0.99;

/// What a line's reads said of its frames, for the next read's loss.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arrivals {
    /// When a read last received frames (unix), and the line's frames a
    /// second when it runs (its highest of late).
    pub last_frame: Option<i64>,
    pub rate: Option<f64>,
    /// When it was last read (unix).
    pub read: Option<i64>,
}

impl Arrivals {
    /// A read at `t` that received `received` frames and misses `missing`
    /// (lost, taken too late, never arrived): what of that counts.
    ///
    /// The burst after an outage of over [`OUTAGE_S`] is no loss: a camera
    /// switched off and on turned its line red for hours by one burst
    /// (15 378 at SNV, 21.12.2026). A shorter one is the loss itself, no
    /// other alarm says it. One read counts at most the frames the line's
    /// rate gives since its last frame, those that never arrived cut first.
    pub fn settle(
        &mut self,
        t: i64,
        received: Option<u64>,
        missing: (u64, u64, u64),
    ) -> (u64, u64, u64) {
        let gap = self.last_frame.map_or(0, |last| t.saturating_sub(last));
        let still = self.read != self.last_frame;
        let out = if still && gap > OUTAGE_S && received.is_some_and(|n| n > 0) {
            (0, 0, 0)
        } else if let Some(rate) = self.rate {
            trim(missing, (rate * gap.max(0) as f64).ceil() as u64)
        } else {
            missing
        };
        if let Some(n) = received.filter(|n| *n > 0) {
            let since = self.read.map_or(0, |r| t.saturating_sub(r));
            if since > 0 {
                let kept = self.rate.unwrap_or(0.0) * RATE_STAYS;
                self.rate = Some(kept.max(n as f64 / since as f64));
            }
            self.last_frame = Some(t);
        }
        self.read = Some(t);
        out
    }
}

/// `missing` (lost, late, never arrived) cut to at most `most` in all,
/// those that never arrived first, then the late ones.
fn trim((lost, late, nothing): (u64, u64, u64), most: u64) -> (u64, u64, u64) {
    let mut over = (lost + late + nothing).saturating_sub(most);
    let mut cut = |n: u64| {
        let c = n.min(over);
        over -= c;
        n - c
    };
    let nothing = cut(nothing);
    let late = cut(late);
    (cut(lost), late, nothing)
}

/// What `now` added since `before`: frames lost (damaged pictures too),
/// duplicated, skipped, each by [`summed`]; the first read of a connection
/// adds nothing (what it counted came before mcontrol looked).
pub fn delta(before: Option<&Counters>, now: &Counters) -> (u64, u64, u64) {
    let Some(b) = before else {
        return (0, 0, 0);
    };
    let d = |a: u64, z: u64| summed(b, now, a, z);
    (
        d(b.lost, now.lost) + d(b.concealed, now.concealed),
        d(b.duplicated, now.duplicated),
        d(b.skipped, now.skipped),
    )
}

/// What a counter grew by from `a` to `z`. A node keeps its counts through
/// a reconnect within its run (only `counters_since` moves: SNV's Dante
/// input read the same 473 114 again then, #259), so within one run only
/// growth counts, and a count that fell is a new base, never a loss (the
/// log follower started again and read its last 1 MB anew: a JPEG XS sum fell
/// 11 389 to 4 307 at SNV on 20.12.2026, second review of #259). A new run
/// counts nothing while it is younger than [`RUN_SETTLES_S`] (a new run
/// whose start is not known is that young at its first read); one first read
/// later counts what it counted since its start.
fn summed(before: &Counters, now: &Counters, a: u64, z: u64) -> u64 {
    let known = now.run_since > 0;
    let young = known && now.at.saturating_sub(now.run_since) < RUN_SETTLES_S;
    if before.run_id != now.run_id {
        if known && !young { z } else { 0 }
    } else if young || z < a {
        0
    } else {
        z - a
    }
}

/// The lost slices and the resend counts `now` added since `before`
/// (#281), each by [`summed`]. Counts a node starts to publish within a
/// run count from zero; a read that carries none is `None`, never 0.
pub fn delta_jxs(before: Option<&Counters>, now: &Counters) -> (u64, Option<api::VideoResend>) {
    let Some(b) = before else {
        return (0, now.resend.map(|_| api::VideoResend::default()));
    };
    let d = |a: u64, z: u64| summed(b, now, a, z);
    let was = b.resend.unwrap_or_default();
    (
        d(b.slices, now.slices),
        now.resend.map(|n| api::VideoResend {
            asked_packets: d(was.asked_packets, n.asked_packets),
            asked_slices: d(was.asked_slices, n.asked_slices),
            recovered: d(was.recovered, n.recovered),
            too_late: d(was.too_late, n.too_late),
        }),
    )
}

/// Whether the camera of a line is off ([`Counters::off`]), or was switched
/// on only just now: the pictures its box left out then are no loss (#452),
/// nor are those its capture lost while it locked onto the signal (#454).
fn unlit(now: &Counters) -> bool {
    now.off() || now.at < now.settles_until
}

/// The pictures taken too late and those nothing of arrived that `now`
/// added since `before` (#283), each by [`summed`]; `None`: not published.
/// What was not sent by the box of a camera that is off is none ([`unlit`]).
pub fn delta_pictures(before: Option<&Counters>, now: &Counters) -> (Option<u64>, Option<u64>) {
    let d = |was: fn(&Counters) -> Option<u64>| {
        was(now).map(|z| before.map_or(0, |b| summed(b, now, was(b).unwrap_or(0), z)))
    };
    let nothing = d(|c| c.nothing).map(|n| if unlit(now) { 0 } else { n });
    (d(|c| c.late), nothing)
}

/// A connection as last read, and when.
#[derive(Debug, Clone)]
pub struct Seen {
    pub node: String,
    pub conn: ConnRead,
    pub at: Instant,
    /// The frames that read received ([`delta_received`], #294).
    pub received: Option<u64>,
}

/// What the reader last saw: the discovery's error, the nodes with when
/// each last answered, every connection by id.
#[derive(Debug, Default)]
pub struct State {
    pub discovery_error: Option<String>,
    pub nodes: Vec<(api::VideoNode, Option<Instant>)>,
    pub conns: HashMap<String, Seen>,
    /// Each listed node's name and the host of its URL: the switch
    /// ports name a device by its address with it (#215), and the report
    /// gives it as the node's `host` (#260: the machine it runs on) and
    /// the URL's port as its `port` (#289).
    pub hosts: Vec<(String, String, Option<u16>)>,
    /// Each node's `loss_stages` as last read (#283): the nodes that
    /// publish them.
    pub stages: HashMap<String, Stages>,
}

/// The losses that can have hit the video, summed by the minute with the
/// busiest moment's PC and programs: a lossy hour is 60 rows, and another
/// program's own losses never push a service off the list.
pub fn losses_by_minute(losses: &[api::VideoLoss]) -> Vec<api::VideoLoss> {
    let mut out: Vec<api::VideoLoss> = Vec::new();
    for l in losses.iter().filter(|l| l.hits_video()) {
        match out.last_mut().filter(|o| o.t / 60 == l.t / 60) {
            Some(o) => {
                o.card += l.card;
                o.kernel += l.kernel;
                o.queue += l.queue;
                o.queue_video += l.queue_video;
                if l.busy_pct > o.busy_pct {
                    o.busy_pct = l.busy_pct;
                    o.top.clone_from(&l.top);
                }
            }
            None => out.push(l.clone()),
        }
    }
    out
}

/// The pictures lost, summed by the minute.
pub fn pictures_by_minute(points: &[api::VideoPoint]) -> Vec<api::VideoPoint> {
    let both = |x: Option<u64>, y: Option<u64>| match (x, y) {
        (Some(x), Some(y)) => Some(x + y),
        (x, y) => x.or(y),
    };
    let mut out: Vec<api::VideoPoint> = Vec::new();
    for p in points {
        match out.last_mut().filter(|o| o.t / 60 == p.t / 60) {
            Some(o) => {
                o.lost += p.lost;
                o.late = both(o.late, p.late);
                o.nothing = both(o.nothing, p.nothing);
            }
            None => out.push(p.clone()),
        }
    }
    out
}

/// The node that receives JPEG XS input `id` (#283): the one that reports
/// it, or after it stopped (an input gone the next day) the one its id
/// names (`jxs:<node>:<input>`); `None` for any other connection.
pub fn receiver(st: &State, id: &str) -> Option<String> {
    if let Some(s) = st.conns.get(id) {
        return (s.conn.kind == "jxs" && s.conn.direction == "in").then(|| s.node.clone());
    }
    let (node, _) = id.strip_prefix("jxs:")?.split_once(':')?;
    (!node.contains("->")).then(|| node.to_owned())
}

/// The host of `url` (`http://10.77.9.62:8899/video.json` → `10.77.9.62`).
pub fn url_host(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let netloc = rest.split('/').next()?;
    let host = netloc.rsplit_once(':').map_or(netloc, |(h, _)| h);
    (!host.is_empty()).then_some(host)
}

/// What the reads of a window of `span` s before `now` covered (#292):
/// the sum of each read's covered time as stored (`covered`,
/// [`CaptureReads::read`]), whole, as its loss is counted whole: the rate is
/// the reads' loss over the reads' time. An older row without it counts its
/// first read's interval and each gap to the next read up to three reads'
/// interval (a longer gap is the node off). `reads` oldest first.
pub fn read_time(reads: &[(i64, Option<i64>)], now: i64, span: i64) -> u64 {
    let every = READ_EVERY.as_secs();
    let mut read = 0;
    let mut prev: Option<i64> = None;
    for &(t, covered) in reads.iter().filter(|r| r.0 > now - span && r.0 <= now) {
        read += match covered {
            Some(c) => u64::try_from(c).unwrap_or(0),
            None => prev.map_or(every, |p| u64::try_from(t - p).unwrap_or(0).min(3 * every)),
        };
        prev = Some(t);
    }
    read
}

/// Each camera's capture as last read (#292): its counters and when, on the
/// monotonic clock, so a read gives its loss and the time it covers.
#[derive(Debug, Default)]
pub struct CaptureReads {
    last: HashMap<String, (Counters, std::time::Instant)>,
}

impl CaptureReads {
    /// A read of `id` at `at` (monotonic) and `t` (unix): the loss it adds
    /// ([`delta`]) and the time it covers, s: since the last read of the
    /// same run (the camera ran on, its counters carry the gap); for a new
    /// run since its start (`counters_since`), at most since the last read,
    /// and since the last read when its start does not read; a first read
    /// one read's interval (it counts no loss). Whole seconds, rounded. A
    /// camera that is off or was just switched on loses nothing ([`unlit`]).
    pub fn read(&mut self, id: &str, now: Counters, at: std::time::Instant, t: i64) -> (u64, u64) {
        let every = READ_EVERY.as_secs();
        let before = self.last.get(id);
        // A camera's counters start with its run (#292).
        let start = unix_of(&now.since);
        let now = now.in_run(before.map(|b| &b.0), start, t);
        let (mut lost, _, _) = delta(before.map(|b| &b.0), &now);
        if lost > 0 && unlit(&now) {
            info!(
                id,
                lost,
                "video: lost at the capture of a camera that is off or was just switched on, not counted"
            );
            lost = 0;
        }
        let covered = before.map_or(every, |(b, was)| {
            // Rounded, never cut: a 10.9 s round is 11 s, not 10.
            let since_last = at.saturating_duration_since(*was).as_secs_f64().round() as u64;
            if b.run_id == now.run_id && b.since == now.since {
                since_last
            } else {
                time::OffsetDateTime::parse(
                    &now.since,
                    &time::format_description::well_known::Rfc3339,
                )
                .ok()
                .and_then(|s| u64::try_from(t - s.unix_timestamp()).ok())
                .map_or(since_last, |s| s.min(since_last))
            }
        });
        self.last.insert(id.to_owned(), (now, at));
        (lost, covered)
    }
}

/// When the node's run began (`run_start`), unix seconds; `None` when it
/// does not say it in a form read here.
pub fn run_start(n: &NodeRead) -> Option<i64> {
    unix_of(&n.run_start)
}

/// An RFC 3339 time as unix seconds.
fn unix_of(t: &str) -> Option<i64> {
    time::OffsetDateTime::parse(t, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(time::OffsetDateTime::unix_timestamp)
}

/// Each listed node's name, the host of its URL and its port (when the
/// URL names one), as [`State::hosts`] keeps them.
pub fn hosts_of(listed: &[Listed]) -> Vec<(String, String, Option<u16>)> {
    listed
        .iter()
        .filter_map(|l| {
            let host = url_host(&l.url)?;
            Some((l.name.clone(), host.to_owned(), url_port(&l.url)))
        })
        .collect()
}

/// The port of `url` when it names one (`http://10.77.9.62:8896/video.json`
/// → 8896).
pub fn url_port(url: &str) -> Option<u16> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let netloc = rest.split('/').next()?;
    netloc.rsplit_once(':')?.1.parse().ok()
}

pub type Latest = Arc<RwLock<State>>;

/// A node's connections are those of its last answer (6.12: strih-snv's
/// OBS dropped cam1/4/6/7, and the Map kept their lines): what `node` no
/// longer reports goes.
fn keep_reported(conns: &mut HashMap<String, Seen>, node: &str, ids: &[&str]) {
    conns.retain(|id, s| {
        let keep = s.node != node || ids.contains(&id.as_str());
        if !keep {
            info!(node = %node, conn = %id, "video: connection no longer reported");
        }
        keep
    });
}

/// A node off the list has no connections.
fn keep_listed(conns: &mut HashMap<String, Seen>, nodes: &[&str]) {
    conns.retain(|id, s| {
        let keep = nodes.contains(&s.node.as_str());
        if !keep {
            info!(node = %s.node, conn = %id, "video: node off the list, connection gone");
        }
        keep
    });
}

fn ask(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    agent
        .get(url)
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            ureq::Error::Transport(t) => crate::noanswer::words(&t),
        })?
        .into_string()
        .map_err(|e| format!("not read: {e}"))
}

/// Starts the reader; nothing runs without a discovery URL.
pub fn start(
    url: Option<String>,
    latest: Latest,
    services: Arc<crate::services::Services>,
    history: Arc<crate::history::Store>,
    stop: Arc<AtomicBool>,
) {
    let Some(url) = url.filter(|u| !u.trim().is_empty()) else {
        info!("video: no node list configured (`video_nodes_url`), none asked");
        return;
    };
    info!(url = %url, "video: reading the video nodes");
    std::thread::Builder::new()
        .name("video".into())
        .spawn(move || run(&url, &latest, &services, &history, &stop))
        .expect("spawn the video reader");
}

fn run(
    url: &str,
    latest: &Latest,
    services: &crate::services::Services,
    history: &crate::history::Store,
    stop: &AtomicBool,
) {
    let agent = crate::noanswer::agent().timeout(WAIT).build();
    let mut listed: Vec<Listed> = Vec::new();
    let mut discovered: Option<Instant> = None;
    let mut counters: HashMap<String, Counters> = HashMap::new();
    // Each camera's capture as last read (#292: the time a read covers).
    let mut captures = CaptureReads::default();
    let mut misses: HashMap<String, u32> = HashMap::new();
    // Per connection: the quality fields that did not fit, as last said,
    // and what its quality log last said (#245).
    let mut misfit: HashMap<String, Vec<String>> = HashMap::new();
    let mut qlog: HashMap<String, QualityLog> = HashMap::new();
    // Per connection: what its reads said of its frames (#259).
    let mut arrivals: HashMap<String, Arrivals> = HashMap::new();
    // Each strih's OBS beside a vswitcher that is on: its run and the
    // pictures of the cameras it had got at the round before (#329).
    let mut obs_pictures: HashMap<String, vswitcher::Pictures> = HashMap::new();
    let mut streamer_pictures: HashMap<String, vswitcher::Pictures> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        // An unread list is asked again on the next round, not a minute on.
        let unread = latest
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .discovery_error
            .is_some();
        if unread || discovered.is_none_or(|t| t.elapsed() >= DISCOVER_EVERY) {
            discovered = Some(Instant::now());
            let read = ask(&agent, url).and_then(|b| parse_discovery(&b));
            let mut st = latest.write().unwrap_or_else(|e| e.into_inner());
            match read {
                Ok(nodes) => {
                    if nodes != listed {
                        info!(nodes = nodes.len(), "video: node list read");
                    }
                    st.discovery_error = None;
                    // Nodes keep their last state across a re-read.
                    st.nodes = nodes
                        .iter()
                        .map(|l| {
                            st.nodes
                                .iter()
                                .find(|(n, _)| n.name == l.name)
                                .cloned()
                                .unwrap_or_else(|| {
                                    (
                                        api::VideoNode {
                                            name: l.name.clone(),
                                            kind: l.kind.clone(),
                                            age_s: None,
                                            error: Some("not asked yet".into()),
                                            capture: None,
                                            host: None,
                                            port: None,
                                            screen: None,
                                            run_id: None,
                                            black: None,
                                        },
                                        None,
                                    )
                                })
                        })
                        .collect();
                    let names: Vec<&str> = nodes.iter().map(|l| l.name.as_str()).collect();
                    keep_listed(&mut st.conns, &names);
                    st.hosts = hosts_of(&nodes);
                    listed = nodes;
                }
                Err(e) => {
                    if st.discovery_error.as_deref() != Some(e.as_str()) {
                        warn!(url = %url, error = %e, "video: node list not read");
                    }
                    st.discovery_error = Some(e);
                }
            }
        }
        let t = crate::history::unix_now();
        let known = services.snapshot(Instant::now());
        let names: Vec<&str> = listed.iter().map(|l| l.name.as_str()).collect();
        let cameras: Vec<&str> = listed
            .iter()
            .filter(|l| !l.kind.eq_ignore_ascii_case(api::OBS))
            .map(|l| l.name.as_str())
            .collect();
        for l in &listed {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            // The strih that vswitcher cuts is read from it (#329), the
            // stream PC that streamer has from that (#434).
            let kind_was = {
                let st = latest.read().unwrap_or_else(|e| e.into_inner());
                let node = st.nodes.iter().find(|(n, _)| n.name == l.name);
                node.map(|(n, _)| n.kind.clone())
            };
            let held = |kind: &str| kind_was.as_deref() == Some(kind);
            // Whether OBS gets the pictures of `from`, asked only while both
            // programs say they are on: more than at the round before.
            let was = obs_pictures.remove(&l.name);
            let mut obs_gets = |from: &[&str]| {
                let r = ask(&agent, &l.url).and_then(|b| parse_node(&b)).ok()?;
                let now = vswitcher::pictures(&r, from);
                let grew = was.as_ref().and_then(|w| now.grew(w));
                obs_pictures.insert(l.name.clone(), now);
                grew
            };
            let cuts = vswitcher::on(l, &known, held(api::VSWITCHER), || obs_gets(&cameras));
            // The same of streamer, asked only while OBS gets none.
            let was = streamer_pictures.remove(&l.name);
            let gets = |s: &api::service::Service| {
                let b = ask(&agent, &streamer::url(s)).ok()?;
                let r = streamer::read(&b, &l.name).ok()?;
                // Its one line is the strih's program, whatever it calls it.
                let from: Vec<&str> = r.connections.iter().map(|c| c.source.as_str()).collect();
                let now = vswitcher::pictures(&r, &from);
                let grew = was.as_ref().and_then(|w| now.grew(w));
                streamer_pictures.insert(l.name.clone(), now);
                grew
            };
            let instead = cuts.map(|s| (api::VSWITCHER, s)).or_else(|| {
                let obs_gets = || obs_gets(&names);
                streamer::on(l, &known, held(api::STREAMER), obs_gets, gets)
                    .map(|s| (api::STREAMER, s))
            });
            let read = match instead {
                Some((api::VSWITCHER, s)) => ask(&agent, &vswitcher::url(s)).and_then(|b| {
                    // Without its quality a line goes on as it is.
                    let quality = ask(&agent, &vswitcher::quality_url(s)).unwrap_or_default();
                    vswitcher::read(&b, &quality, &l.name, s, &cameras, t)
                }),
                Some((_, s)) => {
                    ask(&agent, &streamer::url(s)).and_then(|b| streamer::read(&b, &l.name))
                }
                None => ask(&agent, &l.url).and_then(|b| parse_node(&b)),
            };
            let mut st = latest.write().unwrap_or_else(|e| e.into_inner());
            let Some(slot) = st.nodes.iter().position(|(n, _)| n.name == l.name) else {
                continue;
            };
            let kind = instead.map_or(l.kind.as_str(), |(app, _)| app);
            if st.nodes[slot].0.kind != kind {
                info!(node = %l.name, was = %st.nodes[slot].0.kind, now = %kind, from = %instead.map_or(l.url.as_str(), |(_, s)| s.id.as_str()), "video: the node is read from another program");
                st.nodes[slot].0.kind = kind.to_owned();
                // The other one's run is not this one's, and what it
                // counted before is no loss of now.
                st.nodes[slot].0.run_id = None;
                let of = |id: &String| st.conns.get(id).is_some_and(|c| c.node == l.name);
                counters.retain(|id, _| !of(id));
                arrivals.retain(|id, _| !of(id));
            }
            match read {
                Ok(r) => {
                    let was = st.nodes[slot].0.error.take();
                    if was.is_some() {
                        info!(node = %l.name, "video: node answers");
                    }
                    st.nodes[slot].1 = Some(Instant::now());
                    misses.insert(l.name.clone(), 0);
                    // The camera's own loss, stored like a connection's;
                    // the node counts one only while its read carries it
                    // (the report fills in the windows).
                    st.nodes[slot].0.screen = screen_of(&r.display);
                    st.nodes[slot].0.black = r.black.as_bool();
                    st.nodes[slot].0.run_id = (!r.run_id.is_empty()).then(|| r.run_id.clone());
                    let capture = capture_of(&r);
                    st.nodes[slot].0.capture =
                        capture.as_ref().map(|_| api::VideoCapture::default());
                    if let Some(now) = capture {
                        let id = capture_id(&l.name);
                        let (lost, covered) = captures.read(&id, now, std::time::Instant::now(), t);
                        let p = api::VideoPoint {
                            t,
                            lost,
                            covered: Some(covered),
                            ..api::VideoPoint::default()
                        };
                        if let Err(e) = history.add_video(&id, &p) {
                            warn!(node = %l.name, error = %e, "video: capture loss not stored");
                        }
                        if lost > 0 {
                            warn!(node = %l.name, lost, "video: frames lost at capture");
                        }
                    }
                    // Its PC's losses (#283): the node keeps its last ones
                    // and gives them again at every read; a new one is
                    // stored and logged.
                    match Stages::of(&r.loss_stages) {
                        Some(now) => {
                            let was = st.stages.get(&l.name);
                            let now = now.after(was, t);
                            let new = now.new_since(was);
                            if was.is_none() {
                                info!(node = %l.name, losses = new.len(), "video: its PC's losses read");
                            } else if !new.is_empty() {
                                warn!(node = %l.name, losses = new.len(), newest = ?new.last(), "video: packets lost on its PC");
                            }
                            if was.is_none_or(|w| w.unread != now.unread) && !now.unread.is_empty()
                            {
                                warn!(node = %l.name, unread = %now.unread.join(", "), "video: loss counters its PC could not read");
                            }
                            match history.add_video_losses(&l.name, &new, now.measured()) {
                                Ok(()) => {
                                    st.stages.insert(l.name.clone(), now);
                                }
                                // Not kept as seen: stored at the next read.
                                Err(e) => {
                                    warn!(node = %l.name, error = %e, "video: losses not stored")
                                }
                            }
                        }
                        None => {
                            st.stages.remove(&l.name);
                        }
                    }
                    let ids: Vec<String> = r.connections.iter().map(|c| c.id.clone()).collect();
                    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                    keep_reported(&mut st.conns, &l.name, &ids);
                    let began = run_start(&r);
                    for c in r.connections {
                        let now = Counters::of(&r.run_id, &c).in_run(counters.get(&c.id), began, t);
                        let (lost, duplicated, skipped) = delta(counters.get(&c.id), &now);
                        let received = delta_received(counters.get(&c.id), &now);
                        let (slices, resend) = delta_jxs(counters.get(&c.id), &now);
                        let (late, nothing) = delta_pictures(counters.get(&c.id), &now);
                        let before = counters.get(&c.id);
                        let grew = |b: &Counters| b.nothing.unwrap_or(0) < now.nothing.unwrap_or(0);
                        if unlit(&now) && before.is_some_and(grew) {
                            info!(conn = %c.id, left_out = ?now.nothing, before = ?before.and_then(|b| b.nothing),
                                "video: left out by the box of a camera that is off or was just switched on, not counted");
                        }
                        let missing = (lost, late.unwrap_or(0), nothing.unwrap_or(0));
                        let kept = arrivals
                            .entry(c.id.clone())
                            .or_default()
                            .settle(t, received, missing);
                        if kept != missing {
                            info!(conn = %c.id, said = ?missing, counted = ?kept,
                                "video: a burst after no frames, or more than its rate allows, not counted");
                        }
                        let (lost, late, nothing) =
                            (kept.0, late.map(|_| kept.1), nothing.map(|_| kept.2));
                        let now = now.keeping(counters.get(&c.id));
                        counters.insert(c.id.clone(), now);
                        let p = api::VideoPoint {
                            t,
                            latency_ms: c.latency_ms,
                            lost,
                            duplicated,
                            skipped,
                            slices,
                            resend,
                            late,
                            nothing,
                            // A connection's read covers no capture time.
                            covered: None,
                        };
                        if let Err(e) = history.add_video(&c.id, &p) {
                            warn!(conn = %c.id, error = %e, "video: read not stored");
                        }
                        if lost + slices + nothing.unwrap_or(0) > 0 {
                            warn!(conn = %c.id, lost, slices, never_arrived = ?nothing, resend = ?resend, "video: frames damaged or lost");
                        }
                        // A JPEG XS link's quality (#245): what does not
                        // fit is said once per change, a change of its
                        // health or problems once two reads agree.
                        let (q, misfits) = Quality::of(&c);
                        let said = misfit.entry(c.id.clone()).or_default();
                        if *said != misfits {
                            if !misfits.is_empty() {
                                warn!(conn = %c.id, fields = %misfits.join(", "), "video: quality fields of the wrong type left out");
                            }
                            *said = misfits;
                        }
                        let now = Said {
                            health: q.health.clone(),
                            problems: q.problems.clone(),
                        };
                        if let Some((was, now)) = qlog.entry(c.id.clone()).or_default().read(now) {
                            let was = was.map_or_else(|| "none".to_owned(), |w| w.to_string());
                            let detail = q.detail.as_deref().unwrap_or("");
                            match quality_note(now.health.as_deref()) {
                                (true, note) => {
                                    warn!(conn = %c.id, now = %now, was = %was, detail = %detail, "{note}")
                                }
                                (false, note) => {
                                    info!(conn = %c.id, now = %now, was = %was, detail = %detail, "{note}")
                                }
                            }
                        }
                        st.conns.insert(
                            c.id.clone(),
                            Seen {
                                node: l.name.clone(),
                                conn: c,
                                at: Instant::now(),
                                received,
                            },
                        );
                    }
                }
                Err(e) => {
                    let m = misses.entry(l.name.clone()).or_insert(0);
                    *m += 1;
                    let (node, at) = &mut st.nodes[slot];
                    if (at.is_none() || *m >= MISSES) && node.error.as_deref() != Some(e.as_str()) {
                        warn!(node = %l.name, error = %e, "video: node does not answer");
                        node.error = Some(e);
                    }
                }
            }
        }
        let until = Instant::now() + READ_EVERY;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// What the reader last saw, without the history DB: the list's error,
/// the nodes (each with its age and where it runs) and every connection as
/// last read. [`report`] adds the windows; the event's readiness (#294)
/// judges from it alone.
pub fn live(latest: &Latest) -> (Option<String>, Vec<api::VideoNode>, Vec<Seen>) {
    let st = latest.read().unwrap_or_else(|e| e.into_inner());
    (
        st.discovery_error.clone(),
        st.nodes
            .iter()
            .map(|(n, at)| api::VideoNode {
                age_s: at.map(|a| i64::try_from(a.elapsed().as_secs()).unwrap_or(i64::MAX)),
                // Where it runs (#260): the host of its URL as the
                // list last gave it.
                host: st
                    .hosts
                    .iter()
                    .find(|(name, _, _)| *name == n.name)
                    .map(|(_, h, _)| h.clone()),
                port: st
                    .hosts
                    .iter()
                    .find(|(name, _, _)| *name == n.name)
                    .and_then(|(_, _, p)| *p),
                ..n.clone()
            })
            .collect(),
        st.conns.values().cloned().collect(),
    )
}

/// The report `GET /api/video` gives: the nodes and each connection seen,
/// with its windows from the history store.
pub fn report(
    latest: &Latest,
    history: &crate::history::Store,
    now: i64,
) -> Result<api::VideoReport, String> {
    let (discovery_error, mut nodes, seen) = live(latest);
    // A camera node's own loss, from what was stored of it.
    for n in &mut nodes {
        if n.capture.is_some() {
            let id = capture_id(&n.name);
            let w = history.video_windows(&id, now)?;
            let times = history.video_read_times(&id, now)?;
            n.capture = Some(api::VideoCapture {
                lost_5m: w[0].0,
                lost_1h: w[1].0,
                lost_3h: w[2].0,
                lost_6h: w[3].0,
                covered_s: std::array::from_fn(|i| {
                    read_time(&times, now, [300, 3600, 3 * 3600, 6 * 3600][i])
                }),
            });
        }
    }
    let mut connections = Vec::with_capacity(seen.len());
    for s in seen {
        let w = history.video_windows(&s.conn.id, now)?;
        // Its resend counts while its node's newest read carries them.
        let (slices, resend) = history.video_jxs_windows(&s.conn.id, now)?;
        let (late, nothing) = history.video_late_windows(&s.conn.id, now)?;
        let resend = s.conn.resend().map(|_| resend);
        let resend_hold_ms = s.conn.resend_hold_ms.as_u64();
        // Its quality, `bad` once its node has been silent too long.
        let q = Quality::of(&s.conn).0.at_age(s.at.elapsed().as_secs());
        connections.push(api::VideoConn {
            id: s.conn.id.clone(),
            node: s.node,
            source: s.conn.source,
            sink: s.conn.sink,
            sink_input: s.conn.sink_input,
            kind: s.conn.kind,
            direction: s.conn.direction,
            latency_ms: s.conn.latency_ms,
            lost_5m: w[0].0,
            duplicated_5m: w[0].1,
            skipped_5m: w[0].2,
            lost_1h: w[1].0,
            duplicated_1h: w[1].1,
            skipped_1h: w[1].2,
            lost_3h: w[2].0,
            duplicated_3h: w[2].1,
            skipped_3h: w[2].2,
            lost_6h: w[3].0,
            duplicated_6h: w[3].1,
            skipped_6h: w[3].2,
            spark: history.video_spark(&s.conn.id, now)?,
            age_s: Some(i64::try_from(s.at.elapsed().as_secs()).unwrap_or(i64::MAX)),
            bpp: q.bpp,
            fps: q.fps,
            quality_detail: q.detail,
            quality_health: q.health,
            quality_problems: q.problems,
            slices,
            resend_hold_ms,
            resend,
            received: s.received,
            late,
            nothing,
            counts_received: s.conn.frames_received.as_u64().is_some(),
        });
    }
    connections.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(api::VideoReport {
        now,
        discovery_error,
        nodes,
        connections,
        left_out: history.left_out()?,
        // The box's `tally_wifi`, set by the handler (#292).
        tally_wifi: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nodes_url_gives_its_host() {
        assert_eq!(
            url_host("http://10.77.9.62:8899/video.json"),
            Some("10.77.9.62")
        );
        assert_eq!(url_host("http://strih.lan/video.json"), Some("strih.lan"));
        assert_eq!(url_host("http:///x"), None);
    }

    #[test]
    fn a_connection_a_node_no_longer_reports_leaves_the_report() {
        let seen = |node: &str, id: &str| {
            (
                id.to_owned(),
                Seen {
                    node: node.into(),
                    conn: ConnRead {
                        id: id.into(),
                        ..ConnRead::default()
                    },
                    at: Instant::now(),
                    received: None,
                },
            )
        };
        let mut conns: HashMap<String, Seen> = [
            seen("strih", "cam1"),
            seen("strih", "cam2"),
            seen("stream", "pgm"),
            seen("cam9", "cam9-out"),
        ]
        .into_iter()
        .collect();
        // strih answers without cam1: only its own connections move.
        keep_reported(&mut conns, "strih", &["cam2", "new"]);
        let mut ids: Vec<&str> = conns.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["cam2", "cam9-out", "pgm"]);
        // cam9 leaves the node list: its connections go with it.
        keep_listed(&mut conns, &["strih", "stream"]);
        let mut ids: Vec<&str> = conns.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["cam2", "pgm"]);
    }

    const NODE: &str = r#"{"schema": 1, "node": "strih", "kind": "obs",
        "read_at": "2026-11-20T09:30:05Z", "run_start": "2026-11-20T02:49:10Z",
        "run_id": "boot:1",
        "connections": [{"id": "jxs:cam3->strih:in", "source": "cam3", "sink": "strih",
            "sink_input": "JXS cam3 src", "kind": "jxs", "direction": "in",
            "latency_ms": 41.0, "frames_received": 98765, "frames_lost": 2,
            "frames_duplicated": 4, "frames_skipped": 1, "slices_lost": 0,
            "slices_concealed": 3, "relocks": 0, "decoder_opens": 1,
            "counters_since": "2026-11-20T02:49:12Z", "something_new": true}]}"#;

    #[test]
    fn a_node_list_and_a_nodes_read_parse_and_a_newer_schema_is_refused() {
        let l = parse_discovery(
            r#"{"schema": 1, "venue": "x", "nodes": [{"name": "cam2", "kind": "cambox", "url": "http://h:1/video.json"}]}"#,
        )
        .unwrap();
        assert_eq!(
            l[0],
            Listed {
                name: "cam2".into(),
                kind: "cambox".into(),
                url: "http://h:1/video.json".into()
            }
        );
        let e = parse_discovery(r#"{"schema": 2, "nodes": []}"#).unwrap_err();
        assert!(
            e.contains("schema 2, newer than this mcontrol reads (1)"),
            "{e}"
        );
        let n = parse_node(NODE).unwrap();
        assert_eq!(n.run_id, "boot:1");
        let c = &n.connections[0];
        assert_eq!(
            (c.source.as_str(), c.sink.as_str(), c.kind.as_str()),
            ("cam3", "strih", "jxs")
        );
        assert_eq!(
            (c.latency_ms, c.frames_lost, c.slices_concealed),
            (Some(41.0), 2, 3)
        );
        assert!(parse_node(&NODE.replace(r#""schema": 1"#, r#""schema": 3"#)).is_err());
        assert!(parse_node("not json").is_err());
    }

    /// An OBS box's read as camera-box serves it (strih-snv, 27.11.2026):
    /// a JPEG XS input names its loss in lost slices, a Dante input in
    /// receive holes; neither carries `frames_lost`.
    const OBS: &str = r#"{"schema": 1, "node": "strih-snv", "kind": "obs",
        "read_at": "2026-11-27T15:10:30+01:00", "run_start": "2026-11-27T11:17:16+01:00",
        "run_id": "2026-11-27 11-17-16.txt",
        "connections": [
          {"id": "jxs:strih-snv:JXS cam2 src", "sink": "strih-snv", "sink_input": "JXS cam2 src",
           "kind": "jxs", "direction": "in", "counters_since": "2026-11-27T11:17:22.633+01:00",
           "source": "cam2", "jxs_frames": 419601, "jxs_lost_slices": 61, "jxs_concealed": 1,
           "received": 419567, "underruns": 100, "relocks": 0, "latency_ms": 36,
           "frames_received": 419567, "frames_duplicated": 100, "slices_lost": 61,
           "slices_concealed": 1},
          {"id": "dante:strih-snv:mix", "sink": "strih-snv", "sink_input": "mix",
           "kind": "dante", "direction": "in", "counters_since": "2026-11-27T11:17:22.700+01:00",
           "rx_packets": 1000, "rx_gaps": 2, "rx_holes": 5, "rx_loss": 0.5}]}"#;

    #[test]
    fn an_obs_read_counts_damaged_pictures_and_dante_holes_as_lost_and_slices_apart() {
        let n = parse_node(OBS).unwrap();
        let jxs = Counters::of(&n.run_id, &n.connections[0]);
        assert_eq!((jxs.lost, jxs.duplicated, jxs.concealed), (0, 100, 1));
        assert_eq!(jxs.slices, 61);
        // This read publishes no resend counts: none, never 0.
        assert_eq!(jxs.resend, None);
        let before = Counters {
            concealed: 0,
            slices: 20,
            ..jxs.clone()
        };
        // 41 slices lost in one damaged picture: one lost, not 42.
        assert_eq!(delta(Some(&before), &jxs), (1, 0, 0));
        assert_eq!(delta_jxs(Some(&before), &jxs), (41, None));
        assert_eq!(n.connections[0].latency_ms, Some(36.0));
        let dante = Counters::of(&n.run_id, &n.connections[1]);
        assert_eq!(dante.lost, 5);
    }

    /// A cambox's read as camera-box 1.8.19 serves it (cam2, 27.11.2026):
    /// its NDI output has no sink, given as `null`, not left out.
    const CAM: &str = r#"{"capture_corrupted":0,"capture_dropped":0,"capture_frames":176768,
        "capture_lost":169,"connections":[{"counters_since":"2026-11-27T18:58:29Z",
        "direction":"out","frames_duplicated":195,"frames_sent":176937,"frames_skipped":26,
        "id":"ndi:cam2->usb","kind":"ndi","latency_ms":null,"sink":null,"sink_input":null,
        "source":"cam2","stream_name":"usb"},{"bpp":4,"connected":true,
        "counters_since":"2026-11-27T18:58:30Z","direction":"out","frames_sent":88467,
        "id":"jxs:cam2->10.77.9.202:7002","kind":"jxs","latency_ms":15.969,
        "sink":"10.77.9.202:7002","sink_input":null,"source":"cam2","stream_name":null}],
        "counters_since":"2026-11-27T18:58:29Z","kind":"cambox","node":"cam2",
        "read_at":"2026-11-27T19:47:42Z","run_id":"7ccc8e30:8366881",
        "run_start":"2026-11-27T18:58:29Z","schema":1,"version":"1.8.19"}"#;

    #[test]
    fn a_cambox_read_with_null_fields_parses() {
        let n = parse_node(CAM).unwrap();
        let ndi = &n.connections[0];
        assert_eq!((ndi.sink.as_str(), ndi.sink_input.as_str()), ("", ""));
        assert_eq!(Counters::of(&n.run_id, ndi).skipped, 26);
        let jxs = &n.connections[1];
        assert_eq!(jxs.sink, "10.77.9.202:7002");
        assert_eq!(jxs.latency_ms, Some(15.969));
    }

    /// An OBS box's JPEG XS records with their quality (#245, camera-box
    /// issue 1589), as its `bundle_state_video.py` writes them: an input at
    /// its receiver's cap, the program output (an `out`: `sink` the node
    /// itself, no `source`) stepping its bpp itself, an input that has had
    /// no window yet, and one whose quality fields are `null`.
    const QUALITY: &str = r#"{"schema": 1, "node": "strih-snv", "kind": "obs", "run_id": "r1",
        "connections": [
          {"id": "jxs:strih-snv:JXS cam1 src", "source": "cam1", "sink": "strih-snv",
           "sink_input": "JXS cam1 src", "kind": "jxs", "direction": "in", "latency_ms": 36,
           "counters_since": "2026-12-11T22:00:01.000+01:00",
           "bpp_cap": 4, "bpp": 4, "fps": 30.0, "quality_at": "2026-12-11T22:10:05.120+01:00",
           "quality_detail": "4 bpp (cap 4) · 30.0 fps · lost 0/5 s",
           "quality_health": "ok", "quality_problems": []},
          {"id": "jxs:strih-snv:camera-box JPEG XS program", "sink": "strih-snv",
           "sink_input": "camera-box JPEG XS program", "kind": "jxs", "direction": "out",
           "counters_since": "2026-12-11T22:00:01.000+01:00", "jxs_frames": 9000,
           "bpp": 8, "fps": 25.0, "quality_at": "2026-12-11T22:10:05.300+01:00",
           "bpp_auto": true, "encode_ms_avg": 28.2, "encode_ms_max": 33.4,
           "quality_detail": "8 bpp (auto) · 25.0 fps · encode 28.2/33.4 ms · dropped 0/5 s",
           "quality_health": "warn", "quality_problems": ["25.0 fps, below 27"]},
          {"id": "jxs:strih-snv:JXS cam4 src", "sink": "strih-snv", "sink_input": "JXS cam4 src",
           "kind": "jxs", "direction": "in", "counters_since": null, "bpp_cap": 4,
           "quality_detail": "no window yet (cap 4)", "quality_health": "bad",
           "quality_problems": ["no window line yet"]},
          {"id": "jxs:strih-snv:JXS cam3 src", "sink": "strih-snv", "kind": "jxs",
           "direction": "in", "bpp": null, "fps": null, "bpp_cap": null,
           "quality_detail": null, "quality_health": null, "quality_problems": null}]}"#;

    fn quality(c: &ConnRead) -> Quality {
        let (q, misfits) = Quality::of(c);
        assert!(misfits.is_empty(), "{}: {misfits:?}", c.id);
        q
    }

    #[test]
    fn a_jpeg_xs_links_quality_is_read_with_nulls_and_without() {
        let n = parse_node(QUALITY).unwrap();
        assert_eq!(
            quality(&n.connections[0]),
            Quality {
                bpp: Some(4.0),
                fps: Some(30.0),
                detail: Some("4 bpp (cap 4) · 30.0 fps · lost 0/5 s".into()),
                health: Some("ok".into()),
                problems: vec![],
            }
        );
        let pgm = &n.connections[1];
        assert_eq!((pgm.direction.as_str(), pgm.source.as_str()), ("out", ""));
        assert_eq!(pgm.sink, "strih-snv");
        let q = quality(pgm);
        assert_eq!(
            (q.bpp, q.fps, q.health.as_deref()),
            (Some(8.0), Some(25.0), Some("warn"))
        );
        assert_eq!(q.problems, ["25.0 fps, below 27"]);
        // No window yet: bad, no bpp or fps, the cap in its line.
        assert_eq!(
            quality(&n.connections[2]),
            Quality {
                bpp: None,
                fps: None,
                detail: Some("no window yet (cap 4)".into()),
                health: Some("bad".into()),
                problems: vec!["no window line yet".into()],
            }
        );
        assert!(quality(&n.connections[3]).is_none());
        // An older node, or a link of another kind: none, except a
        // camera-box 1.8.19 cambox's JPEG XS output, which names its bpp.
        for c in parse_node(OBS).unwrap().connections {
            assert!(quality(&c).is_none(), "{}", c.id);
        }
        let cam = parse_node(CAM).unwrap();
        assert!(quality(&cam.connections[0]).is_none());
        assert_eq!(
            quality(&cam.connections[1]),
            Quality {
                bpp: Some(4.0),
                ..Quality::default()
            }
        );
    }

    #[test]
    fn a_quality_field_of_the_wrong_type_is_left_out_and_never_refuses_the_read() {
        let n = parse_node(
            r#"{"schema": 1, "run_id": "r1", "connections": [
              {"id": "a", "kind": "jxs", "direction": "in", "bpp": "4", "fps": 30,
               "quality_detail": "4 bpp · 30.0 fps", "quality_health": 1,
               "quality_problems": "x"},
              {"id": "b", "kind": "jxs", "direction": "in", "bpp": 4, "fps": true,
               "quality_detail": ["no"], "quality_health": "warn",
               "quality_problems": [null, "lost 2/5 s", 5, "", {"a": 1}]}]}"#,
        )
        .unwrap();
        let (a, misfits) = Quality::of(&n.connections[0]);
        assert_eq!(
            a,
            Quality {
                fps: Some(30.0),
                detail: Some("4 bpp · 30.0 fps".into()),
                ..Quality::default()
            }
        );
        assert_eq!(
            misfits,
            [r#"bpp "4""#, "quality_health 1", r#"quality_problems "x""#]
        );
        let (b, misfits) = Quality::of(&n.connections[1]);
        assert_eq!(
            b,
            Quality {
                bpp: Some(4.0),
                health: Some("warn".into()),
                problems: vec!["lost 2/5 s".into()],
                ..Quality::default()
            }
        );
        assert_eq!(
            misfits,
            [
                "fps true",
                r#"quality_detail ["no"]"#,
                "quality_problems item 5",
                r#"quality_problems item {"a":1}"#
            ]
        );
    }

    #[test]
    fn a_silent_nodes_links_turn_bad_with_how_long_they_were_not_read() {
        let q = quality(&parse_node(QUALITY).unwrap().connections[0]);
        // For a minute, as any trouble (#345): as its node last said.
        for age in [30, 45, 59] {
            assert_eq!(q.clone().at_age(age), q);
        }
        let old = q.clone().at_age(60);
        assert_eq!(
            (old.health.as_deref(), old.problems.as_slice()),
            (Some("bad"), ["not read for 60 s".to_owned()].as_slice())
        );
        assert_eq!((old.bpp, old.detail), (q.bpp, q.detail));
        // A link with no quality keeps none.
        assert!(Quality::default().at_age(600).is_none());
    }

    #[test]
    fn the_report_gives_each_link_its_quality_and_a_silent_nodes_bad() {
        let history = crate::history::Store::memory().unwrap();
        let latest: Latest = Arc::default();
        let long_ago = Instant::now().checked_sub(Duration::from_secs(65)).unwrap();
        for mut c in parse_node(QUALITY).unwrap().connections {
            // The program output was last reported 65 s ago.
            let at = if c.direction == "out" {
                long_ago
            } else {
                Instant::now()
            };
            // The frames its newest read received (#294): the inputs
            // count them.
            let received = (c.direction == "in").then_some(300);
            if c.direction == "in" {
                c.frames_received = serde_json::json!(98765);
            }
            latest.write().unwrap().conns.insert(
                c.id.clone(),
                Seen {
                    node: "strih-snv".into(),
                    conn: c,
                    at,
                    received,
                },
            );
        }
        let r = report(&latest, &history, 1_800_000_000).unwrap();
        let by = |id: &str| r.connections.iter().find(|c| c.id == id).unwrap();
        let cam = by("jxs:strih-snv:JXS cam1 src");
        assert_eq!((cam.bpp, cam.fps), (Some(4.0), Some(30.0)));
        assert_eq!((cam.received, cam.counts_received), (Some(300), true));
        assert_eq!(
            cam.quality_detail.as_deref(),
            Some("4 bpp (cap 4) · 30.0 fps · lost 0/5 s")
        );
        assert_eq!(cam.quality_health.as_deref(), Some("ok"));
        let pgm = by("jxs:strih-snv:camera-box JPEG XS program");
        assert_eq!(pgm.quality_health.as_deref(), Some("bad"));
        assert_eq!((pgm.received, pgm.counts_received), (None, false));
        assert_eq!(pgm.quality_problems.len(), 1);
        assert!(
            pgm.quality_problems[0].starts_with("not read for 6"),
            "{:?}",
            pgm.quality_problems
        );
        let none_yet = by("jxs:strih-snv:JXS cam4 src");
        assert_eq!(
            (none_yet.bpp, none_yet.quality_health.as_deref()),
            (None, Some("bad"))
        );
        assert_eq!(none_yet.quality_problems, ["no window line yet"]);
        // Null fields are none, never an empty text.
        let nulls = by("jxs:strih-snv:JXS cam3 src");
        assert_eq!(
            (nulls.bpp, &nulls.quality_detail, &nulls.quality_health),
            (None, &None, &None)
        );
        assert!(nulls.quality_problems.is_empty());
        // The API's answer reads back the same, and an older server's
        // answer (no quality fields) reads as none.
        let json = serde_json::to_string(cam).unwrap();
        assert_eq!(&serde_json::from_str::<api::VideoConn>(&json).unwrap(), cam);
        let mut old = serde_json::to_value(cam).unwrap();
        for k in [
            "bpp",
            "fps",
            "quality_detail",
            "quality_health",
            "quality_problems",
        ] {
            old.as_object_mut().unwrap().remove(k);
        }
        let old: api::VideoConn = serde_json::from_value(old).unwrap();
        assert_eq!((old.bpp, old.quality_health), (None, None));
        assert!(old.quality_problems.is_empty());
    }

    #[test]
    fn a_quality_change_is_logged_once_two_reads_agree_and_a_flap_never() {
        let said = |h: Option<&str>, p: &[&str]| Said {
            health: h.map(str::to_owned),
            problems: p.iter().map(|x| (*x).to_owned()).collect(),
        };
        let ok = said(Some("ok"), &[]);
        let slow = said(Some("warn"), &["26.5 fps, below 27"]);
        let slower = said(Some("warn"), &["25.0 fps, below 27"]);
        let mut log = QualityLog::default();
        // The first read waits for the second.
        assert_eq!(log.read(ok.clone()), None);
        assert_eq!(log.read(ok.clone()), Some((None, ok.clone())));
        assert_eq!(log.read(ok.clone()), None);
        // A link flapping around 27 fps: never two reads in a row.
        for _ in 0..3 {
            assert_eq!(log.read(slow.clone()), None);
            assert_eq!(log.read(ok.clone()), None);
        }
        // Two reads agree: said, with what was said before.
        assert_eq!(log.read(slow.clone()), None);
        assert_eq!(
            log.read(slow.clone()),
            Some((Some(ok.clone()), slow.clone()))
        );
        // Its problems change, its health does not: not said (their
        // numbers move every read; the next change of word says the newest).
        assert_eq!(log.read(slower.clone()), None);
        assert_eq!(log.read(slower.clone()), None);
        // A move to none (a node that no longer judges it).
        assert_eq!(log.read(Said::default()), None);
        assert_eq!(
            log.read(Said::default()),
            Some((Some(slow.clone()), Said::default()))
        );
        // A link that never had a quality is never said.
        let mut ndi = QualityLog::default();
        assert_eq!(ndi.read(Said::default()), None);
        assert_eq!(ndi.read(Said::default()), None);
        assert_eq!(ndi.read(Said::default()), None);
        assert_eq!(slower.to_string(), "warn: 25.0 fps, below 27");
        assert_eq!(Said::default().to_string(), "none");
    }

    /// camera-box's problems carry measured numbers that move from read to
    /// read (#245 re-review): a stale link whose age grows and a lossy link
    /// whose counts vary are said once their health word holds for two
    /// reads, with the newest problems.
    #[test]
    fn a_stale_link_whose_age_grows_and_a_lossy_link_with_varying_counts_are_logged() {
        let said = |h: &str, p: &[&str]| Said {
            health: Some(h.to_owned()),
            problems: p.iter().map(|x| (*x).to_owned()).collect(),
        };
        let ok = said("ok", &[]);
        let stale = |age: u32| said("bad", &[&format!("no window line for {age} s")]);
        let mut log = QualityLog::default();
        assert_eq!(log.read(ok.clone()), None);
        assert_eq!(log.read(ok.clone()), Some((None, ok.clone())));
        // Its window goes stale, its age growing on every read.
        assert_eq!(log.read(stale(25)), None);
        assert_eq!(log.read(stale(35)), Some((Some(ok.clone()), stale(35))));
        // Said once: the age growing says nothing more.
        for age in [45, 55, 65] {
            assert_eq!(log.read(stale(age)), None, "{age}");
        }
        // Back: said once two reads agree, with the stale line before it.
        assert_eq!(log.read(ok.clone()), None);
        assert_eq!(log.read(ok.clone()), Some((Some(stale(35)), ok.clone())));

        let lost = |n: u32| {
            said(
                "warn",
                &[&format!("{n} slices lost in the last 5 s window")],
            )
        };
        let mut log = QualityLog::default();
        assert_eq!(log.read(ok.clone()), None);
        assert_eq!(log.read(ok.clone()), Some((None, ok.clone())));
        assert_eq!(log.read(lost(7)), None);
        assert_eq!(log.read(lost(3)), Some((Some(ok.clone()), lost(3))));
        for n in [12, 1, 9] {
            assert_eq!(log.read(lost(n)), None, "{n}");
        }
        // A flap between two words is still never said.
        for n in [2, 4, 6] {
            assert_eq!(log.read(ok.clone()), None);
            assert_eq!(log.read(lost(n)), None);
        }
    }

    #[test]
    fn the_log_says_a_quality_by_the_one_reading_of_its_health() {
        assert_eq!(quality_note(Some("ok")), (false, "video: quality ok"));
        assert_eq!(
            quality_note(Some("warn")),
            (true, "video: quality in trouble")
        );
        assert_eq!(
            quality_note(Some("bad")),
            (true, "video: quality in trouble")
        );
        assert_eq!(
            quality_note(Some("great")),
            (true, "video: quality health word not known")
        );
        assert_eq!(quality_note(None), (false, "video: quality none"));
        // The same reading as the Map's colour.
        for w in ["ok", "warn", "bad"] {
            assert_eq!(
                api::QualityHealth::of(w).map(api::QualityHealth::word),
                Some(w)
            );
        }
        assert_eq!(api::QualityHealth::of("OK"), None);
    }

    #[test]

    fn a_cambox_reads_its_capture_loss_and_an_obs_box_has_none() {
        let n = parse_node(CAM).unwrap();
        let c = capture_of(&n).unwrap();
        // capture_lost 169 + capture_dropped 0 + capture_corrupted 0.
        assert_eq!(
            (c.run_id.as_str(), c.since.as_str(), c.lost),
            ("7ccc8e30:8366881", "2026-11-27T18:58:29Z", 169)
        );
        let more = parse_node(
            &CAM.replace(r#""capture_dropped":0"#, r#""capture_dropped":6"#)
                .replace(r#""capture_corrupted":0"#, r#""capture_corrupted":7"#),
        )
        .unwrap();
        let after = capture_of(&more).unwrap();
        assert_eq!(after.lost, 182);
        // Only what the read added counts, as for a connection.
        assert_eq!(delta(Some(&c), &after), (13, 0, 0));
        assert_eq!(capture_of(&parse_node(OBS).unwrap()), None);
        assert_eq!(capture_id("cam2"), "capture:cam2");
    }

    #[test]
    fn what_a_capture_loses_while_its_camera_is_switched_on_is_no_loss() {
        // PP's cam1, 30.12.2026 (#454): switched on at 18:57:26 CET, the card
        // locked onto the signal in two seconds and marked its first pictures
        // as broken; "15 pictures lost in 5 min" was an alarm.
        let read = |black: Option<bool>, dropped: u64, corrupted: u64| {
            let mut n = serde_json::json!({"node": "cam1", "kind": "cambox", "schema": 1,
                "run_id": "a", "run_start": "2026-12-30T17:45:58Z",
                "counters_since": "2026-12-30T17:45:58Z",
                "capture_lost_pictures": dropped, "capture_corrupted": corrupted});
            if let Some(b) = black {
                n["black"] = b.into();
            }
            capture_of(&parse_node(&n.to_string()).unwrap()).unwrap()
        };
        let start = std::time::Instant::now();
        let mut reads = CaptureReads::default();
        let mut lost = |c: Counters, after: u64| {
            let at = start + std::time::Duration::from_secs(after);
            let t = 1_798_653_376 + i64::try_from(after).unwrap();
            reads.read("capture:cam1", c, at, t).0
        };
        assert_eq!(lost(read(Some(true), 0, 0), 0), 0);
        assert_eq!(lost(read(Some(true), 1, 0), 60), 0);
        assert_eq!(lost(read(Some(false), 10, 5), 71), 0);
        assert_eq!(lost(read(Some(false), 12, 8), 81), 0);
        // Once it is on, each is one.
        assert_eq!(lost(read(Some(false), 14, 8), 260), 2);
        // A signal that fails for some seconds, again and again, is a cable:
        // all of them count, during it and after it.
        assert_eq!(lost(read(Some(true), 16, 11), 270), 5);
        assert_eq!(lost(read(Some(false), 18, 11), 280), 2);
        assert_eq!(lost(read(Some(false), 19, 11), 290), 1);
        assert_eq!(lost(read(Some(true), 20, 11), 360), 1);
        // Switched off for good: none from its first minute on.
        assert_eq!(lost(read(Some(true), 21, 11), 420), 0);
        // A camera that does not say it counts all of them.
        assert_eq!(lost(read(None, 21, 11), 900), 0);
        assert_eq!(lost(read(None, 27, 11), 1_100), 6);
    }

    #[test]
    fn a_read_covers_the_time_since_the_last_read_of_the_same_run() {
        // Review 8 and 9 of PR #291: a read of the same run covers the time
        // since the run's last read (monotonic: a clock step moves nothing);
        // a new run (another run_id, or the same with its counters' start
        // moved) covers the time since its start, at most since the last
        // read; a first read covers one read's interval and counts nothing.
        let c = |run: &str, since: &str, lost| Counters {
            run_id: run.into(),
            since: since.into(),
            lost,
            ..Counters::default()
        };
        let at = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let mut r = CaptureReads::default();
        let t = 1_800_000_000;
        assert_eq!(
            r.read("cam", c("a", "2027-01-15T08:00:00Z", 3), at, t),
            (0, 10)
        );
        assert_eq!(
            r.read(
                "cam",
                c("a", "2027-01-15T08:00:00Z", 9),
                at + s(600),
                t + 9_999
            ),
            (6, 600)
        );
        // A new run started 120 s before its first read, an hour after the
        // last: its loss since its start over those 120 s.
        let start = t + 600 + 3600 - 120;
        let since = time::OffsetDateTime::from_unix_timestamp(start)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        assert_eq!(
            r.read("cam", c("b", &since, 4), at + s(4200), start + 120),
            (4, 120)
        );
        // The same run_id with its start moved: a new run as well, since
        // its start (50 s), not since the last read (100 s); its count fell
        // within the run, a new base (#259).
        let later = time::OffsetDateTime::from_unix_timestamp(start + 100)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        assert_eq!(
            r.read("cam", c("b", &later, 2), at + s(4300), start + 150),
            (0, 50)
        );
        // A start it cannot read: the time since the last read (review 10
        // of PR #291), never one read's 10 s; its loss is the new run's
        // first minute, which counts nothing (#259).
        assert_eq!(
            r.read("cam", c("x", "?", 1), at + s(4400), start + 250),
            (0, 100)
        );
        // Another camera is its own.
        assert_eq!(
            r.read("cam2", c("a", "?", 5), at + s(4400), start + 250),
            (0, 10)
        );
        // A round of 10.9 s counts 11 s, not 10 (review 10: a fraction
        // dropped every read made the rate 9 % high).
        assert_eq!(
            r.read(
                "cam2",
                c("a", "?", 5),
                at + s(4400) + std::time::Duration::from_millis(10_900),
                start + 261
            ),
            (0, 11)
        );
        // ... and 10.4 s counts 10, never rounded up (review 11).
        assert_eq!(
            r.read(
                "cam2",
                c("a", "?", 5),
                at + s(4400) + std::time::Duration::from_millis(21_300),
                start + 272
            ),
            (0, 10)
        );
        // A new run whose start reads before the last read (its clock an
        // hour behind): at most the time since the last read (review 11).
        let behind = time::OffsetDateTime::from_unix_timestamp(start + 272 - 3600)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        assert_eq!(
            r.read(
                "cam2",
                c("z", &behind, 7),
                at + s(4400) + std::time::Duration::from_millis(121_300),
                start + 372
            ),
            (7, 100)
        );
    }

    #[test]
    fn a_camera_that_counts_its_lost_pictures_is_read_by_them_never_by_its_grid_repeats() {
        // dcontroller#292, vstack#93: `capture_lost` is the emit grid's
        // repeats (a slower source clock raises it with nothing lost); the
        // pictures the device never delivered are `capture_lost_pictures`
        // (= `capture_dropped` + `capture_gap_pictures`). PP cam4, vcapture
        // 1.9.8, 18.12.2026 17:04 CET.
        let cam4 = CAM
            .replace(
                r#""capture_lost":169"#,
                r#""capture_lost":9,"capture_lost_pictures":36,"capture_gap_pictures":8"#,
            )
            .replace(r#""capture_dropped":0"#, r#""capture_dropped":28"#)
            .replace(r#""capture_corrupted":0"#, r#""capture_corrupted":21"#);
        assert!(
            cam4.contains("capture_lost_pictures"),
            "the fixture changed"
        );
        assert!(
            cam4.contains(r#""capture_dropped":28"#),
            "the fixture changed"
        );
        let c = capture_of(&parse_node(&cam4).unwrap()).unwrap();
        assert_eq!(
            c.lost,
            36 + 21,
            "lost pictures + corrupted, no grid repeats, no dropped twice"
        );
    }

    #[test]
    fn the_report_gives_a_camera_its_capture_loss_by_window() {
        let history = crate::history::Store::memory().unwrap();
        let now = 1_800_000_000;
        let p = |t, lost| api::VideoPoint {
            t,
            lost,
            ..api::VideoPoint::default()
        };
        history
            .add_video(&capture_id("cam2"), &p(now - 60, 3))
            .unwrap();
        history
            .add_video(&capture_id("cam2"), &p(now - 1800, 4))
            .unwrap();
        history
            .add_video(&capture_id("cam2"), &p(now - 7200, 5))
            .unwrap();
        // Older than the Map's longest window (#200): in no figure.
        history
            .add_video(&capture_id("cam2"), &p(now - 7 * 3600, 6))
            .unwrap();
        let node = |name: &str, capture| {
            (
                api::VideoNode {
                    name: name.into(),
                    kind: "cambox".into(),
                    capture,
                    ..api::VideoNode::default()
                },
                None,
            )
        };
        let latest: Latest = Arc::default();
        latest.write().unwrap().nodes = vec![
            node("cam2", Some(api::VideoCapture::default())),
            node("strih", None),
        ];
        let r = report(&latest, &history, now).unwrap();
        assert_eq!(
            r.nodes[0].capture,
            Some(api::VideoCapture {
                lost_5m: 3,
                lost_1h: 7,
                lost_3h: 12,
                lost_6h: 12,
                // What each window read of it (#292): its first read's 10 s
                // and each gap to the next up to 30 s (these reads are far
                // apart: the camera was off between them).
                covered_s: [10, 40, 70, 70],
            })
        );
        assert_eq!(r.nodes[1].capture, None);
        // A camera back after weeks off (rows are kept 30 days): what it
        // read since, never since its first row (review 5 of PR #291).
        let cam7 = capture_id("cam7");
        history.add_video(&cam7, &p(now - 20 * 86_400, 0)).unwrap();
        for k in 0..6 {
            let lost = if k == 5 { 9 } else { 0 };
            history
                .add_video(&cam7, &p(now - 50 + k * 10, lost))
                .unwrap();
        }
        latest.write().unwrap().nodes = vec![node("cam7", Some(api::VideoCapture::default()))];
        let r = report(&latest, &history, now).unwrap();
        let c = r.nodes[0].capture.clone().unwrap();
        assert_eq!((c.lost_5m, c.covered_s), (9, [60, 60, 60, 60]));
        // A round of reads that takes 12 s, not 10 (slow or silent nodes in
        // the list, review 6 of PR #291): the time read, never reads × 10 s.
        let cam8 = capture_id("cam8");
        for k in 0..25 {
            history.add_video(&cam8, &p(now - 288 + k * 12, 0)).unwrap();
        }
        latest.write().unwrap().nodes = vec![node("cam8", Some(api::VideoCapture::default()))];
        let r = report(&latest, &history, now).unwrap();
        assert_eq!(r.nodes[0].capture.clone().unwrap().covered_s[0], 298);
        // A gap inside a window is no time read (review 7 of PR #291): read
        // 30 min this morning, off, back for the last hour; each gap
        // between reads counts up to three reads' interval.
        let cam9 = capture_id("cam9");
        for k in 0..180 {
            history
                .add_video(&cam9, &p(now - 5 * 3600 + k * 10, 0))
                .unwrap();
        }
        for k in 0..360 {
            history
                .add_video(&cam9, &p(now - 3590 + k * 10, 0))
                .unwrap();
        }
        latest.write().unwrap().nodes = vec![node("cam9", Some(api::VideoCapture::default()))];
        let r = report(&latest, &history, now).unwrap();
        let c = r.nodes[0].capture.clone().unwrap().covered_s;
        assert_eq!(c[1], 3600, "the last hour's 360 reads, 10 s each");
        assert_eq!(
            c[3],
            1800 + 30 + 3590,
            "the morning's 30 min, one gap of 30 s, the hour's reads after its first"
        );
        // A camera that ran on while it could not be read for 10 min (review
        // 8 of PR #291): the read after the gap carries the gap's loss and
        // says it covered the gap (`covered`, stored per read), so the gap
        // is time read.
        let cam10 = capture_id("cam10");
        let read = |t, lost, covered| api::VideoPoint {
            covered: Some(covered),
            ..p(t, lost)
        };
        for k in 0..=60 {
            history
                .add_video(&cam10, &read(now - 3000 + k * 10, 0, 10))
                .unwrap();
        }
        history
            .add_video(&cam10, &read(now - 1800, 9, 600))
            .unwrap();
        for k in 1..=180 {
            history
                .add_video(&cam10, &read(now - 1800 + k * 10, 0, 10))
                .unwrap();
        }
        history
            .add_video(&capture_id("cam11"), &read(now - 290, 1, 600))
            .unwrap();
        latest.write().unwrap().nodes = vec![
            node("cam10", Some(api::VideoCapture::default())),
            node("cam11", Some(api::VideoCapture::default())),
        ];
        let r = report(&latest, &history, now).unwrap();
        let c = r.nodes[0].capture.clone().unwrap().covered_s;
        assert_eq!(c[1], 610 + 600 + 1800, "the unread 10 min were read time");
        // A read in a window brings its whole time with its whole loss (review
        // 9 of PR #291: clipped time beside unclipped loss read 30 a minute
        // for a camera losing 1): the rate is the reads' loss over the reads'
        // time, whatever the window's length.
        assert_eq!(r.nodes[1].capture.clone().unwrap().covered_s[0], 600);
        let cam12 = capture_id("cam12");
        history.add_video(&cam12, &read(now - 5, 0, 400)).unwrap();
        history.add_video(&cam12, &read(now, 0, 10)).unwrap();
        latest.write().unwrap().nodes = vec![node("cam12", Some(api::VideoCapture::default()))];
        let r = report(&latest, &history, now).unwrap();
        assert_eq!(r.nodes[0].capture.clone().unwrap().covered_s[0], 410);
    }

    #[test]
    fn the_report_gives_each_node_the_host_of_its_url_in_the_list() {
        // #260: the machine a node runs on, so the Map puts the rig
        // services at that host in the node's box.
        let history = crate::history::Store::memory().unwrap();
        let node = |name: &str| {
            (
                api::VideoNode {
                    name: name.into(),
                    kind: "obs".into(),
                    ..api::VideoNode::default()
                },
                None,
            )
        };
        let listed = parse_discovery(
            r#"{"schema": 1, "nodes": [
                {"name": "strih-snv", "kind": "obs", "url": "http://10.77.9.202:8899/video.json"},
                {"name": "cam2", "kind": "cambox", "url": "http://cam2.lan/video.json"}]}"#,
        )
        .unwrap();
        let latest: Latest = Arc::default();
        {
            let mut st = latest.write().unwrap();
            st.nodes = vec![node("strih-snv"), node("cam2"), node("stream-snv")];
            // As the reader keeps them at each read of the list.
            st.hosts = hosts_of(&listed);
        }
        let r = report(&latest, &history, 1_800_000_000).unwrap();
        let host = |name: &str| {
            r.nodes
                .iter()
                .find(|n| n.name == name)
                .unwrap()
                .host
                .clone()
        };
        assert_eq!(host("strih-snv").as_deref(), Some("10.77.9.202"));
        assert_eq!(host("cam2").as_deref(), Some("cam2.lan"));
        // A node the list gave no host for: none, never a guess.
        assert_eq!(host("stream-snv"), None);
        // And the port of its URL (review 5 of PR #291: two cameras on
        // one PC are told apart by it).
        let port = |name: &str| r.nodes.iter().find(|n| n.name == name).unwrap().port;
        assert_eq!(port("strih-snv"), Some(8899));
        assert_eq!(port("cam2"), None, "no port in its URL");
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains(r#""host":"10.77.9.202""#), "{json}");
    }

    /// stream-pp's program input as camera-box serves it (17.12.2026).
    const RESEND: &str = r#"{"schema": 1, "run_id": "r1", "connections": [
        {"id": "jxs:stream-pp:JXS PGM src", "sink": "stream-pp", "kind": "jxs",
         "direction": "in", "counters_since": "s1", "source": "strih-pp",
         "jxs_asked_datagrams": 29048, "jxs_asked_slices": 112660,
         "jxs_recovered": 10790, "jxs_too_late": 116220, "jxs_requests_sent": 9927,
         "resend_hold_ms": 70, "latency_ms": 163, "slices_lost": 201072,
         "slices_concealed": 4846}]}"#;

    #[test]
    fn a_links_resend_counts_are_what_each_read_added_and_absent_is_never_zero() {
        let conn = |body: &str| parse_node(body).unwrap().connections.remove(0);
        let c = conn(RESEND);
        assert_eq!(c.resend_hold_ms.as_u64(), Some(70));
        let all = api::VideoResend {
            asked_packets: 29048,
            asked_slices: 112_660,
            recovered: 10790,
            too_late: 116_220,
        };
        assert_eq!(c.resend(), Some(all));
        let now = Counters::of("r1", &c);
        // The first read: what it counted came before mcontrol looked.
        assert_eq!(
            delta_jxs(None, &now),
            (0, Some(api::VideoResend::default()))
        );
        let more = conn(&RESEND.replace("10790", "10800").replace("116220", "116223"));
        assert_eq!(
            delta_jxs(Some(&now), &Counters::of("r1", &more)).1,
            Some(api::VideoResend {
                recovered: 10,
                too_late: 3,
                ..api::VideoResend::default()
            })
        );
        // A new run counts nothing in its first minute (#259); counts first
        // published in a run count from zero.
        assert_eq!(
            delta_jxs(Some(&now), &Counters::of("r2", &c)).1,
            Some(api::VideoResend::default())
        );
        let none = Counters {
            resend: None,
            ..now.clone()
        };
        assert_eq!(delta_jxs(Some(&none), &now).1, Some(all));
        assert_eq!(delta_jxs(Some(&now), &none).1, None);
        // Counts gone for one read and back: only what is new.
        let kept = none.clone().keeping(Some(&now));
        assert_eq!(
            delta_jxs(Some(&kept), &now).1,
            Some(api::VideoResend::default())
        );
        // A reconnect moves `counters_since` alone: the node's sums go on
        // through it, so they are not counted again.
        let again = Counters::of("r1", &conn(&RESEND.replace("s1", "s2")));
        assert_eq!(
            delta_jxs(Some(&now), &again),
            (0, Some(api::VideoResend::default()))
        );
        assert_eq!(delta(Some(&now), &again), (0, 0, 0));
        // A missing key or one of the wrong type: not published, and the
        // rest of the read stands.
        for body in [
            RESEND.replace("jxs_recovered", "other"),
            RESEND.replace("10790", r#""-""#),
        ] {
            let c = conn(&body);
            assert_eq!(c.resend(), None);
            assert_eq!(c.latency_ms, Some(163.0));
        }
    }

    #[test]
    fn a_nodes_losses_are_read_with_their_time_and_what_does_not_fit_is_left_out() {
        // stream-pp, 17.12.2026, with an event of no readable time.
        let body = r#"{"schema": 1, "run_id": "r1", "loss_stages": {"nic": "rig0",
            "since": "2026-12-17T08:24:54+01:00", "read_at": "2026-12-17T09:05:19+01:00",
            "lost": {"card": 586, "kernel": 0, "queue": 13385, "queue_video": 9493},
            "unread": ["kernel"], "events": [
            {"at": "2026-12-17T08:27:13+01:00", "card": 380, "queue": 3892, "busy_pct": 85,
             "top": ["python3 25", "chrome 18"]},
            {"at": "yesterday", "card": 1}]}}"#;
        let s = Stages::of(&parse_node(body).unwrap().loss_stages).unwrap();
        assert_eq!(s.unread, ["kernel"]);
        assert_eq!(s.span, Some((1_797_492_294, 1_797_494_719)));
        assert_eq!(
            s.events,
            [api::VideoLoss {
                t: 1_797_492_433,
                card: 380,
                kernel: 0,
                queue: 3892,
                queue_video: 0,
                busy_pct: Some(85.0),
                top: vec!["python3 25".into(), "chrome 18".into()],
            }]
        );
        // A node that publishes none, or no object: none.
        assert_eq!(Stages::of(&parse_node(RESEND).unwrap().loss_stages), None);
        let odd = parse_node(r#"{"schema": 1, "loss_stages": "soon"}"#).unwrap();
        assert_eq!(Stages::of(&odd.loss_stages), None);
    }

    #[test]
    fn pictures_taken_too_late_are_what_a_read_added_and_absent_is_none() {
        let read = |n: u64, since: &str| {
            let body = RESEND
                .replace(
                    "\"latency_ms\"",
                    &format!("\"jxs_dropped_unread\": {n}, \"latency_ms\""),
                )
                .replace("s1", since);
            Counters::of("r1", &parse_node(&body).unwrap().connections[0])
        };
        let a = read(43, "s1");
        assert_eq!(delta_pictures(None, &a), (Some(0), None));
        // A reconnect goes on counting.
        assert_eq!(delta_pictures(Some(&a), &read(45, "s2")), (Some(2), None));
    }

    #[test]
    fn only_a_nodes_new_losses_are_stored_and_a_span_with_an_unread_counter_is_not_measured() {
        let loss = |t| api::VideoLoss {
            t,
            card: 1,
            ..api::VideoLoss::default()
        };
        let a = Stages {
            events: vec![loss(1), loss(2)],
            span: Some((0, 10)),
            ..Stages::default()
        };
        assert_eq!(a.new_since(None).len(), 2);
        let b = Stages {
            events: vec![loss(2), loss(3)],
            ..a.clone()
        };
        assert_eq!(b.new_since(Some(&a)), [loss(3)]);
        // Known from the first read seen on, through reads with every
        // counter; a missing one starts it over, as a new count does.
        let read = |since, at, unread: &[&str]| Stages {
            span: Some((since, at)),
            unread: unread.iter().map(|u| (*u).to_owned()).collect(),
            ..Stages::default()
        };
        let one = read(0, 100, &[]).after(None, 105);
        assert_eq!(one.measured(), Some((100, 100)));
        let two = read(0, 110, &[]).after(Some(&one), 110);
        assert_eq!(two.measured(), Some((100, 110)));
        let gap = read(0, 120, &["card"]).after(Some(&two), 120);
        assert_eq!(gap.measured(), None);
        let back = read(0, 130, &[]).after(Some(&gap), 130);
        assert_eq!(back.measured(), Some((130, 130)));
        let anew = read(135, 140, &[]).after(Some(&back), 140);
        assert_eq!(anew.measured(), Some((140, 140)));
        // A node whose clock is off: no span, and none over it later.
        let off = read(135, 150, &[]).after(Some(&anew), 450);
        assert_eq!(off.measured(), None);
        let right = read(135, 460, &[]).after(Some(&off), 460);
        assert_eq!(right.measured(), Some((460, 460)));
    }

    #[test]
    fn a_minutes_losses_are_one_with_the_busiest_moment() {
        let loss = |t, card, busy, top: &str| api::VideoLoss {
            t,
            card,
            busy_pct: busy,
            top: vec![top.into()],
            ..api::VideoLoss::default()
        };
        let m = losses_by_minute(&[
            loss(60, 1, Some(40.0), "a"),
            loss(119, 2, Some(90.0), "b"),
            loss(120, 4, None, "c"),
            api::VideoLoss {
                queue: 50,
                ..loss(240, 0, None, "d")
            },
        ]);
        assert_eq!(m, [loss(60, 3, Some(90.0), "b"), loss(120, 4, None, "c")]);
        let p = |t, lost, late| api::VideoPoint {
            t,
            lost,
            late,
            ..api::VideoPoint::default()
        };
        assert_eq!(
            pictures_by_minute(&[p(60, 1, None), p(70, 2, Some(3)), p(130, 5, None)]),
            [p(60, 3, Some(3)), p(130, 5, None)]
        );
    }

    #[test]
    fn a_links_receiver_is_known_after_its_node_dropped_it() {
        let st = State::default();
        assert_eq!(
            receiver(&st, "jxs:stream-pp:JXS PGM src").as_deref(),
            Some("stream-pp")
        );
        assert_eq!(receiver(&st, "jxs:cam1->strih.lan:7001"), None);
        assert_eq!(receiver(&st, "ndi:strih-pp:CG-obs"), None);
    }

    #[test]
    fn the_report_gives_a_links_reserve_and_its_resend_by_window() {
        let history = crate::history::Store::memory().unwrap();
        let now = 1_800_000_000;
        let add = |t, n| {
            let p = api::VideoPoint {
                t,
                slices: n,
                resend: Some(api::VideoResend {
                    asked_packets: n,
                    asked_slices: 2 * n,
                    recovered: 3 * n,
                    too_late: 4 * n,
                }),
                late: Some(2 * n),
                nothing: (n == 1).then_some(193),
                ..api::VideoPoint::default()
            };
            history.add_video("jxs:stream-pp:JXS PGM src", &p).unwrap();
        };
        add(now - 60, 1);
        add(now - 1800, 10);
        let latest: Latest = Arc::default();
        let put = |body: &str| {
            let conn = parse_node(body).unwrap().connections.remove(0);
            let seen = Seen {
                node: "stream-pp".into(),
                at: Instant::now(),
                conn,
                received: None,
            };
            latest.write().unwrap().conns = [(seen.conn.id.clone(), seen)].into_iter().collect();
        };
        put(RESEND);
        let c = report(&latest, &history, now)
            .unwrap()
            .connections
            .remove(0);
        assert_eq!(c.resend_hold_ms, Some(70));
        assert_eq!(c.slices, [1, 11, 11, 11]);
        // The pictures taken too late and those that never arrived (#259:
        // SNV 19.12.2026 06:03, cam2's 193 in one read).
        assert_eq!((c.late, c.nothing), ([2, 22, 22, 22], [193, 193, 193, 193]));
        let r = c.resend.unwrap();
        assert_eq!((r[0].recovered, r[0].too_late), (3, 4));
        assert_eq!((r[1].asked_packets, r[1].asked_slices), (11, 22));
        // The node stops publishing them: none, whatever is stored.
        put(&RESEND.replace("jxs_", "x_").replace("resend_hold_ms", "x"));
        let c = report(&latest, &history, now)
            .unwrap()
            .connections
            .remove(0);
        assert_eq!((c.resend_hold_ms, c.resend), (None, None));
    }

    #[test]
    fn a_reconnect_counts_what_grew_and_a_new_runs_first_minute_counts_nothing() {
        // SNV 20.12.2026: strih-snv's Dante input read 473 114 lost at
        // 17:55:57, and the same 473 114 again at 20:27:03 when its counters'
        // start moved within the same run (the count did not).
        let t = 1_797_000_000;
        let read = |run: &str, since: &str, lost, at| Counters {
            run_id: run.into(),
            since: since.into(),
            lost,
            at,
            run_since: t - 7200,
            ..Counters::default()
        };
        let before = read("r1", "2026-12-20T16:55:57Z", 473_114, t);
        let moved = read("r1", "2026-12-20T19:27:03Z", 473_114, t + 9060);
        assert_eq!(delta(Some(&before), &moved), (0, 0, 0));
        let grew = read("r1", "2026-12-20T19:27:03Z", 473_200, t + 9070);
        assert_eq!(delta(Some(&moved), &grew), (86, 0, 0));
        // Within the run a count that fell is a new base (#259).
        let fell = read("r1", "2026-12-20T19:30:00Z", 7, t + 9080);
        assert_eq!(delta(Some(&grew), &fell), (0, 0, 0));
        // OBS restarted: what its start-up loses in its first minute is no
        // loss of the program (camera-box's own pager counts it so too).
        let start = t + 10_000;
        let new = |lost, at| Counters {
            run_since: start,
            ..read("r2", "x", lost, at)
        };
        assert_eq!(delta(Some(&fell), &new(900, start + 5)), (0, 0, 0));
        assert_eq!(
            delta(Some(&new(900, start + 5)), &new(950, start + 59)),
            (0, 0, 0)
        );
        assert_eq!(
            delta(Some(&new(950, start + 59)), &new(953, start + 69)),
            (3, 0, 0)
        );
        // A new run first read a minute and more after it began: what it
        // counted since its start is its own.
        assert_eq!(delta(Some(&fell), &new(4, start + 120)), (4, 0, 0));
        // The same rule for a JPEG XS link's sums and its pictures.
        let jxs = |run: &str, n: u64, at| Counters {
            slices: n,
            late: Some(n),
            nothing: Some(n),
            resend: Some(api::VideoResend {
                recovered: n,
                ..api::VideoResend::default()
            }),
            run_since: if run == "r1" { t - 7200 } else { start },
            ..read(run, "s", 0, at)
        };
        let a = jxs("r1", 100, t);
        assert_eq!(delta_jxs(Some(&a), &jxs("r2", 30, start + 5)).0, 0);
        assert_eq!(
            delta_pictures(Some(&a), &jxs("r2", 30, start + 5)),
            (Some(0), Some(0))
        );
        assert_eq!(
            delta_jxs(Some(&a), &jxs("r2", 30, start + 5)).1,
            Some(api::VideoResend::default())
        );
        assert_eq!(delta_jxs(Some(&a), &jxs("r2", 30, start + 61)).0, 30);
    }

    #[test]
    fn a_count_that_falls_within_its_run_is_a_new_base_never_a_loss() {
        // SNV 20.12.2026 22:10:25: camera-box's log follower started again
        // and read the last 1 MB anew; a JPEG XS sum fell from 11 389 to
        // 4 307 within the same run.
        let t = 1_797_801_025;
        let read = |n: u64, at| Counters {
            run_id: "2026-12-20 19-01-02.txt".into(),
            since: "s".into(),
            lost: n,
            slices: n,
            late: Some(n),
            at,
            run_since: t - 7200,
            ..Counters::default()
        };
        let before = read(11_389, t - 10);
        let fell = read(4_307, t);
        assert_eq!(delta(Some(&before), &fell), (0, 0, 0));
        assert_eq!(delta_jxs(Some(&before), &fell).0, 0);
        assert_eq!(delta_pictures(Some(&before), &fell), (Some(0), None));
        // From the new base on, its growth.
        assert_eq!(delta(Some(&fell), &read(4_310, t + 10)), (3, 0, 0));
    }

    #[test]
    fn a_burst_after_reads_with_no_frame_is_no_loss_and_one_read_counts_what_its_time_allows() {
        let t = 1_797_000_000;
        let mut a = Arrivals::default();
        assert_eq!(a.settle(t, Some(300), (0, 0, 0)), (0, 0, 0));
        assert_eq!(a.settle(t + 10, Some(300), (1, 0, 2)), (1, 0, 2));
        // cam2 switched off: its line reads no frame; switched on again, the
        // first read says 15 378 never arrived (20.12.2026). The outage
        // was said by its own alarm.
        assert_eq!(a.settle(t + 20, Some(0), (0, 0, 0)), (0, 0, 0));
        assert_eq!(a.settle(t + 540, Some(0), (0, 0, 0)), (0, 0, 0));
        assert_eq!(a.settle(t + 550, Some(250), (0, 0, 15_378)), (0, 0, 0));
        assert_eq!(a.settle(t + 560, Some(300), (2, 0, 5)), (2, 0, 5));
        // Its node silent for a read: what one read says is at most the
        // frames its rate (30 a second) gives since the last frame, the
        // never-arrived trimmed first.
        assert_eq!(
            a.settle(t + 580, Some(600), (100, 50, 15_378)),
            (100, 50, 450)
        );
        // Black for 20 or 30 s and back: too short for the alarm of a line
        // that stands still, so its missing pictures are the loss.
        for black in [20, 30] {
            let mut a = Arrivals::default();
            a.settle(t, Some(300), (0, 0, 0));
            a.settle(t + 10, Some(300), (0, 0, 0));
            for s in (10..=black).step_by(10) {
                a.settle(t + 10 + s, Some(0), (0, 0, 0));
            }
            let missing = u64::try_from(black).unwrap() * 30;
            let back = a.settle(t + 20 + black, Some(290), (0, 0, missing));
            assert_eq!(back, (0, 0, missing), "{black} s black");
        }
        // The outage itself does not lower the rate the cap takes: 9 s
        // black over two reads.
        let mut a = Arrivals::default();
        a.settle(t, Some(300), (0, 0, 0));
        a.settle(t + 10, Some(300), (0, 0, 0));
        a.settle(t + 20, Some(30), (0, 0, 0));
        assert_eq!(a.settle(t + 30, Some(300), (0, 0, 270)), (0, 0, 270));
        // A line whose rate is not known yet is taken as it says.
        let mut b = Arrivals::default();
        assert_eq!(b.settle(t, Some(300), (0, 0, 9_000)), (0, 0, 9_000));
    }

    #[test]
    fn a_reads_run_began_when_its_node_says_else_at_its_first_read() {
        let t = 1_797_000_000;
        let c = |run: &str| Counters {
            run_id: run.into(),
            ..Counters::default()
        };
        let first = c("r1").in_run(None, None, t);
        assert_eq!((first.at, first.run_since), (t, t));
        let next = c("r1").in_run(Some(&first), None, t + 10);
        assert_eq!((next.at, next.run_since), (t + 10, t));
        // Its node says when it began.
        assert_eq!(c("r1").in_run(None, Some(t - 600), t).run_since, t - 600);
        // A new run begins anew.
        assert_eq!(c("r2").in_run(Some(&next), None, t + 20).run_since, t + 20);
        // The node's run start read from its read.
        let n = parse_node(OBS).unwrap();
        assert_eq!(run_start(&n), Some(1_795_774_636));
        assert_eq!(run_start(&parse_node(QUALITY).unwrap()), None);
    }

    #[test]
    fn a_reads_frames_are_what_it_added_and_a_restart_counts_from_zero() {
        let c = |run: &str, since: &str, lost, dup, skip, conc| Counters {
            run_id: run.into(),
            since: since.into(),
            lost,
            duplicated: dup,
            skipped: skip,
            concealed: conc,
            ..Counters::default()
        };
        let a = c("r1", "s1", 2, 4, 1, 3);
        // The first read: what it counted came before.
        assert_eq!(delta(None, &a), (0, 0, 0));
        assert_eq!(delta(Some(&a), &c("r1", "s1", 5, 4, 2, 3)), (3, 0, 1));
        // Damaged pictures are a loss too.
        assert_eq!(delta(Some(&a), &c("r1", "s1", 2, 4, 1, 7)), (4, 0, 0));
        // A node restart in its first minute counts nothing (#259); a
        // counter that fell within its run is a new base (#259).
        assert_eq!(delta(Some(&a), &c("r2", "s1", 1, 0, 0, 0)), (0, 0, 0));
        assert_eq!(delta(Some(&a), &c("r1", "s2", 0, 2, 0, 0)), (0, 0, 0));
        assert_eq!(delta(Some(&a), &c("r1", "s1", 1, 4, 1, 3)), (0, 0, 0));
    }
}
