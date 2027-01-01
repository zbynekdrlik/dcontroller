//! The on-demand rig test (#259 step 3, owner 18.12.2026: "vzdy vsetko
//! pozapiname a dam test, a na poziadanie dostanem report ci je vsetko pod
//! zatazou ok alebo je nejaky problem a aky"). The test itself runs on
//! dev1's rig server (the runner `rig/bin/rig-test`, started by its `POST
//! /rig-test/start`), never on this box: the load generators, the lease's
//! lockdir and the grading live there (design comment of 18.12.2026 on
//! #259). This box forwards:
//!
//! - `POST /api/rigtest/start {minutes}` → the rig server's `POST
//!   /rig-test/start {venue, minutes}` with this box's venue and the bearer
//!   token of `[rig_test] token_file` (read at each start with the one token
//!   rule, `services::state::load_token`; never logged, never in an
//!   answer). An operator action: confirmed in the page, logged in Changes
//!   with who, the minutes asked, the run's id and the answer in words, a
//!   refusal too.
//!   `{kind: "check"}` (step 4) starts the venue's check the same way: the
//!   same runner reads the venue in about a minute, without load or lease,
//!   and changes nothing; `{kind: "cameras", inputs}` puts the inputs
//!   of the strih the operator confirmed back on their declared cameras.
//! - `GET /api/rigtest` → the rig server's `GET /rig-test.json`, this
//!   venue's runs and who holds its lease only, its RFC 3339 times as unix
//!   seconds.
//!
//! - `hold` and `give` (#478, `maychange`) → its `POST /rig-change/take` and
//!   `/rig-change/give`, with the same token: a computer's short hold of its
//!   own part of the lease.
//!
//! Every answer to the page is a 200 (a refusal `ok: false`, an unread rig
//! server `error`), so the browser logs none. Without `[rig_test]` both say
//! [`NOT_HERE`].

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use mcontrol_api as api;
use mcontrol_api::rigtest as rt;
use serde::Deserialize;
use tracing::{info, warn};

use crate::services::{self, Answer};

/// What a box with no `[rig_test]` answers.
pub const NOT_HERE: &str = "no rig test on this box";
/// The venue a start is logged under on such a box (only an API call gets
/// there: the page offers no Start without a venue).
pub const NO_VENUE: &str = "this box";
/// How long a start waits for the rig server (it starts the runner as a
/// unit and answers at once).
pub const START_WAIT: Duration = Duration::from_secs(10);
/// How long a read of the runs waits: the page asks every 10 s.
pub const READ_WAIT: Duration = Duration::from_secs(3);
/// The longest test a start asks for.
pub const MAX_MINUTES: u32 = 120;
/// The finished runs of a kind the page gets, newest first.
pub const RUNS_SHOWN: usize = 10;
/// What a check's start says on a rig server installed before the checks.
pub const NO_CHECK: &str = "not started: the rig server has no check yet";
/// The same of the cameras put back.
pub const NO_CAMERAS: &str = "not started: the rig server cannot put cameras back yet";
/// Why the lease is not read from a rig server that answers without it (one
/// installed before it said the venues' leases).
pub const NO_LEASE: &str = "the rig server does not say it";
/// The longest venue name (the page's confirm stays under 60 characters).
const VENUE_LEN: usize = 16;
/// The longest name of a computer and of a part of the lease.
const COMPUTER_LEN: usize = 40;

/// `[rig_test]` in the box's config: site facts, never in code.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// dev1's rig server, `http://host:port` (no path).
    pub url: String,
    /// This box's venue as the rig server names it (`pp`, `snv`).
    pub venue: String,
    /// The bearer token's file (`root:mcontrol 0640`), read at each
    /// start.
    pub token_file: PathBuf,
    /// The venue's computers that update themselves (#478), by their name:
    /// the part of the rig's lease each is in (`cam2 = "snv-cams"`).
    #[serde(default)]
    pub computers: BTreeMap<String, String>,
}

impl Config {
    /// The rig server's address with no `/` at its end.
    fn base(&self) -> &str {
        self.url.trim_end_matches('/')
    }
}

