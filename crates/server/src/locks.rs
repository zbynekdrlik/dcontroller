//! Who works in a set of the venue (#406, owner 28.12.2026): the locks of
//! the config (`[[lock]]`), their holds in the history DB (schema step 28),
//! so a restart forgets nobody, each change logged with the changes. A
//! person takes a lock at once and gives it back; a program takes one for
//! some minutes and gives it back by its lease; the plan of events holds
//! them all by itself. Who comes before whom is pure in
//! `dcontroller_api::locks`.
//!
//! A read that fails is an error, never a free lock.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dcontroller_api as api;
use rusqlite::{Connection, OptionalExtension, params};
use tracing::{info, warn};

use crate::history::{self, Store};
use crate::{Shared, events, user};

/// Schema step 28, applied by `history::Store` with the other steps: a
/// person's hold and a program's hold of a lock, side by side, because the
/// program may still be at work when a person takes it.
pub const SCHEMA: &str = "CREATE TABLE lock_person (lock TEXT PRIMARY KEY, who TEXT NOT NULL,
         place TEXT NOT NULL, since INTEGER NOT NULL) WITHOUT ROWID;
     CREATE TABLE lock_program (lock TEXT PRIMARY KEY, lease TEXT NOT NULL, who TEXT NOT NULL,
         reason TEXT NOT NULL, since INTEGER NOT NULL, until INTEGER NOT NULL) WITHOUT ROWID;";

/// The locks as they stand, from the holds kept in `db`.
fn stand(
    db: &Connection,
    specs: &[api::LockSpec],
    e: &api::Events,
) -> rusqlite::Result<api::Locks> {
    let mut person = db.prepare("SELECT who, place, since FROM lock_person WHERE lock = ?1")?;
    let mut program =
        db.prepare("SELECT who, reason, since, until FROM lock_program WHERE lock = ?1")?;
    let locks = specs
        .iter()
        .map(|spec| {
            let of_person = person
                .query_row(params![spec.id], |r| {
                    Ok(api::LockHold {
                        who: r.get(0)?,
                        reason: r.get(1)?,
                        since: Some(r.get(2)?),
                        until: None,
                    })
                })
                .optional()?;
            let of_program = program
                .query_row(params![spec.id], |r| {
                    Ok(api::LockHold {
                        who: r.get(0)?,
                        reason: r.get(1)?,
                        since: Some(r.get(2)?),
                        until: Some(r.get(3)?),
                    })
                })
                .optional()?;
            Ok(api::lock_now(spec.clone(), of_person, of_program, e))
        })
        .collect::<rusqlite::Result<_>>()?;
    Ok(api::Locks {
        now: e.now,
        locks,
        next_event: e.next.as_ref().map(|n| n.start),
    })
}

impl Store {
    pub fn locks(&self, specs: &[api::LockSpec], e: &api::Events) -> Result<api::Locks, String> {
        stand(&self.conn(), specs, e).map_err(|e| e.to_string())
    }

    /// A program takes all the locks it asks for or none, decided and
    /// written in one transaction.
    pub fn take_locks(
        &self,
        specs: &[api::LockSpec],
        e: &api::Events,
        req: &api::LockTake,
    ) -> Result<Result<api::LockTaken, api::LockRefused>, String> {
        let mut db = self.conn();
        let take = |db: &mut Connection| -> rusqlite::Result<_> {
            let tx = db.transaction()?;
            let until = match api::may_take(&stand(&tx, specs, e)?, req) {
                Ok(until) => until,
                Err(refused) => return Ok(Err(refused)),
            };
            let lease: String =
                tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
            for id in &req.locks {
                tx.execute(
                    "INSERT OR REPLACE INTO lock_program (lock, lease, who, reason, since, until)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, lease, req.who, req.reason, e.now, until],
                )?;
            }
            tx.commit()?;
            Ok(Ok(api::LockTaken { lease, until }))
        };
        take(&mut db).map_err(|e| e.to_string())
    }

