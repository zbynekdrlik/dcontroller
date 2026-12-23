//! What the history DB keeps under a device's name, and its move to a new
//! name in one transaction (#164): the Map place, setting (#255) and join to a machine
//! (#260), the saved scenes, the
//! latency history (`device` row, the receivers' `flow.sources`), the last
//! record (`known`) and the record of use (`usage.target`).

use dcontroller_api as api;
use rusqlite::{OptionalExtension, Transaction, params};
use tracing::{info, warn};

use crate::history::Store;

/// What a move changed, for the log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moved {
    pub place: Option<String>,
    pub scenes: Vec<String>,
    /// Its own latency history went with it.
    pub receiver: bool,
    pub flows: usize,
    pub known: bool,
    pub uses: usize,
    /// Rows of its resend history (#219, as receiver or source).
    pub resend: usize,
    /// Its Map setting (#255), when it had one.
    pub show: Option<api::MapShow>,
    /// The machine it is joined to on the Map (#260), when it is.
    pub machine: Option<String>,
}

impl Moved {
    /// One line for the log and the step.
    pub fn text(&self) -> String {
        format!(
            "place {}; scenes {}; latency history as receiver {}; {} flow record(s); last record {}; {} view(s) in the record of use; {} resend row(s); machine {}; Map setting {}",
            self.place.as_deref().unwrap_or("none"),
            if self.scenes.is_empty() {
                "none".to_owned()
            } else {
                self.scenes.join(", ")
            },
            if self.receiver { "moved" } else { "none" },
            self.flows,
            if self.known {
                "dropped (the new name is written at the next listing)"
            } else {
                "none"
            },
            self.uses,
            self.resend,
            self.machine.as_deref().unwrap_or("none"),
            self.show.map_or("none", api::MapShow::words),
        )
    }
}

/// How many times `scene` names `device` (case aside): as a receiver, in a
/// row (its receiver or its source) and in an address.
pub fn scene_refs(scene: &api::Scene, device: &str) -> usize {
    let is = |n: &str| n.eq_ignore_ascii_case(device);
    scene.devices.iter().filter(|d| is(d)).count()
        + scene
            .rows
            .iter()
            .map(|r| {
                usize::from(is(&r.rx_device))
                    + usize::from(r.source.as_ref().is_some_and(|s| is(&s.device)))
            })
            .sum::<usize>()
        + scene.addresses.iter().filter(|a| is(&a.device)).count()
}

/// How many of `scene`'s rows name `device` (case aside), as their
/// receiver or their source: the count the operator sees in the plan.
pub fn scene_rows(scene: &api::Scene, device: &str) -> usize {
    let is = |n: &str| n.eq_ignore_ascii_case(device);
    scene
        .rows
        .iter()
        .filter(|r| is(&r.rx_device) || r.source.as_ref().is_some_and(|s| is(&s.device)))
        .count()
}

/// Renames every reference to `old` in `scene` to `new`; how many.
pub fn rename_in_scene(scene: &mut api::Scene, old: &str, new: &str) -> usize {
    let mut n = 0;
    let mut swap = |name: &mut String| {
        if name.eq_ignore_ascii_case(old) {
            new.clone_into(name);
            n += 1;
        }
    };
    scene.devices.iter_mut().for_each(&mut swap);
    for r in &mut scene.rows {
        swap(&mut r.rx_device);
        if let Some(s) = r.source.as_mut() {
            swap(&mut s.device);
        }
    }
    for a in &mut scene.addresses {
        swap(&mut a.device);
    }
    n
}

