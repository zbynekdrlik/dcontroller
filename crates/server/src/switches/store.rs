//! The switch ports' history in the history DB (#215, schema step 15):
//! every port's 10 s reads (bit rates, link speed, FCS errors, drops and
//! receive errors) for a day, rolled up like the latency history into
//! minutes for 30 days and hours for a year; where each device (a MAC)
//! was plugged and when, so its history follows it from port to port; and
//! the last name each MAC had. Ports are keyed by their switch's identity
//! and their name, never by an address.

use std::collections::BTreeMap;

use dcontroller_api::switch::{NetDevice, PortHistory, PortMac, Stint};
use rusqlite::{Connection, OptionalExtension, params};

use super::plugs::{Act, Open};
use super::topo::PortKey;
use crate::history::{KEEP_HOURS, KEEP_MINUTES, KEEP_SECONDS, Store};

/// Schema step 15, applied by `history::Store` with the other steps.
pub const SCHEMA: &str = "CREATE TABLE net_port (id INTEGER PRIMARY KEY, switch TEXT NOT NULL,
         name TEXT NOT NULL);
     CREATE UNIQUE INDEX net_port_name ON net_port (switch COLLATE NOCASE, name COLLATE NOCASE);
     CREATE TABLE port_sample (port INTEGER NOT NULL, t INTEGER NOT NULL, in_bps INTEGER NOT NULL,
         out_bps INTEGER NOT NULL, speed_mbit INTEGER NOT NULL, fcs INTEGER NOT NULL,
         drops INTEGER NOT NULL, errors INTEGER NOT NULL, PRIMARY KEY (port, t)) WITHOUT ROWID;
     CREATE INDEX port_sample_t ON port_sample (t);
     CREATE TABLE port_minute (port INTEGER NOT NULL, t INTEGER NOT NULL, in_max INTEGER NOT NULL,
         out_max INTEGER NOT NULL, top_max INTEGER NOT NULL, top_sum INTEGER NOT NULL,
         n INTEGER NOT NULL, speed_mbit INTEGER NOT NULL, fcs INTEGER NOT NULL,
         drops INTEGER NOT NULL, errors INTEGER NOT NULL, PRIMARY KEY (port, t)) WITHOUT ROWID;
     CREATE INDEX port_minute_t ON port_minute (t);
     CREATE TABLE port_hour (port INTEGER NOT NULL, t INTEGER NOT NULL, in_max INTEGER NOT NULL,
         out_max INTEGER NOT NULL, top_max INTEGER NOT NULL, top_sum INTEGER NOT NULL,
         n INTEGER NOT NULL, speed_mbit INTEGER NOT NULL, fcs INTEGER NOT NULL,
         drops INTEGER NOT NULL, errors INTEGER NOT NULL, PRIMARY KEY (port, t)) WITHOUT ROWID;
     CREATE INDEX port_hour_t ON port_hour (t);
     CREATE TABLE net_plug (mac TEXT NOT NULL, port INTEGER NOT NULL, first INTEGER NOT NULL,
         last INTEGER NOT NULL, PRIMARY KEY (mac, first)) WITHOUT ROWID;
     CREATE INDEX net_plug_last ON net_plug (last);
     CREATE TABLE net_name (mac TEXT PRIMARY KEY, name TEXT NOT NULL, dante TEXT NOT NULL,
         ip TEXT, vendor TEXT, at INTEGER NOT NULL) WITHOUT ROWID;";

/// One port's 10 s read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub switch: String,
    pub port: String,
    pub t: i64,
    pub in_bps: u64,
    pub out_bps: u64,
    pub speed_mbit: u32,
    pub fcs: u64,
    pub drops: u64,
    pub errors: u64,
}

/// A port's figures over a range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Figures {
    /// The busier way's mean and its busiest 10 s, bits per second.
    pub typical_bps: Option<u64>,
    pub peak_bps: Option<u64>,
    pub speed_mbit: Option<u32>,
    pub fcs: u64,
    pub drops: u64,
    pub errors: u64,
}

