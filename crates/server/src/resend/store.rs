//! The resend counts in the history DB (#219, schema step 16): what each
//! read of a receiver's resend state added on each line (receiver ←
//! source device), kept like the latency history: the reads for a day,
//! rolled up into minutes for 30 days and hours for a year. A read that
//! added nothing is no row. Lines are keyed by the two names (case aside),
//! so a rename moves them (`carry/store.rs`).

use dcontroller_api::History;
use dcontroller_api::resend::{ResendSeries, WINDOWS};
use rusqlite::{Connection, Transaction, params};

use super::Counts;
use crate::history::{KEEP_HOURS, KEEP_MINUTES, KEEP_SECONDS, Store};

/// Schema step 16, applied by `history::Store` with the other steps.
pub const SCHEMA: &str = "CREATE TABLE resend_sample (rx TEXT NOT NULL COLLATE NOCASE,
         tx TEXT NOT NULL COLLATE NOCASE, t INTEGER NOT NULL, asked INTEGER NOT NULL,
         lost INTEGER NOT NULL, recovered INTEGER NOT NULL, missing INTEGER NOT NULL,
         duplicated INTEGER NOT NULL, too_late INTEGER NOT NULL,
         PRIMARY KEY (rx, tx, t)) WITHOUT ROWID;
     CREATE INDEX resend_sample_t ON resend_sample (t);
     CREATE TABLE resend_minute (rx TEXT NOT NULL COLLATE NOCASE,
         tx TEXT NOT NULL COLLATE NOCASE, t INTEGER NOT NULL, asked INTEGER NOT NULL,
         lost INTEGER NOT NULL, recovered INTEGER NOT NULL, missing INTEGER NOT NULL,
         duplicated INTEGER NOT NULL, too_late INTEGER NOT NULL,
         PRIMARY KEY (rx, tx, t)) WITHOUT ROWID;
     CREATE INDEX resend_minute_t ON resend_minute (t);
     CREATE TABLE resend_hour (rx TEXT NOT NULL COLLATE NOCASE,
         tx TEXT NOT NULL COLLATE NOCASE, t INTEGER NOT NULL, asked INTEGER NOT NULL,
         lost INTEGER NOT NULL, recovered INTEGER NOT NULL, missing INTEGER NOT NULL,
         duplicated INTEGER NOT NULL, too_late INTEGER NOT NULL,
         PRIMARY KEY (rx, tx, t)) WITHOUT ROWID;
     CREATE INDEX resend_hour_t ON resend_hour (t);";

/// Schema step 17 (dstack v0.6.278, #219): what the late originals filled
/// per read ([`Counts::filled`], signed), 0 in the rows before it.
pub const SCHEMA_FILLED: &str =
    "ALTER TABLE resend_sample ADD COLUMN filled INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE resend_minute ADD COLUMN filled INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE resend_hour ADD COLUMN filled INTEGER NOT NULL DEFAULT 0;";

/// The tables, finest first.
const TABLES: [&str; 3] = ["resend_sample", "resend_minute", "resend_hour"];

/// The counted columns, in [`Counts`]' order.
const COLUMNS: &str = "asked, lost, recovered, missing, duplicated, too_late, filled";

/// A row already there at the same key adds the new one's counts.
const ADD_UP: &str = "ON CONFLICT (rx, tx, t) DO UPDATE SET asked = asked + excluded.asked,
     lost = lost + excluded.lost, recovered = recovered + excluded.recovered,
     missing = missing + excluded.missing,
     duplicated = duplicated + excluded.duplicated,
     too_late = too_late + excluded.too_late, filled = filled + excluded.filled";

/// One line's counts over the Map's windows ([`WINDOWS`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Window {
    /// The receiver and the source device.
    pub rx: String,
    pub tx: String,
    pub recovered: [u64; 4],
    pub missing: [u64; 4],
    /// What the late originals filled (the sum clamped at 0).
    pub filled: [u64; 4],
}

