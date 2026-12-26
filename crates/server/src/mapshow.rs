//! When each box is drawn on the Map (#255, owner 14.12.2026: nothing leaves
//! the Map by a blanket rule; each device by the owner's own setting; any
//! box in every view: #385): always (no row, every box until set), only
//! when on, only on a problem. Kept in the history DB beside the places
//! (schema step 19), moved with a rename (`carry/store.rs`), dropped with
//! a forget, set by `POST /api/map-show` as a logged change.

use axum::extract::State;
use axum::http::StatusCode;
use dcontroller_api as api;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tracing::{info, warn};

use crate::history::{self, Store};
use crate::{Shared, user};

/// Schema step 19, applied by `history::Store` with the other steps. A
/// device with no row is drawn always.
pub const SCHEMA: &str = "CREATE TABLE map_show (device TEXT PRIMARY KEY COLLATE NOCASE,
         show TEXT NOT NULL, at INTEGER NOT NULL, user TEXT NOT NULL) WITHOUT ROWID;";

/// What marks a machine's entry in Changes (`rx_label`, #385).
pub const MACHINE: &str = "machine";

impl Store {
    /// Every device set to other than always, by name. A stored word this
    /// build does not know is left out (drawn always) and said.
    pub fn shows(&self) -> Result<Vec<api::DeviceShow>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT device, show FROM map_show ORDER BY device")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .filter_map(|(device, key)| match api::MapShow::of_key(&key) {
                Some(show) => Some(api::DeviceShow { device, show }),
                None => {
                    warn!(%device, show = %key, "map show: stored setting not known, drawn always");
                    None
                }
            })
            .collect())
    }

    /// Sets when `device` is drawn (always: its row goes), by `user` at
    /// `at`. Gives the setting before.
    pub fn set_show(
        &self,
        device: &str,
        show: api::MapShow,
        at: i64,
        user: &str,
    ) -> Result<api::MapShow, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let before = show_in(&tx, device).map_err(|e| e.to_string())?;
        if show == api::MapShow::Always {
            tx.execute("DELETE FROM map_show WHERE device = ?1", params![device])
        } else {
            tx.execute(
                "INSERT INTO map_show (device, show, at, user) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (device) DO UPDATE SET device = excluded.device,
                     show = excluded.show, at = excluded.at, user = excluded.user",
                params![device, show.key(), at, user],
            )
        }
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(before)
    }
}

/// `device`'s setting inside a transaction: always when it has no row.
pub fn show_in(tx: &Transaction<'_>, device: &str) -> rusqlite::Result<api::MapShow> {
    let key: Option<String> = tx
        .query_row(
            "SELECT show FROM map_show WHERE device = ?1",
            params![device],
            |r| r.get(0),
        )
        .optional()?;
    Ok(key
        .as_deref()
        .and_then(api::MapShow::of_key)
        .unwrap_or_default())
}

/// Moves `old`'s setting to `new` (a rename, #164/#217), in the rename's
/// transaction. A setting left under the new name (a device gone long ago)
/// gives way, as a place does. The setting moved, if any.
pub fn move_name(
    tx: &Transaction<'_>,
    old: &str,
    new: &str,
) -> rusqlite::Result<Option<api::MapShow>> {
    let key: Option<String> = tx
        .query_row(
            "SELECT show FROM map_show WHERE device = ?1",
            params![old],
            |r| r.get(0),
        )
        .optional()?;
    let Some(key) = key else {
        return Ok(None);
    };
    if !new.eq_ignore_ascii_case(old) {
        tx.execute("DELETE FROM map_show WHERE device = ?1", params![new])?;
    }
    tx.execute(
        "UPDATE map_show SET device = ?2 WHERE device = ?1",
        params![old, new],
    )?;
    Ok(api::MapShow::of_key(&key))
}

/// Drops `name`'s setting with its forget (#122): a forgotten device that
/// comes back is drawn always.
pub fn forget(db: &Connection, name: &str) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM map_show WHERE device = ?1", params![name])
}

/// What is wrong with a setting asked for, if anything: its name as a
/// place's ([`crate::is_box_name`]).
pub fn validate(req: &api::DeviceShow) -> Result<(), String> {
    if !crate::is_box_name(&req.device) {
        return Err("not a device name".to_owned());
    }
    Ok(())
}

/// The Changes entry of a setting asked for and its outcome (the setting
/// before, or why it was not stored).
pub fn entry(
    who: String,
    at: i64,
    req: &api::DeviceShow,
    done: &Result<api::MapShow, String>,
) -> api::ChangeEntry {
    let asked = req.show.words().to_owned();
    // A machine's by its own name, marked as one: its device or video node
    // may carry the same name (#385).
    let machine = api::machine_of_key(&req.device);
    api::ChangeEntry {
        at: u64::try_from(at).unwrap_or(0),
        user: who,
        kind: "place".to_owned(),
        what: "show".to_owned(),
        rx_device: machine.unwrap_or(&req.device).to_owned(),
        rx_label: machine.map_or_else(String::new, |_| MACHINE.to_owned()),
        name_before: done.as_ref().ok().map(|b| b.words().to_owned()),
        name_asked: Some(asked.clone()),
        name_after: done.is_ok().then_some(asked),
        ok: done.is_ok(),
        message: match done {
            Ok(b) if *b == req.show => "unchanged".to_owned(),
            Ok(_) => format!("on the Map: {}", req.show.words()),
            Err(e) => format!("not stored: {e}"),
        },
        ..api::ChangeEntry::default()
    }
}

/// `POST /api/map-show`: sets when a device is drawn on the Map (#255),
/// logs it with the changes, and answers the places with the settings.
pub async fn map_show(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::DeviceShow>,
) -> Result<axum::Json<api::Places>, (StatusCode, String)> {
    let who = user(&headers);
    validate(&req).map_err(|e| {
        // Quoted (`?`): a refused name may hold control characters.
        warn!(user = %who, device = ?req.device, error = %e, "map show: refused");
        (StatusCode::BAD_REQUEST, e)
    })?;
    tokio::task::spawn_blocking(move || {
        let at = history::unix_now();
        let done = s.history.set_show(&req.device, req.show, at, &who);
        match &done {
            Ok(before) => info!(user = %who, device = %req.device, before = before.key(),
                show = req.show.key(), "map show: set"),
            Err(e) => warn!(user = %who, device = %req.device, error = %e, "map show: not stored"),
        }
        s.changes.log_made(&entry(who, at, &req, &done));
        done.and_then(|_| s.history.places())
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "map show: task failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "map show: not stored");
        (StatusCode::INTERNAL_SERVER_ERROR, e)
    })
}

#[cfg(test)]
mod tests;
