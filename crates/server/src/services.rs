//! Rig services under the common contract (dcontroller #197, airuleset
//! rules/av-rig-services.md). The box's config names them
//! (`[[services]] address = "host[:port]"`, site facts stay on the box);
//! the reader asks each one's `GET /api/status` every [`READ_EVERY`] and
//! keeps the newest answer, as the dsync reader does (`dsync.rs`). The
//! config, its schema and the picker lists are read only when the page asks
//! (`GET /api/services/{id}/config`). A save (`PUT`) is one at a time per
//! service, sent
//! with the ETag it was read with (`If-Match`), read back and logged as a
//! `service` change with the fields before, asked for and after. A service
//! whose status names `set_number` (strih-tally) also takes a tally light's
//! number over its WebSocket (`tally.rs`, #246).
//!
//! mcontrol judges nothing: a service's health is its own `health`.
//! A refusal (412 stale, 400 a field) reaches the page in the service's own
//! words as `ok: false`, never as an HTTP error the browser would log.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use mcontrol_api as api;
use mcontrol_api::service as svc;
use serde::Deserialize;
use serde_json::Value;
use tracing::{debug, info, warn};

use crate::dsync::Names;

/// How often every service's status is asked.
pub const READ_EVERY: Duration = Duration::from_secs(2);
/// How long a status ask waits.
pub const WAIT: Duration = Duration::from_secs(2);
/// How long a config, schema or save waits.
pub const CONFIG_WAIT: Duration = Duration::from_secs(5);
/// How long the picker lists may take: a service lists one at a time and
/// answers 503 after 10 s busy (vstack v0.1.32).
pub const SOURCES_WAIT: Duration = Duration::from_secs(12);
/// Unanswered asks in a row after which an answering service is silent.
pub const MISSES: u32 = 3;
/// How many services are asked at once at most (#259). A switched-off PC
/// holds each ask of its services a whole [`WAIT`]: asked one after
/// another, 15 of them held every round, and every other service's turn
/// to red, by 30 s. A round asks each service once and ends when all are
/// done, so one address is never asked twice at once and none more often
/// than one after another.
pub const ASKS_AT_ONCE: usize = 16;
/// How long a round's askers run before there are twice as many, while
/// asks are left ([`at_once`]).
pub const HURRY: Duration = Duration::from_millis(50);
/// A service's reads this far apart say nothing of the time between them
/// (#345): three asks of the slowest asked, a silent service a machine
/// service listed ([`found::DOWN_EVERY`]).
const GAP: Duration = Duration::from_secs(3 * found::DOWN_EVERY.as_secs());
/// The port of an address that names none (the contract names no port of
/// its own: plain HTTP's).
pub const PORT: u16 = 80;
/// The most of a service's answer kept in a message.
const ANSWER_TEXT: usize = 300;

/// One `[[services]]` entry of the box's config.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// `host` or `host:port`.
    pub address: String,
    /// The file holding the bearer token its `PUT /api/state` sends
    /// (#260, contract v2 §5): an absolute path, a file others may not
    /// read (`root:mcontrol 0640`), from the secret store. Read at each
    /// switch; never logged, never sent to the browser. The services a
    /// machine service lists send the token of the entry they were found
    /// through (one rig token).
    #[serde(default)]
    pub token_file: Option<std::path::PathBuf>,
}

/// An address as `host:port` (port 80 when it names none); `Err` for one
/// that is no plain `host[:port]`. The host is an IPv4 address or a name of
/// letters, digits, `.`, `-` and `_`: nothing that could make the URL built
/// from it another request (a `?`, `#`, `@`; #260, a machine service's
/// listed `status_url` becomes such an address).
pub fn address(entry: &str) -> Result<String, String> {
    let a = entry.trim();
    if a.is_empty() {
        return Err("a service address is empty".to_owned());
    }
    if a.contains("://") || a.contains('/') || a.chars().any(char::is_whitespace) {
        return Err(format!(
            "service address {a:?} is no host[:port] (no scheme, no path)"
        ));
    }
    let plain = |host: &str| {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    };
    match a.rsplit_once(':') {
        Some((host, port)) => {
            let ok = plain(host) && port.parse::<u16>().is_ok_and(|p| p > 0);
            if ok {
                Ok(a.to_owned())
            } else {
                Err(format!("service address {a:?} is no host[:port]"))
            }
        }
        None if plain(a) => Ok(format!("{a}:{PORT}")),
        None => Err(format!("service address {a:?} is no host[:port]")),
    }
}