/// A stored resolution of the port history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Ten,
    Minute,
    Hour,
}

impl Tier {
    pub fn unit_s(self) -> i64 {
        match self {
            Tier::Ten => 10,
            Tier::Minute => 60,
            Tier::Hour => 3600,
        }
    }

    /// The rows of port `?1` at this resolution as `(t, in_max, out_max,
    /// top_max, top_sum, n, speed_mbit, fcs, drops, errors)`: the tier's
    /// own rows, then what the finer tiers hold past its last rolled-up
    /// row, aggregated on the fly.
    fn source(self) -> String {
        const TEN: &str = "SELECT t, in_bps AS in_max, out_bps AS out_max,
                 MAX(in_bps, out_bps) AS top_max, MAX(in_bps, out_bps) AS top_sum, 1 AS n,
                 speed_mbit, fcs, drops, errors FROM port_sample WHERE port = ?1";
        let minutes = format!(
            "SELECT t, in_max, out_max, top_max, top_sum, n, speed_mbit, fcs, drops, errors
             FROM port_minute WHERE port = ?1 UNION ALL
             SELECT t - t % 60, MAX(in_max), MAX(out_max), MAX(top_max), SUM(top_sum), SUM(n),
                 MAX(speed_mbit), SUM(fcs), SUM(drops), SUM(errors) FROM ({TEN})
             WHERE t >= (SELECT COALESCE(MAX(t) + 60, 0) FROM port_minute WHERE port = ?1)
             GROUP BY t - t % 60"
        );
        match self {
            Tier::Ten => TEN.to_owned(),
            Tier::Minute => minutes,
            Tier::Hour => format!(
                "SELECT t, in_max, out_max, top_max, top_sum, n, speed_mbit, fcs, drops, errors
                 FROM port_hour WHERE port = ?1 UNION ALL
                 SELECT t - t % 3600, MAX(in_max), MAX(out_max), MAX(top_max), SUM(top_sum),
                     SUM(n), MAX(speed_mbit), SUM(fcs), SUM(drops), SUM(errors) FROM ({minutes})
                 WHERE t >= (SELECT COALESCE(MAX(t) + 3600, 0) FROM port_hour WHERE port = ?1)
                 GROUP BY t - t % 3600"
            ),
        }
    }
}

/// The tier a chart of `span_s` reads, starting `age_s` ago, and its
/// bucket: 10 s up to 6 h, minutes up to 7 days, hours beyond, never a
/// tier that already dropped the start; at most
/// [`dcontroller_api::HISTORY_POINTS`] buckets of whole units.
pub fn plan(span_s: i64, age_s: i64) -> (Tier, i64) {
    let span = span_s.clamp(10, KEEP_HOURS * 2);
    let tier = if span <= 6 * 3600 && age_s <= KEEP_SECONDS {
        Tier::Ten
    } else if span <= 7 * 24 * 3600 && age_s <= KEEP_MINUTES {
        Tier::Minute
    } else {
        Tier::Hour
    };
    (
        tier,
        crate::tiers::step(span, tier.unit_s(), dcontroller_api::HISTORY_POINTS),
    )
}

/// The tier a range's figures are summed from: as few rows as keep them
/// exact enough (hours from two days on).
fn figure_tier(span_s: i64, age_s: i64) -> Tier {
    if span_s <= 6 * 3600 && age_s <= KEEP_SECONDS {
        Tier::Ten
    } else if span_s <= 2 * 24 * 3600 && age_s <= KEEP_MINUTES {
        Tier::Minute
    } else {
        Tier::Hour
    }
}

/// One stored row as the tiers give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub t: i64,
    pub in_max: u64,
    pub out_max: u64,
    pub speed_mbit: u32,
    pub fcs: u64,
    pub drops: u64,
    pub errors: u64,
}

