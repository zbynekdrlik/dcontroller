//! The plan of the venue's events (#386, owner 26.12.2026): kept in the
//! history DB (schema step 27), one row per weekday or date that has an
//! entry; set by `POST /api/events` as a logged change, read by
//! `GET /api/events`, by the event set (`readiness`, `due`) and by the rig's
//! event watch on dev1, which tells the projects. What a day has by the plan
//! is pure in `mcontrol_api::events`.

use axum::extract::State;
use axum::http::StatusCode;
use mcontrol_api as api;
use rusqlite::{OptionalExtension, params};
use tracing::{info, warn};

use crate::history::{self, Store};
use crate::{Shared, user};

/// Schema step 27, applied by `history::Store` with the other steps:
/// `events` is the slot's `api::EventTimes` as JSON.
pub const SCHEMA: &str = "CREATE TABLE event_plan (slot TEXT PRIMARY KEY, events TEXT NOT NULL,
         at INTEGER NOT NULL, user TEXT NOT NULL) WITHOUT ROWID;";

/// How long a date's entry is kept past its date, days.
const KEEP_DAYS: i64 = 31;

impl Store {
    /// The plan, by slot. An entry this build cannot read is left out and
    /// said: its day then has its weekday's events.
    pub fn event_plan(&self) -> Result<Vec<api::EventSlot>, String> {
        self.plan_read().map(|(plan, _)| plan)
    }

    /// The plan and how many entries were left out of it.
    fn plan_read(&self) -> Result<(Vec<api::EventSlot>, usize), String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT slot, events FROM event_plan ORDER BY slot")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let stored = rows.len();
        let plan: Vec<api::EventSlot> = rows
            .into_iter()
            .filter_map(|(slot, json)| match serde_json::from_str(&json) {
                Ok(events) => Some(api::EventSlot { slot, events }),
                Err(e) => {
                    warn!(%slot, error = %e, "event plan: entry not read, left out");
                    None
                }
            })
            .collect();
        let left_out = stored - plan.len();
        Ok((plan, left_out))
    }

    /// Sets a slot's events or takes its entry out, by `user` at `at`; dates
    /// long over go with it. Gives the entry before.
    pub fn set_events(
        &self,
        req: &api::EventSet,
        at: i64,
        user: &str,
    ) -> Result<Option<Vec<api::EventTimes>>, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let before: Option<String> = tx
            .query_row(
                "SELECT events FROM event_plan WHERE slot = ?1",
                params![req.slot],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match &req.events {
            None => tx.execute("DELETE FROM event_plan WHERE slot = ?1", params![req.slot]),
            Some(events) => {
                let json = serde_json::to_string(events).map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT INTO event_plan (slot, events, at, user) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (slot) DO UPDATE SET events = excluded.events,
                         at = excluded.at, user = excluded.user",
                    params![req.slot, json, at, user],
                )
            }
        }
        .map_err(|e| e.to_string())?;
        // A date (`2…`) sorts before every weekday's word.
        if let Some(old) = api::clock::local(at - KEEP_DAYS * 86_400) {
            let d = old.date();
            let old = format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day());
            tx.execute("DELETE FROM event_plan WHERE slot < ?1", params![old])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        // An entry that does not read is none.
        Ok(before.and_then(|b| serde_json::from_str(&b).ok()))
    }
}

/// A slot's entry in words; `None`: it has none.
fn words(events: Option<&[api::EventTimes]>, slot: &str) -> String {
    match events {
        Some(e) => api::event_words(e),
        None if api::date_of(slot).is_some() => "as every week".to_owned(),
        None => "no event".to_owned(),
    }
}

