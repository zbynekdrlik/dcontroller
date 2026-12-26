//! The parts the operator joined to a machine on the Map (#260, owner
//! 14.12.2026: a box is the machine, its services inside). The Map builds
//! machines from exact facts by itself; what no fact says (the control
//! and the Dante side of one PC, a machine's name) the operator says once:
//! a part (a box's name) joined to a machine's name. Kept in the history
//! DB beside the places (schema step 20), moved with a rename
//! (`carry/store.rs`), dropped with a forget, set or cleared by `POST
//! /api/machine` as logged changes.

use axum::extract::State;
use axum::http::StatusCode;
use dcontroller_api as api;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tracing::{info, warn};

use crate::history::{self, Store};
use crate::{Shared, user};

/// Schema step 20, applied by `history::Store` with the other steps. A
/// part with no row is joined to nothing. Names compare case aside, as
/// Dante compares device names.
pub const SCHEMA: &str = "CREATE TABLE machine (part TEXT PRIMARY KEY COLLATE NOCASE,
         machine TEXT NOT NULL COLLATE NOCASE, at INTEGER NOT NULL, user TEXT NOT NULL)
         WITHOUT ROWID;";

/// What a request changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Joined {
    /// Per part, the machine it was joined to before.
    pub before: Vec<Option<String>>,
    /// The machine's place, kept across its name's change, when it had one.
    pub place: Option<Kept>,
    /// When it is drawn on the Map (#385), kept or dropped with its name,
    /// when it had a setting.
    pub show: Option<Shown>,
    /// The parts joined to the machine's old name that the request did not
    /// name and that are not on the Map now: they took its new name, or
    /// were taken out with it.
    pub also: Vec<String>,
}

/// A machine's place kept across a change of its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    pub place: String,
    /// The name it is kept under now: the machine's new name, or (its name
    /// taken off) its first part's.
    pub under: String,
    /// The place that name had before and that gave way.
    pub gave_way: Option<String>,
}

/// A machine's Map setting across a change of its name (#385).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The setting it had under its old name.
    pub show: api::MapShow,
    /// The name it is kept under now; `None`: its name was taken off, it is
    /// drawn always.
    pub under: Option<String>,
    /// The setting that name had before and that gave way.
    pub gave_way: api::MapShow,
}