/// `rows` (oldest first) into buckets of `step` from `from` to `to`, on
/// whole steps as the latency history's (the first bucket holds `from`).
pub fn bucket(rows: &[Row], from: i64, to: i64, step: i64) -> PortHistory {
    let step = step.max(1);
    let t = crate::tiers::buckets(from, to, step);
    let first = t.first().copied().unwrap_or(from);
    let n = t.len();
    let mut h = PortHistory {
        from,
        to,
        step_s: step,
        t,
        in_bps: vec![None; n],
        out_bps: vec![None; n],
        speed_mbit: vec![None; n],
        fcs: vec![0; n],
        drops: vec![0; n],
        errors: vec![0; n],
        ..PortHistory::default()
    };
    for r in rows {
        let Ok(i) = usize::try_from((r.t - first).div_euclid(step)) else {
            continue;
        };
        if i >= n {
            continue;
        }
        let up = |v: &mut Option<u64>, x: u64| *v = Some(v.map_or(x, |o| o.max(x)));
        up(&mut h.in_bps[i], r.in_max);
        up(&mut h.out_bps[i], r.out_max);
        h.speed_mbit[i] = Some(h.speed_mbit[i].map_or(r.speed_mbit, |o| o.max(r.speed_mbit)));
        h.fcs[i] += r.fcs;
        h.drops[i] += r.drops;
        h.errors[i] += r.errors;
    }
    h
}

fn u(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// The id of port `name` of `switch` (case aside), made when new.
fn port_id(db: &Connection, switch: &str, name: &str) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO net_port (switch, name) SELECT ?1, ?2
         WHERE NOT EXISTS (SELECT 1 FROM net_port WHERE switch = ?1 COLLATE NOCASE
             AND name = ?2 COLLATE NOCASE)",
        params![switch, name],
    )?;
    db.query_row(
        "SELECT id FROM net_port WHERE switch = ?1 COLLATE NOCASE AND name = ?2 COLLATE NOCASE",
        params![switch, name],
        |r| r.get(0),
    )
}

/// The id of a port already stored.
fn known_port(db: &Connection, switch: &str, name: &str) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT id FROM net_port WHERE switch = ?1 COLLATE NOCASE AND name = ?2 COLLATE NOCASE",
        params![switch, name],
        |r| r.get(0),
    )
    .optional()
}

fn sum_rows(
    db: &Connection,
    port: i64,
    tier: Tier,
    from: i64,
    to: i64,
) -> rusqlite::Result<Figures> {
    db.query_row(
        &format!(
            "SELECT MAX(top_max), SUM(top_sum), SUM(n), MAX(speed_mbit), COALESCE(SUM(fcs), 0),
                 COALESCE(SUM(drops), 0), COALESCE(SUM(errors), 0)
             FROM ({}) WHERE t >= ?2 AND t <= ?3",
            tier.source()
        ),
        params![port, from, to],
        |r| {
            let n: Option<i64> = r.get(2)?;
            let sum: Option<i64> = r.get(1)?;
            Ok(Figures {
                peak_bps: r.get::<_, Option<i64>>(0)?.map(u),
                typical_bps: match (sum, n) {
                    (Some(s), Some(n)) if n > 0 => Some(u(s / n)),
                    _ => None,
                },
                speed_mbit: r
                    .get::<_, Option<i64>>(3)?
                    .and_then(|s| u32::try_from(s).ok()),
                fcs: u(r.get(4)?),
                drops: u(r.get(5)?),
                errors: u(r.get(6)?),
            })
        },
    )
}