    /// Ends a program's hold: whose it was and of which locks; `None` when
    /// it was over already (given back, taken by the next one, or its time
    /// had run out).
    pub fn give_locks(
        &self,
        lease: &str,
        now: i64,
    ) -> Result<Option<(String, Vec<String>)>, String> {
        let mut db = self.conn();
        let give = |db: &mut Connection| -> rusqlite::Result<_> {
            let tx = db.transaction()?;
            let held: Vec<(String, String)> = tx
                .prepare("SELECT who, lock FROM lock_program WHERE lease = ?1 AND until > ?2 ORDER BY lock")?
                .query_map(params![lease, now], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            tx.execute("DELETE FROM lock_program WHERE lease = ?1", params![lease])?;
            tx.commit()?;
            let who = held.first().map(|(who, _)| who.clone());
            Ok(who.map(|w| (w, held.into_iter().map(|(_, lock)| lock).collect())))
        };
        give(&mut db).map_err(|e| e.to_string())
    }

    /// A person takes a lock or gives it back; says whether that changed
    /// anything. Taken again it keeps its start and its first name.
    pub fn person_lock(&self, req: &api::LockPerson, now: i64) -> Result<bool, String> {
        let db = self.conn();
        let n = if req.held {
            db.execute(
                "INSERT INTO lock_person (lock, who, place, since) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (lock) DO NOTHING",
                params![req.lock, req.who, req.by, now],
            )
        } else {
            db.execute("DELETE FROM lock_person WHERE lock = ?1", params![req.lock])
        };
        n.map(|n| n > 0).map_err(|e| e.to_string())
    }
}

/// The Changes entry of one lock's change, under the lock's name.
fn entry(
    s: &Shared,
    user: &str,
    what: &str,
    lock: &str,
    who: &str,
    done: Result<String, String>,
) -> api::ChangeEntry {
    let ok = done.is_ok();
    let name = (s.locks.iter().find(|l| l.id == lock)).map_or(lock, |l| l.name.as_str());
    api::ChangeEntry {
        at: u64::try_from(history::unix_now()).unwrap_or(0),
        user: user.to_owned(),
        kind: "lock".to_owned(),
        what: what.to_owned(),
        rx_label: name.to_owned(),
        name_asked: Some(who.to_owned()),
        name_after: ok.then(|| who.to_owned()),
        ok,
        message: done.unwrap_or_else(|e| e),
        ..api::ChangeEntry::default()
    }
}

/// The locks with the plan of events as it stands now.
fn report(s: &Shared) -> Result<api::Locks, String> {
    s.history.locks(&s.locks, &events::report(s)?)
}

type Failed = (StatusCode, String);

fn failed(what: &str, e: &str) -> Failed {
    tracing::error!(error = %e, "locks: {what}");
    (StatusCode::INTERNAL_SERVER_ERROR, format!("{what}: {e}"))
}

fn refused(user: &str, e: String) -> Failed {
    warn!(%user, error = %e, "locks: request refused");
    (StatusCode::BAD_REQUEST, e)
}

/// Runs `f` off the async threads; its error is a 500 that says `what`.
async fn off<T: Send + 'static>(
    what: &'static str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, Failed> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| failed("task failed", &e.to_string()))?
        .map_err(|e| failed(what, &e))
}

/// `GET /api/locks`.
pub async fn read(State(s): State<Shared>) -> Result<axum::Json<api::Locks>, Failed> {
    off("not read", move || report(&s)).await.map(axum::Json)
}

/// `POST /api/locks/take`: 200 with the lease, or 409 with the lock in the
/// way.
pub async fn take(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::LockTake>,
) -> Result<Response, Failed> {
    let by = user(&headers);
    api::validate_take(&s.locks, &req).map_err(|e| refused(&by, e))?;
    let done = off("not taken", move || {
        let done = (s.history).take_locks(&s.locks, &events::report(&s)?, &req)?;
        match &done {
            Ok(t) => {
                info!(user = %by, who = %req.who, locks = ?req.locks, reason = %req.reason,
                    until = t.until, "locks: taken");
                for lock in &req.locks {
                    let said = format!("{} for {} min: {}", req.who, req.minutes, req.reason);
                    s.changes
                        .log_made(&entry(&s, &by, "take", lock, &req.who, Ok(said)));
                }
            }
            // A program asks again until it gets it: only in the log.
            Err(r) => info!(user = %by, who = %req.who, locks = ?req.locks, why = %r.why,
                "locks: not given"),
        }
        Ok(done)
    })
    .await?;
    Ok(match done {
        Ok(taken) => axum::Json(taken).into_response(),
        Err(why) => (StatusCode::CONFLICT, axum::Json(why)).into_response(),
    })
}

/// `POST /api/locks/give`.
pub async fn give(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::LockGive>,
) -> Result<axum::Json<api::LockGiven>, Failed> {
    let by = user(&headers);
    off("not given back", move || {
        let done = s.history.give_locks(&req.lease, history::unix_now())?;
        if let Some((who, locks)) = &done {
            info!(user = %by, %who, ?locks, "locks: given back");
            for lock in locks {
                let said = format!("{who} gave it back");
                s.changes
                    .log_made(&entry(&s, &by, "give", lock, who, Ok(said)));
            }
        }
        Ok(axum::Json(api::LockGiven {
            given: done.is_some(),
        }))
    })
    .await
}

/// `POST /api/locks/person`: 200 with the locks as they stand after it.
pub async fn person(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::LockPerson>,
) -> Result<axum::Json<api::Locks>, Failed> {
    let by = user(&headers);
    api::validate_person(&s.locks, &req).map_err(|e| refused(&by, e))?;
    off("not stored", move || {
        let done = s.history.person_lock(&req, history::unix_now());
        let what = if req.held { "person" } else { "person-back" };
        info!(user = %by, who = %req.who, by = %req.by, lock = %req.lock, held = req.held,
            ?done, "locks: a person's press");
        let said = done.clone().map(|changed| {
            let same = if changed { "" } else { ", unchanged" };
            let did = if req.held {
                "works here"
            } else {
                "gave it back"
            };
            format!("{} {did} ({}){same}", req.who, req.by)
        });
        s.changes
            .log_made(&entry(&s, &by, what, &req.lock, &req.who, said));
        done?;
        report(&s).map(axum::Json)
    })
    .await
}