/// Every line with counts in the last 6 hours.
pub type Windows = Vec<Window>;

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn u(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// The rows of receiver `?1` at a stored resolution `unit_s` (1: the
/// reads, 60, 3600) as `(tx, t, recovered, missing, filled)`: the tier's
/// own rows, then what the finer tiers hold past its last rolled-up row.
fn source(unit_s: i64) -> String {
    const READS: &str = "SELECT tx, t, recovered, missing, filled FROM resend_sample WHERE rx = ?1";
    let minutes = format!(
        "SELECT tx, t, recovered, missing, filled FROM resend_minute WHERE rx = ?1 UNION ALL
         SELECT tx, t - t % 60, SUM(recovered), SUM(missing), SUM(filled) FROM ({READS})
         WHERE t >= (SELECT COALESCE(MAX(t) + 60, 0) FROM resend_minute WHERE rx = ?1)
         GROUP BY tx, t - t % 60"
    );
    match unit_s {
        1 => READS.to_owned(),
        60 => minutes,
        _ => format!(
            "SELECT tx, t, recovered, missing, filled FROM resend_hour WHERE rx = ?1 UNION ALL
             SELECT tx, t - t % 3600, SUM(recovered), SUM(missing), SUM(filled) FROM ({minutes})
             WHERE t >= (SELECT COALESCE(MAX(t) + 3600, 0) FROM resend_hour WHERE rx = ?1)
             GROUP BY tx, t - t % 3600"
        ),
    }
}

/// Every resend row of `old` (as receiver and as source) under `new`, in
/// every tier; rows already under `new` at the same time add up. How many
/// rows moved (#217, #219: the line's history follows a rename).
pub fn move_names(tx: &Transaction<'_>, old: &str, new: &str) -> rusqlite::Result<usize> {
    let mut n = 0;
    for table in TABLES {
        if old.eq_ignore_ascii_case(new) {
            // The same key: only the spelling changes.
            for col in ["rx", "tx"] {
                n += tx.execute(
                    &format!("UPDATE {table} SET {col} = ?2 WHERE {col} = ?1"),
                    params![old, new],
                )?;
            }
            continue;
        }
        for (col, other) in [("rx", "tx"), ("tx", "rx")] {
            n += tx.execute(
                &format!(
                    "INSERT INTO {table} ({col}, {other}, t, {COLUMNS})
                     SELECT ?2, {other}, t, {COLUMNS} FROM {table} WHERE {col} = ?1 AND true
                     {ADD_UP}"
                ),
                params![old, new],
            )?;
            tx.execute(
                &format!("DELETE FROM {table} WHERE {col} = ?1"),
                params![old],
            )?;
        }
    }
    Ok(n)
}

impl Store {
    /// Stores what one read of receiver `rx` at `t` added, per source; a
    /// second read in the same second adds to it.
    pub fn add_resend(&self, t: i64, rx: &str, rows: &[(String, Counts)]) -> Result<(), String> {
        let mut db = self.conn();
        let txn = db.transaction().map_err(|e| e.to_string())?;
        for (source, c) in rows.iter().filter(|(_, c)| c.any()) {
            txn.execute(
                &format!(
                    "INSERT INTO resend_sample (rx, tx, t, {COLUMNS})
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) {ADD_UP}"
                ),
                params![
                    rx,
                    source,
                    t,
                    i(c.asked),
                    i(c.lost),
                    i(c.recovered),
                    i(c.missing),
                    i(c.duplicated),
                    i(c.too_late),
                    c.filled
                ],
            )
            .map_err(|e| format!("resend row: {e}"))?;
        }
        txn.commit().map_err(|e| e.to_string())
    }

    /// Rolls the completed reads into minutes and minutes into hours (the
    /// last `window` seconds again), then drops what is past each tier's
    /// keep: as the latency history's rollup.
    pub fn roll_resend(&self, now: i64, window: i64) -> Result<(), String> {
        self.roll_resend_at(now, window, now)
    }

    fn roll_resend_at(&self, at: i64, window: i64, now: i64) -> Result<(), String> {
        let minutes = crate::tiers::minute_span(at, window, now, KEEP_SECONDS);
        let hours = crate::tiers::hour_span(at, window, now, KEEP_MINUTES);
        let db = self.conn();
        let sums = "SUM(asked), SUM(lost), SUM(recovered), SUM(missing), SUM(duplicated),
            SUM(too_late), SUM(filled)";
        for (into, from, unit, (a, b)) in [
            ("resend_minute", "resend_sample", 60, minutes),
            ("resend_hour", "resend_minute", 3600, hours),
        ] {
            // Whole units only: a part would replace a complete row.
            db.execute(
                &format!(
                    "INSERT OR REPLACE INTO {into} (rx, tx, t, {COLUMNS})
                     SELECT rx, tx, t - t % {unit}, {sums} FROM {from}
                     WHERE t >= ?1 AND t < ?2 GROUP BY rx, tx, t - t % {unit}"
                ),
                params![a, b],
            )
            .map_err(|e| format!("roll {from}: {e}"))?;
        }
        for (table, keep) in TABLES.iter().zip([KEEP_SECONDS, KEEP_MINUTES, KEEP_HOURS]) {
            db.execute(&format!("DELETE FROM {table} WHERE t < ?1"), [now - keep])
                .map_err(|e| format!("prune {table}: {e}"))?;
        }
        Ok(())
    }

    /// Rolls up whatever was left unrolled before a restart, an hour at a
    /// time, then as [`Store::roll_resend`].
    pub fn catch_up_resend(&self, now: i64) -> Result<(), String> {
        let since: Option<i64> = self
            .conn()
            .query_row(
                "SELECT MIN(f) FROM (
                     SELECT MAX(s.first, COALESCE(m.last + 60, s.first)) AS f
                     FROM (SELECT rx, tx, MIN(t) AS first FROM resend_sample GROUP BY rx, tx) s
                     LEFT JOIN (SELECT rx, tx, MAX(t) AS last FROM resend_minute GROUP BY rx, tx) m
                         ON m.rx = s.rx AND m.tx = s.tx
                     UNION ALL
                     SELECT MAX(m.first, COALESCE(h.last + 3600, m.first))
                     FROM (SELECT rx, tx, MIN(t) AS first FROM resend_minute GROUP BY rx, tx) m
                     LEFT JOIN (SELECT rx, tx, MAX(t) AS last FROM resend_hour GROUP BY rx, tx) h
                         ON h.rx = m.rx AND h.tx = m.tx)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if let Some(since) = since.map(|t| t.max(now - KEEP_MINUTES)) {
            for at in crate::tiers::catch_up_steps(since, now) {
                self.roll_resend_at(at, crate::tiers::CATCH_UP_WINDOW, now)?;
            }
        }
        self.roll_resend(now, 600)
    }

    /// Every line with counts in the last 6 hours, with its recovered and
    /// still missing per window ending at `now` (the reads: the longest
    /// window is well inside their day).
    pub fn resend_windows(&self, now: i64) -> Result<Windows, String> {
        let db = self.read_conn();
        windows_in(&db, now).map_err(|e| e.to_string())
    }

    /// `h`'s resend series (#219): per source device into its receiver,
    /// recovered, still missing and what the late originals filled per
    /// bucket of `h.t` (`h.step_s`, from the tier `h.tier_s` names); only
    /// sources with counts.
    pub fn resend_series(&self, h: &mut History) -> Result<(), String> {
        let (Some(&first), Some(&last)) = (h.t.first(), h.t.last()) else {
            return Ok(());
        };
        let step = h.step_s.max(1);
        let n = h.t.len();
        let db = self.read_conn();
        let mut q = db
            .prepare(&format!(
                "SELECT tx, t, recovered, missing, filled FROM ({}) WHERE t >= ?2 AND t < ?3 ORDER BY t",
                source(h.tier_s)
            ))
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![h.device, first, last + step], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    u(r.get(2)?),
                    u(r.get(3)?),
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out: Vec<ResendSeries> = Vec::new();
        for row in rows {
            let (source, t, recovered, missing, filled) = row.map_err(|e| e.to_string())?;
            let Ok(k) = usize::try_from((t - first).div_euclid(step)) else {
                continue;
            };
            if k >= n || (recovered + missing == 0 && filled == 0) {
                continue;
            }
            let s = match out
                .iter()
                .position(|s| s.source.eq_ignore_ascii_case(&source))
            {
                Some(p) => &mut out[p],
                None => {
                    out.push(ResendSeries {
                        source,
                        recovered: vec![0; n],
                        missing: vec![0; n],
                        filled_late: vec![0; n],
                    });
                    out.last_mut().expect("pushed above")
                }
            };
            s.recovered[k] += recovered;
            s.missing[k] += missing;
            s.filled_late[k] += filled;
        }
        out.sort_by_key(|s| s.source.to_ascii_lowercase());
        h.resend = out;
        Ok(())
    }
}

