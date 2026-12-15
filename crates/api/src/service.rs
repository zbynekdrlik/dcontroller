//! Rig services under the common contract (dcontroller #197, airuleset
//! rules/av-rig-services.md): `GET /api/status` {app, version, run_id,
//! health, problems, ...}, `GET`/`PUT /api/config` with an ETag, `GET
//! /api/schema` (JSON Schema) and `GET /api/sources` (picker lists). The
//! server reads them, the Map shows them; both sides share these types and
//! the change list a save confirms and logs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A leg's arrows (at the service's end, at the far end) as its way:
/// `up`, `down`, `both`, or empty for none.
pub fn way(arrows: (bool, bool)) -> &'static str {
    match arrows {
        (true, true) => "both",
        (true, false) => "up",
        (false, true) => "down",
        (false, false) => "",
    }
}

/// The status fields the contract names; every other field of a status is
/// the service's own and is shown as it is. Version 2 (#260,
/// `docs/rig-service-contract.md` §2-§3) adds the machine and on/off.
pub const CONTRACT_FIELDS: [&str; 10] = [
    "app",
    "version",
    "run_id",
    "health",
    "problems",
    "links",
    "contract",
    "machine",
    "state",
    "switchable",
];

/// The machine a service says it runs on (contract v2 §2, #260): its rig
/// name (the one the rig uses everywhere, not the OS hostname when the two
/// differ) and every IPv4 address it has on the rig's networks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceMachine {
    pub name: String,
    pub addresses: Vec<String>,
}

/// `POST /api/services/{id}/state` (#260 step 3): the state asked, `on` or
/// `off`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateSet {
    pub state: String,
}

/// Its answer: `ok` once the service reads back the state asked; `ok:
/// false` with the service's own words for a refusal (400, 409), or with
/// what was read, never an HTTP error the browser would log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateReply {
    pub ok: bool,
    /// The `PUT /api/state` went out and the service took it (a 2xx).
    pub sent: bool,
    pub message: String,
    /// The state as read back after the change (or as read before, when
    /// nothing was sent); `None` when none was read.
    pub state: Option<String>,
}

/// A status field as the service panel shows it (#213): a value, or an
/// object as a small list of its fields, each a label and a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Value(String),
    List(Vec<(String, String)>),
}

/// One leg a service reports in its status's optional `links` (#198): what
/// it reaches (`to`, as the Map knows it or a free label), how (`kind`:
/// `vban`, `dante`, `webrtc`, `alsa`, `hdmi`), which way (`direction`:
/// `up` to the service, `down` from it, `both`), and its own health,
/// problems and one line of values. Never derived here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub id: String,
    pub to: String,
    pub kind: String,
    pub direction: String,
    pub health: Option<String>,
    pub problems: Vec<String>,
    pub detail: String,
    /// Its latency, µs, from the status's optional `latency_ms` (a number,
    /// airuleset#1453, intercom#73): the Map labels the leg with it (#213).
    /// `None` when the service names none, or names no number of ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_us: Option<u32>,
}

/// A leg's `latency_ms` as µs: a finite number from 0 up to an hour;
/// anything else (missing, text, negative, absurd) is none.
fn latency_us(v: &Value) -> Option<u32> {
    let ms = v.get("latency_ms")?.as_f64()?;
    (ms.is_finite() && (0.0..=3_600_000.0).contains(&ms)).then(|| (ms * 1000.0).round() as u32)
}

impl Link {
    /// Its state word: `ok`, `warn`, `bad` as the service says, else
    /// `unknown`.
    pub fn state(&self) -> &'static str {
        match self.health.as_deref() {
            Some("ok") => "ok",
            Some("warn") => "warn",
            Some("bad") => "bad",
            _ => "unknown",
        }
    }

    /// The arrows its line carries: (at the service's end, at the far
    /// end). `up` comes to the service, `down` leaves it.
    pub fn arrows(&self) -> (bool, bool) {
        match self.direction.as_str() {
            "up" => (true, false),
            "down" => (false, true),
            "both" => (true, true),
            _ => (false, false),
        }
    }

    /// Its way as one word: `up`, `down`, `both`, or empty for none.
    pub fn way(&self) -> &'static str {
        way(self.arrows())
    }

    /// The hover text: its kind, its values, then each problem, each on a
    /// line. The kind is named here, never on the Map's line (#206, owner
    /// 7.12.2026: no transport styles or tags on a line).
    pub fn title(&self) -> String {
        [self.kind.as_str(), self.detail.as_str()]
            .into_iter()
            .chain(self.problems.iter().map(String::as_str))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The status field a service names when it takes tally numbers (#246,
/// strih-tally): how to send one, in its own words. Its presence is the
/// service saying it takes `SET-ID-OF <A-Z> <1-99>` over its WebSocket;
/// no app name is looked at.
pub const TALLY_COMMAND: &str = "set_number";
/// The status field with the number the owner gave each letter (#246).
pub const TALLY_WANTED: &str = "wanted";
/// The status field with each letter's driver as the service last saw it,
/// kept on its disk, also while the light is off (#246, camera-box issue
/// 1587): `{"A": "cambox", "B": "wifi"}`.
pub const TALLY_DRIVERS: &str = "drivers";
/// Who drives a light that refuses a number from dcontroller: a cambox
/// sets it over USB (#246).
pub const DRIVEN_BY_CAMBOX: &str = "cambox";

/// One tally light of a service that takes tally numbers (#246), by its
/// letter: a lettered light its status lists in `links`, or a letter of
/// its `wanted` with no light connected now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TallyLight {
    /// `A`..`Z`.
    pub letter: String,
    /// A light with this letter is connected now.
    pub connected: bool,
    /// The camera it shows now, its link's `to` (`cam5`); `None` when no
    /// light is connected, or it names none.
    pub camera: Option<String>,
    /// The number the owner gave this letter (`wanted`), if any.
    pub wanted: Option<u32>,
    /// `cambox`, `wifi`, or `None` when nobody knows: its connected link's
    /// own `driven_by` first, else the status's `drivers` (the service's
    /// last seen), else the server's memory ([`Self::remembered`]).
    pub driven_by: Option<String>,
    /// `driven_by` is a driver last seen, not the connected light's own (a
    /// light switched off, or one that names none): a cambox's light that
    /// is off keeps refusing a number when it joins again.
    pub remembered: bool,
    pub board: Option<String>,
    pub fw: Option<String>,
    pub health: Option<String>,
}

impl TallyLight {
    /// Whether dcontroller may set its number: not a light a cambox drives
    /// (it refuses one and keeps its cambox's camera).
    pub fn settable(&self) -> bool {
        self.driven_by.as_deref() != Some(DRIVEN_BY_CAMBOX)
    }
}

/// The camera a tally number names, as the light's `to` reads after it
/// takes it: `cam3`.
pub fn tally_camera(n: u32) -> String {
    format!("cam{n}")
}

/// A tally letter as the service writes it: one of `A`..`Z`, the case
/// aside; `None` for anything else.
pub fn tally_letter(text: &str) -> Option<String> {
    let t = text.trim();
    let mut chars = t.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => Some(c.to_ascii_uppercase().to_string()),
        _ => None,
    }
}

/// Whether a status names [`TALLY_COMMAND`]: the service takes tally
/// numbers (#246).
pub fn takes_tally(status: &Value) -> bool {
    status.get(TALLY_COMMAND).is_some_and(|v| !v.is_null())
}