/// The host of a `host:port`.
pub fn host_of(id: &str) -> &str {
    id.rsplit_once(':').map_or(id, |(h, _)| h)
}

/// Checks the config's services: each a plain address, none twice, a
/// token file an absolute path.
pub fn check(entries: &[Entry]) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = Vec::new();
    for e in entries {
        let id = address(&e.address)?;
        if ids.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
            return Err(format!("service {id} is named twice in [[services]]"));
        }
        if e.token_file.as_ref().is_some_and(|f| !f.is_absolute()) {
            return Err(format!("service {id}: token_file is no absolute path"));
        }
        ids.push(id);
    }
    Ok(ids)
}

/// The token file of each checked entry that names one, by its id.
pub fn token_files(entries: &[Entry]) -> Vec<(String, std::path::PathBuf)> {
    entries
        .iter()
        .filter_map(|e| Some((address(&e.address).ok()?, e.token_file.clone()?)))
        .collect()
}

/// A status body as the API gives it; `Err` when it is no JSON object.
/// Only the contract's fields are read; the whole status is kept for the
/// page as the service gave it.
pub fn parse(id: &str, body: &str) -> Result<svc::Service, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("status is no JSON: {e}"))?;
    let o = v.as_object().ok_or("status is no JSON object")?;
    let text = |k: &str| match o.get(k) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let problems = match o.get("problems") {
        Some(Value::Array(a)) => a.iter().map(svc::text).collect(),
        _ => Vec::new(),
    };
    // Contract v2 (#260, `docs/rig-service-contract.md` §2-§3): the machine
    // it runs on, its state, whether it takes a switch. A field of the
    // wrong shape reads as missing (an older service, §7).
    let machine = o.get("machine").and_then(Value::as_object).and_then(|m| {
        // A machine's name as a join's (#260): plain text, at most
        // `MACHINE_LEN` characters, so its place can be kept.
        let name = m.get("name")?.as_str()?.trim();
        let plain = !name.is_empty()
            && name.chars().count() <= api::MACHINE_LEN
            && !name.chars().any(char::is_control);
        plain.then(|| svc::ServiceMachine {
            name: name.to_owned(),
            addresses: m
                .get("addresses")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str()?.trim().parse::<std::net::Ipv4Addr>().ok())
                .filter(|a| !a.is_loopback() && !a.is_link_local() && !a.is_unspecified())
                .map(|a| a.to_string())
                .collect(),
        })
    });
    let state = o
        .get("state")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "on" | "off"))
        .map(str::to_owned);
    Ok(svc::Service {
        id: id.to_owned(),
        host: host_of(id).to_owned(),
        app: text("app"),
        version: text("version"),
        run_id: text("run_id"),
        health: text("health"),
        problems,
        status: v.clone(),
        age_s: Some(0),
        error: None,
        tally_drivers: std::collections::BTreeMap::new(),
        contract: o.get("contract").and_then(Value::as_u64),
        machine,
        state,
        switchable: o.get("switchable").and_then(Value::as_bool),
        listed_by: None,
        unwell_ms: None,
    })
}

/// Remembers the driver `status` names for each tally letter (#246): a
/// connected light's own, else the status's `drivers` (strih-tally's last
/// seen, camera-box issue 1587). A light switched off keeps the one last
/// seen; a letter the status names no driver for keeps its memory. Whether
/// the memory changed (then it is written to disk, `services/drivers.rs`).
pub fn remember(drivers: &mut std::collections::BTreeMap<String, String>, status: &Value) -> bool {
    let mut changed = false;
    for l in svc::tally_lights(status) {
        if let Some(d) = l.driven_by
            && drivers.get(&l.letter) != Some(&d)
        {
            drivers.insert(l.letter, d);
            changed = true;
        }
    }
    changed
}