impl Store {
    /// Every join, by machine, then part.
    pub fn machines(&self) -> Result<Vec<api::MachineJoin>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT part, machine FROM machine ORDER BY machine, part")
            .map_err(|e| e.to_string())?;
        q.query_map([], |r| {
            Ok(api::MachineJoin {
                part: r.get(0)?,
                machine: r.get(1)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
    }

    /// Joins every one of `req`'s parts to its machine (empty: takes each
    /// out of its machine), by `user` at `at`, all or nothing. The
    /// machine's name takes this spelling on every part joined to it. With
    /// the name the machine had (`was`): the parts still joined to that
    /// name go with it (a part not on the Map now is not in the request):
    /// they take the new name, or are taken out when the name is taken
    /// off; and the place kept under it moves to the new name, its name
    /// taken off, to its first part, so the machine stands where it stood.
    /// No part is on the Map here: [`Store::set_machine_on`] says which.
    pub fn set_machine(
        &self,
        req: &api::MachineSet,
        at: i64,
        user: &str,
    ) -> Result<Joined, String> {
        self.set_machine_on(req, at, user, &[] as &[&str])
    }

    /// [`Store::set_machine`] with the parts on the Map now (`on_map`, by
    /// name, case aside): a part on the Map still joined to the name the
    /// machine had that the request does not name keeps its join (#260:
    /// the confirm never asked for it; a row's join that gives up the name
    /// its machine stands by names the row alone), only the parts off the
    /// Map go with the name.
    pub fn set_machine_on<S: AsRef<str>>(
        &self,
        req: &api::MachineSet,
        at: i64,
        user: &str,
        on_map: &[S],
    ) -> Result<Joined, String> {
        let (parts, machine) = (&req.parts, req.machine.as_str());
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let before = parts
            .iter()
            .map(|p| machine_in(&tx, p))
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        if !machine.is_empty() {
            tx.execute(
                "UPDATE machine SET machine = ?1 WHERE machine = ?1",
                params![machine],
            )
            .map_err(|e| e.to_string())?;
        }
        for part in parts {
            if machine.is_empty() {
                tx.execute("DELETE FROM machine WHERE part = ?1", params![part])
            } else {
                tx.execute(
                    "INSERT INTO machine (part, machine, at, user) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (part) DO UPDATE SET part = excluded.part,
                         machine = excluded.machine, at = excluded.at, user = excluded.user",
                    params![part, machine, at, user],
                )
            }
            .map_err(|e| e.to_string())?;
        }
        let (place, show, also) = match req.was.as_deref() {
            Some(old) if old != machine => {
                let also = others(&tx, old, req, on_map).map_err(|e| e.to_string())?;
                let place = keep_place(&tx, old, req).map_err(|e| e.to_string())?;
                let show = keep_show(&tx, old, req).map_err(|e| e.to_string())?;
                (place, show, also)
            }
            _ => (None, None, Vec::new()),
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Joined {
            before,
            place,
            show,
            also,
        })
    }
}

/// A machine's name changes from `old`: the parts still joined to `old`
/// that are not on the Map now (`on_map`) go with it; they are not in the
/// request (its parts are stored already). Each takes the new name, or is
/// taken out when the name is taken off. A part on the Map the request
/// does not name keeps its join: the confirm never asked for it. The same
/// name spelled anew has none (its spelling was set with the request's
/// parts). The parts moved, by name.
fn others<S: AsRef<str>>(
    tx: &Transaction<'_>,
    old: &str,
    req: &api::MachineSet,
    on_map: &[S],
) -> rusqlite::Result<Vec<String>> {
    if req.machine.eq_ignore_ascii_case(old) {
        return Ok(Vec::new());
    }
    let parts: Vec<String> = tx
        .prepare("SELECT part FROM machine WHERE machine = ?1 ORDER BY part")?
        .query_map(params![old], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?
        .into_iter()
        .filter(|p| !on_map.iter().any(|m| m.as_ref().eq_ignore_ascii_case(p)))
        .collect();
    for part in &parts {
        if req.machine.is_empty() {
            tx.execute("DELETE FROM machine WHERE part = ?1", params![part])?;
        } else {
            tx.execute(
                "UPDATE machine SET machine = ?1 WHERE part = ?2",
                params![req.machine, part],
            )?;
        }
    }
    Ok(parts)
}

/// A machine's name changes from `old` (a place belongs to a name): its
/// place goes with it.
fn keep_place(
    tx: &Transaction<'_>,
    old: &str,
    req: &api::MachineSet,
) -> rusqlite::Result<Option<Kept>> {
    use crate::carry::store::{move_place, place_in};
    if !req.machine.is_empty() {
        // The place the new name had gives way, unless it is the same name
        // spelled anew.
        let gave_way = if req.machine.eq_ignore_ascii_case(old) {
            None
        } else {
            place_in(tx, &req.machine)?
        };
        return Ok(move_place(tx, old, &req.machine)?.map(|place| Kept {
            place,
            under: req.machine.clone(),
            gave_way,
        }));
    }
    // Its name taken off. A part that carries the name keeps the place
    // under it (that part's name is the machine's again, or the part stands
    // alone): nothing moves, the place takes the part's spelling.
    if let Some(part) = req.parts.iter().find(|p| p.eq_ignore_ascii_case(old)) {
        move_place(tx, old, part)?;
        return Ok(None);
    }
    // Else its first part takes it: a machine with no place of its own
    // stands in its first part's that has one. That part's own place (kept
    // from before it was a part, not shown since) gives way.
    let Some(part) = req.parts.first() else {
        return Ok(None);
    };
    let gave_way = place_in(tx, part)?;
    Ok(move_place(tx, old, part)?.map(|place| Kept {
        place,
        under: part.clone(),
        gave_way,
    }))
}

/// A machine's name changes from `old`: when it is drawn (#385) goes with
/// it as its place does. With its name taken off it stays under it while a
/// part carries the name (the machine's name is that part's again), else
/// the machine is drawn always.
fn keep_show(
    tx: &Transaction<'_>,
    old: &str,
    req: &api::MachineSet,
) -> rusqlite::Result<Option<Shown>> {
    use crate::mapshow::{forget, move_name, show_in};
    let new = req.machine.as_str();
    let key = api::machine_key(old);
    if new.is_empty() {
        if req.parts.iter().any(|p| p.eq_ignore_ascii_case(old)) {
            return Ok(None);
        }
        let show = show_in(tx, &key)?;
        let dropped = forget(tx, &key)? > 0;
        return Ok(dropped.then_some(Shown {
            show,
            under: None,
            gave_way: api::MapShow::Always,
        }));
    }
    let gave_way = if new.eq_ignore_ascii_case(old) {
        api::MapShow::Always
    } else {
        show_in(tx, &api::machine_key(new))?
    };
    let moved = move_name(tx, &key, &api::machine_key(new))?;
    Ok(moved.map(|show| Shown {
        show,
        under: Some(new.to_owned()),
        gave_way,
    }))
}

/// The machine `part` is joined to, inside a transaction.
fn machine_in(tx: &Transaction<'_>, part: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        "SELECT machine FROM machine WHERE part = ?1",
        params![part],
        |r| r.get(0),
    )
    .optional()
}

/// Moves `old`'s join to `new` (a rename, #164/#217), in the rename's
/// transaction. A join left under the new name (a device gone long ago)
/// gives way, as a place does. The machine it stays joined to, if any.
pub fn move_name(tx: &Transaction<'_>, old: &str, new: &str) -> rusqlite::Result<Option<String>> {
    let Some(machine) = machine_in(tx, old)? else {
        return Ok(None);
    };
    if !new.eq_ignore_ascii_case(old) {
        tx.execute("DELETE FROM machine WHERE part = ?1", params![new])?;
    }
    tx.execute(
        "UPDATE machine SET part = ?2 WHERE part = ?1",
        params![old, new],
    )?;
    Ok(Some(machine))
}

/// Drops `name`'s join with its forget (#122): a forgotten device that
/// comes back is joined to nothing.
pub fn forget(db: &Connection, name: &str) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM machine WHERE part = ?1", params![name])
}

/// What is wrong with a request, if anything: its parts are box names as
/// a place's ([`crate::is_box_name`]), each once; its machine's name is
/// plain text as a place's, or empty.
pub fn validate(req: &api::MachineSet) -> Result<(), String> {
    if req.parts.is_empty() {
        return Err("no part named".to_owned());
    }
    if req.parts.len() > api::MACHINE_PARTS {
        return Err(format!("at most {} parts at once", api::MACHINE_PARTS));
    }
    if req.parts.iter().any(|p| !crate::is_box_name(p)) {
        return Err("not a box name".to_owned());
    }
    let twice = req.parts.iter().enumerate().any(|(i, p)| {
        req.parts[..i]
            .iter()
            .any(|other| other.eq_ignore_ascii_case(p))
    });
    if twice {
        return Err("a part named twice".to_owned());
    }
    let m = &req.machine;
    if m != m.trim() || m.chars().any(char::is_control) {
        return Err("a machine's name is plain text with no space at its ends".to_owned());
    }
    if m.chars().count() > api::MACHINE_LEN {
        return Err(format!(
            "a machine's name has at most {} characters",
            api::MACHINE_LEN
        ));
    }
    // The name it had may be a box's (its video node's) or its address.
    if req.was.as_ref().is_some_and(|w| !crate::is_box_name(w)) {
        return Err("not a machine's name before".to_owned());
    }
    Ok(())
}

/// The Changes entries of a request and its outcome: one per part, with
/// the machine it was joined to before, the one asked for and the one it
/// is joined to after (or why nothing was stored); and one each for the
/// place and the Map setting (#385) that moved with the machine's name. A machine's name taken off names
/// every part of it (its place goes to one of them): a part no join named
/// is not a change and gets no entry, unless no part had a join. A part
/// the request did not name that went with the machine's old name
/// (`Joined.also`) has its entry too.
pub fn entries(
    who: &str,
    at: i64,
    req: &api::MachineSet,
    done: &Result<Joined, String>,
) -> Vec<api::ChangeEntry> {
    let asked = (!req.machine.is_empty()).then(|| req.machine.clone());
    let was = req.was.as_deref().unwrap_or_default();
    let shown = done.as_ref().ok().and_then(|d| d.show.clone()).map(|s| {
        let kept = s.under.is_some();
        let (before, after) = match kept {
            true => (s.gave_way, s.show),
            false => (s.show, api::MapShow::Always),
        };
        api::ChangeEntry {
            at: u64::try_from(at).unwrap_or(0),
            user: who.to_owned(),
            kind: "place".to_owned(),
            what: "show".to_owned(),
            rx_device: s.under.unwrap_or_else(|| was.to_owned()),
            rx_label: crate::mapshow::MACHINE.to_owned(),
            name_before: Some(before.words().to_owned()),
            name_asked: Some(after.words().to_owned()),
            name_after: Some(after.words().to_owned()),
            ok: true,
            message: match kept {
                true => format!("kept with the machine's new name (was {was})"),
                false => "the machine's name taken off".to_owned(),
            },
            ..api::ChangeEntry::default()
        }
    });
    let moved = done
        .as_ref()
        .ok()
        .and_then(|d| d.place.clone())
        .map(|kept| api::ChangeEntry {
            at: u64::try_from(at).unwrap_or(0),
            user: who.to_owned(),
            kind: "place".to_owned(),
            what: "place".to_owned(),
            // The name the place is kept under now, and the place that
            // name had before (it gave way).
            rx_device: kept.under.clone(),
            name_before: kept.gave_way.clone(),
            name_asked: Some(kept.place.clone()),
            name_after: Some(kept.place.clone()),
            ok: true,
            message: if req.machine.is_empty() {
                format!("place kept with the part (the machine's name {was} taken off)")
            } else {
                format!("place kept with the machine's new name (was {was})")
            },
            ..api::ChangeEntry::default()
        });
    let off = req.machine.is_empty() && req.was.is_some();
    let bare = |i: usize| {
        done.as_ref()
            .is_ok_and(|d| d.before.get(i).is_some_and(Option::is_none))
    };
    let also: Vec<String> = done
        .as_ref()
        .map_or_else(|_| Vec::new(), |d| d.also.clone());
    let said = !off || (also.is_empty() && (0..req.parts.len()).all(bare));
    let followed = also.into_iter().map(|part| api::ChangeEntry {
        at: u64::try_from(at).unwrap_or(0),
        user: who.to_owned(),
        kind: "place".to_owned(),
        what: "machine".to_owned(),
        rx_device: part,
        name_before: req.was.clone(),
        name_asked: asked.clone(),
        name_after: asked.clone(),
        ok: true,
        message: match &asked {
            Some(m) => format!("joined to the machine {m} (with its machine's new name)"),
            None => "taken out of its machine (its name taken off)".to_owned(),
        },
        ..api::ChangeEntry::default()
    });
    req.parts
        .iter()
        .enumerate()
        .filter(|(i, _)| said || !bare(*i))
        .map(|(i, part)| {
            let before = done
                .as_ref()
                .ok()
                .and_then(|d| d.before.get(i).cloned().flatten());
            let same = match (&before, &asked) {
                (Some(b), Some(a)) => b == a,
                (None, None) => true,
                _ => false,
            };
            api::ChangeEntry {
                at: u64::try_from(at).unwrap_or(0),
                user: who.to_owned(),
                kind: "place".to_owned(),
                what: "machine".to_owned(),
                rx_device: part.clone(),
                name_before: before,
                name_asked: asked.clone(),
                name_after: if done.is_ok() { asked.clone() } else { None },
                ok: done.is_ok(),
                message: match (done, &asked) {
                    (Err(e), _) => format!("not stored: {e}"),
                    (Ok(_), _) if same => "unchanged".to_owned(),
                    (Ok(_), Some(m)) => format!("joined to the machine {m}"),
                    (Ok(_), None) => "taken out of its machine".to_owned(),
                },
                ..api::ChangeEntry::default()
            }
        })
        .chain(followed)
        .chain(moved)
        .chain(shown)
        .collect()
}

/// The parts on the Map now, read off what the box answers
/// (`/api/devices`, `/api/video`, `/api/services`), as the page's are.
fn parts_now(s: &Shared) -> Vec<api::machines::Part> {
    let devices = crate::devices_now(s);
    let video = crate::video::report(&s.video, &s.history, history::unix_now())
        .map_err(|e| warn!(error = %e, "machine: video not read for the parts on the Map"))
        .ok();
    let services = s.services.snapshot(std::time::Instant::now());
    api::machines::parts_of(&devices, video.as_ref(), &services)
}

/// Why `req` may not be stored (#260, `machines::refused`): a part it joins
/// to another name is held by its named machine, by the same grouping the
/// page draws on the parts on the Map now. Blocking: the history DB.
fn refusal(
    s: &Shared,
    parts: &[api::machines::Part],
    req: &api::MachineSet,
) -> Result<Option<String>, String> {
    if req.machine.is_empty() {
        return Ok(None);
    }
    let joins = s.history.machines()?;
    Ok(api::machines::refused(parts, &joins, req))
}

/// `POST /api/machine`: joins parts to a machine or takes them out (#260),
/// logs each with the changes, and answers the places with the joins.
pub async fn machine_set(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<api::MachineSet>,
) -> Result<axum::Json<api::MachineReply>, (StatusCode, String)> {
    let who = user(&headers);
    validate(&req).map_err(|e| {
        // Quoted (`?`): a refused name may hold control characters.
        warn!(user = %who, parts = ?req.parts, machine = ?req.machine, error = %e, "machine: refused");
        (StatusCode::BAD_REQUEST, e)
    })?;
    tokio::task::spawn_blocking(move || {
        let at = history::unix_now();
        // A part its named machine holds takes no other name (#260): asked
        // of the same grouping the page draws, from what the box reads now.
        // Read only when asked of: a join's refusal, or which parts still
        // joined to the name it had (`was`) are on the Map.
        let parts = if req.machine.is_empty() && req.was.is_none() {
            Vec::new()
        } else {
            parts_now(&s)
        };
        if let Some(why) = refusal(&s, &parts, &req)? {
            warn!(user = %who, parts = ?req.parts, machine = %req.machine, was = ?req.was,
                why = %why, "machine: refused");
            for entry in entries(&who, at, &req, &Err(format!("refused: {why}"))) {
                s.changes.log_made(&entry);
            }
            return s.history.places().map(|places| api::MachineReply {
                ok: false,
                message: why,
                places,
            });
        }
        let on_map: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
        let done = s.history.set_machine_on(&req, at, &who, &on_map);
        match &done {
            Ok(d) => info!(user = %who, parts = ?req.parts, machine = %req.machine,
                was = ?req.was, before = ?d.before, also = ?d.also, place = ?d.place, "machine: joins set"),
            Err(e) => {
                warn!(user = %who, parts = ?req.parts, error = %e, "machine: not stored");
            }
        }
        for entry in entries(&who, at, &req, &done) {
            s.changes.log_made(&entry);
        }
        done.and_then(|_| s.history.places())
            .map(|places| api::MachineReply {
                ok: true,
                message: String::new(),
                places,
            })
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "machine: task failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
    })?
    .map(axum::Json)
    .map_err(|e| {
        tracing::error!(error = %e, "machine: not stored");
        (StatusCode::INTERNAL_SERVER_ERROR, e)
    })
}

#[cfg(test)]
mod tests;