/// The tally lights a status reports (#246), by letter from A: none unless
/// it names [`TALLY_COMMAND`]. A link with no letter (an old light) is no
/// light; a `wanted` letter with no light connected is listed unconnected.
/// Two links with one letter are one line: the one showing its wanted
/// camera, else a healthy one, else the first. Fields of the wrong type
/// read as missing.
pub fn tally_lights(status: &Value) -> Vec<TallyLight> {
    tally_lights_with(status, &BTreeMap::new())
}

/// [`tally_lights`], each light's driver by precedence: its connected
/// link's own `driven_by`; else the status's [`TALLY_DRIVERS`] for its
/// letter (the service's last seen, kept on its disk); else the one `seen`
/// last by the server ([`Service::tally_drivers`], the fallback for a
/// status without `drivers`). A driver last seen is marked
/// [`TallyLight::remembered`]. A letter only `drivers` names is a light
/// too (one switched off with no number wanted).
pub fn tally_lights_with(status: &Value, seen: &BTreeMap<String, String>) -> Vec<TallyLight> {
    if !takes_tally(status) {
        return Vec::new();
    }
    let word = |v: &Value, k: &str| match v.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let wanted = status.get(TALLY_WANTED).and_then(Value::as_object);
    let wanted_of = |letter: &str| {
        wanted?
            .iter()
            .find(|(k, _)| tally_letter(k).as_deref() == Some(letter))
            .and_then(|(_, v)| v.as_u64())
            .and_then(|n| u32::try_from(n).ok())
    };
    // Every lettered link, by letter, in the status's order.
    let mut by_letter: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    let links = status.get("links").and_then(Value::as_array);
    for v in links.into_iter().flatten() {
        if let Some(letter) = v
            .get("letter")
            .and_then(Value::as_str)
            .and_then(tally_letter)
        {
            by_letter.entry(letter).or_default().push(v);
        }
    }
    let drivers = status.get(TALLY_DRIVERS).and_then(Value::as_object);
    let driver_of = |letter: &str| {
        drivers?
            .iter()
            .find(|(k, _)| tally_letter(k).as_deref() == Some(letter))
            .and_then(|(_, v)| v.as_str())
            .filter(|d| !d.is_empty())
            .map(str::to_owned)
    };
    for k in [wanted, drivers]
        .into_iter()
        .flatten()
        .flat_map(|w| w.keys())
    {
        if let Some(letter) = tally_letter(k) {
            by_letter.entry(letter).or_default();
        }
    }
    by_letter
        .into_iter()
        .map(|(letter, all)| {
            let want = wanted_of(&letter);
            let shows_wanted = |v: &&&Value| {
                want.is_some_and(|n| {
                    word(v, "to").is_some_and(|t| t.eq_ignore_ascii_case(&tally_camera(n)))
                })
            };
            let healthy = |v: &&&Value| word(v, "health").as_deref() == Some("ok");
            let one = all
                .iter()
                .find(shows_wanted)
                .or_else(|| all.iter().find(healthy))
                .or_else(|| all.first());
            let own = one.and_then(|v| word(v, "driven_by"));
            let last = driver_of(&letter).or_else(|| seen.get(&letter).cloned());
            let remembered = own.is_none() && last.is_some();
            TallyLight {
                wanted: want,
                connected: one.is_some(),
                camera: one.and_then(|v| word(v, "to")),
                driven_by: own.or(last),
                remembered,
                board: one.and_then(|v| word(v, "board")),
                fw: one.and_then(|v| word(v, "fw")),
                health: one.and_then(|v| word(v, "health")),
                letter,
            }
        })
        .collect()
}

/// `POST /api/services/{id}/tally`: the number a lettered light is to
/// show (#246). Any number is taken here; the server refuses one outside
/// 1-99 in words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TallySet {
    pub letter: String,
    pub number: i64,
}

/// Its answer: `ok` once the service reads back the number (and the
/// light, when connected, its camera); `ok: false` with the words of a
/// refusal or of what was read, never an HTTP error.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TallySetReply {
    pub ok: bool,
    /// The command went out to the service.
    pub sent: bool,
    pub message: String,
    /// The light as last read (after the change when it was sent).
    pub light: Option<TallyLight>,
}

/// `GET /api/services`: one configured service as last read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    /// `host:port` as the box's config names it: its id in the API.
    pub id: String,
    /// The host part of `id`: what the Map matches a box against.
    pub host: String,
    pub app: Option<String>,
    pub version: Option<String>,
    pub run_id: Option<String>,
    /// The service's own judgement, `ok`, `warn` or `bad`; never derived
    /// here. `None` when its status names none.
    pub health: Option<String>,
    pub problems: Vec<String>,
    /// The whole status as the service gave it (`null` before an answer).
    pub status: Value,
    /// Seconds since its last answer; `None`: never.
    pub age_s: Option<i64>,
    /// Why the last asks failed; `None` while it answers.
    pub error: Option<String>,
    /// The driver the server last saw for each letter of its tally lights
    /// (#246), kept across reads: a cambox's light that is switched off
    /// still refuses a number. Empty for any other service.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tally_drivers: BTreeMap<String, String>,
    /// The contract version its status says (`contract`, #260); `None` for
    /// a service before version 2.
    pub contract: Option<u64>,
    /// The machine it says it runs on (contract v2 §2); `None` when its
    /// status says none (an older service: grouped by its address or the
    /// operator's join, §7).
    pub machine: Option<ServiceMachine>,
    /// `on` or `off` as its status says (contract v2 §3); `None` when it
    /// says neither (an older service: on, never switched, §7).
    pub state: Option<String>,
    /// `false` when its status says it never takes `PUT /api/state`.
    pub switchable: Option<bool>,
    /// The machine service (`app: machine`, contract v2 §4) whose
    /// `services` list names it, by id; `None` for a service only the
    /// box's config names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listed_by: Option<String>,
}

/// A machine service's app (contract v2 §4).
pub const MACHINE_APP: &str = "machine";

/// What [`Service::state`] says before the reader asked it once.
pub const NOT_ASKED: &str = "not asked yet";

impl Service {
    /// Its state for the Map: `ok`, `warn`, `bad` as the service says, or
    /// `unknown`; with its first problem (or why there is none). A service
    /// that stopped answering is `bad`: that is no threshold, it is gone.
    pub fn state(&self) -> (&'static str, String) {
        if let Some(e) = &self.error {
            if self.age_s.is_none() && e == NOT_ASKED {
                return ("unknown", NOT_ASKED.to_owned());
            }
            return ("bad", format!("no answer: {e}"));
        }
        let first = self.problems.first().cloned();
        match self.health.as_deref() {
            Some("ok") => ("ok", first.unwrap_or_else(|| "ok".to_owned())),
            Some("warn") => ("warn", first.unwrap_or_else(|| "warn".to_owned())),
            Some("bad") => ("bad", first.unwrap_or_else(|| "bad".to_owned())),
            Some(other) => (
                "unknown",
                format!("health \"{other}\" is not ok, warn or bad"),
            ),
            None => ("unknown", "its status names no health".to_owned()),
        }
    }

    /// Its name on the Map: the app it says it is, else its id.
    pub fn name(&self) -> String {
        self.app.clone().unwrap_or_else(|| self.id.clone())
    }