/// Takes one ask's outcome into a service's slot, as `dsync::take`: an
/// answer replaces it; a failed ask leaves the last answer, and after
/// [`MISSES`] in a row puts the error over it.
pub fn take(
    slot: &mut svc::Service,
    at: &mut Option<Instant>,
    misses: &mut u32,
    read: Result<svc::Service, String>,
    now: Instant,
) {
    match read {
        Ok(s) => {
            *slot = s;
            *at = Some(now);
            *misses = 0;
        }
        Err(e) => {
            *misses += 1;
            if at.is_none() || *misses >= MISSES {
                slot.error = Some(e);
            }
        }
    }
}

/// One HTTP answer: its status, ETag, `Content-Type` and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub code: u16,
    pub etag: Option<String>,
    pub content_type: Option<String>,
    pub body: String,
}

/// Sends one request with `headers` (`If-Match`, a switch's or the rig
/// test's `Authorization`: never logged); any HTTP status is an [`Answer`],
/// only a request that got none is `Err`.
pub(crate) fn send(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    wait: Duration,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<Answer, String> {
    let mut req = agent.request(method, url).timeout(wait);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let got = match body {
        Some(b) => req.set("Content-Type", "application/json").send_string(b),
        None => req.call(),
    };
    let resp = match got {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => return Err(crate::noanswer::words(&t)),
    };
    let code = resp.status();
    let etag = resp.header("ETag").map(str::to_owned);
    let content_type = resp.header("Content-Type").map(str::to_owned);
    let body = resp
        .into_string()
        .map_err(|e| format!("answer not read: {e}"))?;
    Ok(Answer {
        code,
        etag,
        content_type,
        body,
    })
}

/// A refusal in the service's own words: its `error` field, else its body,
/// cut either way (it goes into Changes and the page), with the HTTP
/// status.
pub fn refusal(a: &Answer) -> String {
    let said: String = serde_json::from_str::<Value>(&a.body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| a.body.trim().to_owned())
        .chars()
        .take(ANSWER_TEXT)
        .collect();
    if said.is_empty() {
        format!("HTTP {}", a.code)
    } else {
        format!("HTTP {}: {said}", a.code)
    }
}

/// A JSON answer read: `Err` for a non-2xx or a body that is no JSON.
fn json_of(what: &str, a: Result<Answer, String>) -> Result<(Value, Option<String>), String> {
    let a = a.map_err(|e| format!("{what} not read: {e}"))?;
    if !(200..300).contains(&a.code) {
        return Err(format!("{what} not read: {}", refusal(&a)));
    }
    let v = serde_json::from_str(&a.body).map_err(|e| format!("{what} is no JSON: {e}"))?;
    Ok((v, a.etag))
}

/// Why an answer is no settings at all (#202): a 4xx, or a 2xx whose body
/// is no JSON (strih-tally's lamps' WebSocket port answers 426 and text).
/// `None` for a JSON answer, a 5xx or no answer, and for the 4xx that say
/// the settings are there but not served now (401, 403 refused; 408, 429
/// try later): those are trouble, shown as an error.
pub fn absent(a: &Result<Answer, String>) -> Option<String> {
    let a = a.as_ref().ok()?;
    if (400..500).contains(&a.code) && !matches!(a.code, 401 | 403 | 408 | 429) {
        return Some(refusal(a));
    }
    if (200..300).contains(&a.code) && serde_json::from_str::<Value>(&a.body).is_err() {
        return Some(format!("HTTP {}: no JSON", a.code));
    }
    None
}

/// One slot per configured service: its newest read, when it last
/// answered and its failed asks in a row.
#[derive(Debug, Clone)]
struct Slot {
    service: svc::Service,
    at: Option<Instant>,
    misses: u32,
    /// When the read in it was started (the reader's or a tally set's,
    /// #246): a read started before it is older news and is dropped.
    started: Option<Instant>,
    /// The driver last seen per letter of its tally lights (#246), kept on
    /// disk across restarts (`services/drivers.rs`).
    drivers: std::collections::BTreeMap<String, String>,
    /// Who found it (#260, contract v2 §4): `None` for a service the box's
    /// config names; else the machine service whose list named it.
    found: Option<found::Found>,
    /// The machine service whose `services` list names it now (a
    /// configured service too): its machine's word for it.
    listed_by: Option<String>,
    /// How many answers in a row of the machine service whose `services`
    /// list found it ask for it no more (#259): it goes at [`MISSES`].
    unasked: u32,
    /// A machine service's answer last counted so, by when it came.
    counted: Option<Instant>,
    /// A machine service's newest answer that lists services (#259): one
    /// that lists none is no word, so this one still holds.
    word: Option<found::Word>,
    /// The bearer token's file its switch sends (#260): its config
    /// entry's, or the one of the entry it was found through.
    token: Option<std::path::PathBuf>,
}

impl Slot {
    /// A slot for `id`, not asked yet.
    fn new(id: &str) -> Slot {
        Slot {
            service: svc::Service {
                id: id.to_owned(),
                host: host_of(id).to_owned(),
                error: Some(svc::NOT_ASKED.to_owned()),
                ..svc::Service::default()
            },
            at: None,
            misses: 0,
            started: None,
            drivers: std::collections::BTreeMap::new(),
            found: None,
            listed_by: None,
            unasked: 0,
            counted: None,
            word: None,
            token: None,
        }
    }
}

/// What every request to a service says it comes from (vdisplay logs it
/// with each PUT): `mcontrol/<version>`.
pub fn user_agent() -> String {
    format!("mcontrol/{}", env!("CARGO_PKG_VERSION"))
}

/// The interface to ask a service at an address from.
type Way = Box<dyn Fn(std::net::SocketAddr) -> Option<String> + Send + Sync>;

/// The services, their newest reads, and the locks that run each one's
/// saves one at a time.
pub struct Services {
    slots: RwLock<Vec<Slot>>,
    agent: ureq::Agent,
    names: Names,
    /// The interface to ask a service at an address from; `None`: as the
    /// kernel sends it ([`lan::way`]).
    way: Way,
    saving: Mutex<std::collections::BTreeMap<String, Arc<Mutex<()>>>>,
    /// Tally sets, one at a time (#246): their own lock, never a config
    /// save's.
    tallying: Mutex<()>,
    /// Where who each service is is kept (#345, `services/seen.rs`); `None`:
    /// not kept (tests).
    seen: Option<seen::File>,
    /// The services said in the log to serve no settings (#202): said once
    /// while it holds.
    no_settings: Mutex<std::collections::BTreeSet<String>>,
    /// The services said in the log to name a machine no join could carry
    /// (#260): said once while it holds.
    odd_machine: Mutex<std::collections::BTreeSet<String>>,
    /// Where the tally drivers last seen are kept (#246); `None`: in memory
    /// only (tests).
    drivers_file: Option<std::path::PathBuf>,
    /// One write of that file at a time.
    writing_drivers: Mutex<()>,
    /// The switch on or off that runs (#260), one at a time: a second one is
    /// refused at once, never kept waiting (#449).
    switching: Mutex<Option<state::Running>>,
    /// Each machine service's list as last taken in (#260), by
    /// `found::key`: a list taken again unchanged changes nothing and says
    /// nothing in the log.
    lists: Mutex<std::collections::BTreeMap<String, Vec<String>>>,
    /// What the log last said of each machine service's entries that are
    /// not read (#259), by the machine service and the kind of line: apart
    /// from `lists`, which a drop clears.
    said: Mutex<std::collections::BTreeMap<(String, &'static str), Vec<String>>>,
    /// When the venue's machine services were last asked
    /// (`GET /api/machines`, #260).
    machines_at: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Services").finish_non_exhaustive()
    }
}

impl Default for Services {
    fn default() -> Self {
        Services::new(&[])
    }
}

impl Services {
    /// The services `ids` names (`host:port`), none asked yet.
    pub fn new(ids: &[String]) -> Self {
        let names = Names::default();
        Services {
            slots: RwLock::new(ids.iter().map(|id| Slot::new(id)).collect()),
            agent: crate::noanswer::agent()
                .resolver(names.clone())
                .user_agent(&user_agent())
                .build(),
            names,
            way: Box::new(|_| None),
            saving: Mutex::default(),
            tallying: Mutex::new(()),
            seen: None,
            no_settings: Mutex::new(std::collections::BTreeSet::new()),
            odd_machine: Mutex::new(std::collections::BTreeSet::new()),
            drivers_file: None,
            writing_drivers: Mutex::new(()),
            lists: Mutex::new(std::collections::BTreeMap::new()),
            said: Mutex::new(std::collections::BTreeMap::new()),
            machines_at: Mutex::new(None),
            switching: Mutex::new(None),
        }
    }

    /// With the config's Dante interface `leg`: a service in its network is
    /// asked over the LAN.
    pub fn with_dante_on(mut self, leg: Option<String>) -> Self {
        self.way = Box::new(move |at| lan::way_now(at, leg.as_deref()));
        self
    }

    /// Keeps on disk, beside the history DB, what has to outlive a restart:
    /// who each service is (#345) and the tally drivers last seen (#246).
    pub fn kept_beside(self, history_db: &std::path::Path) -> Self {
        self.keep_seen_beside(history_db)
            .keep_drivers_in(drivers::beside(history_db))
    }

    /// Each configured service's bearer token file (#260), by its id
    /// ([`token_files`]): what its switch sends.
    pub fn with_tokens(self, files: &[(String, std::path::PathBuf)]) -> Self {
        {
            let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
            for s in slots.iter_mut() {
                s.token = files
                    .iter()
                    .find(|(id, _)| id.eq_ignore_ascii_case(&s.service.id))
                    .map(|(_, f)| f.clone());
            }
        }
        self
    }

    fn ids(&self) -> Vec<String> {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|s| s.service.id.clone())
            .collect()
    }

    /// `id` as configured, the case aside; `None` when no service has it.
    fn known(&self, id: &str) -> Option<String> {
        self.ids().into_iter().find(|x| x.eq_ignore_ascii_case(id))
    }

    /// Every service with its answer's age, in the config's order; none of
    /// those asked and not shown ([`found::unshown`]).
    pub fn snapshot(&self, now: Instant) -> Vec<svc::Service> {
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        let unshown = found::unshown(&slots);
        slots
            .iter()
            .filter(|s| {
                !unshown
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(&s.service.id))
            })
            .map(|s| svc::Service {
                age_s: s.at.map(|t| {
                    i64::try_from(now.saturating_duration_since(t).as_secs()).unwrap_or(i64::MAX)
                }),
                unwell_ms: s.service.unwell_ms.map(crate::unwell::said),
                ..s.service.clone()
            })
            .collect()
    }

    /// One request to the service `id`, on the way it is reached.
    fn ask(
        &self,
        method: &str,
        id: &str,
        path: &str,
        wait: Duration,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Result<Answer, String> {
        // Kept for the client's own lookup; a failed one is not made twice.
        let at = ureq::Resolver::resolve(&self.names, id)
            .map_err(|e| format!("{}: resolve dns name '{id}': {e}", ureq::ErrorKind::Dns))?;
        match at.first().and_then(|&at| (self.way)(at)) {
            Some(iface) => lan::send(&iface, &at, (method, id, path), wait, headers, body),
            None => {
                let url = format!("http://{id}{path}");
                send(&self.agent, method, &url, wait, headers, body)
            }
        }
    }

    fn get(&self, id: &str, path: &str, wait: Duration) -> Result<Answer, String> {
        let r = self.ask("GET", id, path, wait, &[], None);
        if r.is_err() {
            // Looked up again on the next ask.
            self.names.forget(id);
        }
        r
    }

    /// Whether there is a web page at `url`, `http://host[:port]/` (another
    /// status or no HTML: none), asked on the way every request to a service
    /// takes (#461); `Err` when nothing answered.
    pub(crate) fn page(&self, url: &str, wait: Duration) -> Result<bool, String> {
        let host = url.strip_prefix("http://").unwrap_or(url);
        let at = address(host.strip_suffix('/').unwrap_or(host))?;
        let a = self.get(&at, "/", wait)?;
        let html = |t: &str| {
            let kind = t.split(';').next().unwrap_or(t).trim();
            kind.eq_ignore_ascii_case("text/html")
        };
        Ok(a.code == 200 && a.content_type.as_deref().is_some_and(html))
    }

    /// `id`'s status, asked now.
    fn status_now(&self, id: &str) -> Result<svc::Service, String> {
        self.get(id, "/api/status", WAIT)
            .and_then(|a| {
                if (200..300).contains(&a.code) {
                    Ok(a.body)
                } else {
                    Err(refusal(&a))
                }
            })
            .and_then(|b| parse(id, &b))
    }

    /// Takes one ask's outcome, asked at `started`, into `id`'s slot; a
    /// change of its state is said in the log. Any read (the reader's or a
    /// tally set's, #246) started before the one in the slot is older news
    /// and is dropped (`false`). Each answer's tally drivers are remembered
    /// per letter, and written to disk when they change.
    fn take_in(&self, id: &str, started: Instant, read: Result<svc::Service, String>) -> bool {
        let (changed, odd) = {
            let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
            let Some(s) = slots.iter_mut().find(|s| s.service.id == id) else {
                return false;
            };
            if s.started.is_some_and(|k| started < k) {
                debug!(service = %id, "service: a read started before the one taken, dropped");
                return false;
            }
            // Its count before this read, and how long ago the read before
            // it was.
            let before = s
                .started
                .map(|k| (s.service.unwell_ms, started.saturating_duration_since(k)));
            s.started = Some(started);
            let answered = read.is_ok();
            let was = s.service.state().0;
            take(
                &mut s.service,
                &mut s.at,
                &mut s.misses,
                read,
                Instant::now(),
            );
            let changed = answered && remember(&mut s.drivers, &s.service.status);
            if answered && let Some(at) = s.at {
                found::Word::take(&mut s.word, &s.service, at);
            }
            s.service.tally_drivers = s.drivers.clone();
            s.service.listed_by.clone_from(&s.listed_by);
            s.service.unwell_ms = crate::unwell::count(s.service.ill(), before, GAP);
            let (now, why) = s.service.state();
            if was != now {
                if now == "ok" {
                    info!(service = %id, state = now, why = %why, "service: state changed");
                } else {
                    warn!(service = %id, state = now, why = %why, "service: state changed");
                }
            }
            // A machine its status names that no join could carry (#260):
            // read as none, so it stands outside that machine.
            let odd = answered
                && s.service.machine.is_none()
                && s.service
                    .status
                    .get("machine")
                    .is_some_and(Value::is_object);
            (changed, odd)
        };
        if changed {
            self.save_drivers();
        }
        if self.says_odd_machine(id, odd) {
            warn!(service = %id, most = api::MACHINE_LEN,
                "service: its machine has no name a machine can carry (empty, too long or a control character): read as none");
        }
        true
    }

    /// Whether `id`'s machine read as none (`odd`) is news for the log:
    /// true the first time; a read with a machine (or none named) forgets
    /// it, so a later one is said again.
    fn says_odd_machine(&self, id: &str, odd: bool) -> bool {
        let mut said = self.odd_machine.lock().unwrap_or_else(|e| e.into_inner());
        if odd {
            said.insert(id.to_owned())
        } else {
            said.remove(id);
            false
        }
    }

    /// Keeps a status read outside the reader (#246: a tally set's
    /// read-back), asked at `started`, as the reader's own.
    fn keep(&self, id: &str, started: Instant, s: svc::Service) {
        self.take_in(id, started, Ok(s));
    }

    /// Puts a status as read at `at` into its slot: a test's times.
    #[cfg(test)]
    pub(crate) fn put(&self, s: svc::Service, at: Instant) {
        let mut slots = self.slots.write().unwrap();
        let slot = slots.iter_mut().find(|x| x.service.id == s.id).unwrap();
        (slot.service, slot.at) = (s, Some(at));
    }

    /// The driver last seen per letter of `id`'s tally lights (#246).
    fn drivers_of(&self, id: &str) -> std::collections::BTreeMap<String, String> {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|s| s.service.id == id)
            .map(|s| s.drivers.clone())
            .unwrap_or_default()
    }

    /// Asks every service once, [`ASKS_AT_ONCE`] at a time, and takes the
    /// answers in; every [`found::MACHINES_EVERY`] a machine service the
    /// config names is asked right after its status for the venue's other
    /// machine services. Then the services the machine services list
    /// (#260, contract v2 §4) and the venue's lists are taken in, in the
    /// slots' order.
    pub(crate) fn read_all(&self) {
        let venue = self.machines_due();
        let due = self.due(Instant::now());
        let read = at_once(&due, |id| {
            let started = Instant::now();
            let read = self.status_now(id);
            let answered = read.is_ok();
            self.take_in(id, started, read);
            (venue && self.asks_venue(id)).then(|| self.venue_of(id, answered))
        });
        self.save_seen();
        self.find_listed();
        self.take_venues(
            read.into_iter()
                .filter_map(|(id, v)| Some((id, v?)))
                .collect(),
        );
    }
}