impl Store {
    /// Stores one round of reads, in one transaction.
    pub fn add_port_samples(&self, samples: &[Sample]) -> Result<(), String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for s in samples {
            let id = port_id(&tx, &s.switch, &s.port).map_err(|e| format!("port id: {e}"))?;
            tx.execute(
                "INSERT OR REPLACE INTO port_sample (port, t, in_bps, out_bps, speed_mbit, fcs, drops, errors)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, s.t, i(s.in_bps), i(s.out_bps), s.speed_mbit, i(s.fcs), i(s.drops), i(s.errors)],
            )
            .map_err(|e| format!("port sample: {e}"))?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Rolls the ports' completed 10 s reads into minutes and minutes into
    /// hours (the last `window` seconds again), then drops what is past
    /// each tier's keep: as `Store::rollup` does for the latency.
    pub fn roll_ports(&self, now: i64, window: i64) -> Result<(), String> {
        self.roll_ports_at(now, window, now)
    }

    fn roll_ports_at(&self, at: i64, window: i64, now: i64) -> Result<(), String> {
        let minutes = crate::tiers::minute_span(at, window, now, KEEP_SECONDS);
        let hours = crate::tiers::hour_span(at, window, now, KEEP_MINUTES);
        let db = self.conn();
        db.execute(
            "INSERT OR REPLACE INTO port_minute (port, t, in_max, out_max, top_max, top_sum, n,
                 speed_mbit, fcs, drops, errors)
             SELECT port, t - t % 60, MAX(in_bps), MAX(out_bps), MAX(MAX(in_bps, out_bps)),
                 SUM(MAX(in_bps, out_bps)), COUNT(*), MAX(speed_mbit), SUM(fcs), SUM(drops),
                 SUM(errors) FROM port_sample WHERE t >= ?1 AND t < ?2 GROUP BY port, t - t % 60",
            // Whole minutes only: a part would replace a complete row.
            params![minutes.0, minutes.1],
        )
        .map_err(|e| format!("roll port reads: {e}"))?;
        db.execute(
            "INSERT OR REPLACE INTO port_hour (port, t, in_max, out_max, top_max, top_sum, n,
                 speed_mbit, fcs, drops, errors)
             SELECT port, t - t % 3600, MAX(in_max), MAX(out_max), MAX(top_max), SUM(top_sum),
                 SUM(n), MAX(speed_mbit), SUM(fcs), SUM(drops), SUM(errors) FROM port_minute
             WHERE t >= ?1 AND t < ?2 GROUP BY port, t - t % 3600",
            params![hours.0, hours.1],
        )
        .map_err(|e| format!("roll port minutes: {e}"))?;
        for (table, column, keep) in [
            ("port_sample", "t", KEEP_SECONDS),
            ("port_minute", "t", KEEP_MINUTES),
            ("port_hour", "t", KEEP_HOURS),
            ("net_plug", "last", KEEP_HOURS),
        ] {
            db.execute(
                &format!("DELETE FROM {table} WHERE {column} < ?1"),
                [now - keep],
            )
            .map_err(|e| format!("prune {table}: {e}"))?;
        }
        // A MAC's name goes with its last stretch (a name that never
        // changes is never written again).
        db.execute(
            "DELETE FROM net_name WHERE mac NOT IN (SELECT mac FROM net_plug)",
            [],
        )
        .map_err(|e| format!("prune net_name: {e}"))?;
        Ok(())
    }

    /// Rolls up whatever was left unrolled before a restart, an hour at a
    /// time, then as [`Store::roll_ports`].
    pub fn catch_up_ports(&self, now: i64) -> Result<(), String> {
        let since: Option<i64> = self
            .conn()
            .query_row(
                "SELECT MIN(f) FROM (
                     SELECT MAX(s.first, COALESCE(m.last + 60, s.first)) AS f
                     FROM (SELECT port, MIN(t) AS first FROM port_sample GROUP BY port) s
                     LEFT JOIN (SELECT port, MAX(t) AS last FROM port_minute GROUP BY port) m
                         ON m.port = s.port
                     UNION ALL
                     SELECT MAX(m.first, COALESCE(h.last + 3600, m.first))
                     FROM (SELECT port, MIN(t) AS first FROM port_minute GROUP BY port) m
                     LEFT JOIN (SELECT port, MAX(t) AS last FROM port_hour GROUP BY port) h
                         ON h.port = m.port)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if let Some(since) = since.map(|t| t.max(now - KEEP_MINUTES)) {
            for at in crate::tiers::catch_up_steps(since, now) {
                self.roll_ports_at(at, crate::tiers::CATCH_UP_WINDOW, now)?;
            }
        }
        self.roll_ports(now, 600)
    }

    /// Each port's figures over `from..=now`, `None` for a port never stored.
    pub fn port_figures(
        &self,
        ports: &[PortKey],
        from: i64,
        now: i64,
    ) -> Result<BTreeMap<PortKey, Figures>, String> {
        let tier = figure_tier(now - from, now - from);
        let db = self.read_conn();
        let mut out = BTreeMap::new();
        for key in ports {
            if let Some(id) = known_port(&db, &key.0, &key.1).map_err(|e| e.to_string())? {
                out.insert(
                    key.clone(),
                    sum_rows(&db, id, tier, from, now).map_err(|e| e.to_string())?,
                );
            }
        }
        Ok(out)
    }

    /// One port's history from `from` to `to`, bucketed for its chart, with
    /// its peaks over the range and the last 7 days.
    pub fn port_history(
        &self,
        switch: &str,
        port: &str,
        from: i64,
        to: i64,
        now: i64,
    ) -> Result<PortHistory, String> {
        let (from, to) = clamp(from, to, now);
        let (tier, step) = plan(to - from, now - from);
        // The chart and its tiles from its first bucket's start, which
        // holds `from`.
        let first = from - from.rem_euclid(step);
        let db = self.read_conn();
        let Some(id) = known_port(&db, switch, port).map_err(|e| e.to_string())? else {
            return Ok(PortHistory {
                switch: switch.to_owned(),
                port: port.to_owned(),
                ..bucket(&[], from, to, step)
            });
        };
        let mut q = db
            .prepare(&format!(
                "SELECT t, in_max, out_max, speed_mbit, fcs, drops, errors FROM ({})
                 WHERE t >= ?2 AND t <= ?3 ORDER BY t",
                tier.source()
            ))
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![id, first, to], |r| {
                Ok(Row {
                    t: r.get(0)?,
                    in_max: u(r.get(1)?),
                    out_max: u(r.get(2)?),
                    speed_mbit: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                    fcs: u(r.get(4)?),
                    drops: u(r.get(5)?),
                    errors: u(r.get(6)?),
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<Row>>>()
            .map_err(|e| e.to_string())?;
        let range = sum_rows(&db, id, figure_tier(to - first, now - first), first, to)
            .map_err(|e| e.to_string())?;
        let week =
            sum_rows(&db, id, Tier::Hour, now - 7 * 24 * 3600, now).map_err(|e| e.to_string())?;
        Ok(PortHistory {
            switch: switch.to_owned(),
            port: port.to_owned(),
            peak_bps: range.peak_bps,
            peak_7d_bps: week.peak_bps,
            ..bucket(&rows, from, to, step)
        })
    }

    /// A switch renamed from `old` to `new` at `now`: its ports' rows go on
    /// under the new name. When the new name has ports already (an earlier
    /// switch had it), the old rows stay (their stretches read their own
    /// reads) and each device on it now (seen within a stretch's gap)
    /// starts a stretch on the new name's port.
    pub fn rename_switch(&self, old: &str, new: &str, now: i64) -> Result<Renamed, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let n = tx
            .execute(
                "UPDATE net_port SET switch = ?2 WHERE switch = ?1 COLLATE NOCASE
                 AND NOT EXISTS (SELECT 1 FROM net_port WHERE switch = ?2 COLLATE NOCASE)",
                params![old, new],
            )
            .map_err(|e| format!("rename switch: {e}"))?;
        let done = if n > 0 {
            Renamed::Ports
        } else {
            let ports: Vec<(i64, String)> = {
                let mut q = tx
                    .prepare("SELECT id, name FROM net_port WHERE switch = ?1 COLLATE NOCASE")
                    .map_err(|e| e.to_string())?;
                q.query_map([old], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(|e| e.to_string())?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(|e| e.to_string())?
            };
            if ports.is_empty() {
                Renamed::Nothing
            } else {
                let mut started = 0;
                for (id, name) in ports {
                    let to = port_id(&tx, new, &name).map_err(|e| format!("port id: {e}"))?;
                    started += tx
                        .execute(
                            // REPLACE: a row of this very second (a round's
                            // Start) has no reads of its own yet.
                            "INSERT OR REPLACE INTO net_plug (mac, port, first, last)
                             SELECT p.mac, ?2, ?3, ?3 FROM net_plug p WHERE p.port = ?1
                                 AND p.last >= ?3 - ?4
                                 AND p.first = (SELECT MAX(first) FROM net_plug WHERE mac = p.mac)",
                            params![id, to, now, super::plugs::GAP_S],
                        )
                        .map_err(|e| format!("rename switch plugs: {e}"))?;
                }
                Renamed::Stretches(started)
            }
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(done)
    }

    /// Every device's latest stretch, to carry on from after a restart.
    pub fn open_plugs(&self) -> Result<BTreeMap<String, Open>, String> {
        let db = self.conn();
        let mut q = db
            .prepare(
                "SELECT p.mac, n.switch, n.name, p.first, p.last FROM net_plug p
                 JOIN net_port n ON n.id = p.port
                 WHERE p.first = (SELECT MAX(first) FROM net_plug WHERE mac = p.mac)",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    Open {
                        at: (r.get(1)?, r.get(2)?),
                        first: r.get(3)?,
                        last: r.get(4)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()
            .map_err(|e| e.to_string())
    }

    /// Takes a round's stretches (from `plugs::Plugs::take`) and the names
    /// that changed, in one transaction.
    pub fn take_plugs(&self, now: i64, acts: &[Act], names: &[PortMac]) -> Result<(), String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for a in acts {
            match a {
                Act::Extend { mac, first } => {
                    tx.execute(
                        "UPDATE net_plug SET last = ?3 WHERE mac = ?1 AND first = ?2",
                        params![mac, first, now],
                    )
                    .map_err(|e| format!("plug: {e}"))?;
                }
                Act::Start { mac, at } | Act::Move { mac, to: at, .. } => {
                    let id = port_id(&tx, &at.0, &at.1).map_err(|e| format!("port id: {e}"))?;
                    tx.execute(
                        "INSERT OR REPLACE INTO net_plug (mac, port, first, last) VALUES (?1, ?2, ?3, ?3)",
                        params![mac, id, now],
                    )
                    .map_err(|e| format!("plug: {e}"))?;
                }
            }
        }
        for n in names {
            tx.execute(
                "INSERT OR REPLACE INTO net_name (mac, name, dante, ip, vendor, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![n.mac, n.name, n.dante.join("\n"), n.ip, n.vendor, now],
            )
            .map_err(|e| format!("name: {e}"))?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Every device plugged in within `from..=now`: its stretches over the
    /// year (the newest first, at most [`STINTS`]) each with its port's peak
    /// and FCS while it was there, and its peak and counts over the range.
    /// `seen` is how recent a stretch's end must be for it to count as now.
    /// The store is taken per query, never for the whole list (the latency
    /// recorder writes to it every second), and a closed stretch's figures,
    /// which no longer change, come from `cache` once read.
    pub fn net_devices(
        &self,
        from: i64,
        now: i64,
        seen: i64,
        cache: &StintCache,
    ) -> Result<Vec<NetDevice>, String> {
        let rows = {
            let db = self.read_conn();
            let mut q = db
                .prepare(
                    "SELECT p.mac, p.port, n.switch, n.name, p.first, p.last FROM net_plug p
                     JOIN net_port n ON n.id = p.port
                     WHERE p.mac IN (SELECT mac FROM net_plug WHERE last >= ?1)
                     ORDER BY p.mac, p.first DESC",
                )
                .map_err(|e| e.to_string())?;
            q.query_map([from], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?
        };
        let figures = |port: i64, tier: Tier, a: i64, b: i64| {
            sum_rows(&self.read_conn(), port, tier, a, b).map_err(|e| e.to_string())
        };
        let mut kept = cache.lock().unwrap_or_else(|e| e.into_inner());
        let used = now;
        let mut out: Vec<NetDevice> = Vec::new();
        let range_tier = figure_tier(now - from, now - from);
        for (mac, port, switch, name, first, last) in rows {
            if out.last().is_none_or(|d| d.mac != mac) {
                let named = named(&self.read_conn(), &mac).map_err(|e| e.to_string())?;
                out.push(NetDevice {
                    mac: mac.clone(),
                    name: named.name,
                    dante: named.dante,
                    ip: named.ip,
                    vendor: named.vendor,
                    ..NetDevice::default()
                });
            }
            let d = out.last_mut().expect("pushed above");
            if d.stints.len() >= STINTS {
                continue;
            }
            // A stretch's own figures over its whole time (the reads up to
            // one round after its last sighting belong to it).
            let end = (last + super::TABLES_EVERY_S).min(now);
            let closed = now - last > seen;
            let key = (mac.clone(), first, last);
            let own = match kept.get_mut(&key) {
                Some((f, at)) if closed => {
                    *at = used;
                    *f
                }
                _ => {
                    let f = figures(port, figure_tier(end - first, now - first), first, end)?;
                    if closed {
                        kept.insert(key, (f, used));
                    }
                    f
                }
            };
            let is_now = d.stints.is_empty() && !closed;
            if is_now {
                d.now = Some(dcontroller_api::switch::Plug {
                    switch: switch.clone(),
                    port: name.clone(),
                    speed_mbit: own.speed_mbit.unwrap_or(0),
                });
            }
            if end >= from {
                // A closed stretch wholly in the range counts whole.
                let r = if closed && first >= from {
                    own
                } else {
                    figures(port, range_tier, first.max(from), end)?
                };
                if r.peak_bps > d.peak_bps {
                    d.peak_bps = r.peak_bps;
                    d.peak_speed_mbit = r.speed_mbit;
                }
                d.fcs += r.fcs;
                d.drops += r.drops;
            }
            d.stints.push(Stint {
                switch,
                port: name,
                from: first,
                last,
                now: is_now,
                speed_mbit: own.speed_mbit,
                peak_bps: own.peak_bps,
                fcs: own.fcs,
            });
        }
        // What no list asked for a while goes (two viewers on two ranges
        // keep each other's).
        kept.retain(|_, (_, at)| used - *at < CACHE_KEEP_S);
        Ok(out)
    }
}

/// The figures of closed stretches, by (MAC, first, last), and when a list
/// last used them (unix seconds): they never change once a device left
/// the port.
pub type StintCache =
    std::sync::Mutex<std::collections::HashMap<(String, i64, i64), (Figures, i64)>>;

/// A kept stretch no list used this long (seconds) goes.
pub const CACHE_KEEP_S: i64 = 600;

/// What a switch's rename did to the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renamed {
    /// Its ports' rows go on under the new name.
    Ports,
    /// The new name had ports: this many devices start a stretch on them.
    Stretches(usize),
    /// It had no ports stored (never answered, left out).
    Nothing,
}

/// The most stretches a device lists.
pub const STINTS: usize = 20;

/// A MAC's stored name, or the MAC itself.
fn named(db: &Connection, mac: &str) -> rusqlite::Result<PortMac> {
    Ok(db
        .query_row(
            "SELECT name, dante, ip, vendor FROM net_name WHERE mac = ?1",
            [mac],
            |r| {
                let dante: String = r.get(1)?;
                Ok(PortMac {
                    mac: mac.to_owned(),
                    name: r.get(0)?,
                    dante: dante
                        .lines()
                        .map(str::to_owned)
                        .filter(|d| !d.is_empty())
                        .collect(),
                    ip: r.get(2)?,
                    vendor: r.get(3)?,
                })
            },
        )
        .optional()?
        .unwrap_or_else(|| PortMac {
            mac: mac.to_owned(),
            name: mac.to_owned(),
            ..PortMac::default()
        }))
}

/// A range asked for, kept inside what is stored: at least a minute, at
/// most the year, never past now.
pub fn clamp(from: i64, to: i64, now: i64) -> (i64, i64) {
    let to = to.min(now).max(now.saturating_sub(KEEP_HOURS) + 60);
    let from = from.clamp(to.saturating_sub(KEEP_HOURS), to - 60);
    (from, to)
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