fn windows_in(db: &Connection, now: i64) -> rusqlite::Result<Windows> {
    let sum = |col: &str, w: i64| format!("SUM(CASE WHEN t > {} THEN {col} ELSE 0 END)", now - w);
    let cols: Vec<String> = ["recovered", "missing", "filled"]
        .iter()
        .flat_map(|c| WINDOWS.iter().map(move |&w| sum(c, w)))
        .collect();
    // `MAX(t)`: the names as the newest row spells them (SQLite takes the
    // bare columns from that row).
    let mut q = db.prepare(&format!(
        "SELECT rx, tx, MAX(t), {} FROM resend_sample WHERE t > ?1 AND t <= ?2 GROUP BY rx, tx
         ORDER BY rx, tx",
        cols.join(", ")
    ))?;
    let rows = q.query_map(params![now - WINDOWS[3], now], |r| {
        let mut w = Window {
            rx: r.get(0)?,
            tx: r.get(1)?,
            ..Window::default()
        };
        for k in 0..4 {
            w.recovered[k] = u(r.get(3 + k)?);
            w.missing[k] = u(r.get(7 + k)?);
            // A signed sum: clamped at 0 (`u`).
            w.filled[k] = u(r.get(11 + k)?);
        }
        Ok(w)
    })?;
    rows.collect()
}