    /// It is switched off (its status says `state: off`, contract v2 §3).
    pub fn off(&self) -> bool {
        self.state.as_deref() == Some("off")
    }

    /// dcontroller may switch it (contract v2 §3, §7): its status says its
    /// state, `on` or `off`, and not `switchable: false`.
    pub fn switchable(&self) -> bool {
        matches!(self.state.as_deref(), Some("on" | "off")) && self.switchable != Some(false)
    }

    /// It was asked and does not answer (its config entry or its machine
    /// service names it): shown as unreachable, never dropped (§7).
    pub fn unreachable(&self) -> bool {
        self.error.is_some() && self.state().0 == "bad"
    }

    /// The legs its status reports (#198), in its order. An entry with no
    /// `to` is no leg; one with no `id` is known by its `to`; a second
    /// entry with an id already seen is left out (the Map's address of a
    /// leg is its id). Fields of the wrong type read as missing.
    pub fn links(&self) -> Vec<Link> {
        let Some(all) = self.status.get("links").and_then(Value::as_array) else {
            return Vec::new();
        };
        let word = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let mut out: Vec<Link> = Vec::new();
        for v in all {
            let Some(to) = word(v, "to").filter(|t| !t.is_empty()) else {
                continue;
            };
            let id = word(v, "id")
                .filter(|i| !i.is_empty())
                .unwrap_or_else(|| to.clone());
            if out.iter().any(|l| l.id == id) {
                continue;
            }
            out.push(Link {
                id,
                to,
                kind: word(v, "kind").unwrap_or_default(),
                direction: word(v, "direction").unwrap_or_default(),
                health: word(v, "health"),
                problems: v
                    .get("problems")
                    .and_then(Value::as_array)
                    .map(|p| {
                        p.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                detail: word(v, "detail").unwrap_or_default(),
                latency_us: latency_us(v),
            });
        }
        out
    }

    /// Its tally lights (#246): none unless its status names
    /// [`TALLY_COMMAND`]; a light whose status names no driver takes the
    /// one last seen ([`Service::tally_drivers`]).
    pub fn tally_lights(&self) -> Vec<TallyLight> {
        tally_lights_with(&self.status, &self.tally_drivers)
    }

    /// The status fields beyond the contract's, in the service's order, as
    /// the panel shows them (#213): each by its key's [`words`], an object
    /// as a list of its fields (an object inside said by its key's words
    /// first: one level), every value a [`figure`]. A group of objects
    /// (#227: vdisplay's `screens` keyed by connector, its `receivers`
    /// list) is a row per item: an object's item by its key as the service
    /// writes it (`screens HDMI-A-1`, never split into words), a list's by
    /// its number from 1. `config` is left out: the settings form shows it;
    /// so are a tally service's `wanted`, `drivers` and `set_number`
    /// (#246): its lights show them.
    pub fn own_fields(&self) -> Vec<(String, Shown)> {
        let Some(o) = self.status.as_object() else {
            return Vec::new();
        };
        let tally = takes_tally(&self.status);
        let lights =
            |k: &str| tally && (k == TALLY_COMMAND || k == TALLY_WANTED || k == TALLY_DRIVERS);
        let list = |fields: &serde_json::Map<String, Value>| {
            let mut list = Vec::new();
            listed(fields, "", &mut list);
            Shown::List(list)
        };
        let mut out = Vec::new();
        for (k, v) in o
            .iter()
            .filter(|(k, _)| !CONTRACT_FIELDS.contains(&k.as_str()) && *k != "config" && !lights(k))
        {
            match v {
                Value::Object(items) if !items.is_empty() && items.values().all(object) => {
                    for (key, item) in items {
                        if let Value::Object(fields) = item {
                            out.push((format!("{} {key}", words(k)), list(fields)));
                        }
                    }
                }
                Value::Array(items) if !items.is_empty() && items.iter().all(object) => {
                    for (n, item) in items.iter().enumerate() {
                        if let Value::Object(fields) = item {
                            out.push((format!("{} {}", words(k), n + 1), list(fields)));
                        }
                    }
                }
                Value::Object(fields) if !fields.is_empty() => out.push((words(k), list(fields))),
                other => out.push((words(k), Shown::Value(figure(other)))),
            }
        }
        out
    }
}

/// `GET /api/services/{id}/config`: what the settings form is built from.
/// A refusal or a service that does not answer is `ok: false` with the
/// reason, never an HTTP error (the browser would log one).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceForm {
    pub ok: bool,
    pub message: String,
    pub config: Value,
    /// The config's ETag as the service sent it, for the save's `If-Match`.
    pub etag: Option<String>,
    pub schema: Value,
    /// `GET /api/sources` as it answered; `null` when it did not.
    pub sources: Value,
    /// Why the picker lists are missing or short: the sources' own
    /// `errors`, or why they were not read.
    pub sources_errors: Vec<String>,
    /// The service serves no settings (dcontroller #202): its config and
    /// schema both answered a 4xx other than 401/403/408/429, or a 2xx with
    /// no JSON body (strih-tally's lamps' WebSocket port answers 426). `ok` is false, `message` the causes;
    /// the page shows no Settings part. False in an older server's answer.
    pub none: bool,
}

/// `PUT /api/services/{id}/config`: the whole config, and the ETag it was
/// read with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceSave {
    pub config: Value,
    pub etag: String,
}

/// A save's answer: `ok: false` with the service's own words for a refusal
/// (412 stale, 400 a field); the config read back after it either way.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceSaved {
    pub ok: bool,
    /// The service took the save (a 2xx), whether or not it reads back as
    /// asked: the form then holds what was read back and its new ETag.
    pub sent: bool,
    pub message: String,
    pub config: Value,
    pub etag: Option<String>,
    /// The fields the save changed, as read back.
    pub changed: Vec<Changed>,
}

/// One field that differs between two configs: its path and both values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// `output.mode`; an array item as `inputs.0`: for the eye.
    pub path: String,
    /// The same as its keys (a key may hold a dot): for [`get`] and [`set`].
    #[serde(default)]
    pub keys: Vec<String>,
    pub before: String,
    pub after: String,
}

/// An object with fields: one item of a group of objects (#227).
fn object(v: &Value) -> bool {
    v.as_object().is_some_and(|o| !o.is_empty())
}

/// An object's fields into `out`, each labelled by `head` and its key's
/// words; an object inside goes on in the same list, its key's words first.
fn listed(fields: &serde_json::Map<String, Value>, head: &str, out: &mut Vec<(String, String)>) {
    for (k, v) in fields {
        let label = if head.is_empty() {
            words(k)
        } else {
            format!("{head} {}", words(k))
        };
        match v {
            Value::Object(inner) if !inner.is_empty() => listed(inner, &label, out),
            other => out.push((label, figure(other))),
        }
    }
}

/// A status key as words (#213): `video_received_fps` is `video received
/// fps`.
pub fn words(key: &str) -> String {
    let w: Vec<&str> = key.split(['_', '-']).filter(|w| !w.is_empty()).collect();
    if w.is_empty() {
        key.to_owned()
    } else {
        w.join(" ")
    }
}