/// The Changes entry of a request and its outcome (the entry before, or why
/// it was not stored).
pub fn entry(
    who: String,
    at: i64,
    req: &api::EventSet,
    done: &Result<Option<Vec<api::EventTimes>>, String>,
) -> api::ChangeEntry {
    let asked = words(req.events.as_deref(), &req.slot);
    let before = (done.as_ref().ok()).map(|b| words(b.as_deref(), &req.slot));
    api::ChangeEntry {
        at: u64::try_from(at).unwrap_or(0),
        user: who,
        kind: "event".to_owned(),
        what: "plan".to_owned(),
        rx_label: req.slot.clone(),
        name_asked: Some(asked.clone()),
        name_after: done.is_ok().then(|| asked.clone()),
        ok: done.is_ok(),
        message: match done {
            Ok(_) if before.as_ref() == Some(&asked) => "unchanged".to_owned(),
            Ok(_) => format!("{}: {asked}", req.slot),
            Err(e) => format!("not stored: {e}"),
        },
        name_before: before,
        ..api::ChangeEntry::default()
    }
}

/// The plan as it stands now.
pub(crate) fn report(s: &Shared) -> Result<api::Events, String> {
    let production = s.alarms.production() == Some(api::Production::On);
    answer(&s.history, history::unix_now(), production)
}

fn answer(st: &Store, now: i64, production: bool) -> Result<api::Events, String> {
    let (plan, unread) = st.plan_read()?;
    Ok(api::Events {
        unread,
        ..api::events_at(plan, now, production)
    })
}

/// An event of the plan is today and not over ([`api::event_due`]). A plan
/// that does not read is said and is no event.
pub fn due(s: &Shared, unix: i64) -> bool {
    match s.history.event_plan() {
        Ok(plan) => api::event_due(&plan, unix),
        Err(e) => {
            warn!(error = %e, "event plan: not read");
            false
        }
    }
}

/// An event of the plan runs now. A plan that does not read, or not whole,
/// is said and counts as one: nothing is hidden because of it.
pub fn runs(s: &Shared, unix: i64) -> bool {
    match s.history.plan_read() {
        Ok((plan, left_out)) => left_out > 0 || api::events_at(plan, unix, false).running.is_some(),
        Err(e) => {
            warn!(error = %e, "event plan: not read");
            true
        }
    }
}

type Reply = Result<axum::Json<api::Events>, (StatusCode, String)>;

fn failed(what: &str, e: String) -> (StatusCode, String) {
    tracing::error!(error = %e, "event plan: {what}");
    (StatusCode::INTERNAL_SERVER_ERROR, e)
}

/// `GET /api/events`.
pub async fn read(State(s): State<Shared>) -> Reply {
    tokio::task::spawn_blocking(move || report(&s))
        .await
        .map_err(|e| failed("task failed", e.to_string()))?
        .map(axum::Json)
        .map_err(|e| failed("not read", e))
}

/// `POST /api/events`: sets one weekday's or date's events, logs it with
/// the changes, and answers the plan.
pub async fn set(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::EventSet>,
) -> Reply {
    let (who, at) = (user(&headers), history::unix_now());
    let today = api::clock::local(at)
        .map(|t| t.date())
        .ok_or_else(|| failed("no date", at.to_string()))?;
    api::validate_events(&req, today).map_err(|e| {
        warn!(user = %who, slot = ?req.slot, error = %e, "event plan: refused");
        (StatusCode::BAD_REQUEST, e)
    })?;
    tokio::task::spawn_blocking(move || {
        let done = s.history.set_events(&req, at, &who);
        match &done {
            Ok(before) => info!(user = %who, slot = %req.slot, ?before, after = ?req.events,
                "event plan: set"),
            Err(e) => warn!(user = %who, slot = %req.slot, error = %e, "event plan: not stored"),
        }
        s.changes.log_made(&entry(who, at, &req, &done));
        done.and_then(|_| report(&s))
    })
    .await
    .map_err(|e| failed("task failed", e.to_string()))?
    .map(axum::Json)
    .map_err(|e| failed("not stored", e))
}

#[cfg(test)]
mod tests;