/// `ask` of each of `ids`, each once, at most [`ASKS_AT_ONCE`] at a time;
/// the outcomes in `ids`' order, each with its id. One asker starts the
/// round; while asks are left after each [`HURRY`], the askers double (2,
/// 4, … [`ASKS_AT_ONCE`]): a round of services that answer at once starts
/// one thread, as the reader asked one after another before, and one that
/// waits on silent services has them all asked within a fifth of a second.
/// One id alone is asked on the calling thread. A thread that cannot be
/// started is said in the log, and the calling thread asks itself.
pub(crate) fn at_once<T: Send>(ids: &[String], ask: impl Fn(&str) -> T + Sync) -> Vec<(&str, T)> {
    use std::sync::atomic::AtomicUsize;
    if let [id] = ids {
        return vec![(id.as_str(), ask(id))];
    }
    let next = AtomicUsize::new(0);
    let left = AtomicUsize::new(ids.len());
    let done: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::with_capacity(ids.len()));
    let caller = std::thread::current();
    let work = || {
        loop {
            let k = next.fetch_add(1, Ordering::Relaxed);
            let Some(id) = ids.get(k) else { return };
            let got = ask(id);
            done.lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((k, got));
            if left.fetch_sub(1, Ordering::AcqRel) == 1 {
                caller.unpark();
            }
        }
    };
    std::thread::scope(|s| {
        let mut askers = 0;
        while left.load(Ordering::Acquire) > 0 {
            let waiting = ids.len().saturating_sub(next.load(Ordering::Relaxed));
            let more = askers.max(1).min(ASKS_AT_ONCE - askers).min(waiting);
            for _ in 0..more {
                let started = std::thread::Builder::new()
                    .name("services-ask".into())
                    .spawn_scoped(s, work);
                match started {
                    Ok(_) => askers += 1,
                    Err(e) => {
                        warn!(error = %e, "services: an asker not started, the reader asks itself");
                        work();
                        break;
                    }
                }
            }
            std::thread::park_timeout(HURRY);
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|(k, _)| *k);
    done.into_iter()
        .map(|(k, t)| (ids[k].as_str(), t))
        .collect()
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// Starts the reader thread; nothing runs without configured services.
pub fn start(services: Arc<Services>, stop: Arc<AtomicBool>) {
    let ids = services.ids();
    if ids.is_empty() {
        info!("services: none configured (`[[services]]`), none asked");
        return;
    }
    info!(services = ?ids, "services: asking their status");
    std::thread::Builder::new()
        .name("services".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                services.read_all();
                let until = Instant::now() + READ_EVERY;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("spawn the services reader");
}

pub mod config;
pub mod drivers;
pub mod found;
mod kept;
pub mod lan;
mod seen;
pub mod state;
pub mod tally;

#[cfg(test)]
pub(crate) mod tests;