/// A status value for the eye (#213): a number with at most two decimals
/// and no trailing zeros (an integer as one, never `-0`; a fraction from
/// 1e15 on by its power of ten), a string bare, `null` or nothing as `none`, an object's
/// fields (`key value`) joined by commas, a list's items too (items that
/// are objects set apart by semicolons).
pub fn figure(v: &Value) -> String {
    match v {
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), rounded),
        Value::Array(items) if !items.is_empty() => {
            let apart = if items.iter().any(Value::is_object) {
                "; "
            } else {
                ", "
            };
            items.iter().map(figure).collect::<Vec<_>>().join(apart)
        }
        Value::Object(fields) if !fields.is_empty() => fields
            .iter()
            .map(|(k, v)| format!("{} {}", words(k), figure(v)))
            .collect::<Vec<_>>()
            .join(", "),
        Value::Array(_) | Value::Object(_) => "none".to_owned(),
        other => text(other),
    }
}

fn rounded(x: f64) -> String {
    // Two decimals at most, their trailing zeros dropped.
    let trim = |t: &str| t.trim_end_matches('0').trim_end_matches('.').to_owned();
    if x.abs() >= 1e15 {
        let e = format!("{x:.2e}");
        let (digits, power) = e.split_once('e').unwrap_or((&e, "0"));
        return format!("{}e{power}", trim(digits));
    }
    match trim(&format!("{x:.2}")).as_str() {
        "-0" => "0".to_owned(),
        t => t.to_owned(),
    }
}

/// A value as one line of text: a string bare, `null` as `none`, anything
/// else as compact JSON.
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "none".to_owned(),
        Value::Array(a) if numbers(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// A list of numbers: one value, as its field is (vdisplay v0.1.43's CPU
/// cores, dcontroller #241), worded `0, 1`. Texts stay item by item: two
/// lists of them could word alike.
fn numbers(a: &[Value]) -> bool {
    !a.is_empty() && a.iter().all(Value::is_number)
}

/// Every leaf that differs between `before` and `after`, in `after`'s order
/// (then the fields only `before` has); a number by its value. A list of
/// numbers is one leaf (`0, 1`); any other array is compared item by
/// item; a field that appears or goes reads `none` on the other side, and an
/// object that appears or goes is its leaves (#227: a new port's screen,
/// field by field, never one JSON value).
pub fn diff(before: &Value, after: &Value) -> Vec<Changed> {
    let mut out = Vec::new();
    walk(&mut Vec::new(), before, after, &mut out);
    out
}

/// The value at `path` in `v` (an array item by its index); `None` when
/// there is none.
pub fn get<'a>(v: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(v, |at, key| match at {
        Value::Object(o) => o.get(key),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

/// `v` with `new` at `path`; the objects on the way are made when missing.
/// An array item past the end, or a path through a plain value, is left
/// as it is (`false`).
pub fn set(v: &mut Value, path: &[String], new: Value) -> bool {
    let Some((last, way)) = path.split_last() else {
        *v = new;
        return true;
    };
    let mut at = v;
    for key in way {
        if at.is_null() {
            *at = Value::Object(serde_json::Map::new());
        }
        at = match at {
            Value::Object(o) => o.entry(key.clone()).or_insert(Value::Null),
            Value::Array(a) => match key.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
                Some(x) => x,
                None => return false,
            },
            _ => return false,
        };
    }
    if at.is_null() {
        *at = Value::Object(serde_json::Map::new());
    }
    match at {
        Value::Object(o) => {
            o.insert(last.clone(), new);
            true
        }
        Value::Array(a) => match last.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
            Some(x) => {
                *x = new;
                true
            }
            None => false,
        },
        _ => false,
    }
}

fn walk(at: &mut Vec<String>, a: &Value, b: &Value, out: &mut Vec<Changed>) {
    // An object that appears or goes is compared with no fields.
    let none = serde_json::Map::new();
    let objects = match (a, b) {
        (Value::Object(x), Value::Object(y)) => Some((x, y)),
        (Value::Null, Value::Object(y)) => Some((&none, y)),
        (Value::Object(x), Value::Null) => Some((x, &none)),
        _ => None,
    };
    if let Some((x, y)) = objects {
        let before = out.len();
        for (k, vb) in y {
            down(at, k, x.get(k).unwrap_or(&Value::Null), vb, out);
        }
        for (k, va) in x.iter().filter(|(k, _)| !y.contains_key(*k)) {
            down(at, k, va, &Value::Null, out);
        }
        // One that appears or goes with no leaf to tell (`{}`, all null)
        // is still a change: one row for it, below.
        if out.len() > before || (a.is_object() && b.is_object()) {
            return;
        }
    } else if let (Value::Array(x), Value::Array(y)) = (a, b)
        && !((x.is_empty() || numbers(x)) && (y.is_empty() || numbers(y)))
    {
        for i in 0..x.len().max(y.len()) {
            down(
                at,
                &i.to_string(),
                x.get(i).unwrap_or(&Value::Null),
                y.get(i).unwrap_or(&Value::Null),
                out,
            );
        }
        return;
    }
    if !same(a, b) {
        out.push(Changed {
            path: if at.is_empty() {
                "(all)".to_owned()
            } else {
                at.join(".")
            },
            keys: at.clone(),
            before: text(a),
            after: text(b),
        });
    }
}

/// Two leaves are one value: equal, or a whole number and a float of one
/// value (a whole number sent as `-3` reads back from a float field as
/// `-3.0`, #227). Two whole numbers are only equal as whole numbers: past
/// 2^53 two that differ are one f64.
fn same(a: &Value, b: &Value) -> bool {
    // A whole number is the same as a float only when the float holds it
    // exactly (past 2^53 one f64 stands for two whole numbers).
    let exact = |n: &serde_json::Number| {
        n.is_f64()
            || n.as_i64()
                .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
                .is_some_and(|i| i.unsigned_abs() <= 1 << 53)
    };
    a == b
        || matches!((a, b), (Value::Number(x), Value::Number(y))
            if (x.is_f64() || y.is_f64()) && exact(x) && exact(y) && x.as_f64() == y.as_f64())
        || matches!((a, b), (Value::Array(x), Value::Array(y))
            if x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)))
}