/// A flow's source devices with `old` renamed to `new` (once, case
/// aside); `None` when it does not name `old`.
pub fn renamed_sources(sources: &[String], old: &str, new: &str) -> Option<Vec<String>> {
    if !sources.iter().any(|s| s.eq_ignore_ascii_case(old)) {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for s in sources {
        let s = if s.eq_ignore_ascii_case(old) { new } else { s };
        if !out.iter().any(|o| o.eq_ignore_ascii_case(s)) {
            out.push(s.to_owned());
        }
    }
    Some(out)
}

/// A Map view's target (`device/<name>`, `link/<a>/<b>`, `bridge/<name>/…`,
/// as the record of use stores it) with `old` renamed to `new`; `None`
/// when it does not name `old` there.
pub fn renamed_target(target: &str, old: &str, new: &str) -> Option<String> {
    let mut parts: Vec<&str> = target.split('/').collect();
    let names = match parts.first() {
        Some(&"device") => 1..2,
        Some(&"link") => 1..3,
        Some(&"bridge") => 1..2,
        _ => return None,
    };
    let mut hit = false;
    for i in names {
        if parts.get(i).is_some_and(|p| p.eq_ignore_ascii_case(old)) {
            parts[i] = new;
            hit = true;
        }
    }
    hit.then(|| parts.join("/"))
}

fn sources_of(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_else(|e| {
        warn!(sources = %text, error = %e, "carry: flow sources not readable, left as they are");
        Vec::new()
    })
}

/// A flow row's key (device id, slot, since) and its source devices.
type FlowRow = (i64, i64, i64, Vec<String>);

fn e(err: rusqlite::Error) -> String {
    err.to_string()
}

impl Store {
    /// What the history keeps under `name` (case aside).
    pub fn history_keys(&self, name: &str) -> Result<api::HistoryKeys, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(e)?;
        let keys = api::HistoryKeys {
            receiver: device_id(&tx, name).map_err(e)?.is_some(),
            flows: flow_rows(&tx, name)
                .map_err(e)?
                .iter()
                .filter(|(.., s)| renamed_sources(s, name, name).is_some())
                .count(),
            known: tx
                .query_row("SELECT 1 FROM known WHERE name = ?1", params![name], |_| {
                    Ok(())
                })
                .optional()
                .map_err(e)?
                .is_some(),
            uses: use_rows(&tx, name)
                .map_err(e)?
                .iter()
                .filter(|(_, t)| renamed_target(t, name, name).is_some())
                .count(),
        };
        drop(tx);
        Ok(keys)
    }

    /// Moves everything kept under `old` to `new`, all or nothing. The
    /// latency history keeps its rows: a few seconds the recorder already
    /// wrote under the new name join them.
    pub fn carry_name(&self, old: &str, new: &str) -> Result<Moved, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(e)?;
        let moved = Moved {
            place: move_place(&tx, old, new).map_err(e)?,
            scenes: move_scenes(&tx, old, new)?,
            receiver: move_device(&tx, old, new).map_err(e)?,
            flows: move_flows(&tx, old, new).map_err(e)?,
            known: tx
                .execute("DELETE FROM known WHERE name = ?1", params![old])
                .map_err(e)?
                > 0,
            uses: move_uses(&tx, old, new).map_err(e)?,
            resend: crate::resend::store::move_names(&tx, old, new).map_err(e)?,
            show: crate::mapshow::move_name(&tx, old, new).map_err(e)?,
            machine: crate::machine::move_name(&tx, old, new).map_err(e)?,
        };
        crate::known::beside::forget(&tx, old).map_err(e)?;
        tx.commit().map_err(e)?;
        info!(%old, %new, moved = %moved.text(), "carry: the stored names moved");
        Ok(moved)
    }

    /// A device seen under a new name (#217, decided 9.12.2026): what is
    /// dcontroller's own follows it at once, all or nothing: the Map place,
    /// setting and join to a machine, the latency history (its `device` row, the receivers' `flow.sources`)
    /// and the record of use. Never the scenes (a scene is routing: they
    /// move with the confirmed re-route, [`Store::move_scene_names`]), and
    /// the old name's last record stays (the rename alarm and the re-route
    /// know the box by it).
    pub fn follow_name(&self, old: &str, new: &str) -> Result<Moved, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(e)?;
        let moved = Moved {
            place: move_place(&tx, old, new).map_err(e)?,
            receiver: move_device(&tx, old, new).map_err(e)?,
            flows: move_flows(&tx, old, new).map_err(e)?,
            uses: move_uses(&tx, old, new).map_err(e)?,
            resend: crate::resend::store::move_names(&tx, old, new).map_err(e)?,
            show: crate::mapshow::move_name(&tx, old, new).map_err(e)?,
            machine: crate::machine::move_name(&tx, old, new).map_err(e)?,
            ..Moved::default()
        };
        tx.commit().map_err(e)?;
        Ok(moved)
    }

    /// The saved scenes' rows (receivers, sources, addresses) naming `old`
    /// moved to `new`, after a confirmed re-route (#217); the scenes moved.
    pub fn move_scene_names(&self, old: &str, new: &str) -> Result<Vec<String>, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(e)?;
        let scenes = move_scenes(&tx, old, new)?;
        tx.commit().map_err(e)?;
        if !scenes.is_empty() {
            info!(%old, %new, ?scenes, "carry: the scenes moved to the new name");
        }
        Ok(scenes)
    }
}

fn device_id(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<Option<i64>> {
    tx.query_row(
        "SELECT id FROM device WHERE name = ?1 COLLATE NOCASE",
        params![name],
        |r| r.get(0),
    )
    .optional()
}

/// The flow rows whose sources may name `name` (LIKE is case-blind for
/// ASCII; a device name has no `%` or `_`): device, slot, since, sources.
fn flow_rows(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<Vec<FlowRow>> {
    let mut q = tx.prepare(
        "SELECT device, slot, since, sources FROM flow WHERE sources LIKE '%' || ?1 || '%'",
    )?;
    let rows = q.query_map(params![name], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            sources_of(&r.get::<_, String>(3)?),
        ))
    })?;
    rows.collect()
}

