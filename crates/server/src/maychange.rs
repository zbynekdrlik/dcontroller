//! May this computer change now (#478): the venue's answer for computers
//! that bring themselves to the pinned versions, and the short hold they
//! take for it. What the answer is, is pure in `mcontrol_api::maychange`;
//! the hold is one of the rig's ordinary lease, taken through dev1's rig
//! server (`rig/lease/rig_change_routes.py`) with the rig test's token, so
//! every test respects it. The contract: `docs/may-change.md`.
//!
//! What does not read is an error here, and an error is a no to whoever
//! asks: never a free computer.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mcontrol_api as api;
use tracing::{info, warn};

use crate::{Shared, events, history, user};

/// A refusal: its status, and why in words.
type Refused = (StatusCode, axum::Json<api::ChangeRefused>);

fn refused(code: StatusCode, why: impl Into<String>) -> Refused {
    let why = why.into();
    (code, axum::Json(api::ChangeRefused { why, until: None }))
}

/// Nobody can say: the plan, the production or the lease does not read.
fn unread(why: String) -> Refused {
    warn!(%why, "may change: not known");
    refused(StatusCode::SERVICE_UNAVAILABLE, why)
}

/// The answer for `computer` to `who` as all of it reads now.
fn answer(s: &Shared, computer: &str, who: Option<&str>) -> Result<api::MayChange, Refused> {
    let Some(part) = s.rigtest.part_of(computer) else {
        let why = format!("no computer {computer:?} here");
        return Err(refused(StatusCode::NOT_FOUND, why));
    };
    if s.alarms.not_looked() {
        return Err(unread(
            "just started, the production is not read yet".to_owned(),
        ));
    }
    let plan = events::report(s).map_err(|e| unread(format!("the plan of events: {e}")))?;
    if plan.unread > 0 {
        return Err(unread("the plan of events did not read whole".to_owned()));
    }
    let rig = s.rigtest.now();
    let Some(holders) = &rig.lease else {
        let why = rig.error.or(rig.lease_error).unwrap_or_default();
        return Err(unread(format!("the rig's lease: {why}")));
    };
    Ok(api::may_change(
        computer, part, who, &plan, holders, &rig.next,
    ))
}

/// Runs `f` off the async threads.
async fn off<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Refused> + Send + 'static,
) -> Result<T, Refused> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| unread(format!("task failed: {e}")))?
}

/// Who asks: a project's `owner/name`.
#[derive(serde::Deserialize)]
pub struct Asker {
    who: Option<String>,
}

/// `GET /api/may-change/{computer}?who=`.
pub async fn read(
    State(s): State<Shared>,
    Path(computer): Path<String>,
    Query(by): Query<Asker>,
) -> Result<axum::Json<api::MayChange>, Refused> {
    off(move || answer(&s, &computer, by.who.as_deref()))
        .await
        .map(axum::Json)
}

/// The Changes entry of a computer that took itself to change.
fn entry(user: String, computer: &str, req: &api::ChangeTake) -> api::ChangeEntry {
    api::ChangeEntry {
        at: u64::try_from(history::unix_now()).unwrap_or(0),
        user,
        kind: "computer".to_owned(),
        what: "take".to_owned(),
        rx_label: computer.to_owned(),
        name_asked: Some(req.reason.clone()),
        ok: true,
        message: format!("{} for {} min", req.who, req.minutes),
        ..api::ChangeEntry::default()
    }
}

/// `POST /api/may-change/{computer}/take`: 200 with the hold, or 409 with
/// what is in the way.
pub async fn take(
    State(s): State<Shared>,
    Path(computer): Path<String>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::ChangeTake>,
) -> Result<Response, Refused> {
    api::validate_change(&req).map_err(|e| refused(StatusCode::BAD_REQUEST, e))?;
    let by = user(&headers);
    off(move || {
        let now = answer(&s, &computer, Some(&req.who))?;
        let taken = api::may_take_computer(&now, &req)
            .map_err(|r| (StatusCode::CONFLICT, axum::Json(r)))
            .and_then(|_| {
                s.rigtest
                    .hold(&computer, &req)
                    .map_err(|(code, why)| refused(code, why))
            });
        match taken {
            Ok(t) => {
                info!(user = %by, %computer, who = %req.who, reason = %req.reason, until = t.until,
                    "may change: taken");
                s.changes.log_made(&entry(by, &computer, &req));
                Ok(axum::Json(t).into_response())
            }
            // An updater asks again until it gets it: only in the log.
            Err((code, why)) => {
                info!(user = %by, %computer, who = %req.who, why = %why.0.why, "may change: not given");
                Err((code, why))
            }
        }
    })
    .await
}

/// `POST /api/may-change/give`.
pub async fn give(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::ChangeGive>,
) -> Result<axum::Json<api::LockGiven>, Refused> {
    let by = user(&headers);
    off(move || {
        let given = (s.rigtest.give(&req.lease)).map_err(|(code, why)| refused(code, why))?;
        info!(user = %by, given, "may change: given back");
        Ok(axum::Json(api::LockGiven { given }))
    })
    .await
}