/// [`walk`] one step down, at `key`.
fn down(at: &mut Vec<String>, key: &str, a: &Value, b: &Value, out: &mut Vec<Changed>) {
    at.push(key.to_owned());
    walk(at, a, b, out);
    at.pop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn split(path: &str) -> Vec<String> {
        path.split('.').map(str::to_owned).collect()
    }

    #[test]
    fn a_services_state_is_its_own_health_and_no_answer_is_bad() {
        let mut s = Service {
            id: "cam:8790".into(),
            health: Some("warn".into()),
            problems: vec!["NDI source not found".into(), "second".into()],
            age_s: Some(1),
            ..Service::default()
        };
        assert_eq!(s.state(), ("warn", "NDI source not found".to_owned()));
        s.health = Some("ok".into());
        s.problems.clear();
        assert_eq!(s.state(), ("ok", "ok".to_owned()));
        s.health = Some("fine".into());
        assert_eq!(s.state().0, "unknown");
        s.health = None;
        assert_eq!(s.state().0, "unknown");
        s.error = Some("connection refused".into());
        assert_eq!(
            s.state(),
            ("bad", "no answer: connection refused".to_owned())
        );
        let fresh = Service {
            error: Some(NOT_ASKED.into()),
            ..Service::default()
        };
        assert_eq!(fresh.state().0, "unknown");
    }

    #[test]
    fn a_v2_service_is_switched_only_with_a_state_and_never_when_it_says_not() {
        let s = |state: Option<&str>, switchable: Option<bool>| Service {
            state: state.map(Into::into),
            switchable,
            age_s: Some(1),
            health: Some("ok".into()),
            ..Service::default()
        };
        assert!(s(Some("on"), None).switchable());
        assert!(s(Some("off"), Some(true)).switchable());
        assert!(s(Some("off"), None).off());
        // An older service (no state): on, never switched (§7); one that
        // says it takes no switch; a state that is no word of the contract.
        assert!(!s(None, None).switchable());
        assert!(!s(None, None).off());
        assert!(!s(Some("on"), Some(false)).switchable());
        assert!(!s(Some("standby"), None).switchable());
        // Unreachable: asked and no answer; never before the first ask.
        let mut down = s(Some("on"), None);
        down.error = Some("connection refused".into());
        assert!(down.unreachable());
        let fresh = Service {
            error: Some(NOT_ASKED.into()),
            ..Service::default()
        };
        assert!(!fresh.unreachable());
        assert!(!s(Some("on"), None).unreachable());
        // Its v2 fields are the contract's, not shown as its own.
        let v2 = Service {
            status: json!({"app": "capture", "health": "ok", "contract": 2,
                "machine": {"name": "cam7", "addresses": ["10.77.9.67"]},
                "state": "off", "switchable": true, "fps": 0}),
            ..Service::default()
        };
        assert_eq!(
            v2.own_fields(),
            vec![("fps".to_owned(), Shown::Value("0".to_owned()))]
        );
        // The API's answer: an older server's has none of them.
        let old: Service = serde_json::from_str(r#"{"id":"a:1","host":"a"}"#).unwrap();
        assert_eq!((old.machine, old.state, old.listed_by), (None, None, None));
    }

    #[test]
    fn a_status_shows_the_services_own_fields_beside_the_contracts() {
        let s = Service {
            status: json!({"app": "vdisplay", "health": "ok", "problems": [],
                "ndi_connected": true, "fps": 50.0, "ndi_source_name": null, "out": {"mode": "1080p50"}}),
            ..Service::default()
        };
        let v = |t: &str| Shown::Value(t.to_owned());
        assert_eq!(
            s.own_fields(),
            vec![
                ("ndi connected".to_owned(), v("true")),
                ("fps".to_owned(), v("50")),
                ("ndi source name".to_owned(), v("none")),
                (
                    "out".to_owned(),
                    Shown::List(vec![("mode".to_owned(), "1080p50".to_owned())])
                ),
            ]
        );
    }

    /// A live vdisplay 0.1.34's status (8.12.2026).
    #[test]
    fn a_status_object_is_a_short_list_its_numbers_rounded_and_config_left_out() {
        let s = Service {
            status: json!({"app": "vdisplay", "version": "0.1.34", "run_id": "r", "health": "warn",
                "problems": ["sound +107 ms against the picture"],
                "config": {"version": 1, "video": {"ndi_source": "CAM-A (Arena - BG)"},
                    "output": {"card": "auto", "connector": "HDMI-A-2", "mode": "auto"}},
                "config_error": null,
                "totals": {"video_received": 37955, "video_dropped": 6, "audio_underruns": 7165},
                "rates": {"video_received_fps": 28.994724033030778, "video_dropped_ps": 0.0,
                    "audio_underruns_ps": 6.998726490731567},
                "av_offset_ms": 99.189,
                "listing_busy_s": null,
                "window": {"secs": 5.0000293939999665,
                    "rates": {"video_received_fps": 29.79982481279009, "audio_underruns_ps": 5.599967078913574},
                    "av_offset_ms": 106.748},
                "cards": ["card0", "card1"],
                "outputs": [{"name": "HDMI-A-1", "hz": 50}, {"name": "DP-1", "hz": 60}],
                "huge": 1e300,
                "level": -0.004}),
            ..Service::default()
        };
        let f = s.own_fields();
        let names: Vec<&str> = f.iter().map(|(k, _)| k.as_str()).collect();
        // `config` is the settings form's; every key in words.
        assert_eq!(
            names,
            [
                "config error",
                "totals",
                "rates",
                "av offset ms",
                "listing busy s",
                "window",
                "cards",
                "outputs 1",
                "outputs 2",
                "huge",
                "level"
            ]
        );
        let row = |name: &str| f.iter().find(|(k, _)| k == name).unwrap().1.clone();
        let list = |items: &[(&str, &str)]| {
            Shown::List(
                items
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
            )
        };
        assert_eq!(row("config error"), Shown::Value("none".into()));
        // Integers as integers.
        assert_eq!(
            row("totals"),
            list(&[
                ("video received", "37955"),
                ("video dropped", "6"),
                ("audio underruns", "7165")
            ])
        );
        // At most two decimals, no trailing zeros.
        assert_eq!(
            row("rates"),
            list(&[
                ("video received fps", "28.99"),
                ("video dropped ps", "0"),
                ("audio underruns ps", "7")
            ])
        );
        assert_eq!(row("av offset ms"), Shown::Value("99.19".into()));
        // One level: an object inside is said by its own key's words first.
        assert_eq!(
            row("window"),
            list(&[
                ("secs", "5"),
                ("rates video received fps", "29.8"),
                ("rates audio underruns ps", "5.6"),
                ("av offset ms", "106.75")
            ])
        );
        assert_eq!(row("cards"), Shown::Value("card0, card1".into()));
        // A list of objects (#227): a row per item, numbered.
        assert_eq!(
            row("outputs 1"),
            list(&[("name", "HDMI-A-1"), ("hz", "50")])
        );
        assert_eq!(row("outputs 2"), list(&[("name", "DP-1"), ("hz", "60")]));
        // A number past what a panel can show in figures: its power of ten.
        assert_eq!(row("huge"), Shown::Value("1e300".into()));
        assert_eq!(row("level"), Shown::Value("0".into()), "no minus zero");
    }

    /// vdisplay v0.1.42's status (config v2, vstack#67): `screens` keyed by
    /// connector, `receivers` a list (the shape its release binary serves).
    #[test]
    fn a_keyed_group_is_a_row_per_item_by_its_key_as_written() {
        let s = Service {
            status: json!({"app": "vdisplay", "version": "0.1.42", "run_id": "r", "health": "ok",
                "problems": [], "config": {"version": 2, "screens": {}},
                "cpu_pct": 1.2345,
                "screens": {
                    "HDMI-A-1": {"health": "ok", "problems": [], "enabled": true,
                        "output": "/dev/dri/card0 HDMI-A-1 1920x1080@50",
                        "totals": {"video_received": 37955},
                        "window": {"secs": 5.0000293939999665, "rates": {"cpu_pct": 1.5}}},
                    "HDMI-A-2": {"health": "ok", "problems": [], "enabled": false, "output": null}
                },
                "receivers": [{"source": "CAM-A (Arena - BG)", "bandwidth": "full",
                    "connected": null, "screens": ["HDMI-A-1", "HDMI-A-2"]}],
                "empty": {}}),
            ..Service::default()
        };
        let pairs = |items: &[(&str, &str)]| {
            Shown::List(
                items
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
            )
        };
        assert_eq!(
            s.own_fields(),
            vec![
                ("cpu pct".to_owned(), Shown::Value("1.23".into())),
                // The connector's name as the service writes it, never split
                // into words; each screen its own row.
                (
                    "screens HDMI-A-1".to_owned(),
                    pairs(&[
                        ("health", "ok"),
                        ("problems", "none"),
                        ("enabled", "true"),
                        ("output", "/dev/dri/card0 HDMI-A-1 1920x1080@50"),
                        ("totals video received", "37955"),
                        ("window secs", "5"),
                        ("window rates cpu pct", "1.5")
                    ])
                ),
                (
                    "screens HDMI-A-2".to_owned(),
                    pairs(&[
                        ("health", "ok"),
                        ("problems", "none"),
                        ("enabled", "false"),
                        ("output", "none")
                    ])
                ),
                (
                    "receivers 1".to_owned(),
                    pairs(&[
                        ("source", "CAM-A (Arena - BG)"),
                        ("bandwidth", "full"),
                        ("connected", "none"),
                        ("screens", "HDMI-A-1, HDMI-A-2")
                    ])
                ),
                ("empty".to_owned(), Shown::Value("none".into())),
            ]
        );
    }

    #[test]
    fn a_services_links_are_read_from_its_status_and_never_judged() {
        let s = Service {
            status: json!({"app": "intercom", "health": "ok", "links": [
                {"id": "cam1", "to": "cam1", "kind": "vban", "direction": "both", "health": "warn",
                    "problems": ["loss 2%"], "detail": "48 kHz · 12 ms"},
                {"to": "phone-ana", "kind": "webrtc", "direction": "up", "health": "ok"},
                {"id": "nothing", "kind": "alsa"},
                {"id": "cam1", "to": "cam9", "kind": "vban"},
                {"id": "odd", "to": "hdmi-1", "health": 3, "problems": ["x", 1], "detail": null},
                "not a leg"
            ], "fps": 1}),
            ..Service::default()
        };
        let l = s.links();
        let ids: Vec<&str> = l.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(
            ids,
            ["cam1", "phone-ana", "odd"],
            "no `to`: no leg; a second cam1: left out"
        );
        assert_eq!(l[0].to, "cam1");
        assert_eq!(l[0].kind, "vban");
        assert_eq!(l[0].state(), "warn");
        assert_eq!(l[0].arrows(), (true, true));
        // Its kind first (#206: no transport tag on the line, the kind in
        // its hover), then its values, then each problem.
        assert_eq!(l[0].title(), "vban\n48 kHz · 12 ms\nloss 2%");
        assert_eq!(l[1].id, "phone-ana", "no id: known by its `to`");
        assert_eq!(l[1].arrows(), (true, false));
        assert_eq!((l[0].way(), l[1].way(), l[2].way()), ("both", "up", ""));
        assert_eq!(l[1].title(), "webrtc");
        assert_eq!(l[2].state(), "unknown", "a health that is no word");
        assert_eq!(l[2].problems, ["x"]);
        assert_eq!(l[2].arrows(), (false, false));
        let down = Link {
            direction: "down".into(),
            ..Link::default()
        };
        assert_eq!(down.arrows(), (false, true));
        // `links` is the contract's: not shown again as an own field.
        assert_eq!(
            s.own_fields(),
            vec![("fps".to_owned(), Shown::Value("1".to_owned()))]
        );
        // No links at all, or not a list: none.
        assert!(Service::default().links().is_empty());
        let odd = Service {
            status: json!({"links": {"cam1": 1}}),
            ..Service::default()
        };
        assert!(odd.links().is_empty());
    }

    #[test]
    fn a_legs_latency_is_read_when_it_names_a_number_of_ms() {
        // airuleset#1453 / intercom#73: an optional `latency_ms` per leg;
        // the Map labels the leg with it (#213). Tolerant: anything that is
        // no sane number of ms is no latency.
        let s = Service {
            status: json!({"links": [
                {"id": "a", "to": "cam1", "latency_ms": 16},
                {"id": "b", "to": "cam2", "latency_ms": 37.25},
                {"id": "c", "to": "cam3", "latency_ms": "16 ms"},
                {"id": "d", "to": "cam4", "latency_ms": -1},
                {"id": "e", "to": "cam5", "latency_ms": null},
                {"id": "f", "to": "cam6"},
                {"id": "g", "to": "cam7", "latency_ms": 0}
            ]}),
            ..Service::default()
        };
        let got: Vec<Option<u32>> = s.links().iter().map(|l| l.latency_us).collect();
        assert_eq!(
            got,
            [Some(16_000), Some(37_250), None, None, None, None, Some(0)]
        );
    }

    /// strih-tally's status as read live on 11.12.2026 (#246), with an
    /// old light (no letter), a cambox light and a second B added.
    fn tally_status() -> Value {
        json!({"app": "strih-tally", "version": "sha256:6725b900f581", "run_id": "577339-1797024792",
            "health": "ok", "problems": [], "pgm": 3, "pvw": 6, "program_scene": "Cam 3",
            "preview_scene": "Cam 6", "obs_connected": true,
            "links": [
                {"id": "ESP-4117D4-5", "to": "cam5", "kind": "tally", "direction": "down", "health": "ok",
                    "problems": [], "detail": "off", "ip": "10.77.9.156", "letter": "D", "board": "esp32s3",
                    "fw": 10, "driven_by": "wifi"},
                {"id": "ESP-412110-3", "to": "cam3", "kind": "tally", "direction": "down", "health": "ok",
                    "problems": [], "detail": "program · Cam 3", "ip": "10.77.9.163", "letter": "B",
                    "board": "esp32s3", "fw": 10, "driven_by": "wifi"},
                {"id": "ESP-OLD-1", "to": "cam8", "kind": "tally", "letter": null, "board": null, "fw": 7,
                    "driven_by": null},
                {"id": "ESP-USB-2", "to": "cam2", "kind": "tally", "letter": "c", "board": "esp8266",
                    "fw": "9b", "driven_by": "cambox", "health": "warn"},
                {"id": "ESP-SECOND-B", "to": "cam9", "kind": "tally", "letter": "B", "driven_by": "wifi"}
            ],
            "wanted": {"A": 7, "B": 3, "C": 4, "D": 5, "E": "x"},
            "set_number": "send the text `SET-ID-OF <A-Z> <1-99>` over this service's WebSocket (port 9240)"})
    }

    #[test]
    fn a_tally_service_lists_one_light_per_letter_with_its_camera_and_wanted_number() {
        let s = Service {
            status: tally_status(),
            ..Service::default()
        };
        let l = s.tally_lights();
        let letters: Vec<&str> = l.iter().map(|x| x.letter.as_str()).collect();
        // A wanted letter with no light (A, E), the lettered lights by
        // letter; the old light (no letter) is none, the second B left out.
        assert_eq!(letters, ["A", "B", "C", "D", "E"]);
        assert_eq!(
            l[0],
            TallyLight {
                letter: "A".into(),
                wanted: Some(7),
                ..TallyLight::default()
            },
            "a wanted letter with no light connected: no camera"
        );
        assert!(
            l[0].settable(),
            "a light that is off takes it when it joins"
        );
        assert_eq!(
            l[1],
            TallyLight {
                letter: "B".into(),
                connected: true,
                camera: Some("cam3".into()),
                wanted: Some(3),
                driven_by: Some("wifi".into()),
                remembered: false,
                board: Some("esp32s3".into()),
                fw: Some("10".into()),
                health: Some("ok".into()),
            }
        );
        // A lower-case letter is its letter; a cambox light is not settable.
        assert_eq!(l[2].letter, "C");
        assert_eq!(l[2].camera.as_deref(), Some("cam2"));
        assert_eq!(l[2].wanted, Some(4));
        assert_eq!(l[2].fw.as_deref(), Some("9b"));
        assert!(!l[2].settable());
        assert!(l[3].settable());
        // A wanted that is no number is none.
        assert_eq!((l[4].connected, l[4].wanted), (false, None));
        // The lights show `wanted` and `set_number`: not plain fields too.
        let keys: Vec<String> = s.own_fields().into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            keys,
            [
                "pgm",
                "pvw",
                "program scene",
                "preview scene",
                "obs connected"
            ]
        );
        assert_eq!(tally_camera(3), "cam3");
    }

    #[test]
    fn a_status_with_no_set_number_lists_no_tally_lights() {
        let mut st = tally_status();
        st.as_object_mut().unwrap().remove("set_number");
        let s = Service {
            status: st,
            ..Service::default()
        };
        assert!(s.tally_lights().is_empty());
        // Its `wanted` is then a field of its own, as any other.
        assert!(s.own_fields().iter().any(|(k, _)| k == "wanted"));
        let mut st = tally_status();
        st["set_number"] = Value::Null;
        assert!(tally_lights(&st).is_empty(), "null names none");
        assert!(Service::default().tally_lights().is_empty());
        // Lettered links but no `wanted`: the lights, no number wanted.
        let mut st = tally_status();
        st.as_object_mut().unwrap().remove("wanted");
        let l = tally_lights(&st);
        assert_eq!(l.len(), 3);
        assert!(l.iter().all(|x| x.connected && x.wanted.is_none()));
    }

    #[test]
    fn a_repeated_letter_is_the_light_on_its_wanted_camera_else_a_healthy_one_else_the_first() {
        let status = |wanted: u32, health: [&str; 3]| {
            json!({"set_number": "x", "wanted": {"B": wanted}, "links": [
                {"id": "b1", "to": "cam5", "letter": "B", "health": health[0], "driven_by": "wifi"},
                {"id": "b2", "to": "cam3", "letter": "B", "health": health[1], "driven_by": "wifi"},
                {"id": "b3", "to": "cam9", "letter": "B", "health": health[2], "driven_by": "cambox"}
            ]})
        };
        let camera = |st: &Value| {
            let l = tally_lights(st);
            assert_eq!(l.len(), 1, "one line per letter");
            l[0].camera.clone().unwrap()
        };
        // The one on its wanted camera, whatever its place or health.
        assert_eq!(camera(&status(3, ["ok", "bad", "ok"])), "cam3");
        assert_eq!(camera(&status(9, ["ok", "ok", "warn"])), "cam9");
        // None on it: a healthy one, then the first.
        assert_eq!(camera(&status(4, ["bad", "warn", "ok"])), "cam9");
        assert_eq!(camera(&status(4, ["warn", "ok", "ok"])), "cam3");
        assert_eq!(camera(&status(4, ["warn", "bad", "x"])), "cam5");
        // Its other fields are that light's.
        let l = tally_lights(&status(9, ["ok", "ok", "warn"]));
        assert_eq!(l[0].driven_by.as_deref(), Some("cambox"));
        assert!(!l[0].settable());
    }

    #[test]
    fn a_light_whose_status_names_no_driver_takes_the_one_last_seen() {
        let st = json!({"set_number": "x", "wanted": {"A": 7, "C": 2, "D": 4}, "links": [
            {"id": "a", "to": "cam7", "letter": "A", "driven_by": null},
            {"id": "d", "to": "cam4", "letter": "D", "driven_by": "wifi"}
        ]});
        let seen: BTreeMap<String, String> = [("A", "wifi"), ("C", "cambox"), ("D", "cambox")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let l = tally_lights_with(&st, &seen);
        let row = |x: &str| l.iter().find(|y| y.letter == x).unwrap().clone();
        // C is off now: a cambox's light last seen, still refusing.
        let c = row("C");
        assert_eq!(
            (c.connected, c.driven_by.as_deref(), c.remembered),
            (false, Some("cambox"), true)
        );
        assert!(!c.settable());
        // A names no driver now: the one last seen.
        let a = row("A");
        assert_eq!((a.driven_by.as_deref(), a.remembered), (Some("wifi"), true));
        // D names its own now: that one, never the memory.
        let d = row("D");
        assert_eq!(
            (d.driven_by.as_deref(), d.remembered),
            (Some("wifi"), false)
        );
        assert!(d.settable());
        // Without a memory, C is a letter of unknown driver.
        let c = tally_lights(&st)
            .into_iter()
            .find(|y| y.letter == "C")
            .unwrap();
        assert_eq!((c.driven_by, c.remembered), (None, false));
        // The service's own memory is what its lights use.
        let s = Service {
            status: st,
            tally_drivers: seen,
            ..Service::default()
        };
        assert!(!s.tally_lights()[1].settable());
        // An empty memory is not in its JSON (other services, older pages).
        let v = serde_json::to_value(Service::default()).unwrap();
        assert!(v.get("tally_drivers").is_none());
    }

    #[test]
    fn a_lights_driver_is_its_own_then_the_services_drivers_then_the_servers_memory() {
        // camera-box issue 1587: strih-tally names each letter's driver as
        // it last saw it, kept on its disk, also while the light is off.
        let st = json!({"set_number": "x", "wanted": {"A": 1, "B": 2, "C": 3, "D": 4},
        "drivers": {"A": "cambox", "B": "cambox", "c": "wifi", "E": "cambox", "F": 7},
        "links": [
            {"id": "a", "to": "cam1", "letter": "A", "driven_by": "wifi"},
            {"id": "b", "to": "cam2", "letter": "B", "driven_by": null}
        ]});
        let seen: BTreeMap<String, String> = [("B", "wifi"), ("C", "cambox"), ("D", "cambox")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let l = tally_lights_with(&st, &seen);
        let of = |x: &str| {
            let y = l.iter().find(|y| y.letter == x).unwrap();
            (y.driven_by.clone(), y.remembered, y.settable())
        };
        let d = |s: &str| Some(s.to_owned());
        // A connected link's own driver comes first.
        assert_eq!(of("A"), (d("wifi"), false, true));
        // A connected link naming none: the service's drivers, over memory.
        assert_eq!(of("B"), (d("cambox"), true, false));
        // Off: the service's drivers (its letter's case aside) over memory.
        assert_eq!(of("C"), (d("wifi"), true, true));
        // The service names none for D: the server's memory.
        assert_eq!(of("D"), (d("cambox"), true, false));
        // A letter only `drivers` names is a light, switched off.
        let e = l.iter().find(|y| y.letter == "E").unwrap();
        assert_eq!((e.connected, e.wanted, e.settable()), (false, None, false));
        // A driver that is no word is none: F listed, its driver unknown.
        assert_eq!(of("F"), (None, false, true));
        // `drivers` is the lights': not a plain status field.
        let s = Service {
            status: st,
            ..Service::default()
        };
        assert!(s.own_fields().iter().all(|(k, _)| k != "drivers"));
    }

    #[test]
    fn a_tally_letter_is_one_of_a_to_z_the_case_aside() {
        assert_eq!(tally_letter("b").as_deref(), Some("B"));
        assert_eq!(tally_letter(" Z ").as_deref(), Some("Z"));
        for bad in ["", "AB", "1", "Ä", "-", "b c"] {
            assert_eq!(tally_letter(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_diff_names_every_changed_leaf_by_its_path() {
        let a = json!({"ndi": {"source": "CAM 1", "timeout_s": 5}, "alsa": "hw:0", "keep": [1, 2]});
        let b = json!({"ndi": {"source": "CAM 2", "timeout_s": 5}, "alsa": null, "keep": [1, 3, 4], "new": true});
        let rows = |d: Vec<Changed>| -> Vec<(String, String, String)> {
            d.into_iter().map(|c| (c.path, c.before, c.after)).collect()
        };
        let row = |p: &str, x: &str, y: &str| (p.to_owned(), x.to_owned(), y.to_owned());
        assert_eq!(
            rows(diff(&a, &b)),
            vec![
                row("ndi.source", "CAM 1", "CAM 2"),
                row("alsa", "hw:0", "none"),
                row("keep", "1, 2", "1, 3, 4"),
                row("new", "none", "true"),
            ]
        );
        assert!(diff(&a, &a).is_empty());
        // A list of plain values is one value, as its field is (vdisplay
        // v0.1.43's CPU cores, vstack#51): never item by item under a path
        // no field has.
        assert_eq!(
            rows(diff(&json!({"cpus": null}), &json!({"cpus": [0, 1]}))),
            vec![row("cpus", "none", "0, 1")]
        );
        assert_eq!(
            rows(diff(&json!({"cpus": [0, 1, 2]}), &json!({"cpus": [0, 1]}))),
            vec![row("cpus", "0, 1, 2", "0, 1")]
        );
        assert!(diff(&json!({"cpus": [0, 1]}), &json!({"cpus": [0, 1.0]})).is_empty());
        // Only a list of numbers is one value (review of #241): texts could
        // read alike (`["a, b"]`, `["a", "b"]`), so they stay item by item.
        assert_eq!(
            rows(diff(&json!({"t": ["a, b"]}), &json!({"t": ["a", "b"]}))),
            vec![row("t.0", "a, b", "a"), row("t.1", "none", "b")]
        );
        assert_eq!(text(&json!(["a", "b"])), r#"["a","b"]"#);
        // A whole number past 2^53 and a float are the same only when the
        // float holds it exactly.
        assert_eq!(
            rows(diff(
                &json!({"id": 9_007_199_254_740_993_u64}),
                &json!({"id": 9_007_199_254_740_992.0})
            )),
            vec![row("id", "9007199254740993", "9007199254740992.0")]
        );
        assert!(diff(&json!({"id": 4096}), &json!({"id": 4096.0})).is_empty());
        // A list of objects is still its leaves.
        assert_eq!(
            rows(diff(&json!({"l": [{"a": 1}]}), &json!({"l": [{"a": 2}]}))),
            vec![row("l.0.a", "1", "2")]
        );
        assert_eq!(
            rows(diff(&json!({"x": 1, "y": 2}), &json!({"x": 1}))),
            vec![row("y", "2", "none")]
        );
        assert_eq!(diff(&json!(1), &json!(2))[0].path, "(all)");
        // An object that appears or goes (#227: a new port's screen): each
        // of its leaves, never the object as one JSON value.
        assert_eq!(
            rows(diff(
                &json!({"screens": {"A": {"on": true}}}),
                &json!({"screens": {"A": {"on": true}, "B": {"on": true, "out": {"mode": "auto"}, "src": null}}})
            )),
            vec![
                row("screens.B.on", "none", "true"),
                row("screens.B.out.mode", "none", "auto")
            ]
        );
        assert_eq!(
            rows(diff(&json!({"B": {"on": true}}), &json!({}))),
            vec![row("B.on", "true", "none")]
        );
        // A number is its value: a whole number the page sends (`-3`) reads
        // back from a service's float field as `-3.0`, and is no change
        // (#227: vdisplay's gain and limiter ceiling).
        assert!(diff(&json!({"g": -3, "z": 0.0}), &json!({"g": -3.0, "z": 0})).is_empty());
        assert_eq!(
            rows(diff(&json!({"g": -3}), &json!({"g": -3.5}))),
            vec![row("g", "-3", "-3.5")]
        );
        // Two whole numbers are compared as whole numbers: past 2^53 two
        // that differ are one f64, still a change.
        assert_eq!(
            rows(diff(
                &json!({"id": 9_007_199_254_740_993_u64}),
                &json!({"id": 9_007_199_254_740_992_u64})
            )),
            vec![row("id", "9007199254740993", "9007199254740992")]
        );
        assert_eq!(
            diff(
                &json!({"id": -9_007_199_254_740_993_i64}),
                &json!({"id": -9_007_199_254_740_992_i64})
            )
            .len(),
            1
        );
        // One with no leaf that differs is still a change, as one value.
        assert_eq!(
            rows(diff(&json!({}), &json!({"x": {}}))),
            vec![row("x", "none", "{}")]
        );
        assert_eq!(
            rows(diff(&json!({"x": {"a": null}}), &json!({}))),
            vec![row("x", "{\"a\":null}", "none")]
        );
        // A key with a dot in it: the keys still find it.
        let d = diff(
            &json!({"hw:0.1": {"gain": 1}}),
            &json!({"hw:0.1": {"gain": 2}}),
        );
        assert_eq!(d[0].keys, vec!["hw:0.1".to_owned(), "gain".to_owned()]);
        let mut v = json!({"hw:0.1": {"gain": 1}});
        assert!(set(&mut v, &d[0].keys, json!(2)));
        assert_eq!(get(&v, &d[0].keys), Some(&json!(2)));
    }

    #[test]
    fn a_path_reads_and_writes_nested_fields_and_array_items() {
        let mut v = json!({"output": {"mode": "1080p50"}, "inputs": [{"name": "a"}]});
        assert_eq!(get(&v, &split("output.mode")), Some(&json!("1080p50")));
        assert_eq!(get(&v, &split("inputs.0.name")), Some(&json!("a")));
        assert_eq!(get(&v, &split("inputs.3.name")), None);
        assert!(set(&mut v, &split("output.mode"), json!("720p50")));
        assert!(set(&mut v, &split("audio.pcm"), json!("hw:1")));
        assert!(set(&mut v, &split("inputs.0.name"), json!("b")));
        assert!(!set(&mut v, &split("inputs.5.name"), json!("c")));
        assert!(!set(&mut v, &split("output.mode.x"), json!(1)));
        assert_eq!(
            v,
            json!({"output": {"mode": "720p50"}, "inputs": [{"name": "b"}], "audio": {"pcm": "hw:1"}})
        );
        // Every changed path written into a copy of the old one gives the new.
        let old = json!({"a": {"b": 1, "c": [1, 2]}, "d": "x"});
        let new = json!({"a": {"b": 2, "c": [1, 5]}, "d": null});
        let mut built = old.clone();
        for c in diff(&old, &new) {
            let value = get(&new, &c.keys).cloned().unwrap_or(Value::Null);
            assert!(set(&mut built, &c.keys, value));
        }
        assert_eq!(built, new);
    }
}