/// The Map views in the record of use that may name `name`.
fn use_rows(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut q = tx.prepare(
        "SELECT rowid, target FROM usage WHERE view = 'map' AND target LIKE '%' || ?1 || '%'",
    )?;
    let rows = q.query_map(params![name], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Moves the place kept under `old` to `new` (a place belongs to a name:
/// a device's, or a machine's, #260); a place left under `new` gives way.
/// Names compare case aside and keep one row: of two spellings of `old`
/// its exact one moves, the other goes. The place moved, if any.
pub(crate) fn move_place(
    tx: &Transaction<'_>,
    old: &str,
    new: &str,
) -> rusqlite::Result<Option<String>> {
    let row: Option<(String, i64)> = tx
        .query_row(
            "SELECT place, ord FROM place WHERE device = ?1 COLLATE NOCASE
             ORDER BY device = ?1 DESC LIMIT 1",
            params![old],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((place, ord)) = row else {
        return Ok(None);
    };
    // Every spelling of the old name, and a place left under the new one
    // (a device gone long ago): one row per name.
    for name in [old, new] {
        tx.execute(
            "DELETE FROM place WHERE device = ?1 COLLATE NOCASE",
            params![name],
        )?;
    }
    tx.execute(
        "INSERT INTO place (device, place, ord) VALUES (?1, ?2, ?3)",
        params![new, place, ord],
    )?;
    Ok(Some(place))
}

/// The place kept under `name` (case aside), inside a transaction.
pub(crate) fn place_in(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        "SELECT place FROM place WHERE device = ?1 COLLATE NOCASE
         ORDER BY device = ?1 DESC LIMIT 1",
        params![name],
        |r| r.get(0),
    )
    .optional()
}

fn move_scenes(tx: &Transaction<'_>, old: &str, new: &str) -> Result<Vec<String>, String> {
    let bodies: Vec<(String, String)> = {
        let mut q = tx.prepare("SELECT name, body FROM scene").map_err(e)?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?
    };
    let mut moved = Vec::new();
    for (name, body) in bodies {
        let mut scene = match serde_json::from_str::<api::Scene>(&body) {
            Ok(s) => s,
            Err(err) => {
                warn!(scene = %name, error = %err, "carry: a stored scene does not parse, left as it is");
                continue;
            }
        };
        if rename_in_scene(&mut scene, old, new) == 0 {
            continue;
        }
        let body = serde_json::to_string(&scene).map_err(|err| err.to_string())?;
        tx.execute(
            "UPDATE scene SET body = ?2 WHERE name = ?1",
            params![name, body],
        )
        .map_err(e)?;
        moved.push(name);
    }
    Ok(moved)
}

/// The device's own latency history: its `device` row takes the new name;
/// rows the recorder wrote under the new name meanwhile join the old id
/// (as schema step 3 merged names split by case).
fn move_device(tx: &Transaction<'_>, old: &str, new: &str) -> rusqlite::Result<bool> {
    let Some(keep) = device_id(tx, old)? else {
        return Ok(false);
    };
    if let Some(drop) = device_id(tx, new)?.filter(|d| *d != keep) {
        tx.execute(
            "INSERT INTO second (device, slot, t, peak, late)
             SELECT ?1, slot, t, peak, late FROM second WHERE device = ?2
             ON CONFLICT (device, t, slot) DO UPDATE SET peak = MAX(peak, excluded.peak),
                 late = late + excluded.late",
            params![keep, drop],
        )?;
        for tier in ["minute", "hour"] {
            tx.execute(
                &format!(
                    "INSERT INTO {tier} (device, slot, t, peak, sum, n, late)
                     SELECT ?1, slot, t, peak, sum, n, late FROM {tier} WHERE device = ?2
                     ON CONFLICT (device, t, slot) DO UPDATE SET peak = MAX(peak, excluded.peak),
                         sum = sum + excluded.sum, n = n + excluded.n, late = late + excluded.late"
                ),
                params![keep, drop],
            )?;
        }
        for table in ["flow", "bridge"] {
            tx.execute(
                &format!("UPDATE OR IGNORE {table} SET device = ?1 WHERE device = ?2"),
                params![keep, drop],
            )?;
        }
        for table in ["second", "minute", "hour", "flow", "bridge"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE device = ?1"),
                params![drop],
            )?;
        }
        tx.execute("DELETE FROM device WHERE id = ?1", params![drop])?;
        info!(%old, %new, keep, drop, "carry: latency history written under the new name joined the old");
    }
    tx.execute(
        "UPDATE device SET name = ?2 WHERE id = ?1",
        params![keep, new],
    )?;
    Ok(true)
}

fn move_flows(tx: &Transaction<'_>, old: &str, new: &str) -> rusqlite::Result<usize> {
    let mut n = 0;
    for (device, slot, since, sources) in flow_rows(tx, old)? {
        let Some(renamed) = renamed_sources(&sources, old, new) else {
            continue;
        };
        let json = serde_json::to_string(&renamed).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "UPDATE flow SET sources = ?4 WHERE device = ?1 AND slot = ?2 AND since = ?3",
            params![device, slot, since, json],
        )?;
        n += 1;
    }
    Ok(n)
}

fn move_uses(tx: &Transaction<'_>, old: &str, new: &str) -> rusqlite::Result<usize> {
    let mut n = 0;
    for (rowid, target) in use_rows(tx, old)? {
        if let Some(t) = renamed_target(&target, old, new) {
            tx.execute(
                "UPDATE usage SET target = ?2 WHERE rowid = ?1",
                params![rowid, t],
            )?;
            n += 1;
        }
    }
    Ok(n)
}