/// A short name of lowercase letters, digits and `-`.
fn short_name(n: &str, longest: usize) -> bool {
    let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    !n.is_empty() && n.len() <= longest && n.chars().all(word)
}

/// What is wrong with `[rig_test]`, if anything: the url is `http://` and
/// a host (a path, a query or a user would send the token elsewhere), the
/// venue a short lowercase word, the token file an absolute path.
pub fn check(c: &Config) -> Result<(), String> {
    let host = c
        .url
        .strip_prefix("http://")
        .map(|h| h.strip_suffix('/').unwrap_or(h));
    let host_ok = host.is_some_and(|h| {
        !h.is_empty()
            && h.chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':'))
    });
    if !host_ok {
        return Err(format!(
            "[rig_test] url {:?}: http://host:port of the rig server, nothing after it",
            c.url
        ));
    }
    if !short_name(&c.venue, VENUE_LEN) {
        return Err(format!(
            "[rig_test] venue {:?}: 1 to {VENUE_LEN} lowercase letters, digits or '-'",
            c.venue
        ));
    }
    if !c.token_file.is_absolute() {
        return Err(format!(
            "[rig_test] token_file {}: an absolute path",
            c.token_file.display()
        ));
    }
    for (computer, part) in &c.computers {
        if !short_name(computer, COMPUTER_LEN) || !short_name(part, COMPUTER_LEN) {
            return Err(format!(
                "[rig_test.computers] {computer:?} = {part:?}: a computer and its part of the \
                 lease, each 1 to {COMPUTER_LEN} lowercase letters, digits or '-'"
            ));
        }
    }
    Ok(())
}

/// Why a start for `minutes` is refused unsent, if it is.
pub fn minutes_refusal(minutes: u32) -> Option<String> {
    (minutes == 0 || minutes > MAX_MINUTES)
        .then(|| format!("not started: a rig test runs 1 to {MAX_MINUTES} minutes, not {minutes}"))
}

/// The rig server's start body. Only a test carries minutes: a rig server
/// from before the checks reads a start with minutes as a test, whatever its
/// kind, and refuses one without (`not_there`).
pub fn start_body(venue: &str, req: &rt::Start) -> String {
    match req.kind {
        rt::Kind::Test => serde_json::json!({ "venue": venue, "minutes": req.minutes }),
        rt::Kind::Cameras => {
            serde_json::json!({ "venue": venue, "kind": req.kind, "inputs": req.inputs })
        }
        rt::Kind::Check | rt::Kind::Other => {
            serde_json::json!({ "venue": venue, "kind": req.kind })
        }
    }
    .to_string()
}

/// Why a start is refused unsent, if it is.
pub fn unsent(req: &rt::Start) -> Option<String> {
    match req.kind {
        rt::Kind::Test => minutes_refusal(req.minutes),
        rt::Kind::Cameras if req.inputs.is_empty() => {
            Some("not started: no input to put back".to_owned())
        }
        rt::Kind::Other => Some("not started: no such run".to_owned()),
        rt::Kind::Check | rt::Kind::Cameras => None,
    }
}

/// What to say when `answer` to a start of `kind` is the refusal of a rig
/// server installed before that kind: it asks for the minutes, or for a kind
/// it knows.
pub fn not_there(kind: rt::Kind, answer: &Answer) -> Option<&'static str> {
    let words = match kind {
        rt::Kind::Test | rt::Kind::Other => return None,
        rt::Kind::Check => NO_CHECK,
        rt::Kind::Cameras => NO_CAMERAS,
    };
    let refusal = services::refusal(answer);
    let asks = ["minutes must be", "kind must be"];
    (answer.code == 400 && asks.iter().any(|a| refusal.contains(a))).then_some(words)
}

/// A start's answer in the page's words: the run's id, or the refusal.
pub fn reply_of(answer: Result<Answer, String>) -> rt::Reply {
    let a = match answer {
        Err(e) => return refused(format!("not started: the rig server did not answer: {e}")),
        Ok(a) => a,
    };
    if !(200..300).contains(&a.code) {
        return refused(format!(
            "refused by the rig server: {}",
            services::refusal(&a)
        ));
    }
    let id = serde_json::from_str::<serde_json::Value>(&a.body)
        .ok()
        .and_then(|v| {
            v.get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .filter(|id| !id.is_empty());
    let message = id.as_ref().map_or_else(
        || "started; the rig server named no id".to_owned(),
        |id| format!("started {id}"),
    );
    rt::Reply {
        ok: true,
        id,
        message,
    }
}

fn refused(message: impl Into<String>) -> rt::Reply {
    rt::Reply {
        ok: false,
        id: None,
        message: message.into(),
    }
}

/// The rig server's `/rig-test.json`: every venue's runs, its times as
/// RFC 3339 text.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct List {
    pub running: Vec<ListRunning>,
    pub runs: Vec<ListReport>,
    /// Each venue's holders, by venue.
    pub leases: HashMap<String, ListLease>,
    /// In place of `leases` when the rig server could not read them.
    pub leases_error: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListLease {
    pub holders: Option<Vec<ListHolder>>,
    /// Not there from a rig server older than the plan (#445): none.
    pub next: Vec<ListPlanned>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListPlanned {
    pub repo: Option<String>,
    pub reason: Option<String>,
    pub from: Option<String>,
    pub until: Option<String>,
    pub resources: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListHolder {
    pub repo: Option<String>,
    pub run_id: Option<String>,
    pub job: Option<String>,
    pub reason: Option<String>,
    pub acquired_at: Option<String>,
    pub expected_release_at: Option<String>,
    pub declared_hold_s: Option<u64>,
    pub overdue: bool,
    pub stale: bool,
    pub resources: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListRunning {
    pub id: String,
    pub venue: String,
    pub kind: Option<String>,
    pub minutes: u32,
    pub started: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListReport {
    pub id: String,
    pub venue: String,
    pub kind: Option<String>,
    pub minutes: u32,
    pub started: Option<String>,
    pub ended: Option<String>,
    /// `null` while the test runs (its partial report).
    pub verdict: Option<String>,
    pub steps: Vec<rt::Step>,
    pub wrong_inputs: Option<Vec<rt::WrongInput>>,
}

/// A run's kind; one not said (a rig server from before the checks) is a
/// test. One not known here is [`rt::Kind::Other`], said by [`other_kind`].
fn kind_of(said: Option<&str>) -> rt::Kind {
    match said {
        None | Some("test") => rt::Kind::Test,
        Some("check") => rt::Kind::Check,
        Some("cameras") => rt::Kind::Cameras,
        Some(_) => rt::Kind::Other,
    }
}

/// The word of a kind not known here, cut to a word's length.
fn other_kind(said: Option<String>) -> Option<String> {
    said.filter(|k| kind_of(Some(k)) == rt::Kind::Other)
        .map(|k| k.chars().take(20).collect())
}

/// An RFC 3339 time as unix seconds; `None` when absent or unreadable.
pub fn unix_of(t: Option<&str>) -> Option<i64> {
    let t = t?;
    time::OffsetDateTime::parse(t, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(time::OffsetDateTime::unix_timestamp)
}

/// The list read: `Err` in words for no answer, a refusal or no list.
pub fn list_of(answer: Result<Answer, String>) -> Result<List, String> {
    let a = answer.map_err(|e| format!("the rig server did not answer: {e}"))?;
    if !(200..300).contains(&a.code) {
        return Err(format!("the rig server answered {}", services::refusal(&a)));
    }
    serde_json::from_str(&a.body).map_err(|e| format!("the rig server's list did not read: {e}"))
}

/// Who holds `venue` in `list` (none: it is free), taken out of it; `Err`
/// in words when the list does not say, which is never a free venue.
pub fn lease_of(list: &mut List, venue: &str) -> Result<Vec<rt::Holder>, String> {
    let holders = list.leases.remove(venue).and_then(|l| l.holders);
    let Some(holders) = holders else {
        return Err(list.leases_error.take().unwrap_or(NO_LEASE.to_owned()));
    };
    Ok(holders
        .into_iter()
        .map(|h| rt::Holder {
            since: unix_of(h.acquired_at.as_deref()),
            until: unix_of(h.expected_release_at.as_deref()),
            repo: h.repo,
            run_id: h.run_id,
            job: h.job,
            reason: h.reason,
            declared_hold_s: h.declared_hold_s,
            overdue: h.overdue,
            stale: h.stale,
            resources: h.resources,
        })
        .collect())
}

/// Who comes next on `venue` in `list`, taken out of it, in the rig server's
/// order (the earliest first).
pub fn next_of(list: &mut List, venue: &str) -> Vec<rt::Planned> {
    let next = list
        .leases
        .get_mut(venue)
        .map(|l| std::mem::take(&mut l.next));
    next.unwrap_or_default()
        .into_iter()
        .map(|p| rt::Planned {
            from: unix_of(p.from.as_deref()),
            until: unix_of(p.until.as_deref()),
            repo: p.repo,
            reason: p.reason,
            resources: p.resources,
        })
        .collect()
}

/// `venue`'s runs in `list`: those running, and the newest
/// [`RUNS_SHOWN`] finished reports of each kind (a check is quick: many
/// never push the tests out), newest first (by their start; one whose
/// start does not read last).
pub fn of_venue(list: List, venue: &str) -> (Vec<rt::Running>, Vec<rt::Report>) {
    let running = list
        .running
        .into_iter()
        .filter(|r| r.venue == venue)
        .map(|r| rt::Running {
            started: unix_of(r.started.as_deref()),
            kind: kind_of(r.kind.as_deref()),
            other_kind: other_kind(r.kind),
            id: r.id,
            venue: r.venue,
            minutes: r.minutes,
        })
        .collect();
    let mut runs: Vec<rt::Report> = list
        .runs
        .into_iter()
        // A running test's partial report (no verdict yet) is its running
        // entry, never a report; a finished one always has a verdict (the
        // rig server finishes a dead runner's report as `error`).
        .filter(|r| r.venue == venue && r.verdict.is_some())
        .map(|r| rt::Report {
            started: unix_of(r.started.as_deref()),
            ended: unix_of(r.ended.as_deref()),
            kind: kind_of(r.kind.as_deref()),
            other_kind: other_kind(r.kind),
            id: r.id,
            venue: r.venue,
            minutes: r.minutes,
            verdict: r.verdict.unwrap_or_default(),
            steps: r.steps,
            wrong_inputs: r.wrong_inputs,
        })
        .collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.started));
    let (mut tests, mut checks, mut cameras, mut others) = (0, 0, 0, 0);
    runs.retain(|r| {
        let n = match r.kind {
            rt::Kind::Test => &mut tests,
            rt::Kind::Check => &mut checks,
            rt::Kind::Cameras => &mut cameras,
            rt::Kind::Other => &mut others,
        };
        *n += 1;
        *n <= RUNS_SHOWN
    });
    (running, runs)
}

/// Why a hold was not taken or given back: the status to answer with, and
/// words.
pub type Refusal = (StatusCode, String);

/// The rig server's answer to a take.
#[derive(Deserialize)]
struct Took {
    lease: String,
    until: Option<String>,
}

/// Its refusal.
#[derive(Default, Deserialize)]
struct Said {
    error: String,
}

/// The forwarding: `[rig_test]` (none: [`NOT_HERE`]), one start at a time,
/// and the last read's error, logged once per change (the page reads every
/// 10 s).
pub struct RigTest {
    cfg: Option<Config>,
    agent: ureq::Agent,
    starting: Mutex<()>,
    read_error: Mutex<Option<String>>,
}

impl Default for RigTest {
    fn default() -> Self {
        RigTest::new(None)
    }
}

impl RigTest {
    pub fn new(cfg: Option<Config>) -> Self {
        RigTest {
            cfg,
            agent: crate::noanswer::agent()
                .user_agent(&services::user_agent())
                .build(),
            starting: Mutex::new(()),
            read_error: Mutex::new(None),
        }
    }

    /// `POST /api/rigtest/start`: forwards the start and logs it in
    /// Changes (module doc), a refusal too.
    pub fn start(
        &self,
        req: &rt::Start,
        user: &str,
        changes: &crate::change::Changes,
    ) -> rt::Reply {
        let reply = self.send_start(req);
        changes.log_made(&api::ChangeEntry {
            at: u64::try_from(crate::history::unix_now()).unwrap_or(0),
            user: user.to_owned(),
            kind: "rig-test".to_owned(),
            what: match req.kind {
                rt::Kind::Test => "start",
                rt::Kind::Check => "check",
                rt::Kind::Cameras => "cameras",
                rt::Kind::Other => "other",
            }
            .to_owned(),
            rx_device: self
                .cfg
                .as_ref()
                .map_or_else(|| NO_VENUE.to_owned(), |c| c.venue.clone()),
            name_asked: match req.kind {
                rt::Kind::Test => Some(format!("{} min", req.minutes)),
                _ if req.inputs.is_empty() => None,
                _ => Some(
                    req.inputs
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
            },
            name_after: reply.id.clone(),
            ok: reply.ok,
            message: reply.message.clone(),
            ..api::ChangeEntry::default()
        });
        reply
    }

    fn send_start(&self, req: &rt::Start) -> rt::Reply {
        let Some(cfg) = &self.cfg else {
            warn!(
                kind = ?req.kind,
                minutes = req.minutes,
                "rig test: no start sent: no [rig_test] on this box"
            );
            return refused(NOT_HERE);
        };
        if let Some(why) = unsent(req) {
            warn!(venue = %cfg.venue, minutes = req.minutes, "rig test: no start sent: {why}");
            return refused(why);
        }
        let _one = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        let token = match services::state::load_token(&cfg.token_file) {
            Ok(t) => t,
            Err(e) => {
                warn!(venue = %cfg.venue, error = %e, "rig test: no start sent");
                return refused(format!("not started: {e}"));
            }
        };
        let bearer = format!("Bearer {}", token.expose());
        info!(venue = %cfg.venue, kind = ?req.kind, minutes = req.minutes, rig_server = %cfg.base(), "rig test: starting");
        let answer = services::send(
            &self.agent,
            "POST",
            &format!("{}/rig-test/start", cfg.base()),
            START_WAIT,
            &[("Authorization", &bearer)],
            Some(&start_body(&cfg.venue, req)),
        );
        let old = answer.as_ref().ok().and_then(|a| not_there(req.kind, a));
        let reply = old.map_or_else(|| reply_of(answer), refused);
        if reply.ok {
            info!(venue = %cfg.venue, id = ?reply.id, "rig test: started");
        } else {
            warn!(venue = %cfg.venue, why = %reply.message, "rig test: not started");
        }
        reply
    }

    /// The part of the lease that `computer` of this venue is in.
    pub fn part_of(&self, computer: &str) -> Option<&str> {
        let part = self.cfg.as_ref()?.computers.get(computer)?;
        Some(part)
    }

    /// Takes `computer`'s part of the lease for `req`; else the status to
    /// answer with, and why.
    pub fn hold(&self, computer: &str, req: &api::ChangeTake) -> Result<api::ChangeTaken, Refusal> {
        let body = serde_json::json!({
            "venue": self.cfg.as_ref().map(|c| &c.venue),
            "part": self.part_of(computer),
            "computer": computer,
            "minutes": req.minutes,
            "who": req.who,
            "reason": req.reason,
        });
        let took: Took = self.change("take", &body)?;
        // Held, and its end does not read: its minutes from now.
        let until = unix_of(took.until.as_deref())
            .unwrap_or_else(|| crate::history::unix_now() + req.minutes * 60);
        Ok(api::ChangeTaken {
            lease: took.lease,
            until,
        })
    }

    /// Gives a hold of [`Self::hold`] back; false when it was over already.
    pub fn give(&self, lease: &str) -> Result<bool, Refusal> {
        let given: api::LockGiven = self.change("give", &serde_json::json!({ "lease": lease }))?;
        Ok(given.given)
    }

    /// One `POST /rig-change/{what}`: its answer read. A 400 and a 409 are
    /// the rig server's word on the asker; all else is ours to say as not
    /// known.
    fn change<T: serde::de::DeserializeOwned>(
        &self,
        what: &str,
        body: &serde_json::Value,
    ) -> Result<T, Refusal> {
        let down = |why: String| {
            warn!(what, %why, "rig change: not done");
            (StatusCode::SERVICE_UNAVAILABLE, why)
        };
        let cfg = (self.cfg.as_ref()).ok_or_else(|| down(NOT_HERE.to_owned()))?;
        let token = services::state::load_token(&cfg.token_file).map_err(down)?;
        let bearer = format!("Bearer {}", token.expose());
        let a = services::send(
            &self.agent,
            "POST",
            &format!("{}/rig-change/{what}", cfg.base()),
            START_WAIT,
            &[("Authorization", &bearer)],
            Some(&body.to_string()),
        )
        .map_err(|e| down(format!("the rig server did not answer: {e}")))?;
        match a.code {
            200 => serde_json::from_str(&a.body)
                .map_err(|e| down(format!("the rig server's answer did not read: {e}"))),
            400 | 409 => {
                let said: Said = serde_json::from_str(&a.body).unwrap_or_default();
                let code = StatusCode::from_u16(a.code).unwrap_or(StatusCode::CONFLICT);
                Err((code, said.error))
            }
            _ => Err(down(format!(
                "the rig server answered {}",
                services::refusal(&a)
            ))),
        }
    }

    /// `GET /api/rigtest`: this venue's runs and lease as the rig server
    /// says them now; its error in words when it did not answer.
    pub fn now(&self) -> rt::Tests {
        let Some(cfg) = &self.cfg else {
            return rt::Tests {
                error: Some(NOT_HERE.to_owned()),
                ..rt::Tests::default()
            };
        };
        let read = list_of(services::send(
            &self.agent,
            "GET",
            &format!("{}/rig-test.json", cfg.base()),
            READ_WAIT,
            &[],
            None,
        ));
        self.note_read(&cfg.venue, read.as_ref().err());
        match read {
            Ok(mut list) => {
                let next = next_of(&mut list, &cfg.venue);
                let (lease, lease_error) = match lease_of(&mut list, &cfg.venue) {
                    Ok(holders) => (Some(holders), None),
                    Err(why) => (None, Some(why)),
                };
                let (running, runs) = of_venue(list, &cfg.venue);
                rt::Tests {
                    venue: Some(cfg.venue.clone()),
                    running,
                    runs,
                    lease,
                    lease_error,
                    next,
                    error: None,
                }
            }
            Err(e) => rt::Tests {
                venue: Some(cfg.venue.clone()),
                error: Some(e),
                ..rt::Tests::default()
            },
        }
    }

    /// Logs a read's error when it differs from the last one, and the
    /// first good read after one; whether it logged.
    fn note_read(&self, venue: &str, error: Option<&String>) -> bool {
        let mut last = self.read_error.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == error {
            return false;
        }
        match error {
            Some(e) => warn!(venue, error = %e, "rig test: runs not read"),
            None => info!(venue, "rig test: runs read again"),
        }
        *last = error.cloned();
        true
    }
}

/// `POST /api/rigtest/start` (module doc).
pub async fn start_route(
    State(s): State<crate::Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<rt::Start>,
) -> Result<axum::Json<rt::Reply>, StatusCode> {
    let who = crate::user(&headers);
    tokio::task::spawn_blocking(move || s.rigtest.start(&req, &who, &s.changes))
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "rig test start: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `GET /api/rigtest` (module doc).
pub async fn now_route(
    State(s): State<crate::Shared>,
) -> Result<axum::Json<rt::Tests>, StatusCode> {
    tokio::task::spawn_blocking(move || s.rigtest.now())
        .await
        .map(axum::Json)
        .map_err(|e| {
            tracing::error!(error = %e, "rig test read: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[cfg(test)]
mod tests;
