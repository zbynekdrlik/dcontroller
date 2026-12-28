//! The latency history: every receiver's per-second peak lateness and late
//! packets per RX flow, kept in SQLite in three tiers (seconds for a day,
//! minutes for a month, hours for a year) and read back bucketed for any
//! range (`GET /api/history/{device}`). The recorder (`recorder.rs`) fills
//! it; nothing here talks to a device.

use std::path::Path;
use std::sync::Mutex;

use dcontroller_api as api;
use rusqlite::{Connection, OptionalExtension, params};
use tracing::{info, warn};

/// How long each tier is kept, seconds.
pub const KEEP_SECONDS: i64 = 24 * 3600;
pub const KEEP_MINUTES: i64 = 30 * 24 * 3600;
pub const KEEP_HOURS: i64 = 365 * 24 * 3600;

/// The schema, one step per version (`PRAGMA user_version`). A step that
/// shipped is never edited: a change is a new step.
const MIGRATIONS: &[&str] = &[
    // 1: the first schema.
    "CREATE TABLE device (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
     CREATE TABLE second (device INTEGER NOT NULL, slot INTEGER NOT NULL, t INTEGER NOT NULL,
         peak INTEGER NOT NULL, late INTEGER NOT NULL, PRIMARY KEY (device, t, slot)) WITHOUT ROWID;
     CREATE TABLE minute (device INTEGER NOT NULL, slot INTEGER NOT NULL, t INTEGER NOT NULL,
         peak INTEGER NOT NULL, sum INTEGER NOT NULL, n INTEGER NOT NULL, late INTEGER NOT NULL,
         PRIMARY KEY (device, t, slot)) WITHOUT ROWID;
     CREATE TABLE hour (device INTEGER NOT NULL, slot INTEGER NOT NULL, t INTEGER NOT NULL,
         peak INTEGER NOT NULL, sum INTEGER NOT NULL, n INTEGER NOT NULL, late INTEGER NOT NULL,
         PRIMARY KEY (device, t, slot)) WITHOUT ROWID;
     CREATE TABLE flow (device INTEGER NOT NULL, slot INTEGER NOT NULL, since INTEGER NOT NULL,
         latency_us INTEGER NOT NULL, rate INTEGER NOT NULL, channels TEXT NOT NULL,
         sources TEXT NOT NULL, PRIMARY KEY (device, slot, since)) WITHOUT ROWID;",
    // 2: time indexes for the rollup, the pruning and the overview.
    "CREATE INDEX second_t ON second (t);
     CREATE INDEX minute_t ON minute (t);
     CREATE INDEX hour_t ON hour (t);",
    // 3: one row per device name, case aside (Dante compares names so):
    // rows split by case before v0.1.24 are merged into the oldest id.
    "CREATE TEMP TABLE dup AS SELECT d.id AS id,
         (SELECT MIN(e.id) FROM device e WHERE e.name = d.name COLLATE NOCASE) AS keep FROM device d;
     DELETE FROM dup WHERE id = keep;
     INSERT INTO second (device, slot, t, peak, late)
         SELECT dup.keep, s.slot, s.t, s.peak, s.late FROM second s JOIN dup ON dup.id = s.device WHERE true
         ON CONFLICT (device, t, slot) DO UPDATE SET peak = MAX(peak, excluded.peak), late = late + excluded.late;
     INSERT INTO minute (device, slot, t, peak, sum, n, late)
         SELECT dup.keep, m.slot, m.t, m.peak, m.sum, m.n, m.late FROM minute m JOIN dup ON dup.id = m.device WHERE true
         ON CONFLICT (device, t, slot) DO UPDATE SET peak = MAX(peak, excluded.peak), sum = sum + excluded.sum,
             n = n + excluded.n, late = late + excluded.late;
     INSERT INTO hour (device, slot, t, peak, sum, n, late)
         SELECT dup.keep, h.slot, h.t, h.peak, h.sum, h.n, h.late FROM hour h JOIN dup ON dup.id = h.device WHERE true
         ON CONFLICT (device, t, slot) DO UPDATE SET peak = MAX(peak, excluded.peak), sum = sum + excluded.sum,
             n = n + excluded.n, late = late + excluded.late;
     INSERT OR IGNORE INTO flow (device, slot, since, latency_us, rate, channels, sources)
         SELECT dup.keep, f.slot, f.since, f.latency_us, f.rate, f.channels, f.sources FROM flow f JOIN dup ON dup.id = f.device;
     DELETE FROM second WHERE device IN (SELECT id FROM dup);
     DELETE FROM minute WHERE device IN (SELECT id FROM dup);
     DELETE FROM hour WHERE device IN (SELECT id FROM dup);
     DELETE FROM flow WHERE device IN (SELECT id FROM dup);
     DELETE FROM device WHERE id IN (SELECT id FROM dup);
     DROP TABLE dup;
     CREATE UNIQUE INDEX device_name_nocase ON device (name COLLATE NOCASE);",
    // 4: a bridge device's own figures (dcontroller #108), one row per
    // stored read, kept as long as the minutes.
    "CREATE TABLE bridge (device INTEGER NOT NULL, t INTEGER NOT NULL, latency_us INTEGER NOT NULL,
         to_target_us INTEGER NOT NULL, from_target_us INTEGER NOT NULL,
         to_delay_us INTEGER NOT NULL, from_delay_us INTEGER NOT NULL,
         to_underruns INTEGER NOT NULL, from_underruns INTEGER NOT NULL,
         to_cause TEXT NOT NULL, from_cause TEXT NOT NULL, late_callbacks INTEGER NOT NULL,
         late_bins TEXT NOT NULL, run_start_ms INTEGER NOT NULL,
         PRIMARY KEY (device, t)) WITHOUT ROWID;
     CREATE INDEX bridge_t ON bridge (t);",
    // 5: a bridge's card-to-card time each way and its driver's name
    // (dcontroller #117); NULL while the device does not say.
    "ALTER TABLE bridge ADD COLUMN card_to_dante_us INTEGER;
     ALTER TABLE bridge ADD COLUMN card_to_asio_us INTEGER;
     ALTER TABLE bridge ADD COLUMN driver TEXT;",
    // 6: what is opened in the app, so its design follows use (#142).
    "CREATE TABLE usage (t INTEGER NOT NULL, user TEXT NOT NULL, view TEXT NOT NULL,
         target TEXT NOT NULL);
     CREATE INDEX usage_t ON usage (t);",
    // 7: each dsync service node's state over time (#124 2c), kept as long
    // as the minutes; the node as the box's config names it.
    "CREATE TABLE dsync (node TEXT NOT NULL, t INTEGER NOT NULL, answered INTEGER NOT NULL,
         locked INTEGER, phase_error_us REAL, mode TEXT, PRIMARY KEY (node, t)) WITHOUT ROWID;
     CREATE INDEX dsync_t ON dsync (t);",
    // 8: each video connection's reads (#124 phase 1): its latency and the
    // frames each read added, kept as long as the minutes.
    "CREATE TABLE video (conn TEXT NOT NULL, t INTEGER NOT NULL, latency_ms REAL,
         lost INTEGER NOT NULL, duplicated INTEGER NOT NULL, skipped INTEGER NOT NULL,
         PRIMARY KEY (conn, t)) WITHOUT ROWID;
     CREATE INDEX video_t ON video (t);",
    // 9: where the owner put each device on the Map (#122). A place keeps
    // its position among the places from its first use on.
    "CREATE TABLE place (device TEXT PRIMARY KEY, place TEXT NOT NULL) WITHOUT ROWID;
     CREATE TABLE place_name (name TEXT PRIMARY KEY, pos INTEGER NOT NULL) WITHOUT ROWID;",
    // 10: a device's position inside its place, as the owner dragged it.
    "ALTER TABLE place ADD COLUMN ord INTEGER NOT NULL DEFAULT 0;",
    // 11: every device this server has listed (#122): its last record and
    // when it was last listed, so a device switched off keeps its box.
    "CREATE TABLE known (name TEXT PRIMARY KEY COLLATE NOCASE, last_seen INTEGER NOT NULL,
         record TEXT NOT NULL) WITHOUT ROWID;",
    // 12: Dante patch scenes (#168): a name and its rows and addresses as
    // JSON (`api::Scene`), saved from the live state, site data; and the
    // last scene switched to (one row), to show what moved since.
    "CREATE TABLE scene (name TEXT PRIMARY KEY COLLATE NOCASE, saved_at INTEGER NOT NULL,
         saved_by TEXT NOT NULL, body TEXT NOT NULL) WITHOUT ROWID;
     CREATE TABLE scene_last (id INTEGER PRIMARY KEY CHECK (id = 1), name TEXT NOT NULL,
         at INTEGER NOT NULL, user TEXT NOT NULL);",
    // 13: the video nodes left out of the Map (#182), who and when.
    "CREATE TABLE video_left_out (node TEXT PRIMARY KEY COLLATE NOCASE, at INTEGER NOT NULL,
         user TEXT NOT NULL) WITHOUT ROWID;",
    // 14: every control used in the app (#200): its `data-testid`, the
    // value chosen and the kind, so the layout follows use per control.
    "CREATE TABLE control_use (t INTEGER NOT NULL, user TEXT NOT NULL, view TEXT NOT NULL,
         control TEXT NOT NULL, value TEXT NOT NULL, kind TEXT NOT NULL);
     CREATE INDEX control_use_t ON control_use (t);",
    // 15: the switch ports (#215): each port's 10 s reads and their
    // minutes and hours, where each device (a MAC) was plugged and when,
    // and each MAC's last name (`switches/store.rs`).
    crate::switches::store::SCHEMA,
    // 16: the resend links' counts (#219): what each read of a receiver's
    // resend state added per line, and their minutes and hours
    // (`resend/store.rs`).
    crate::resend::store::SCHEMA,
    // 17: what the late originals filled per read (#219, dstack v0.6.278:
    // lost - recovered - given_up of a version-2 read, 0 for version 1).
    crate::resend::store::SCHEMA_FILLED,
    // 18: the receivers of the last switch still waiting to come online
    // (#252, a JSON list), so a restart keeps following them.
    "ALTER TABLE scene_last ADD COLUMN waiting TEXT NOT NULL DEFAULT '[]';",
    // 19: when each device is drawn on the Map (#255): only the devices
    // set to other than always (`mapshow.rs`).
    crate::mapshow::SCHEMA,
    // 20: the parts the operator joined to a machine on the Map (#260,
    // `machine.rs`).
    crate::machine::SCHEMA,
    // 21: a JPEG XS link's lost slices apart from its damaged pictures, and
    // its resend's counts (#281; NULL: its node published none). What the
    // older rows of such a link call lost was slices.
    "ALTER TABLE video ADD COLUMN slices INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE video ADD COLUMN asked_packets INTEGER;
     ALTER TABLE video ADD COLUMN asked_slices INTEGER;
     ALTER TABLE video ADD COLUMN recovered INTEGER;
     ALTER TABLE video ADD COLUMN too_late INTEGER;
     UPDATE video SET slices = lost, lost = 0 WHERE conn GLOB 'jxs:*' AND lost > 0;",
    // 22: where a JPEG XS link's pictures were lost (#283): its pictures
    // taken too late or never arrived (NULL: not published), and each loss
    // on a video node's PC as the node timed it, and the spans it counted
    // them in.
    "ALTER TABLE video ADD COLUMN late INTEGER;
     ALTER TABLE video ADD COLUMN no_packet INTEGER;
     CREATE TABLE video_loss (node TEXT NOT NULL, t INTEGER NOT NULL, card INTEGER NOT NULL,
         kernel INTEGER NOT NULL, queue INTEGER NOT NULL, queue_video INTEGER NOT NULL,
         busy_pct REAL, top TEXT NOT NULL, PRIMARY KEY (node, t)) WITHOUT ROWID;
     CREATE INDEX video_loss_t ON video_loss (t);
     CREATE TABLE video_measured (node TEXT NOT NULL, since INTEGER NOT NULL, t INTEGER NOT NULL,
         PRIMARY KEY (node, since)) WITHOUT ROWID;",
    // 23: the time a camera's capture read covers (#292; NULL: an older
    // row or a connection's): its rate a minute is over what was read.
    "ALTER TABLE video ADD COLUMN covered INTEGER;",
    // 24: the venue's alarms (#259 step 5), a row each with its start and
    // its end (`alarms/store.rs`).
    crate::alarms::store::SCHEMA,
    // 25: the rig services of the last switch still waiting to answer
    // (#252, a JSON list of ids), so a restart keeps following them.
    "ALTER TABLE scene_last ADD COLUMN services TEXT NOT NULL DEFAULT '[]';",
    // 26: which devices of one box were listed side by side, `a` < `b` in
    // lower case, and over how many passes (#337, `known::beside`).
    crate::known::beside::SCHEMA,
    // 27: the plan of the venue's events (#386, `events.rs`).
    crate::events::SCHEMA,
    // 28: who works in a set of the venue (#406, `locks.rs`).
    crate::locks::SCHEMA,
];

/// How far back the record of use is counted unless asked otherwise.
pub const USAGE_DAYS: u32 = 30;
/// How long the record of use is kept, and the longest it is counted
/// over: a year, so a control used yearly can be judged (#200, airuleset
/// rules/web-frontend.md).
pub const USAGE_KEEP_DAYS: u32 = 365;
/// The longest view or target name kept.
pub const USAGE_TEXT: usize = 200;
/// The most control uses one batch may carry (#200); the rest are dropped.
pub const CONTROL_BATCH: usize = 200;

/// Video reads thinned as [`thin`], each kept point summing the frames of
/// the reads it stands for and keeping the highest latency among them.
fn thin_video(rows: Vec<api::VideoPoint>, max: usize) -> Vec<api::VideoPoint> {
    let n = rows.len();
    if n <= max || max == 0 {
        return rows;
    }
    let k = n.div_ceil(max);
    let mut out = Vec::with_capacity(max);
    let mut acc: Option<api::VideoPoint> = None;
    for (i, mut p) in rows.into_iter().enumerate() {
        if let Some(a) = acc.take() {
            p.lost += a.lost;
            p.duplicated += a.duplicated;
            p.skipped += a.skipped;
            p.slices += a.slices;
            let both = |x: Option<u64>, y: Option<u64>| match (x, y) {
                (Some(x), Some(y)) => Some(x + y),
                (x, y) => x.or(y),
            };
            p.late = both(p.late, a.late);
            p.nothing = both(p.nothing, a.nothing);
            // A capture point covers all its reads' time (#292).
            p.covered = both(p.covered, a.covered);
            p.resend = match (p.resend, a.resend) {
                (Some(mut x), Some(y)) => {
                    x += y;
                    Some(x)
                }
                (x, y) => x.or(y),
            };
            p.latency_ms = match (p.latency_ms, a.latency_ms) {
                (Some(x), Some(y)) => Some(x.max(y)),
                (x, y) => x.or(y),
            };
        }
        if (n - 1 - i).is_multiple_of(k) {
            out.push(p);
        } else {
            acc = Some(p);
        }
    }
    out
}

/// dsync states thinned as [`thin`], each kept point taking the worst of
/// the ones it stands for: a lock lost between two kept points stays
/// visible, and the largest phase error with it.
fn thin_dsync(rows: Vec<api::DsyncPoint>, max: usize) -> Vec<api::DsyncPoint> {
    let n = rows.len();
    if n <= max || max == 0 {
        return rows;
    }
    let k = n.div_ceil(max);
    let mut out = Vec::with_capacity(max);
    let mut worst: Option<api::DsyncPoint> = None;
    for (i, mut p) in rows.into_iter().enumerate() {
        if let Some(w) = worst.take() {
            p.answered &= w.answered;
            if w.locked == Some(false) {
                p.locked = Some(false);
            }
            p.phase_error_us = match (p.phase_error_us, w.phase_error_us) {
                (Some(a), Some(b)) => Some(if b.abs() > a.abs() { b } else { a }),
                (a, b) => a.or(b),
            };
        }
        if (n - 1 - i).is_multiple_of(k) {
            out.push(p);
        } else {
            worst = Some(p);
        }
    }
    out
}

/// Every k-th of `rows` so at most `max` are left, the newest always kept.
fn thin<T>(rows: Vec<T>, max: usize) -> Vec<T> {
    let n = rows.len();
    if n <= max || max == 0 {
        return rows;
    }
    let k = n.div_ceil(max);
    rows.into_iter()
        .enumerate()
        .filter(|(i, _)| (n - 1 - i).is_multiple_of(k))
        .map(|(_, r)| r)
        .collect()
}

/// Now, unix seconds.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// One second of one flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub slot: u16,
    /// Unix seconds.
    pub t: i64,
    pub peak_us: u32,
    pub late: u32,
}

/// A flow's description as the recorder read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlowInfo {
    pub latency_us: u32,
    pub rate: u32,
    pub channels: Vec<String>,
    pub sources: Vec<String>,
}

/// The tier a range reads from and the bucket size: seconds up to 2 h,
/// minutes up to 7 days, hours beyond, and never a tier that has already
/// dropped the range's start (`age_s`: how long ago it was); at most
/// [`api::HISTORY_POINTS`] buckets, each a whole number of the tier's unit.
pub fn plan(span_s: i64, age_s: i64) -> (Tier, i64) {
    let span = span_s.clamp(1, KEEP_HOURS * 2);
    let tier = if span <= 2 * 3600 && age_s <= KEEP_SECONDS {
        Tier::Second
    } else if span <= 7 * 24 * 3600 && age_s <= KEEP_MINUTES {
        Tier::Minute
    } else {
        Tier::Hour
    };
    (
        tier,
        crate::tiers::step(span, tier.unit_s(), api::HISTORY_POINTS),
    )
}

/// A stored resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Second,
    Minute,
    Hour,
}

impl Tier {
    pub fn unit_s(self) -> i64 {
        match self {
            Tier::Second => 1,
            Tier::Minute => 60,
            Tier::Hour => 3600,
        }
    }

    /// The rows of device `?1` at this resolution as `(slot, t, peak, sum,
    /// n, late)`: the tier's own rows, then what the finer tiers hold past
    /// its last rolled-up row, aggregated on the fly (the end of any range,
    /// and everything before the first rollup).
    fn source(self) -> String {
        const SECONDS: &str =
            "SELECT slot, t, peak, peak AS sum, 1 AS n, late FROM second WHERE device = ?1";
        let minutes = String::from(
            "SELECT slot, t, peak, sum, n, late FROM minute WHERE device = ?1 UNION ALL
             SELECT slot, t - t % 60, MAX(peak), SUM(peak), COUNT(*), SUM(late) FROM second
             WHERE device = ?1 AND t >= (SELECT COALESCE(MAX(t) + 60, 0) FROM minute WHERE device = ?1)
             GROUP BY slot, t - t % 60"
        );
        match self {
            Tier::Second => SECONDS.to_owned(),
            Tier::Minute => minutes,
            Tier::Hour => format!(
                "SELECT slot, t, peak, sum, n, late FROM hour WHERE device = ?1 UNION ALL
                 SELECT slot, t - t % 3600, MAX(peak), SUM(sum), SUM(n), SUM(late) FROM ({minutes})
                 WHERE t >= (SELECT COALESCE(MAX(t) + 3600, 0) FROM hour WHERE device = ?1)
                 GROUP BY slot, t - t % 3600"
            ),
        }
    }
}

/// The store: one SQLite file, one writing connection (one writer at a
/// time) and, on a file, one reading connection.
pub struct Store {
    db: Mutex<Connection>,
    /// A second, read-only connection to the same file for the readings
    /// that sum many rows (the switch ports' Devices list, #215): in WAL
    /// mode it never waits for the writer nor holds it up. `None` in
    /// memory (tests), where the one connection serves both.
    reader: Option<Mutex<Connection>>,
}

impl Store {
    /// Opens (or creates) the database at `path` and brings its schema up.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
        let db = Connection::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("WAL: {e}"))?;
        db.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| format!("synchronous: {e}"))?;
        let mut st = Self::with(db)?;
        // A plain connection told to only read (`query_only`): it shares
        // the WAL index with the writer like any other connection.
        let reader =
            Connection::open(path).map_err(|e| format!("open {} to read: {e}", path.display()))?;
        reader
            .pragma_update(None, "query_only", true)
            .map_err(|e| format!("query_only: {e}"))?;
        reader
            .busy_timeout(std::time::Duration::from_secs(2))
            .map_err(|e| format!("busy timeout: {e}"))?;
        st.reader = Some(Mutex::new(reader));
        Ok(st)
    }

    /// An in-memory store (tests).
    pub fn memory() -> Result<Self, String> {
        Self::with(Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    fn with(db: Connection) -> Result<Self, String> {
        let at: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| format!("schema version: {e}"))?;
        for (i, step) in MIGRATIONS
            .iter()
            .enumerate()
            .skip(usize::try_from(at).unwrap_or(0))
        {
            db.execute_batch(&format!(
                "BEGIN; {step}; PRAGMA user_version = {}; COMMIT;",
                i + 1
            ))
            .map_err(|e| format!("schema step {}: {e}", i + 1))?;
            info!(version = i + 1, "history: schema step applied");
        }
        Ok(Store {
            db: Mutex::new(db),
            reader: None,
        })
    }

    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The read-only connection (the one connection in memory): for
    /// readings that must never hold up the writers.
    pub(crate) fn read_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.reader
            .as_ref()
            .unwrap_or(&self.db)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// The id of the device named `name`, case aside (as Dante compares
    /// names), made when new.
    fn device_id(db: &Connection, name: &str) -> rusqlite::Result<i64> {
        db.execute(
            "INSERT INTO device (name) SELECT ?1
             WHERE NOT EXISTS (SELECT 1 FROM device WHERE name = ?1 COLLATE NOCASE)",
            [name],
        )?;
        // The device keeps the spelling it was last listed with.
        db.execute(
            "UPDATE device SET name = ?1 WHERE name = ?1 COLLATE NOCASE AND name <> ?1",
            [name],
        )?;
        db.query_row(
            "SELECT id FROM device WHERE name = ?1 COLLATE NOCASE",
            [name],
            |r| r.get(0),
        )
    }

    /// Stores `samples` of `device` in one transaction (a second stored
    /// twice keeps the larger peak and adds the late packets).
    pub fn add(&self, device: &str, samples: &[Sample]) -> Result<(), String> {
        if samples.is_empty() {
            return Ok(());
        }
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let id = Self::device_id(&tx, device).map_err(|e| e.to_string())?;
        {
            let mut ins = tx
                .prepare_cached(
                    "INSERT INTO second (device, slot, t, peak, late) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (device, t, slot) DO UPDATE SET
                     peak = MAX(peak, excluded.peak), late = late + excluded.late",
                )
                .map_err(|e| e.to_string())?;
            for s in samples {
                ins.execute(params![id, s.slot, s.t, s.peak_us, s.late])
                    .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Stores one read of a bridge device's figures (a second stored twice
    /// keeps the later read).
    /// Records that `user` opened `e` at `now`; drops what is older than
    /// [`USAGE_KEEP_DAYS`].
    pub fn record_use(&self, now: i64, user: &str, e: &api::UseEvent) -> Result<(), String> {
        let cut = |s: &str| s.chars().take(USAGE_TEXT).collect::<String>();
        let db = self.conn();
        db.execute(
            "INSERT INTO usage (t, user, view, target) VALUES (?1, ?2, ?3, ?4)",
            params![now, cut(user), cut(&e.view), cut(&e.target)],
        )
        .map_err(|e| e.to_string())?;
        db.execute(
            "DELETE FROM usage WHERE t < ?1",
            params![now - i64::from(USAGE_KEEP_DAYS) * 86_400],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Records a batch of control uses (#200) by `user` at `now`, at most
    /// [`CONTROL_BATCH`]; drops what is older than [`USAGE_KEEP_DAYS`]. Returns
    /// how many were stored.
    pub fn record_controls(
        &self,
        now: i64,
        user: &str,
        events: &[api::ControlEvent],
    ) -> Result<usize, String> {
        let cut = |s: &str| s.chars().take(USAGE_TEXT).collect::<String>();
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let mut n = 0;
        {
            let mut ins = tx
                .prepare_cached(
                    "INSERT INTO control_use (t, user, view, control, value, kind)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(|e| e.to_string())?;
            for e in events.iter().take(CONTROL_BATCH) {
                if e.control.is_empty() {
                    continue;
                }
                ins.execute(params![
                    now,
                    cut(user),
                    cut(&e.view),
                    cut(&e.control),
                    cut(&e.value),
                    cut(&e.kind)
                ])
                .map_err(|e| e.to_string())?;
                n += 1;
            }
            tx.execute(
                "DELETE FROM control_use WHERE t < ?1",
                params![now - i64::from(USAGE_KEEP_DAYS) * 86_400],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(n)
    }

    /// Each control and value used in the last `days`, the most used
    /// first (#200).
    fn controls(&self, now: i64, days: u32) -> Result<Vec<api::ControlCount>, String> {
        let db = self.conn();
        let mut q = db
            .prepare(
                "SELECT control, value, COUNT(*), COUNT(DISTINCT t / 86400), MIN(t), MAX(t)
                 FROM control_use WHERE t >= ?1 GROUP BY control, value
                 ORDER BY COUNT(*) DESC, MAX(t) DESC, control, value LIMIT 500",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![now - i64::from(days) * 86_400], |r| {
                Ok(api::ControlCount {
                    control: r.get(0)?,
                    value: r.get(1)?,
                    count: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    days: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                    first: r.get(4)?,
                    last: r.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    /// Each control used in the last `days`, all its values together: its
    /// uses, distinct days, first and last use, the most used first (#223).
    fn control_totals(&self, now: i64, days: u32) -> Result<Vec<api::ControlTotal>, String> {
        let db = self.conn();
        let mut q = db
            .prepare(
                "SELECT control, COUNT(*), COUNT(DISTINCT t / 86400), MIN(t), MAX(t)
                 FROM control_use WHERE t >= ?1 GROUP BY control
                 ORDER BY COUNT(*) DESC, MAX(t) DESC, control LIMIT 500",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![now - i64::from(days) * 86_400], |r| {
                Ok(api::ControlTotal {
                    control: r.get(0)?,
                    count: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    days: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    first: r.get(3)?,
                    last: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    /// Each view and thing opened in the last [`USAGE_DAYS`], the most
    /// opened first.
    /// Every device's place, the places in the order of their first use,
    /// when each device is drawn (#255) and the parts joined to a machine
    /// (#260).
    pub fn places(&self) -> Result<api::Places, String> {
        let (places, names) = self.places_only()?;
        Ok(api::Places {
            places,
            names,
            shows: self.shows()?,
            machines: self.machines()?,
        })
    }

    /// The places and their order, without the settings.
    fn places_only(&self) -> Result<(Vec<api::Place>, Vec<String>), String> {
        let db = self.conn();
        let mut q = db
            .prepare(
                "SELECT p.device, p.place FROM place p JOIN place_name n ON n.name = p.place
                 ORDER BY n.pos, p.ord, p.device",
            )
            .map_err(|e| e.to_string())?;
        let places = q
            .query_map([], |r| {
                Ok(api::Place {
                    device: r.get(0)?,
                    place: r.get(1)?,
                    before: None,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut q = db
            .prepare(
                "SELECT name FROM place_name WHERE name IN (SELECT place FROM place) ORDER BY pos",
            )
            .map_err(|e| e.to_string())?;
        let names = q
            .query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<String>, _>>()
            .map_err(|e| e.to_string())?;
        Ok((places, names))
    }

    /// Writes down the devices listed at `now`. A device's record is kept
    /// from its last complete read: an unread one only moves `last_seen`.
    pub fn remember(&self, now: i64, listed: &[api::Device]) -> Result<(), String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for d in listed {
            let record = serde_json::to_string(d).map_err(|e| e.to_string())?;
            if d.channels.is_some() {
                tx.execute(
                    "INSERT INTO known (name, last_seen, record) VALUES (?1, ?2, ?3)
                     ON CONFLICT (name) DO UPDATE SET name = excluded.name,
                         last_seen = excluded.last_seen, record = excluded.record",
                    params![d.name, now, record],
                )
            } else {
                tx.execute(
                    "INSERT INTO known (name, last_seen, record) VALUES (?1, ?2, ?3)
                     ON CONFLICT (name) DO UPDATE SET last_seen = excluded.last_seen",
                    params![d.name, now, record],
                )
            }
            .map_err(|e| e.to_string())?;
        }
        crate::known::beside::count(&tx, now, listed).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// The devices known to be two apps of one box (#337).
    pub fn beside(&self) -> Result<crate::known::beside::Beside, String> {
        crate::known::beside::read(&self.conn()).map_err(|e| e.to_string())
    }

    /// Every device remembered: its last record and when it was last listed.
    pub fn known(&self) -> Result<Vec<(api::Device, i64)>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT name, last_seen, record FROM known ORDER BY name")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (name, at, record) = row.map_err(|e| e.to_string())?;
            match serde_json::from_str::<api::Device>(&record) {
                Ok(d) => out.push((d, at)),
                Err(e) => warn!(device = %name, error = %e, "known device: record skipped"),
            }
        }
        Ok(out)
    }

    /// The video nodes left out of the Map (#182), by name.
    pub fn left_out(&self) -> Result<Vec<String>, String> {
        let db = self.conn();
        let mut q = db
            .prepare("SELECT node FROM video_left_out ORDER BY node")
            .map_err(|e| e.to_string())?;
        let rows: Result<Vec<String>, _> = q
            .query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect();
        rows.map_err(|e| e.to_string())
    }

    /// Leaves a video node out of the Map (`out`) or puts it back. Whether
    /// that changed anything.
    pub fn set_left_out(&self, node: &str, out: bool, at: i64, user: &str) -> Result<bool, String> {
        let db = self.conn();
        let n = if out {
            db.execute(
                "INSERT OR IGNORE INTO video_left_out (node, at, user) VALUES (?1, ?2, ?3)",
                params![node, at, user],
            )
        } else {
            db.execute("DELETE FROM video_left_out WHERE node = ?1", params![node])
        }
        .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    /// Forgets a device and takes its place, its Map setting (#255) and
    /// its join to a machine (#260) away. Whether it was known.
    pub fn forget(&self, name: &str) -> Result<bool, String> {
        let db = self.conn();
        let n = db
            .execute("DELETE FROM known WHERE name = ?1", params![name])
            .map_err(|e| e.to_string())?;
        db.execute(
            "DELETE FROM place WHERE device = ?1 COLLATE NOCASE",
            params![name],
        )
        .map_err(|e| e.to_string())?;
        crate::mapshow::forget(&db, name).map_err(|e| e.to_string())?;
        crate::machine::forget(&db, name).map_err(|e| e.to_string())?;
        crate::known::beside::forget(&db, name).map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    /// Puts `place` before the place `before` among the places (empty:
    /// last). Gives the order of the places in use after it.
    pub fn order_place(&self, place: &str, before: &str) -> Result<Vec<String>, String> {
        {
            let mut db = self.conn();
            let tx = db.transaction().map_err(|e| e.to_string())?;
            let mut names: Vec<String> = {
                let mut q = tx
                    .prepare("SELECT name FROM place_name ORDER BY pos")
                    .map_err(|e| e.to_string())?;
                q.query_map([], |r| r.get(0))
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(|e| e.to_string())?
            };
            if !names.iter().any(|n| n == place) {
                return Err(format!("no such place: {place}"));
            }
            names.retain(|n| n != place);
            let at = names
                .iter()
                .position(|n| n == before)
                .unwrap_or(names.len());
            names.insert(at, place.to_owned());
            for (i, n) in names.iter().enumerate() {
                tx.execute(
                    "UPDATE place_name SET pos = ?2 WHERE name = ?1",
                    params![n, i as i64 + 1],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(self.places()?.names)
    }

    /// Puts `device` in `place` (empty: in none), before the device
    /// `ahead` there (`Some("")`: at the end; `None`: where it is when it
    /// is in that place already, else at the end). Gives the place before.
    pub fn set_place(
        &self,
        device: &str,
        place: &str,
        ahead: Option<&str>,
    ) -> Result<Option<String>, String> {
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        // A name has one place, its case aside (Dante compares names so,
        // and a machine's name too, #260): the name is found, and its row
        // replaced, whatever its spelling.
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let before = crate::carry::store::place_in(&tx, device).map_err(|e| e.to_string())?;
        let forget = |tx: &rusqlite::Transaction<'_>| {
            tx.execute(
                "DELETE FROM place WHERE device = ?1 COLLATE NOCASE",
                params![device],
            )
            .map_err(|e| e.to_string())
        };
        if place.is_empty() {
            forget(&tx)?;
        } else {
            tx.execute(
                "INSERT OR IGNORE INTO place_name (name, pos)
                 VALUES (?1, (SELECT COALESCE(MAX(pos), 0) + 1 FROM place_name))",
                params![place],
            )
            .map_err(|e| e.to_string())?;
            // The place's devices in their order, without this one.
            let mut order: Vec<String> = {
                let mut q = tx
                    .prepare("SELECT device FROM place WHERE place = ?1 ORDER BY ord, device")
                    .map_err(|e| e.to_string())?;
                q.query_map(params![place], |r| r.get(0))
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(|e| e.to_string())?
            };
            let was = order.iter().position(|d| same(d, device));
            order.retain(|d| !same(d, device));
            let at = match ahead {
                Some(b) => order.iter().position(|d| same(d, b)).unwrap_or(order.len()),
                None => was.unwrap_or(order.len()),
            };
            order.insert(at.min(order.len()), device.to_owned());
            // Its row under any spelling, in any place, goes first.
            forget(&tx)?;
            for (i, d) in order.iter().enumerate() {
                tx.execute(
                    "INSERT INTO place (device, place, ord) VALUES (?1, ?2, ?3)
                     ON CONFLICT (device) DO UPDATE SET place = excluded.place, ord = excluded.ord",
                    params![d, place, i as i64 + 1],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(before)
    }

    /// What was opened and used over the last `days` (`None`:
    /// [`USAGE_DAYS`]), clamped to 1 to [`USAGE_KEEP_DAYS`].
    pub fn usage(&self, now: i64, days: Option<u32>) -> Result<api::Usage, String> {
        let days = days.unwrap_or(USAGE_DAYS).clamp(1, USAGE_KEEP_DAYS);
        let db = self.conn();
        let mut q = db
            .prepare(
                "SELECT view, target, COUNT(*), MAX(t) FROM usage WHERE t >= ?1
                 GROUP BY view, target ORDER BY COUNT(*) DESC, MAX(t) DESC, view, target LIMIT 200",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![now - i64::from(days) * 86_400], |r| {
                Ok(api::UseCount {
                    view: r.get(0)?,
                    target: r.get(1)?,
                    count: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    last: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        drop(q);
        drop(db);
        Ok(api::Usage {
            days,
            rows,
            controls: self.controls(now, days)?,
            per_control: self.control_totals(now, days)?,
        })
    }

    /// A video connection's read at `p.t` (#124 phase 1).
    pub fn add_video(&self, conn: &str, p: &api::VideoPoint) -> Result<(), String> {
        let i = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        self.conn()
            .execute(
                "INSERT OR REPLACE INTO video (conn, t, latency_ms, lost, duplicated, skipped,
                     slices, asked_packets, asked_slices, recovered, too_late, late, no_packet,
                     covered)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    conn,
                    p.t,
                    p.latency_ms,
                    i(p.lost),
                    i(p.duplicated),
                    i(p.skipped),
                    i(p.slices),
                    p.resend.map(|r| i(r.asked_packets)),
                    p.resend.map(|r| i(r.asked_slices)),
                    p.resend.map(|r| i(r.recovered)),
                    p.resend.map(|r| i(r.too_late)),
                    p.late.map(i),
                    p.nothing.map(i),
                    p.covered.map(i),
                ],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// A video connection's frames lost, duplicated and skipped before
    /// `now`, in this order: the last 5 minutes, hour, 3 hours and 6 hours
    /// (the Map's windows, #200).
    pub fn video_windows(&self, conn: &str, now: i64) -> Result<[(u64, u64, u64); 4], String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT COALESCE(SUM(lost), 0), COALESCE(SUM(duplicated), 0), COALESCE(SUM(skipped), 0)
                 FROM video WHERE conn = ?1 AND t > ?2 AND t <= ?3",
            )
            .map_err(|e| e.to_string())?;
        let mut out = [(0, 0, 0); 4];
        for (i, span) in [300, 3600, 3 * 3600, 6 * 3600].into_iter().enumerate() {
            let (a, b, c): (i64, i64, i64) = q
                .query_row(params![conn, now - span, now], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .map_err(|e| e.to_string())?;
            let u = |v: i64| u64::try_from(v).unwrap_or(0);
            out[i] = (u(a), u(b), u(c));
        }
        Ok(out)
    }

    /// A video connection's (or a camera's capture's) reads stored in the
    /// last 6 hours (the Map's longest window), oldest first: each read's
    /// time and the time it covers when stored (#292).
    pub fn video_read_times(
        &self,
        conn: &str,
        now: i64,
    ) -> Result<Vec<(i64, Option<i64>)>, String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT t, covered FROM video WHERE conn = ?1 AND t > ?2 AND t <= ?3 ORDER BY t",
            )
            .map_err(|e| e.to_string())?;
        q.query_map(params![conn, now - 6 * 3600, now], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .and_then(|rows| rows.collect())
        .map_err(|e| e.to_string())
    }

    /// A JPEG XS link's lost slices and its resend's counts (#281) in the
    /// windows of [`Store::video_windows`].
    pub fn video_jxs_windows(
        &self,
        conn: &str,
        now: i64,
    ) -> Result<([u64; 4], [api::VideoResend; 4]), String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT COALESCE(SUM(slices), 0), COALESCE(SUM(asked_packets), 0),
                        COALESCE(SUM(asked_slices), 0), COALESCE(SUM(recovered), 0),
                        COALESCE(SUM(too_late), 0)
                 FROM video WHERE conn = ?1 AND t > ?2 AND t <= ?3",
            )
            .map_err(|e| e.to_string())?;
        let mut slices = [0; 4];
        let mut resend = [api::VideoResend::default(); 4];
        for (i, span) in [300, 3600, 3 * 3600, 6 * 3600].into_iter().enumerate() {
            (slices[i], resend[i]) = q
                .query_row(params![conn, now - span, now], |r| {
                    let u = |k| r.get::<_, i64>(k).map(|v| u64::try_from(v).unwrap_or(0));
                    Ok((
                        u(0)?,
                        api::VideoResend {
                            asked_packets: u(1)?,
                            asked_slices: u(2)?,
                            recovered: u(3)?,
                            too_late: u(4)?,
                        },
                    ))
                })
                .map_err(|e| e.to_string())?;
        }
        Ok((slices, resend))
    }

    /// A JPEG XS link's pictures taken too late and those that never
    /// arrived (#283) in the windows of [`Store::video_windows`]: what the
    /// Map counts missing with its lost ones (#259).
    pub fn video_late_windows(&self, conn: &str, now: i64) -> Result<([u64; 4], [u64; 4]), String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT COALESCE(SUM(late), 0), COALESCE(SUM(no_packet), 0)
                 FROM video WHERE conn = ?1 AND t > ?2 AND t <= ?3",
            )
            .map_err(|e| e.to_string())?;
        let (mut late, mut nothing) = ([0; 4], [0; 4]);
        for (i, span) in [300, 3600, 3 * 3600, 6 * 3600].into_iter().enumerate() {
            (late[i], nothing[i]) = q
                .query_row(params![conn, now - span, now], |r| {
                    let u = |k| r.get::<_, i64>(k).map(|v| u64::try_from(v).unwrap_or(0));
                    Ok((u(0)?, u(1)?))
                })
                .map_err(|e| e.to_string())?;
        }
        Ok((late, nothing))
    }

    /// The losses on `node`'s PC as the node timed them (#283; one given
    /// again replaces itself), and the span it counted them in.
    pub fn add_video_losses(
        &self,
        node: &str,
        losses: &[api::VideoLoss],
        measured: Option<(i64, i64)>,
    ) -> Result<(), String> {
        let i = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        let mut db = self.conn();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for l in losses {
            let top = serde_json::to_string(&l.top).map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT OR REPLACE INTO video_loss
                     (node, t, card, kernel, queue, queue_video, busy_pct, top)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    node,
                    l.t,
                    i(l.card),
                    i(l.kernel),
                    i(l.queue),
                    i(l.queue_video),
                    l.busy_pct,
                    top
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some((since, to)) = measured {
            tx.execute(
                "INSERT INTO video_measured (node, since, t) VALUES (?1, ?2, ?3)
                 ON CONFLICT (node, since) DO UPDATE SET t = MAX(t, excluded.t)",
                params![node, since, to],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// The spans `node`'s PC counted its losses in that touch the range.
    pub fn video_measured(
        &self,
        node: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<(i64, i64)>, String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT since, t FROM video_measured
                 WHERE node = ?1 AND t >= ?2 AND since <= ?3 ORDER BY since",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![node, from, to], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// The losses on `node`'s PC from `from` to `to`, oldest first.
    pub fn video_losses(
        &self,
        node: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<api::VideoLoss>, String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT t, card, kernel, queue, queue_video, busy_pct, top FROM video_loss
                 WHERE node = ?1 AND t >= ?2 AND t <= ?3 ORDER BY t",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![node, from, to], |r| {
                let u = |k| r.get::<_, i64>(k).map(|v| u64::try_from(v).unwrap_or(0));
                Ok(api::VideoLoss {
                    t: r.get(0)?,
                    card: u(1)?,
                    kernel: u(2)?,
                    queue: u(3)?,
                    queue_video: u(4)?,
                    busy_pct: r.get(5)?,
                    top: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// A video connection's last hour of latency, [`api::SPARK_POINTS`]
    /// buckets (the mean of each), ms.
    pub fn video_spark(&self, conn: &str, now: i64) -> Result<Vec<Option<f64>>, String> {
        let hour = now - 3600;
        let step = 3600 / api::SPARK_POINTS;
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT (t - ?2 - 1) / ?3 AS b, AVG(latency_ms) FROM video
                 WHERE conn = ?1 AND t > ?2 AND t <= ?4 AND latency_ms IS NOT NULL GROUP BY b",
            )
            .map_err(|e| e.to_string())?;
        let mut out = vec![None; usize::try_from(api::SPARK_POINTS).unwrap_or(0)];
        let rows = q
            .query_map(params![conn, hour, step, now], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (b, v) = row.map_err(|e| e.to_string())?;
            if let Some(cell) = usize::try_from(b).ok().and_then(|i| out.get_mut(i)) {
                *cell = Some(v);
            }
        }
        Ok(out)
    }

    /// A video connection's reads from `from` to `to`, at most
    /// [`api::HISTORY_POINTS`], oldest first; a thinned point carries the
    /// frames of the reads it stands for and the highest latency.
    pub fn video(&self, conn: &str, from: i64, to: i64) -> Result<api::VideoHistory, String> {
        let rows = self.video_rows(conn, from, to, false)?;
        Ok(api::VideoHistory {
            conn: conn.to_owned(),
            from,
            to,
            points: thin_video(rows, usize::try_from(api::HISTORY_POINTS).unwrap_or(1500)),
            losses: Vec::new(),
            measured: Vec::new(),
            before: None,
            recent: Vec::new(),
            recent_points: Vec::new(),
        })
    }

    /// The last read of a video connection before `t`.
    pub fn video_before(&self, conn: &str, t: i64) -> Result<Option<i64>, String> {
        self.conn()
            .query_row(
                "SELECT MAX(t) FROM video WHERE conn = ?1 AND t < ?2",
                params![conn, t],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// A video connection's reads in the range; `losing`: those with a
    /// picture lost alone.
    pub fn video_rows(
        &self,
        conn: &str,
        from: i64,
        to: i64,
        losing: bool,
    ) -> Result<Vec<api::VideoPoint>, String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT t, latency_ms, lost, duplicated, skipped, slices,
                        asked_packets, asked_slices, recovered, too_late, late, no_packet, covered
                 FROM video
                 WHERE conn = ?1 AND t >= ?2 AND t <= ?3 AND (NOT ?4 OR lost > 0 OR late > 0 OR no_packet > 0)
                 ORDER BY t",
            )
            .map_err(|e| e.to_string())?;
        let u = |v: i64| u64::try_from(v).unwrap_or(0);
        q.query_map(params![conn, from, to, losing], |r| {
            Ok(api::VideoPoint {
                t: r.get(0)?,
                latency_ms: r.get(1)?,
                lost: u(r.get(2)?),
                duplicated: u(r.get(3)?),
                skipped: u(r.get(4)?),
                slices: u(r.get(5)?),
                // Written together: all four or none.
                resend: match r.get::<_, Option<i64>>(6)? {
                    Some(asked) => Some(api::VideoResend {
                        asked_packets: u(asked),
                        asked_slices: u(r.get(7)?),
                        recovered: u(r.get(8)?),
                        too_late: u(r.get(9)?),
                    }),
                    None => None,
                },
                late: r.get::<_, Option<i64>>(10)?.map(u),
                nothing: r.get::<_, Option<i64>>(11)?.map(u),
                covered: r.get::<_, Option<i64>>(12)?.map(u),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())
    }

    /// A dsync service node's state at `t` (#124 2c).
    pub fn add_dsync(&self, node: &str, p: &api::DsyncPoint) -> Result<(), String> {
        self.conn()
            .execute(
                "INSERT OR REPLACE INTO dsync (node, t, answered, locked, phase_error_us, mode)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![node, p.t, p.answered, p.locked, p.phase_error_us, p.mode],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// `node`'s stored states from `from` to `to` (unix seconds), at most
    /// [`api::HISTORY_POINTS`], evenly thinned, oldest first. A thinned
    /// point keeps a lock lost in the states it stands for.
    pub fn dsync(&self, node: &str, from: i64, to: i64) -> Result<api::DsyncHistory, String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT t, answered, locked, phase_error_us, mode FROM dsync
                 WHERE node = ?1 AND t >= ?2 AND t <= ?3 ORDER BY t",
            )
            .map_err(|e| e.to_string())?;
        let rows: Vec<api::DsyncPoint> = q
            .query_map(params![node, from, to], |r| {
                Ok(api::DsyncPoint {
                    t: r.get(0)?,
                    answered: r.get(1)?,
                    locked: r.get(2)?,
                    phase_error_us: r.get(3)?,
                    mode: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        drop(q);
        drop(db);
        Ok(api::DsyncHistory {
            node: node.to_owned(),
            from,
            to,
            points: thin_dsync(rows, usize::try_from(api::HISTORY_POINTS).unwrap_or(1500)),
        })
    }

    pub fn add_bridge(&self, device: &str, p: &api::BridgePoint) -> Result<(), String> {
        let db = self.conn();
        let id = Self::device_id(&db, device).map_err(|e| e.to_string())?;
        let bins = p
            .late_bins
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        // SQLite integers are i64; counts past that would be a broken device.
        let i = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        db.execute(
            "INSERT OR REPLACE INTO bridge (device, t, latency_us, to_target_us, from_target_us,
                 to_delay_us, from_delay_us, to_underruns, from_underruns, to_cause, from_cause,
                 late_callbacks, late_bins, run_start_ms, card_to_dante_us, card_to_asio_us, driver)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                id,
                p.t,
                p.latency_us,
                p.to_asio_target_us,
                p.from_asio_target_us,
                p.to_asio_converter_delay_us,
                p.from_asio_converter_delay_us,
                i(p.to_asio_underruns),
                i(p.from_asio_underruns),
                p.to_asio_cause,
                p.from_asio_cause,
                i(p.late_callbacks),
                bins,
                i(p.run_start_unix_ms),
                p.card_asio_to_dante_us,
                p.card_dante_to_asio_us,
                p.driver,
            ],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    /// `device`'s bridge figures from `from` to `to` (unix seconds), at most
    /// [`api::HISTORY_POINTS`] of them, evenly thinned, oldest first.
    pub fn bridge(&self, device: &str, from: i64, to: i64) -> Result<api::Bridge, String> {
        let rows = self.bridge_points(device, from, to)?;
        Ok(api::Bridge {
            device: device.to_owned(),
            from,
            to,
            points: thin(rows, usize::try_from(api::HISTORY_POINTS).unwrap_or(1500)),
        })
    }

    /// Every stored read of `device`'s bridge figures from `from` to `to`,
    /// oldest first.
    /// The underruns `device` counted from `from` to `to`, each way, as
    /// the 1 h figure counts them (a restart counts its new value from
    /// zero), summed in the database so a day of reads is not loaded.
    fn bridge_underruns(&self, device: &str, from: i64, to: i64) -> Result<(u64, u64), String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT COALESCE(SUM(CASE WHEN pr IS NULL THEN 0
                            WHEN pr != run OR tu < pt THEN tu ELSE tu - pt END), 0),
                        COALESCE(SUM(CASE WHEN pr IS NULL THEN 0
                            WHEN pr != run OR fu < pf THEN fu ELSE fu - pf END), 0)
                 FROM (SELECT b.to_underruns AS tu, b.from_underruns AS fu, b.run_start_ms AS run,
                          LAG(b.to_underruns) OVER w AS pt, LAG(b.from_underruns) OVER w AS pf,
                          LAG(b.run_start_ms) OVER w AS pr
                       FROM bridge b JOIN device d ON d.id = b.device
                       WHERE d.name = ?1 COLLATE NOCASE AND b.t >= ?2 AND b.t <= ?3
                       WINDOW w AS (ORDER BY b.t))",
            )
            .map_err(|e| e.to_string())?;
        let (t, f): (i64, i64) = q
            .query_row(params![device, from, to], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        Ok((u64::try_from(t).unwrap_or(0), u64::try_from(f).unwrap_or(0)))
    }

    fn bridge_points(
        &self,
        device: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<api::BridgePoint>, String> {
        let db = self.conn();
        let mut q = db
            .prepare_cached(
                "SELECT b.t, b.latency_us, b.to_target_us, b.from_target_us, b.to_delay_us,
                     b.from_delay_us, b.to_underruns, b.from_underruns, b.to_cause, b.from_cause,
                     b.late_callbacks, b.late_bins, b.run_start_ms, b.card_to_dante_us,
                     b.card_to_asio_us, b.driver
                 FROM bridge b JOIN device d ON d.id = b.device
                 WHERE d.name = ?1 COLLATE NOCASE AND b.t >= ?2 AND b.t <= ?3 ORDER BY b.t",
            )
            .map_err(|e| e.to_string())?;
        let u = |v: i64| u64::try_from(v).unwrap_or(0);
        let rows: Vec<api::BridgePoint> = q
            .query_map(params![device, from, to], |r| {
                let bins: String = r.get(11)?;
                Ok(api::BridgePoint {
                    t: r.get(0)?,
                    latency_us: r.get(1)?,
                    to_asio_target_us: r.get(2)?,
                    from_asio_target_us: r.get(3)?,
                    to_asio_converter_delay_us: r.get(4)?,
                    from_asio_converter_delay_us: r.get(5)?,
                    to_asio_underruns: u(r.get(6)?),
                    from_asio_underruns: u(r.get(7)?),
                    to_asio_cause: r.get(8)?,
                    from_asio_cause: r.get(9)?,
                    late_callbacks: u(r.get(10)?),
                    late_bins: bins
                        .split(',')
                        .filter(|b| !b.is_empty())
                        .map(|b| b.parse().unwrap_or(0))
                        .collect(),
                    run_start_unix_ms: u(r.get(12)?),
                    card_asio_to_dante_us: r.get(13)?,
                    card_dante_to_asio_us: r.get(14)?,
                    driver: r.get(15)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    /// Records `flow` as `device`'s slot `slot` from `now` on, when it
    /// differs from the last one recorded.
    pub fn set_flow(
        &self,
        device: &str,
        slot: u16,
        flow: &FlowInfo,
        now: i64,
    ) -> Result<(), String> {
        let db = self.conn();
        let id = Self::device_id(&db, device).map_err(|e| e.to_string())?;
        let last = Self::flow_at(&db, id, slot, i64::MAX).map_err(|e| e.to_string())?;
        if last.as_ref() == Some(flow) {
            return Ok(());
        }
        let json = |v: &Vec<String>| serde_json::to_string(v).unwrap_or_else(|_| "[]".into());
        db.execute(
            "INSERT OR REPLACE INTO flow (device, slot, since, latency_us, rate, channels, sources)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                slot,
                now,
                flow.latency_us,
                flow.rate,
                json(&flow.channels),
                json(&flow.sources)
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn flow_at(db: &Connection, id: i64, slot: u16, at: i64) -> rusqlite::Result<Option<FlowInfo>> {
        db.query_row(
            "SELECT latency_us, rate, channels, sources FROM flow
             WHERE device = ?1 AND slot = ?2 AND since <= ?3 ORDER BY since DESC LIMIT 1",
            params![id, slot, at],
            |r| {
                let list = |s: String| serde_json::from_str::<Vec<String>>(&s).unwrap_or_default();
                Ok(FlowInfo {
                    latency_us: r.get(0)?,
                    rate: r.get(1)?,
                    channels: list(r.get(2)?),
                    sources: list(r.get(3)?),
                })
            },
        )
        .optional()
    }

    /// Rolls completed seconds into minutes and minutes into hours (the
    /// last `window` seconds again, so a late write is counted), then drops
    /// what is past each tier's keep. `now` in unix seconds.
    pub fn rollup(&self, now: i64, window: i64) -> Result<(), String> {
        self.roll(now, window, now)
    }

    /// The rollup as of `at` (the window before it), with the prune edges
    /// of the real `now`.
    fn roll(&self, at: i64, window: i64, now: i64) -> Result<(), String> {
        let minutes = crate::tiers::minute_span(at, window, now, KEEP_SECONDS);
        let hours = crate::tiers::hour_span(at, window, now, KEEP_MINUTES);
        let db = self.conn();
        db.execute(
            "INSERT OR REPLACE INTO minute (device, slot, t, peak, sum, n, late)
             SELECT device, slot, t - t % 60, MAX(peak), SUM(peak), COUNT(*), SUM(late) FROM second
             WHERE t >= ?1 AND t < ?2 GROUP BY device, slot, t - t % 60",
            // Whole minutes only: a partial one would replace a complete row
            // (one starting before the window, or one the prune already cut).
            params![minutes.0, minutes.1],
        )
        .map_err(|e| format!("roll seconds: {e}"))?;
        db.execute(
            "INSERT OR REPLACE INTO hour (device, slot, t, peak, sum, n, late)
             SELECT device, slot, t - t % 3600, MAX(peak), SUM(sum), SUM(n), SUM(late) FROM minute
             WHERE t >= ?1 AND t < ?2 GROUP BY device, slot, t - t % 3600",
            // Whole hours only, likewise.
            params![hours.0, hours.1],
        )
        .map_err(|e| format!("roll minutes: {e}"))?;
        for (table, keep) in [
            ("second", KEEP_SECONDS),
            ("minute", KEEP_MINUTES),
            ("hour", KEEP_HOURS),
            ("bridge", KEEP_MINUTES),
            ("dsync", KEEP_MINUTES),
            ("video", KEEP_MINUTES),
            ("video_loss", KEEP_MINUTES),
            ("video_measured", KEEP_MINUTES),
        ] {
            db.execute(&format!("DELETE FROM {table} WHERE t < ?1"), [now - keep])
                .map_err(|e| format!("prune {table}: {e}"))?;
        }
        Ok(())
    }

    /// Rolls up everything left unrolled (seconds and minutes from before a
    /// restart or a stall, per device), an hour at a time so the store is
    /// never held long, then as [`Store::rollup`].
    pub fn catch_up(&self, now: i64) -> Result<(), String> {
        let since: Option<i64> = {
            let db = self.conn();
            // Per device: its first second past its last minute, and its
            // first minute past its last hour; the earliest of all.
            db.query_row(
                "SELECT MIN(f) FROM (
                     SELECT MAX(s.first, COALESCE(m.last + 60, s.first)) AS f
                     FROM (SELECT device, MIN(t) AS first FROM second GROUP BY device) s
                     LEFT JOIN (SELECT device, MAX(t) AS last FROM minute GROUP BY device) m ON m.device = s.device
                     UNION ALL
                     SELECT MAX(m.first, COALESCE(h.last + 3600, m.first))
                     FROM (SELECT device, MIN(t) AS first FROM minute GROUP BY device) m
                     LEFT JOIN (SELECT device, MAX(t) AS last FROM hour GROUP BY device) h ON h.device = m.device)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?
        };
        if let Some(since) = since.map(|t| t.max(now - KEEP_MINUTES)) {
            // From the hour holding the oldest unrolled row, an hour at a
            // time: each call rolls that hour's minutes, then its hour.
            for at in crate::tiers::catch_up_steps(since, now) {
                self.roll(at, crate::tiers::CATCH_UP_WINDOW, now)?;
            }
        }
        self.rollup(now, 600)
    }

    /// Every receiver with samples in the last hour before `now`: its peak
    /// against its flow's latency, its late packets over the hour, and a
    /// sparkline of the hour.
    pub fn overview(&self, now: i64) -> Result<api::Overview, String> {
        let hour = now - 3600;
        let step = 3600 / api::SPARK_POINTS;
        let db = self.conn();
        let mut out = api::Overview {
            now,
            receivers: Vec::new(),
        };
        let mut q = db
            .prepare(
                "SELECT d.name, d.id, COUNT(DISTINCT s.slot), MAX(s.t) FROM second s JOIN device d ON d.id = s.device
                 WHERE s.t > ?1 AND s.t <= ?2 GROUP BY d.id ORDER BY d.name COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let devices: Vec<(String, i64, u16, i64)> = q
            .query_map(params![hour, now], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let mut late_q = db
            .prepare_cached(
                "SELECT COALESCE(SUM(late), 0),
                        COUNT(DISTINCT CASE WHEN late > 0 THEN t END),
                        COUNT(DISTINCT CASE WHEN t > ?3 - 300 AND late > 0 THEN t END)
                 FROM second WHERE device = ?1 AND t > ?2 AND t <= ?3",
            )
            .map_err(|e| e.to_string())?;
        let mut per = db
            .prepare_cached(
                // Each second against the flow its slot carried at that
                // second: a slot re-patched within the hour keeps its old
                // samples on the old latency (0: no flow known).
                "SELECT s.slot, (s.t - ?2 - 1) / ?4 AS b, COALESCE(f.latency_us, 0),
                        MAX(s.peak), CAST(AVG(s.peak) AS INTEGER)
                 FROM second s LEFT JOIN flow f ON f.device = s.device AND f.slot = s.slot
                     AND f.since = (SELECT MAX(since) FROM flow
                                    WHERE device = s.device AND slot = s.slot AND since <= s.t)
                 WHERE s.device = ?1 AND s.t > ?2 AND s.t <= ?3 GROUP BY s.slot, b, f.since",
            )
            .map_err(|e| e.to_string())?;
        for (name, id, flows, last) in devices {
            let (late_1h, late_s_1h, late_s_5m): (i64, i64, i64) = late_q
                .query_row(params![id, hour, now], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .map_err(|e| e.to_string())?;
            let mut r = api::ReceiverSummary {
                device: name,
                flows,
                late_1h: u64::try_from(late_1h).unwrap_or(0),
                late_s_1h: u64::try_from(late_s_1h).unwrap_or(0),
                late_s_5m: u64::try_from(late_s_5m).unwrap_or(0),
                spark: vec![None; usize::try_from(api::SPARK_POINTS).unwrap_or(0)],
                age_s: Some(now - last),
                ..api::ReceiverSummary::default()
            };
            let rows = per
                .query_map(params![id, hour, now, step], |rw| {
                    Ok((
                        rw.get::<_, i64>(1)?,
                        rw.get::<_, u32>(2)?,
                        rw.get::<_, u32>(3)?,
                        rw.get::<_, u32>(4)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            // The flow closest to its latency (largest share); with no
            // latency known, the largest peak.
            let mut best: Option<(u32, u32)> = None;
            for row in rows {
                let (b, lat, peak, mean) = row.map_err(|e| e.to_string())?;
                let per_mille = |us: u32| {
                    if lat > 0 {
                        u32::try_from(u64::from(us) * 1000 / u64::from(lat)).unwrap_or(u32::MAX)
                    } else {
                        0
                    }
                };
                let share = per_mille(peak);
                if best.is_none_or(|(s, p)| (share, peak) > (s, p)) {
                    best = Some((share, peak));
                    r.peak_us = peak;
                    r.latency_us = lat;
                }
                if let Some(cell) = usize::try_from(b).ok().and_then(|i| r.spark.get_mut(i)) {
                    // The typical second (mean of the per-second peaks), as
                    // the chart draws it; the worst second is `peak_us`.
                    let typical = per_mille(mean);
                    *cell = Some(cell.map_or(typical, |c| c.max(typical)));
                }
            }
            out.receivers.push(r);
        }
        Ok(out)
    }

    /// Every connection (a receiver's flows from one source device) with
    /// samples in the last hour before `now`, and every bridge device read
    /// in the last five minutes (dcontroller #122).
    pub fn links(&self, now: i64) -> Result<api::Links, String> {
        // Keeps the peak closest to its latency: (share in ‰, peak, latency).
        fn keep_best(best: &mut Option<(u32, u32, u32)>, peak: u32, lat: u32) {
            let share = if lat > 0 {
                u32::try_from(u64::from(peak) * 1000 / u64::from(lat)).unwrap_or(u32::MAX)
            } else {
                0
            };
            if best.is_none_or(|(s, p, _)| (share, peak) > (s, p)) {
                *best = Some((share, peak, lat));
            }
        }
        let hour = now - 3600;
        // Whole minutes older than the hour come from the minute tier.
        let hour_floor = hour - hour.rem_euclid(60);
        // The Map's longest window (#200): nothing older is read.
        let six = now - 6 * 3600;
        let step = 3600 / api::SPARK_POINTS;
        let points = usize::try_from(api::SPARK_POINTS).unwrap_or(0);
        let db = self.conn();
        let mut out = api::Links {
            now,
            ..api::Links::default()
        };
        let mut q = db
            .prepare(
                "SELECT d.name, d.id FROM second s JOIN device d ON d.id = s.device
                 WHERE s.t > ?1 AND s.t <= ?2 GROUP BY d.id ORDER BY d.name COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let devices: Vec<(String, i64)> = q
            .query_map(params![hour, now], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        // Each stored value against the flow its slot carried then (before
        // a slot's first description: that description).
        const FLOW: &str = "LEFT JOIN flow f ON f.device = x.device AND f.slot = x.slot
            AND f.since = COALESCE(
                (SELECT MAX(since) FROM flow WHERE device = x.device AND slot = x.slot AND since <= x.t),
                (SELECT MIN(since) FROM flow WHERE device = x.device AND slot = x.slot))";
        let mut per = db
            .prepare_cached(&format!(
                "SELECT x.slot, COALESCE(f.since, 0), COALESCE(f.latency_us, 0), COALESCE(f.sources, '[]'),
                        CASE WHEN x.t > ?2 THEN (x.t - ?2 - 1) / ?4 ELSE -1 END AS b,
                        MAX(x.peak), SUM(x.peak), COUNT(*), SUM(x.late), MAX(x.t)
                 FROM second x {FLOW}
                 WHERE x.device = ?1 AND x.t >= ?5 AND x.t <= ?3 GROUP BY x.slot, b, f.since"
            ))
            .map_err(|e| e.to_string())?;
        let mut older = db
            .prepare_cached(&format!(
                "SELECT COALESCE(f.sources, '[]'), COALESCE(f.latency_us, 0), x.t >= ?4 AS recent,
                        SUM(x.late), MAX(x.peak)
                 FROM minute x {FLOW}
                 WHERE x.device = ?1 AND x.t >= ?2 AND x.t < ?3
                 GROUP BY f.sources, f.latency_us, recent"
            ))
            .map_err(|e| e.to_string())?;
        // Seconds with a late packet, per source (#130), over the Map's
        // windows (#200): two flows late in the same second count it once.
        let mut late_s = db
            .prepare_cached(&format!(
                "SELECT COALESCE(f.sources, '[]'), x.t FROM second x {FLOW}
                 WHERE x.device = ?1 AND x.t > ?2 AND x.t <= ?3 AND x.late > 0
                 GROUP BY f.sources, x.t"
            ))
            .map_err(|e| e.to_string())?;
        let source = |text: &str| -> String {
            let list: Vec<String> = serde_json::from_str(text).unwrap_or_default();
            if list.is_empty() {
                "?".to_owned()
            } else {
                list.join(", ")
            }
        };
        let count = |v: i64| u64::try_from(v).unwrap_or(0);
        for (name, id) in devices {
            // Per source: its summary, its flows (slot, since) and each
            // flow's sum and count of peaks.
            type Flows = Vec<((u16, i64), u64, u64)>;
            // The hour's best (share of the latency, peak), and each
            // window's best (share, peak, latency): 3 hours, 5 minutes and
            // 6 hours (#200).
            type Best = Option<(u32, u32, u32)>;
            type Found = (api::LinkSummary, Flows, Option<(u32, u32)>, [Best; 3]);
            let mut found: Vec<Found> = Vec::new();
            let rows = per
                .query_map(params![id, hour, now, step, hour_floor], |r| {
                    Ok((
                        (r.get::<_, u16>(0)?, r.get::<_, i64>(1)?),
                        r.get::<_, u32>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, u32>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (flow, lat, sources, b, peak, sum, n, late, last) =
                    row.map_err(|e| e.to_string())?;
                let from = source(&sources);
                let i = match found
                    .iter()
                    .position(|(l, _, _, _)| l.from.eq_ignore_ascii_case(&from))
                {
                    Some(i) => i,
                    None => {
                        found.push((
                            api::LinkSummary {
                                from,
                                to: name.clone(),
                                spark: vec![None; points],
                                ..api::LinkSummary::default()
                            },
                            Vec::new(),
                            None,
                            [None, None, None],
                        ));
                        found.len() - 1
                    }
                };
                let (l, flows, best, spans) = &mut found[i];
                // Everything in the second tier is inside 3 hours.
                l.late_3h += count(late);
                l.late_6h += count(late);
                for i in [0, 2] {
                    keep_best(&mut spans[i], peak, lat);
                }
                if b < 0 {
                    // The seconds between the minute tier and the hour.
                    continue;
                }
                l.late_1h += count(late);
                // The hour's last buckets are the last 5 minutes (#122).
                if b >= api::SPARK_POINTS - 300 / step {
                    l.late_5m += count(late);
                    keep_best(&mut spans[1], peak, lat);
                }
                l.age_s = Some(l.age_s.map_or(now - last, |a| a.min(now - last)));
                match flows.iter_mut().find(|(k, _, _)| *k == flow) {
                    Some((_, s, c)) => {
                        *s += count(sum);
                        *c += count(n);
                    }
                    None => flows.push((flow, count(sum), count(n))),
                }
                let per_mille = |us: u64| {
                    if lat > 0 {
                        u32::try_from(us * 1000 / u64::from(lat)).unwrap_or(u32::MAX)
                    } else {
                        0
                    }
                };
                let share = per_mille(u64::from(peak));
                if best.is_none_or(|(s, p)| (share, peak) > (s, p)) {
                    *best = Some((share, peak));
                    l.peak_us = peak;
                    l.latency_us = lat;
                }
                if let Some(cell) = usize::try_from(b).ok().and_then(|i| l.spark.get_mut(i)) {
                    let typical = per_mille(count(sum) / count(n).max(1));
                    *cell = Some(cell.map_or(typical, |c| c.max(typical)));
                }
            }
            let rows = older
                .query_map(params![id, six, hour_floor, now - 3 * 3600], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, u32>(4)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (sources, lat, recent, late, peak) = row.map_err(|e| e.to_string())?;
                let from = source(&sources);
                // A connection with nothing in the last hour is not listed.
                if let Some((l, _, _, spans)) = found
                    .iter_mut()
                    .find(|(l, _, _, _)| l.from.eq_ignore_ascii_case(&from))
                {
                    // Every row is inside the 6 hours.
                    l.late_6h += count(late);
                    keep_best(&mut spans[2], peak, lat);
                    if recent {
                        l.late_3h += count(late);
                        keep_best(&mut spans[0], peak, lat);
                    }
                }
            }
            let rows = late_s
                .query_map(params![id, six, now], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|e| e.to_string())?;
            // Per source: late seconds in 5 minutes, the hour, 3 and 6 hours.
            let mut seconds: Vec<(String, [u64; 4])> = Vec::new();
            for row in rows {
                let (text, t) = row.map_err(|e| e.to_string())?;
                let from = source(&text);
                let i = match seconds
                    .iter()
                    .position(|(f, _)| f.eq_ignore_ascii_case(&from))
                {
                    Some(i) => i,
                    None => {
                        seconds.push((from, [0; 4]));
                        seconds.len() - 1
                    }
                };
                for (n, span) in seconds[i].1.iter_mut().zip([300, 3600, 3 * 3600, 6 * 3600]) {
                    if t > now - span {
                        *n += 1;
                    }
                }
            }
            for (l, _, _, _) in &mut found {
                if let Some((_, [m5, h1, h3, h6])) = seconds
                    .iter()
                    .find(|(f, _)| f.eq_ignore_ascii_case(&l.from))
                {
                    l.late_s_5m = (*m5).min(300);
                    l.late_s_1h = (*h1).min(3600);
                    l.late_s_3h = (*h3).min(3 * 3600);
                    l.late_s_6h = (*h6).min(6 * 3600);
                }
            }
            for (mut l, flows, _, spans) in found {
                if flows.is_empty() {
                    continue;
                }
                if let Some((_, p, lat)) = spans[0] {
                    (l.peak_3h_us, l.latency_3h_us) = (p, lat);
                }
                if let Some((_, p, lat)) = spans[1] {
                    (l.peak_5m_us, l.latency_5m_us) = (p, lat);
                }
                if let Some((_, p, lat)) = spans[2] {
                    (l.peak_6h_us, l.latency_6h_us) = (p, lat);
                }
                l.flows = u16::try_from(flows.len()).unwrap_or(u16::MAX);
                l.typical_us = flows
                    .iter()
                    .map(|(_, s, c)| u32::try_from(s / (*c).max(1)).unwrap_or(u32::MAX))
                    .max()
                    .unwrap_or(0);
                out.links.push(l);
            }
        }
        out.links.sort_by(|a, b| {
            (a.to.to_lowercase(), a.from.to_lowercase())
                .cmp(&(b.to.to_lowercase(), b.from.to_lowercase()))
        });
        drop(per);
        drop(older);
        drop(late_s);
        drop(q);
        let mut q = db
            .prepare(
                "SELECT d.name FROM bridge b JOIN device d ON d.id = b.device
                 WHERE b.t > ?1 AND b.t <= ?2 GROUP BY d.id ORDER BY d.name COLLATE NOCASE",
            )
            .map_err(|e| e.to_string())?;
        let names: Vec<String> = q
            .query_map(params![now - 300, now], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        drop(q);
        drop(db);
        for device in names {
            let points = self.bridge_points(&device, hour, now)?;
            let Some(last) = points.last().cloned() else {
                continue;
            };
            // What a count grew by over the points read after `since`.
            let grown_since = |since: i64, count: fn(&api::BridgePoint) -> u64| -> u64 {
                points
                    .windows(2)
                    .filter(|w| w[1].t > since)
                    .map(|w| {
                        let (p, c) = (count(&w[0]), count(&w[1]));
                        // A restart (a new run, or a count that fell)
                        // counts its new value from zero.
                        if w[0].run_start_unix_ms != w[1].run_start_unix_ms || c < p {
                            c
                        } else {
                            c - p
                        }
                    })
                    .sum()
            };
            let grown = |count: fn(&api::BridgePoint) -> u64| grown_since(hour, count);
            let (to_3h, from_3h) = self.bridge_underruns(&device, now - 3 * 3600, now)?;
            let (to_6h, from_6h) = self.bridge_underruns(&device, now - 6 * 3600, now)?;
            out.bridges.push(api::BridgeSummary {
                device,
                to_asio_underruns_1h: grown(|p| p.to_asio_underruns),
                from_asio_underruns_1h: grown(|p| p.from_asio_underruns),
                to_asio_underruns_5m: grown_since(now - 300, |p| p.to_asio_underruns),
                from_asio_underruns_5m: grown_since(now - 300, |p| p.from_asio_underruns),
                to_asio_underruns_3h: to_3h,
                from_asio_underruns_3h: from_3h,
                to_asio_underruns_6h: to_6h,
                from_asio_underruns_6h: from_6h,
                last,
            });
        }
        Ok(out)
    }

    /// The history of `device` from `from` to `to` (unix seconds), asked
    /// at `now`. The range is clamped to what is kept (a year back, an hour
    /// ahead), so any request stays small.
    /// Every source device in the flow table (never pruned), first seen
    /// first, case aside.
    fn source_order(db: &Connection) -> rusqlite::Result<Vec<String>> {
        let mut q = db.prepare("SELECT sources FROM flow ORDER BY since, device, slot")?;
        let rows = q.query_map([], |r| r.get::<_, String>(0))?;
        let mut order: Vec<String> = Vec::new();
        for text in rows {
            let text = text?;
            let sources: Vec<String> = serde_json::from_str(&text).unwrap_or_else(|e| {
                warn!(sources = %text, error = %e, "history: flow sources not readable");
                Vec::new()
            });
            for s in sources {
                if !order.iter().any(|o| o.eq_ignore_ascii_case(&s)) {
                    order.push(s);
                }
            }
        }
        Ok(order)
    }

    pub fn history(
        &self,
        device: &str,
        from: i64,
        to: i64,
        now: i64,
    ) -> Result<api::History, String> {
        let (lo, hi) = (
            now.saturating_sub(KEEP_HOURS + 3600),
            now.saturating_add(3600),
        );
        let (from, to) = (from.min(to).clamp(lo, hi), from.max(to).clamp(lo, hi));
        let (tier, step) = plan(to - from, now - from);
        let mut out = api::History {
            device: device.to_owned(),
            from,
            to,
            step_s: step,
            tier_s: tier.unit_s(),
            ..api::History::default()
        };
        out.t = crate::tiers::buckets(from, to, step);
        let first = out.t.first().copied().unwrap_or(from);
        let db = self.conn();
        out.source_order = Self::source_order(&db).map_err(|e| e.to_string())?;
        let Some(id) = db
            .query_row(
                "SELECT id FROM device WHERE name = ?1 COLLATE NOCASE",
                [device],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        else {
            return Ok(out);
        };
        // Each stored value with the flow its slot carried at its time (the
        // `since` of that description; before the first one, the first one):
        // a slot whose flow changed in the range reads as one series per flow.
        let src = format!(
            "SELECT s.*, COALESCE(
                 (SELECT MAX(since) FROM flow WHERE device = ?1 AND slot = s.slot AND since <= s.t),
                 (SELECT MIN(since) FROM flow WHERE device = ?1 AND slot = s.slot), 0) AS seg
             FROM ({}) s",
            tier.source()
        );
        let mut q = db
            .prepare(&format!(
                "SELECT slot, seg, t - (t - ?2) % ?4 AS b, MAX(peak), SUM(sum), SUM(n), SUM(late)
                 FROM ({src}) WHERE t >= ?2 AND t <= ?3
                 GROUP BY slot, seg, b ORDER BY slot, seg, b"
            ))
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map(params![id, first, to, step], |r| {
                Ok((
                    (r.get::<_, u16>(0)?, r.get::<_, i64>(1)?),
                    r.get::<_, i64>(2)?,
                    r.get::<_, u32>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut flows: Vec<api::FlowHistory> = Vec::new();
        let mut sums: Vec<(i64, i64)> = Vec::new();
        let mut segs: Vec<i64> = Vec::new();
        for row in rows {
            let ((slot, seg), b, peak, s, cnt, late) = row.map_err(|e| e.to_string())?;
            if flows.last().is_none_or(|f| f.slot != slot) || segs.last() != Some(&seg) {
                let info = Self::flow_at(&db, id, slot, seg)
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                flows.push(api::FlowHistory {
                    slot,
                    latency_us: info.latency_us,
                    rate: info.rate,
                    channels: info.channels,
                    sources: info.sources,
                    max_us: vec![None; out.t.len()],
                    mean_us: vec![None; out.t.len()],
                    late: vec![0; out.t.len()],
                    ..api::FlowHistory::default()
                });
                sums.push((0, 0));
                segs.push(seg);
            }
            let (Some(f), Some(acc)) = (flows.last_mut(), sums.last_mut()) else {
                continue;
            };
            let Some(i) = usize::try_from((b - first) / step)
                .ok()
                .filter(|&i| i < out.t.len())
            else {
                continue;
            };
            let late = u64::try_from(late).unwrap_or(0);
            f.max_us[i] = Some(peak);
            f.mean_us[i] = (cnt > 0).then(|| u32::try_from(s / cnt).unwrap_or(u32::MAX));
            f.late[i] = late;
            f.peak_us = f.peak_us.max(peak);
            f.late_total += late;
            acc.0 += s;
            acc.1 += cnt;
        }
        // The distribution and the count past the latency, over the stored values.
        let mut values = db
            .prepare(&format!(
                "SELECT peak FROM ({src}) WHERE slot = ?2 AND seg = ?5 AND t >= ?3 AND t <= ?4"
            ))
            .map_err(|e| e.to_string())?;
        for ((f, (s, cnt)), seg) in flows.iter_mut().zip(sums).zip(segs) {
            f.avg_us = if cnt > 0 {
                u32::try_from(s / cnt).unwrap_or(u32::MAX)
            } else {
                0
            };
            let edges = api::latency_bins(f.latency_us);
            f.histogram = vec![0; edges.len() + 1];
            let vals = values
                .query_map(params![id, f.slot, first, to, seg], |r| r.get::<_, u32>(0))
                .map_err(|e| e.to_string())?;
            for v in vals {
                let v = v.map_err(|e| e.to_string())?;
                f.histogram[api::latency_bin(&edges, v)] += 1;
                if f.latency_us > 0 && v > f.latency_us {
                    f.over += 1;
                }
            }
        }
        out.flows = flows;
        Ok(out)
    }
}

#[cfg(test)]
mod bridge_tests {
    use super::*;

    fn point(t: i64, under: u64) -> api::BridgePoint {
        api::BridgePoint {
            t,
            latency_us: 1000,
            to_asio_target_us: 1000,
            from_asio_target_us: 1667,
            to_asio_converter_delay_us: 167,
            from_asio_converter_delay_us: 167,
            to_asio_underruns: under,
            from_asio_underruns: 0,
            to_asio_cause: "driver".into(),
            from_asio_cause: "none".into(),
            late_callbacks: 3,
            late_bins: vec![5, 4, 3, 2, 1, 0, 0, 1],
            run_start_unix_ms: 1_700_000_000_000,
            card_asio_to_dante_us: (t % 20 == 0).then_some(7300),
            card_dante_to_asio_us: (t % 20 == 0).then_some(7500),
            driver: (t % 20 == 0).then(|| "SoundGrid".to_owned()),
        }
    }

    #[test]
    fn links_name_each_bridge_read_lately_with_its_last_hours_underruns() {
        let st = Store::memory().unwrap();
        let now = 10_000;
        // An hour and more ago: 5 underruns already; then +2; a restart with 1.
        st.add_bridge("dsg", &point(now - 4000, 5)).unwrap();
        st.add_bridge("dsg", &point(now - 3000, 5)).unwrap();
        st.add_bridge("dsg", &point(now - 2000, 7)).unwrap();
        let mut again = point(now - 20, 1);
        again.run_start_unix_ms += 1;
        st.add_bridge("dsg", &again).unwrap();
        // Not read in the last five minutes: not a bridge now.
        st.add_bridge("old", &point(now - 400, 0)).unwrap();
        let l = st.links(now).unwrap();
        assert_eq!(l.bridges.len(), 1);
        let b = &l.bridges[0];
        assert_eq!(b.device, "dsg");
        assert_eq!(b.last, again);
        assert_eq!((b.to_asio_underruns_1h, b.from_asio_underruns_1h), (3, 0));
    }

    #[test]
    fn the_slices_older_rows_called_lost_move_to_their_own_column() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        for step in &MIGRATIONS[..20] {
            db.execute_batch(step).unwrap();
        }
        db.execute_batch(
            "INSERT INTO video (conn, t, latency_ms, lost, duplicated, skipped) VALUES
             ('jxs:a', 1, 70, 401, 2, 0), ('ndi:b', 1, 3, 5, 0, 0);",
        )
        .unwrap();
        db.execute_batch(MIGRATIONS[20]).unwrap();
        let row = |conn: &str| {
            db.query_row(
                "SELECT lost, slices, duplicated, recovered FROM video WHERE conn = ?1",
                [conn],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(row("jxs:a"), (0, 401, 2, None));
        assert_eq!(row("ndi:b"), (5, 0, 0, None));
    }

    #[test]
    fn a_database_from_before_the_alarms_opens_with_its_rows_and_takes_one() {
        // A site's DB (hundreds of MB) as the version before left it: the
        // step adds a table and its indexes, nothing it holds is written.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.db");
        let before = {
            let db = Connection::open(&path).unwrap();
            for step in &MIGRATIONS[..23] {
                db.execute_batch(step).unwrap();
            }
            db.pragma_update(None, "user_version", 23).unwrap();
            db.execute_batch(
                "INSERT INTO video (conn, t, latency_ms, lost, duplicated, skipped)
                 VALUES ('ndi:b', 100, 3, 5, 0, 0);",
            )
            .unwrap();
            let pages: i64 = db
                .pragma_query_value(None, "page_count", |r| r.get(0))
                .unwrap();
            pages
        };
        let st = Store::open(&path).unwrap();
        assert_eq!(st.video_windows("ndi:b", 100).unwrap()[0], (5, 0, 0));
        assert_eq!(st.open_alarms().unwrap(), []);
        let (at, pages): (i64, i64) = {
            let db = st.conn();
            (
                db.pragma_query_value(None, "user_version", |r| r.get(0))
                    .unwrap(),
                db.pragma_query_value(None, "page_count", |r| r.get(0))
                    .unwrap(),
            )
        };
        assert_eq!(at, 28);
        assert_eq!(pages, before + 7, "a page for each new table and index");
        let a = api::Alarm {
            key: "k".into(),
            words: "w".into(),
            last: "w".into(),
            project: "obs".into(),
            start: 1,
            end: None,
            reason: None,
            production: api::Production::On,
            read: None,
        };
        st.open_alarm(&a).unwrap();
        drop(st);
        // Open ones are there for the next start.
        assert_eq!(Store::open(&path).unwrap().open_alarms().unwrap(), [a]);
    }

    #[test]
    fn a_pcs_losses_are_read_back_the_next_day_and_pruned_with_the_minutes() {
        let st = Store::memory().unwrap();
        let now = 3_000_000;
        let l = api::VideoLoss {
            t: now,
            card: 55,
            queue: 890,
            queue_video: 894,
            busy_pct: Some(48.0),
            top: vec!["obs 24".into(), "python3 11".into()],
            ..api::VideoLoss::default()
        };
        // Given again at the next read: one row.
        for _ in 0..2 {
            st.add_video_losses("stream-pp", std::slice::from_ref(&l), Some((now - 50, now)))
                .unwrap();
        }
        // Its span grows with each read; a restart of the node starts one.
        st.add_video_losses("stream-pp", &[], Some((now - 50, now + 10)))
            .unwrap();
        st.add_video_losses("stream-pp", &[], Some((now + 40, now + 90)))
            .unwrap();
        assert_eq!(
            st.video_measured("stream-pp", now, now + 20).unwrap(),
            [(now - 50, now + 10)]
        );
        let day = now + 86_400;
        assert_eq!(st.video_losses("stream-pp", now - 10, day).unwrap(), [l]);
        assert!(st.video_losses("strih-pp", 0, day).unwrap().is_empty());
        st.rollup(now + KEEP_MINUTES + 1000, 3600).unwrap();
        assert!(st.video_losses("stream-pp", 0, day).unwrap().is_empty());
    }

    #[test]
    fn a_thinned_capture_point_keeps_the_time_its_reads_covered() {
        // Review 9 of PR #291: a chart point made of several reads covers
        // all their time.
        let p = |t, covered| api::VideoPoint {
            t,
            lost: 1,
            covered,
            ..api::VideoPoint::default()
        };
        let out = thin_video(
            vec![p(1, Some(10)), p(2, Some(600)), p(3, None), p(4, Some(10))],
            2,
        );
        assert_eq!(
            out.iter().map(|p| (p.lost, p.covered)).collect::<Vec<_>>(),
            [(2, Some(610)), (2, Some(10))]
        );
    }

    #[test]
    fn a_links_resend_counts_are_kept_thinned_and_none_stays_none() {
        let st = Store::memory().unwrap();
        for t in 0..4000 {
            // Published from the second half on.
            let resend = (t >= 2000).then_some(api::VideoResend {
                asked_packets: 1,
                asked_slices: 2,
                recovered: 3,
                too_late: 4,
            });
            let p = api::VideoPoint {
                t,
                slices: 5,
                resend,
                late: (t >= 2000).then_some(1),
                ..api::VideoPoint::default()
            };
            st.add_video("jxs:x", &p).unwrap();
        }
        let h = st.video("jxs:x", 0, 4000).unwrap();
        assert!(h.points.len() <= 1500);
        assert_eq!(h.points.first().unwrap().resend, None);
        assert_eq!(h.points.iter().map(|p| p.slices).sum::<u64>(), 20_000);
        assert_eq!(h.points.first().unwrap().late, None);
        assert_eq!(h.points.iter().filter_map(|p| p.late).sum::<u64>(), 2000);
        assert_eq!(st.video_before("jxs:x", 0).unwrap(), None);
        assert_eq!(st.video_before("jxs:x", 10).unwrap(), Some(9));
        assert_eq!(st.video_rows("jxs:x", 0, 4000, true).unwrap().len(), 2000);
        let mut all = api::VideoResend::default();
        h.points
            .iter()
            .filter_map(|p| p.resend)
            .for_each(|r| all += r);
        assert_eq!(
            (
                all.asked_packets,
                all.asked_slices,
                all.recovered,
                all.too_late
            ),
            (2000, 4000, 6000, 8000)
        );
    }

    #[test]
    fn a_video_connections_reads_sum_by_window_thin_keeping_their_frames_and_prune() {
        let st = Store::memory().unwrap();
        let now = 3_000_000;
        let p = |t: i64, lat: f64, lost: u64, dup: u64, skip: u64| api::VideoPoint {
            t,
            latency_ms: Some(lat),
            lost,
            duplicated: dup,
            skipped: skip,
            ..api::VideoPoint::default()
        };
        // 3000 reads 10 s apart over 8 h 20 min: frames lost 2 h ago and in
        // the last hour, duplicated 20 h ago (before the reads: one more).
        for i in 0..3000 {
            let t = now - 30_000 + i * 10;
            let (lost, dup) = match i {
                2280 => (3, 0),
                2950 => (1, 0),
                _ => (0, 0),
            };
            st.add_video(
                "jxs:cam3->strih",
                &p(t, 40.0 + (i % 3) as f64, lost, dup, 0),
            )
            .unwrap();
        }
        st.add_video("jxs:cam3->strih", &p(now - 20 * 3600, 40.0, 0, 5, 2))
            .unwrap();
        st.add_video("other", &p(now, 10.0, 9, 9, 9)).unwrap();
        let w = st.video_windows("jxs:cam3->strih", now).unwrap();
        // 5 minutes (the newest loss is 500 s old), the hour, 3 and 6 hours
        // (#200): the losses 2 h ago and in the hour, never the duplicates
        // 20 h ago (no window reaches a day).
        assert_eq!(w, [(0, 0, 0), (1, 0, 0), (4, 0, 0), (4, 0, 0)]);
        // 6 hours hold a loss 5 h old that 3 hours do not; none one 7 h old.
        st.add_video("six", &p(now - 7 * 3600, 1.0, 4, 0, 0))
            .unwrap();
        st.add_video("six", &p(now - 5 * 3600, 1.0, 2, 0, 0))
            .unwrap();
        st.add_video("six", &p(now - 100, 1.0, 1, 0, 0)).unwrap();
        let w = st.video_windows("six", now).unwrap();
        assert_eq!(w.map(|x| x.0), [1, 1, 1, 3], "5 min, 1 h, 3 h, 6 h");
        let spark = st.video_spark("jxs:cam3->strih", now).unwrap();
        assert_eq!(spark.len(), 60);
        assert!(spark.iter().flatten().all(|v| (40.0..=42.0).contains(v)));
        let h = st.video("jxs:cam3->strih", now - 24 * 3600, now).unwrap();
        assert!(h.points.len() <= 1500, "{}", h.points.len());
        // Thinned, no frame is lost on the way and the peak latency stays.
        assert_eq!(h.points.iter().map(|p| p.lost).sum::<u64>(), 4);
        assert_eq!(h.points.iter().map(|p| p.duplicated).sum::<u64>(), 5);
        assert!(h.points.iter().any(|p| p.latency_ms == Some(42.0)));
        st.rollup(now + KEEP_MINUTES + 20_000, 3600).unwrap();
        assert!(
            st.video("jxs:cam3->strih", 0, now)
                .unwrap()
                .points
                .is_empty()
        );
    }

    #[test]
    fn a_dsync_nodes_states_are_kept_thinned_with_their_lock_losses_and_pruned() {
        let st = Store::memory().unwrap();
        let now = 3_000_000;
        let point =
            |t: i64, answered: bool, locked: Option<bool>, err: Option<f64>| api::DsyncPoint {
                t,
                answered,
                locked,
                phase_error_us: err,
                mode: answered.then(|| "LOCK".to_owned()),
            };
        // 3000 states 10 s apart; one lost lock and one unanswered ask in
        // the middle, the largest phase error next to them.
        for i in 0..3000 {
            let t = now - 30_000 + i * 10;
            let p = match i {
                1201 => point(t, true, Some(false), Some(80.0)),
                1203 => point(t, false, None, None),
                _ => point(t, true, Some(true), Some(1.5)),
            };
            st.add_dsync("pc:8898", &p).unwrap();
        }
        // Another node's states are its own.
        st.add_dsync("other:8898", &point(now, true, Some(true), Some(0.5)))
            .unwrap();
        let h = st.dsync("pc:8898", now - 40_000, now).unwrap();
        assert_eq!(h.node, "pc:8898");
        assert!(h.points.len() <= 1500, "{}", h.points.len());
        assert!(h.points.windows(2).all(|w| w[0].t < w[1].t));
        // Thinned, the lock loss, the silence and the 80 µs survive.
        assert!(h.points.iter().any(|p| p.locked == Some(false)));
        assert!(h.points.iter().any(|p| !p.answered));
        assert!(h.points.iter().any(|p| p.phase_error_us == Some(80.0)));
        assert_eq!(h.points.last().unwrap().t, now - 10);
        // A short range is every state as stored.
        let one = st
            .dsync("pc:8898", now - 30_000 + 12_010, now - 30_000 + 12_030)
            .unwrap();
        assert_eq!(
            one.points.iter().map(|p| p.lost()).collect::<Vec<_>>(),
            [true, false, true]
        );
        assert_eq!(st.dsync("other:8898", 0, now).unwrap().points.len(), 1);
        // Kept as long as the minutes.
        st.rollup(now + KEEP_MINUTES + 20_000, 3600).unwrap();
        assert!(st.dsync("pc:8898", 0, now).unwrap().points.is_empty());
    }

    #[test]
    fn a_bridges_underruns_per_window_count_past_the_hour_and_across_a_restart() {
        let st = Store::memory().unwrap();
        let now = 100_000;
        // Older than 6 hours (#200): in no window.
        st.add_bridge("dsg", &point(now - 30_000, 4)).unwrap();
        // A window's first read is its base.
        st.add_bridge("dsg", &point(now - 20_000, 6)).unwrap();
        st.add_bridge("dsg", &point(now - 15_000, 7)).unwrap();
        st.add_bridge("dsg", &point(now - 9000, 8)).unwrap();
        st.add_bridge("dsg", &point(now - 3000, 9)).unwrap();
        let mut again = point(now - 20, 2);
        again.run_start_unix_ms += 1;
        st.add_bridge("dsg", &again).unwrap();
        let l = st.links(now).unwrap();
        let b = &l.bridges[0];
        // 6 hours: 6 to 9 (+3) and the restart's 2; 3 hours: 8 to 9 (+1)
        // and the 2; the hour: only the 2.
        assert_eq!((b.to_asio_underruns_6h, b.from_asio_underruns_6h), (5, 0));
        assert_eq!((b.to_asio_underruns_3h, b.from_asio_underruns_3h), (3, 0));
        assert_eq!(b.to_asio_underruns_1h, 2);
    }

    #[test]
    fn bridge_reads_come_back_as_stored_in_their_range_case_aside() {
        let st = Store::memory().unwrap();
        st.add_bridge("dsg", &point(100, 0)).unwrap();
        st.add_bridge("dsg", &point(110, 2)).unwrap();
        st.add_bridge("other", &point(110, 9)).unwrap();
        let b = st.bridge("DSG", 0, 105).unwrap();
        assert_eq!(b.points, vec![point(100, 0)]);
        let b = st.bridge("dsg", 0, 200).unwrap();
        assert_eq!(b.points, vec![point(100, 0), point(110, 2)]);
        assert!(st.bridge("nobody", 0, 200).unwrap().points.is_empty());
        // Pruned with the minutes.
        st.rollup(110 + KEEP_MINUTES + 1, 60).unwrap();
        assert!(st.bridge("dsg", 0, i64::MAX).unwrap().points.is_empty());
    }

    #[test]
    fn a_long_range_is_thinned_keeping_the_newest() {
        let rows: Vec<i64> = (0..10).collect();
        assert_eq!(thin(rows.clone(), 4), vec![0, 3, 6, 9]);
        assert_eq!(thin(rows.clone(), 10), rows);
        assert_eq!(
            *thin((0..3001).collect::<Vec<i64>>(), 1500).last().unwrap(),
            3000
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(slot: u16, t: i64, peak_us: u32, late: u32) -> Sample {
        Sample {
            slot,
            t,
            peak_us,
            late,
        }
    }

    fn flow(latency_us: u32) -> FlowInfo {
        FlowInfo {
            latency_us,
            rate: 48000,
            channels: vec!["In 1".into()],
            sources: vec!["desk".into()],
        }
    }

    #[test]
    fn a_device_listed_once_is_remembered_with_its_last_complete_record() {
        let st = Store::memory().unwrap();
        let dev = |name: &str, read: bool| api::Device {
            name: name.into(),
            model: Some("Box".into()),
            channels: read.then(api::Channels::default),
            ..api::Device::default()
        };
        st.remember(100, &[dev("desk", true), dev("obs-pc", true)])
            .unwrap();
        // Listed again, not read yet: the record stays, the time moves.
        st.remember(200, &[dev("OBS-PC", false)]).unwrap();
        let k = st.known().unwrap();
        assert_eq!(k.len(), 2);
        assert_eq!((k[1].0.name.as_str(), k[1].1), ("obs-pc", 200));
        assert!(k[1].0.channels.is_some());
        // Off the network: absent, with how long ago.
        let listed = [dev("desk", true)];
        let a = crate::known::absent(&st, &listed, 260);
        assert_eq!(a.len(), 1);
        assert_eq!(
            (a[0].device.name.as_str(), a[0].last_seen, a[0].ago_s),
            ("obs-pc", 200, 60)
        );
        // Forgotten, with its place.
        st.set_place("obs-pc", "FOH", None).unwrap();
        assert!(st.forget("OBS-PC").unwrap());
        assert!(!st.forget("obs-pc").unwrap());
        assert!(crate::known::absent(&st, &listed, 260).is_empty());
        assert!(st.places().unwrap().places.is_empty());
    }

    #[test]
    fn a_video_node_is_left_out_of_the_map_and_put_back() {
        let st = Store::memory().unwrap();
        assert!(st.left_out().unwrap().is_empty());
        assert!(st.set_left_out("cam2", true, 100, "owner").unwrap());
        // Once is enough, the case aside.
        assert!(!st.set_left_out("CAM2", true, 110, "owner").unwrap());
        assert!(st.set_left_out("cam9", true, 120, "owner").unwrap());
        assert_eq!(st.left_out().unwrap(), ["cam2", "cam9"]);
        assert!(st.set_left_out("Cam2", false, 130, "owner").unwrap());
        assert!(!st.set_left_out("cam2", false, 140, "owner").unwrap());
        assert_eq!(st.left_out().unwrap(), ["cam9"]);
    }

    #[test]
    fn a_renamed_device_is_not_absent_under_its_old_name() {
        let st = Store::memory().unwrap();
        let dev = |name: &str, address: &str, clock_id: &str| api::Device {
            name: name.into(),
            address: address.into(),
            clock: Some(api::Clock {
                id: clock_id.into(),
                ..api::Clock::default()
            }),
            ..api::Device::default()
        };
        st.remember(
            100,
            &[
                dev("listen", "10.0.0.5:4440", "aa:aa:aa:aa:aa:01"),
                dev("player", "10.0.0.6:4440", "aa:aa:aa:aa:aa:02"),
                dev("mixer", "10.0.0.7:4440", "aa:aa:aa:aa:aa:03"),
                dev("obs", "10.0.0.8:4440", "aa:aa:aa:aa:aa:04"),
            ],
        )
        .unwrap();
        let listed = [
            // The same box (address and clock id), renamed: not absent.
            dev("listen-room", "10.0.0.5:4440", "aa:aa:aa:aa:aa:01"),
            // Another device on the same host (same clock id, another
            // port): `player` is still gone.
            dev("player-2", "10.0.0.6:4442", "aa:aa:aa:aa:aa:02"),
            // Another box that took the old address: `mixer` is gone.
            dev("desk", "10.0.0.7:4440", "bb:bb:bb:bb:bb:03"),
            // Renamed and given another address (6.12, strih-obs became
            // strih-pp-obs on .202): the same clock id on the same port.
            dev("obs-pp", "10.0.0.20:4440", "aa:aa:aa:aa:aa:04"),
        ];
        let a = crate::known::absent(&st, &listed, 200);
        let names: Vec<&str> = a.iter().map(|a| a.device.name.as_str()).collect();
        assert_eq!(names, ["mixer", "player"]);
        // The renamed box remembered under its new name, then switched off:
        // it is absent once, under the name it was last seen with.
        st.remember(300, &listed).unwrap();
        let a = crate::known::absent(&st, &[], 400);
        let names: Vec<&str> = a.iter().map(|a| a.device.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "desk",
                "listen-room",
                "obs-pp",
                "player-2",
                "mixer",
                "player"
            ]
        );
    }

    #[test]
    fn a_device_keeps_its_place_and_a_place_its_position() {
        let st = Store::memory().unwrap();
        assert_eq!(st.places().unwrap(), api::Places::default());
        assert_eq!(st.set_place("desk", "FOH", None).unwrap(), None);
        assert_eq!(st.set_place("rack", "Stage", None).unwrap(), None);
        assert_eq!(st.set_place("amp", "FOH", None).unwrap(), None);
        let place = |d: &str, p: &str| api::Place {
            device: d.into(),
            place: p.into(),
            before: None,
        };
        let all = || st.places().unwrap().places;
        // FOH was used first: its devices first, as they came.
        assert_eq!(
            all(),
            [
                place("desk", "FOH"),
                place("amp", "FOH"),
                place("rack", "Stage")
            ]
        );
        assert_eq!(st.places().unwrap().names, ["FOH", "Stage"]);
        // Dragged: amp above desk. Set again with no position, it stays.
        // Sent to the end, it is last again.
        st.set_place("amp", "FOH", Some("desk")).unwrap();
        assert_eq!(all()[..2], [place("amp", "FOH"), place("desk", "FOH")]);
        st.set_place("amp", "FOH", None).unwrap();
        assert_eq!(all()[0], place("amp", "FOH"));
        st.set_place("amp", "FOH", Some("")).unwrap();
        assert_eq!(all()[..2], [place("desk", "FOH"), place("amp", "FOH")]);
        // Into another place before one of its devices.
        assert_eq!(
            st.set_place("amp", "Stage", Some("rack")).unwrap(),
            Some("FOH".into())
        );
        assert_eq!(
            all(),
            [
                place("desk", "FOH"),
                place("amp", "Stage"),
                place("rack", "Stage")
            ]
        );
        // Moved: the place before comes back. A place no device stands in
        // is not offered (a mistyped name goes with its last device), and
        // keeps its position for when it is back.
        assert_eq!(
            st.set_place("desk", "Stage", None).unwrap(),
            Some("FOH".into())
        );
        assert_eq!(st.set_place("amp", "", None).unwrap(), Some("Stage".into()));
        assert_eq!(st.set_place("amp", "", None).unwrap(), None);
        assert_eq!(all(), [place("rack", "Stage"), place("desk", "Stage")]);
        assert_eq!(st.places().unwrap().names, ["Stage"]);
        assert_eq!(st.set_place("amp", "FOH", None).unwrap(), None);
        assert_eq!(all()[0], place("amp", "FOH"));
        assert_eq!(st.places().unwrap().names, ["FOH", "Stage"]);
        // The places put in another order: Stage first; its devices lead.
        assert_eq!(st.order_place("Stage", "FOH").unwrap(), ["Stage", "FOH"]);
        assert_eq!(all()[0].place, "Stage");
        assert_eq!(all().last().unwrap(), &place("amp", "FOH"));
        // Last again; a place that does not exist is refused.
        assert_eq!(st.order_place("Stage", "").unwrap(), ["FOH", "Stage"]);
        assert!(st.order_place("Attic", "").is_err());
    }

    #[test]
    fn each_control_is_counted_with_all_its_values_its_days_and_its_first_and_last_use() {
        let st = Store::memory().unwrap();
        let now = 40_000_000;
        let ev = |control: &str, value: &str| api::ControlEvent {
            view: "map".into(),
            control: control.into(),
            value: value.into(),
            kind: "click".into(),
        };
        st.record_controls(now - 3 * 86_400, "owner", &[ev("map-range", "6 h")])
            .unwrap();
        st.record_controls(
            now - 86_400,
            "owner",
            &[ev("map-range", "1 h"), ev("map-range", "6 h")],
        )
        .unwrap();
        st.record_controls(
            now - 10,
            "owner",
            &[ev("map-range", "1 h"), ev("map-find", "")],
        )
        .unwrap();
        let u = st.usage(now, None).unwrap();
        // One row per control: every value's uses, the days (a day with
        // two values counts once), the first and the last use.
        assert_eq!(
            u.per_control,
            [
                api::ControlTotal {
                    control: "map-range".into(),
                    count: 4,
                    days: 3,
                    first: now - 3 * 86_400,
                    last: now - 10,
                },
                api::ControlTotal {
                    control: "map-find".into(),
                    count: 1,
                    days: 1,
                    first: now - 10,
                    last: now - 10,
                },
            ]
        );
        // Per value, its own first use.
        let six = u
            .controls
            .iter()
            .find(|c| c.control == "map-range" && c.value == "6 h")
            .unwrap();
        assert_eq!(
            (six.count, six.days, six.first, six.last),
            (2, 2, now - 3 * 86_400, now - 86_400)
        );
        // Only the days asked for: a use before them is not the first.
        let one = st.usage(now, Some(2)).unwrap();
        assert_eq!(one.per_control[0].first, now - 86_400);
    }

    #[test]
    fn each_control_and_value_is_counted_with_its_days_and_last_use() {
        let st = Store::memory().unwrap();
        let now = 40_000_000;
        let ev = |control: &str, value: &str| api::ControlEvent {
            view: "map".into(),
            control: control.into(),
            value: value.into(),
            kind: "click".into(),
        };
        // Over a year ago: dropped by the next record. 40 days ago: kept
        // (#200: a year), counted only when asked for more than 30 days.
        st.record_controls(now - 366 * 86_400, "owner", &[ev("map-range", "7 d")])
            .unwrap();
        st.record_controls(now - 40 * 86_400, "owner", &[ev("map-range", "24 h")])
            .unwrap();
        // Two days, one of them twice, and another value once.
        let n = st
            .record_controls(
                now - 86_400,
                "owner",
                &[ev("map-range", "1 h"), ev("map-range", "1 h")],
            )
            .unwrap();
        assert_eq!(n, 2);
        st.record_controls(
            now - 10,
            "local",
            &[
                ev("map-range", "1 h"),
                ev("map-problems", ""),
                // No control: nothing to count.
                ev("", "x"),
            ],
        )
        .unwrap();
        st.record_controls(now, "owner", &[ev("map-range", "5 min")])
            .unwrap();
        let got: Vec<(String, String, u64, u32, i64)> = st
            .usage(now, None)
            .unwrap()
            .controls
            .into_iter()
            .map(|c| (c.control, c.value, c.count, c.days, c.last))
            .collect();
        let row = |c: &str, v: &str, n, d, t| (c.to_owned(), v.to_owned(), n, d, t);
        assert_eq!(
            got,
            [
                row("map-range", "1 h", 3, 2, now - 10),
                row("map-range", "5 min", 1, 1, now),
                row("map-problems", "", 1, 1, now - 10),
            ]
        );
        // A batch past the limit keeps its first CONTROL_BATCH uses.
        let many = vec![ev("map-find", ""); CONTROL_BATCH + 5];
        assert_eq!(
            st.record_controls(now, "owner", &many).unwrap(),
            CONTROL_BATCH
        );
        // A year back: the 40-day-old use is there, the older one is gone.
        let year = st.usage(now, Some(365)).unwrap();
        assert_eq!(year.days, 365);
        let values: Vec<&str> = year
            .controls
            .iter()
            .filter(|c| c.control == "map-range")
            .map(|c| c.value.as_str())
            .collect();
        assert!(values.contains(&"24 h"), "{values:?}");
        assert!(!values.contains(&"7 d"), "{values:?}");
        // Past a year or below a day is clamped.
        assert_eq!(st.usage(now, Some(5000)).unwrap().days, USAGE_KEEP_DAYS);
        assert_eq!(st.usage(now, Some(0)).unwrap().days, 1);
    }

    #[test]
    fn what_is_opened_is_counted_the_most_first_and_old_use_drops() {
        let st = Store::memory().unwrap();
        let now = 40_000_000;
        let ev = |view: &str, target: &str| api::UseEvent {
            view: view.into(),
            target: target.into(),
            ..api::UseEvent::default()
        };
        st.record_use(now - 400 * 86_400, "owner", &ev("old", ""))
            .unwrap();
        st.record_use(now - 40 * 86_400, "owner", &ev("devices", ""))
            .unwrap();
        st.record_use(now - 100, "owner", &ev("map", "link/a/b"))
            .unwrap();
        st.record_use(now - 50, "owner", &ev("routing", ""))
            .unwrap();
        st.record_use(now - 10, "local", &ev("map", "link/a/b"))
            .unwrap();
        // A name past the limit is cut, not refused.
        st.record_use(now, "owner", &ev("map", &"x".repeat(500)))
            .unwrap();
        let u = st.usage(now, None).unwrap();
        assert_eq!(u.days, USAGE_DAYS);
        let got: Vec<(&str, &str, u64, i64)> = u
            .rows
            .iter()
            .map(|r| {
                (
                    r.view.as_str(),
                    &r.target[..r.target.len().min(8)],
                    r.count,
                    r.last,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("map", "link/a/b", 2, now - 10),
                ("map", "xxxxxxxx", 1, now),
                ("routing", "", 1, now - 50),
            ]
        );
        assert_eq!(u.rows[1].target.len(), USAGE_TEXT);
        // The 400-day-old use was dropped by the next record; the 40-day-old
        // one is kept (#200: a year) and counted over a year.
        let n: i64 = st
            .conn()
            .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 5);
        let year = st.usage(now, Some(365)).unwrap();
        assert!(year.rows.iter().any(|r| r.view == "devices"));
        assert!(!year.rows.iter().any(|r| r.view == "old"));
    }

    #[test]
    fn a_connections_late_seconds_count_each_second_of_the_hour_once() {
        let st = Store::memory().unwrap();
        let now = 2_000_000;
        let src = |s: &str| FlowInfo {
            sources: vec![s.into()],
            ..flow(1000)
        };
        st.set_flow("desk", 1, &src("player"), now - 90_000)
            .unwrap();
        st.set_flow("desk", 2, &src("player"), now - 90_000)
            .unwrap();
        st.set_flow("desk", 3, &src("video"), now - 90_000).unwrap();
        st.add(
            "desk",
            &[
                // Two hours ago: not this hour.
                s(1, now - 7200, 400, 5),
                // Both flows late in one second, then one more second.
                s(1, now - 100, 400, 2),
                s(2, now - 100, 400, 4),
                s(1, now - 50, 400, 1),
                s(2, now - 40, 400, 0),
                s(3, now - 30, 400, 0),
            ],
        )
        .unwrap();
        let l = st.links(now).unwrap();
        let by = |from: &str| l.links.iter().find(|x| x.from == from).unwrap();
        assert_eq!(by("player").late_s_1h, 2);
        assert_eq!(by("player").late_1h, 7);
        assert_eq!(by("video").late_s_1h, 0);
    }

    #[test]
    fn links_sum_a_receivers_flows_per_source_device() {
        let st = Store::memory().unwrap();
        let now = 2_000_000;
        let src = |s: &str, latency_us| FlowInfo {
            sources: vec![s.into()],
            ..flow(latency_us)
        };
        // desk hears two sources: player on two flows, video on one.
        st.set_flow("desk", 1, &src("player", 1000), now - 90_000)
            .unwrap();
        st.set_flow("desk", 2, &src("PLAYER", 2000), now - 90_000)
            .unwrap();
        st.set_flow("desk", 3, &src("video", 10_000), now - 90_000)
            .unwrap();
        st.add(
            "desk",
            &[
                // Eight hours ago: older than every window (#200), though
                // its peak would be the closest to its latency.
                s(1, now - 8 * 3600, 1990, 5),
                // Five hours ago: counts for 6 hours only.
                s(1, now - 5 * 3600, 400, 7),
                s(3, now - 5 * 3600, 400, 2),
                // The last hour.
                s(1, now - 1800, 300, 0),
                s(1, now - 1799, 500, 3),
                s(2, now - 1800, 1900, 0),
                s(3, now - 10, 4000, 1),
            ],
        )
        .unwrap();
        // The minute tier holds what is older than the hour.
        st.rollup(now, 9 * 3600).unwrap();
        let l = st.links(now).unwrap();
        assert_eq!(l.now, now);
        let names: Vec<(&str, &str)> = l
            .links
            .iter()
            .map(|x| (x.from.as_str(), x.to.as_str()))
            .collect();
        assert_eq!(names, [("player", "desk"), ("video", "desk")]);
        let p = &l.links[0];
        assert_eq!(p.flows, 2);
        // Slot 2 is closest to its latency: 1900 of 2000.
        assert_eq!((p.peak_us, p.latency_us), (1900, 2000));
        assert_eq!(p.typical_us, 1900);
        assert_eq!(p.late_1h, 3);
        // #142: 3 h holds the hour only (the other samples are 5 h old).
        assert_eq!(p.late_3h, 3);
        // Late seconds per window (#200): player was late 1799 s and 5 h
        // ago, video 10 s and 5 h ago; never 8 h ago.
        assert_eq!(
            (p.late_s_5m, p.late_s_1h, p.late_s_3h, p.late_s_6h),
            (0, 1, 1, 2)
        );
        // #122: nothing of player's came in the last 5 minutes; video's
        // late packet did, 10 s ago, with its peak of 4000 against 10 000.
        assert_eq!((p.late_5m, p.peak_5m_us, p.latency_5m_us), (0, 0, 0));
        let five = &l.links[1];
        assert_eq!(
            (five.late_5m, five.peak_5m_us, five.latency_5m_us),
            (1, 4000, 10_000)
        );
        assert_eq!((p.peak_3h_us, p.latency_3h_us), (1900, 2000));
        assert_eq!(p.age_s, Some(1799));
        assert_eq!(p.spark.len(), 60);
        assert_eq!(p.spark.iter().flatten().copied().max(), Some(950));
        let v = &l.links[1];
        assert_eq!((v.flows, v.peak_us, v.latency_us), (1, 4000, 10_000));
        assert_eq!(v.late_1h, 1);
        assert_eq!(v.late_3h, 1);
        assert_eq!(
            (v.late_s_5m, v.late_s_1h, v.late_s_3h, v.late_s_6h),
            (1, 1, 1, 2)
        );
        // #200: 6 hours hold the samples 5 h old that 3 hours leave out.
        assert_eq!((p.late_6h, v.late_6h), (10, 3));
        assert_eq!((p.peak_6h_us, p.latency_6h_us), (1900, 2000));
        assert_eq!((v.peak_6h_us, v.latency_6h_us), (4000, 10_000));
        // A receiver silent for the last hour has no connection listed.
        st.set_flow("amp", 1, &src("desk", 1000), now - 90_000)
            .unwrap();
        st.add("amp", &[s(1, now - 2 * 3600, 100, 0)]).unwrap();
        assert_eq!(st.links(now).unwrap().links.len(), 2);
        assert!(st.links(now).unwrap().bridges.is_empty());
    }

    #[test]
    fn source_devices_keep_their_first_seen_order_on_every_receiver() {
        let st = Store::memory().unwrap();
        let t0 = 1_000_000;
        let src = |s: &str, latency_us| FlowInfo {
            sources: vec![s.into()],
            ..flow(latency_us)
        };
        st.set_flow("desk", 1, &src("tascam", 1000), t0).unwrap();
        st.set_flow("desk", 2, &src("master", 1000), t0 + 10)
            .unwrap();
        st.set_flow("rack", 1, &src("MASTER", 1000), t0 + 20)
            .unwrap();
        st.set_flow("rack", 2, &src("band", 1000), t0 + 30).unwrap();
        let order = |device: &str| {
            st.history(device, t0, t0 + 60, t0 + 60)
                .unwrap()
                .source_order
        };
        assert_eq!(order("desk"), vec!["tascam", "master", "band"]);
        assert_eq!(order("rack"), order("desk"));
        assert_eq!(order("nobody"), order("desk"));
    }

    #[test]
    fn plan_picks_the_tier_by_span_and_keeps_the_buckets_few() {
        assert_eq!(plan(300, 0), (Tier::Second, 1));
        assert_eq!(plan(3600, 0), (Tier::Second, 3));
        assert_eq!(plan(2 * 3600, 0), (Tier::Second, 5));
        assert_eq!(plan(6 * 3600, 0), (Tier::Minute, 60));
        assert_eq!(plan(7 * 24 * 3600, 0), (Tier::Minute, 420));
        assert_eq!(plan(30 * 24 * 3600, 0), (Tier::Hour, 3600));
        assert_eq!(plan(365 * 24 * 3600, 0), (Tier::Hour, 6 * 3600));
        for span in [1, 59, 7200, 7201, 600_000, 31_536_000] {
            assert!(span / plan(span, 0).1 <= api::HISTORY_POINTS, "span {span}");
        }
    }

    #[test]
    fn seconds_come_back_bucketed_per_flow_with_the_flow_description() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        st.set_flow("desk", 1, &flow(1000), t0 - 10).unwrap();
        st.add(
            "desk",
            &[
                s(1, t0, 100, 0),
                s(1, t0 + 1, 300, 0),
                s(1, t0 + 2, 1200, 3),
                s(2, t0 + 1, 50, 0),
            ],
        )
        .unwrap();
        let h = st.history("desk", t0, t0 + 299, t0 + 299).unwrap();
        assert_eq!((h.tier_s, h.step_s), (1, 1));
        assert_eq!(h.t.len(), 300);
        assert_eq!(h.t[0], t0);
        assert_eq!(h.flows.len(), 2);
        let f = &h.flows[0];
        assert_eq!((f.slot, f.latency_us, f.rate), (1, 1000, 48000));
        assert_eq!(f.sources, vec!["desk".to_owned()]);
        assert_eq!(&f.max_us[..4], &[Some(100), Some(300), Some(1200), None]);
        assert_eq!(f.late[2], 3);
        assert_eq!(
            (f.peak_us, f.avg_us, f.late_total, f.over),
            (1200, 533, 3, 1)
        );
        assert_eq!(f.histogram.iter().sum::<u64>(), 3);
        assert_eq!(f.histogram[8], 1); // 1200 µs: past the 1000 µs latency
        // A slot with no description recorded reads latency 0.
        assert_eq!(h.flows[1].latency_us, 0);
        // An unknown device: the time axis, no flows.
        let none = st.history("nobody", t0, t0 + 59, t0 + 59).unwrap();
        assert!(none.flows.is_empty());
        assert_eq!(none.t.len(), 60);
    }

    #[test]
    fn a_slot_whose_flow_changed_in_the_range_reads_as_one_series_per_flow() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        let src = |s: &str, latency_us| FlowInfo {
            sources: vec![s.into()],
            ..flow(latency_us)
        };
        st.set_flow("desk", 1, &src("tascam", 1000), t0 - 10)
            .unwrap();
        st.set_flow("desk", 1, &src("master", 2000), t0 + 100)
            .unwrap();
        st.add(
            "desk",
            &[
                s(1, t0 + 1, 1500, 4),
                s(1, t0 + 99, 300, 0),
                s(1, t0 + 100, 2500, 7),
            ],
        )
        .unwrap();
        let h = st.history("desk", t0, t0 + 299, t0 + 299).unwrap();
        assert_eq!(h.flows.len(), 2);
        let (old, new) = (&h.flows[0], &h.flows[1]);
        // Each sample is under the flow the slot carried at its time.
        assert_eq!(
            (old.slot, old.sources.clone()),
            (1, vec!["tascam".to_owned()])
        );
        assert_eq!(old.latency_us, 1000);
        assert_eq!(
            (old.max_us[1], old.max_us[99], old.max_us[100]),
            (Some(1500), Some(300), None)
        );
        assert_eq!((old.peak_us, old.late_total, old.over), (1500, 4, 1));
        assert_eq!(old.histogram.iter().sum::<u64>(), 2);
        assert_eq!(
            (new.slot, new.sources.clone()),
            (1, vec!["master".to_owned()])
        );
        assert_eq!(new.latency_us, 2000);
        assert_eq!((new.max_us[1], new.max_us[100]), (None, Some(2500)));
        assert_eq!((new.peak_us, new.late_total, new.over), (2500, 7, 1));
        assert_eq!(new.histogram.iter().sum::<u64>(), 1);
    }

    #[test]
    fn samples_before_a_slots_first_description_take_that_description() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        st.add("desk", &[s(1, t0 + 1, 100, 0), s(1, t0 + 200, 100, 0)])
            .unwrap();
        st.set_flow("desk", 1, &flow(1000), t0 + 100).unwrap();
        let h = st.history("desk", t0, t0 + 299, t0 + 299).unwrap();
        assert_eq!(h.flows.len(), 1);
        assert_eq!(h.flows[0].latency_us, 1000);
        assert_eq!(h.flows[0].histogram.iter().sum::<u64>(), 2);
    }

    #[test]
    fn buckets_take_the_max_and_the_mean_of_their_seconds() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000; // a whole hour
        let samples: Vec<Sample> = (0..3600)
            .map(|k| s(1, t0 + k, (k % 10) as u32 * 10, 0))
            .collect();
        st.add("desk", &samples).unwrap();
        let h = st.history("desk", t0, t0 + 3599, t0 + 3599).unwrap();
        assert_eq!(h.step_s, 3);
        let f = &h.flows[0];
        // Bucket 0: seconds 0, 1, 2 -> peaks 0, 10, 20.
        assert_eq!((f.max_us[0], f.mean_us[0]), (Some(20), Some(10)));
        assert_eq!(f.peak_us, 90);
        assert_eq!(f.avg_us, 45);
    }

    #[test]
    fn longer_ranges_include_the_seconds_not_yet_rolled_up() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000; // a whole hour
        let samples: Vec<Sample> = (0..7200)
            .map(|k| s(1, t0 + k, if k == 7100 { 700 } else { 100 }, 0))
            .collect();
        st.add("desk", &samples).unwrap();
        // Nothing rolled up yet: a 6 h range still has every minute.
        let h = st
            .history("desk", t0, t0 + 6 * 3600, t0 + 6 * 3600)
            .unwrap();
        assert_eq!(h.tier_s, 60);
        assert_eq!(h.flows[0].max_us.iter().flatten().count(), 120);
        assert_eq!(h.flows[0].max_us[118], Some(700));
        // The first hour rolled up, the second not: both read, once each.
        st.rollup(t0 + 3600, 3600).unwrap();
        let h = st
            .history("desk", t0, t0 + 6 * 3600, t0 + 6 * 3600)
            .unwrap();
        assert_eq!(h.flows[0].max_us.iter().flatten().count(), 120);
        assert_eq!(h.flows[0].mean_us[0], Some(100));
        // A 30 day range: two hours, the second from not-yet-rolled seconds.
        let d = st
            .history("desk", t0, t0 + 30 * 24 * 3600, t0 + 30 * 24 * 3600)
            .unwrap();
        assert_eq!(d.tier_s, 3600);
        assert_eq!(&d.flows[0].max_us[..3], &[Some(100), Some(700), None]);
        assert_eq!(d.flows[0].histogram.iter().sum::<u64>(), 2);
    }

    #[test]
    fn rollup_feeds_minutes_and_hours_and_prunes_old_seconds() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000; // a whole hour
        let samples: Vec<Sample> = (0..7200)
            .map(|k| {
                s(
                    1,
                    t0 + k,
                    if k == 90 { 900 } else { 100 },
                    u32::from(k == 90),
                )
            })
            .collect();
        st.add("desk", &samples).unwrap();
        st.rollup(t0 + 7200, 7200).unwrap();
        // A 6 h range reads minutes: the minute holding second 90 has its peak.
        let h = st
            .history("desk", t0, t0 + 6 * 3600, t0 + 6 * 3600)
            .unwrap();
        assert_eq!((h.tier_s, h.step_s), (60, 60));
        let f = &h.flows[0];
        assert_eq!(f.max_us[1], Some(900));
        assert_eq!(f.mean_us[1], Some((59 * 100 + 900) / 60));
        assert_eq!(f.late[1], 1);
        assert_eq!(f.max_us[0], Some(100));
        assert_eq!(f.max_us.iter().flatten().count(), 120);
        // A 30 day range reads hours.
        let d = st
            .history("desk", t0, t0 + 30 * 24 * 3600, t0 + 30 * 24 * 3600)
            .unwrap();
        assert_eq!(d.tier_s, 3600);
        assert_eq!(d.flows[0].max_us[0], Some(900));
        assert_eq!(d.flows[0].late_total, 1);
        // A day later the seconds are gone, the minutes stay.
        st.rollup(t0 + 7200 + KEEP_SECONDS + 60, 60).unwrap();
        // Asked as of then, an old hour reads minutes: the seconds are gone.
        let later = t0 + 7200 + KEEP_SECONDS + 60;
        let gone = st.history("desk", t0, t0 + 3599, later).unwrap();
        assert_eq!(gone.tier_s, 60);
        let secs: i64 = st
            .conn()
            .query_row("SELECT COUNT(*) FROM second", [], |r| r.get(0))
            .unwrap();
        assert_eq!(secs, 0);
        let kept = st
            .history("desk", t0, t0 + 6 * 3600, t0 + 6 * 3600)
            .unwrap();
        assert_eq!(kept.flows[0].max_us[1], Some(900));
    }

    #[test]
    fn a_flow_description_is_stored_only_when_it_changes_and_read_as_of_the_range() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        st.set_flow("desk", 1, &flow(1000), t0).unwrap();
        st.set_flow("desk", 1, &flow(1000), t0 + 5).unwrap();
        st.set_flow("desk", 1, &flow(250), t0 + 100).unwrap();
        st.add("desk", &[s(1, t0 + 1, 100, 0), s(1, t0 + 101, 100, 0)])
            .unwrap();
        let count: i64 = st
            .conn()
            .query_row("SELECT COUNT(*) FROM flow", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            st.history("desk", t0, t0 + 50, t0 + 50).unwrap().flows[0].latency_us,
            1000
        );
        // Over both: each description holds its own samples.
        let both = st.history("desk", t0, t0 + 200, t0 + 200).unwrap();
        let lat: Vec<u32> = both.flows.iter().map(|f| f.latency_us).collect();
        assert_eq!(lat, vec![1000, 250]);
    }

    #[test]
    fn the_overview_sums_each_receiver_over_its_flows() {
        let st = Store::memory().unwrap();
        let now = 1_800_000_000;
        st.set_flow("stage", 1, &flow(1000), now - 7200).unwrap();
        st.set_flow("stage", 2, &flow(250), now - 7200).unwrap();
        st.add(
            "stage",
            &[
                s(1, now - 3599, 400, 0),
                s(2, now - 10, 200, 2),
                s(1, now - 10, 300, 1), // the same second: counted once
                s(1, now - 1000, 300, 4),
                s(1, now - 5, 300, 0),
                s(1, now - 5000, 100, 5), // over an hour ago: not counted
            ],
        )
        .unwrap();
        st.add("old", &[s(1, now - 5000, 100, 0)]).unwrap();
        let o = st.overview(now).unwrap();
        assert_eq!(o.now, now);
        assert_eq!(
            o.receivers.len(),
            1,
            "a receiver silent for an hour is left out"
        );
        let r = &o.receivers[0];
        assert_eq!(r.device, "stage");
        assert_eq!(r.flows, 2);
        // The flow closest to its latency: 200 of 250 µs (80 %), not 400 of 1000.
        assert_eq!((r.peak_us, r.latency_us), (200, 250));
        assert_eq!(r.late_1h, 7);
        // Seconds with late packets: two in the hour, one in the last 5 min.
        assert_eq!((r.late_s_1h, r.late_s_5m), (2, 1));
        assert_eq!(r.age_s, Some(5));
        assert_eq!(r.spark.len(), 60);
        assert_eq!(r.spark[0], Some(400)); // 400 of 1000 µs
        assert_eq!(r.spark[59], Some(800)); // 200 of 250 µs beats 300 of 1000
        assert_eq!(r.spark[30], None);
    }

    #[test]
    fn overview_sparkline_is_the_typical_second_as_the_chart() {
        // The chart draws the mean of the per-second peaks; the list's
        // sparkline must draw the same, or one rare second over the latency
        // shows as "exceeded" beside a chart under its line (#50).
        let st = Store::memory().unwrap();
        let now = 1_800_000_000;
        st.set_flow("iem", 1, &flow(250), now - 7200).unwrap();
        st.add(
            "iem",
            &[
                s(1, now - 3599, 150, 0),
                s(1, now - 3598, 150, 0),
                s(1, now - 3597, 300, 0), // one rare second past 250 µs
            ],
        )
        .unwrap();
        let r = &st.overview(now).unwrap().receivers[0];
        assert_eq!(
            r.spark[0],
            Some(800),
            "mean 200 of 250 µs, not the worst 300"
        );
        // The worst peak stays reported on its own.
        assert_eq!((r.peak_us, r.latency_us), (300, 250));
    }

    #[test]
    fn overview_sparkline_takes_the_latency_of_the_flow_at_that_time() {
        // A slot re-patched within the hour: its old samples belong to the
        // old flow's latency, not today's (#50: 2.2 ms of an 8.4 ms flow
        // read as 880 % of a 0.25 ms one).
        let st = Store::memory().unwrap();
        let now = 1_800_000_000;
        st.set_flow("iem", 1, &flow(8000), now - 7200).unwrap();
        st.set_flow("iem", 1, &flow(250), now - 1800).unwrap();
        st.add("iem", &[s(1, now - 3599, 2000, 0), s(1, now - 10, 200, 0)])
            .unwrap();
        let r = &st.overview(now).unwrap().receivers[0];
        assert_eq!(r.spark[0], Some(250), "2000 of the old 8000 µs");
        assert_eq!(r.spark[59], Some(800), "200 of today's 250 µs");
        assert_eq!((r.peak_us, r.latency_us), (200, 250));
    }

    #[test]
    fn device_names_match_case_aside() {
        // The recorder once stored samples under "stage-1" and flows under
        // "Stage-1": two device rows, and neither page found both.
        let st = Store::memory().unwrap();
        let now = 1_800_000_000;
        st.set_flow("Stage-1", 1, &flow(1000), now - 60).unwrap();
        st.add("stage-1", &[s(1, now - 5, 400, 0)]).unwrap();
        let ids: i64 = st
            .conn()
            .query_row("SELECT COUNT(*) FROM device", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ids, 1);
        let h = st.history("Stage-1", now - 60, now, now).unwrap();
        assert_eq!(h.flows[0].latency_us, 1000);
        assert_eq!(h.flows[0].peak_us, 400);
        assert_eq!(st.overview(now).unwrap().receivers[0].latency_us, 1000);
    }

    #[test]
    fn the_rollup_every_minute_keeps_whole_hours_and_minutes() {
        // The recorder rolls up every minute with a 600 s window; the hour
        // row must still hold all its 3600 seconds afterwards.
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000; // a whole hour
        let samples: Vec<Sample> = (0..7200).map(|k| s(1, t0 + k, 100, 1)).collect();
        st.add("desk", &samples).unwrap();
        for m in 1..=125 {
            st.rollup(t0 + m * 60 + 7, 600).unwrap();
        }
        let (n, late): (i64, i64) = st
            .conn()
            .query_row("SELECT n, late FROM hour WHERE t = ?1", [t0], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n, late), (3600, 3600));
        let mins: i64 = st
            .conn()
            .query_row("SELECT MIN(n) FROM minute", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mins, 60);
    }

    #[test]
    fn a_second_stored_twice_keeps_its_peak_and_adds_its_late_packets() {
        let st = Store::memory().unwrap();
        st.add("desk", &[s(1, 100, 700, 3)]).unwrap();
        st.add("desk", &[s(1, 100, 200, 2)]).unwrap();
        let (peak, late): (i64, i64) = st
            .conn()
            .query_row("SELECT peak, late FROM second", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((peak, late), (700, 5));
    }

    #[test]
    fn an_extreme_range_is_clamped_and_stays_small() {
        let st = Store::memory().unwrap();
        let now = 1_800_000_000;
        for (from, to) in [
            (i64::MIN, 0),
            (0, i64::MAX),
            (i64::MIN, i64::MAX),
            (now, now - 10),
        ] {
            let h = st.history("desk", from, to, now).unwrap();
            assert!(
                h.t.len() as i64 <= api::HISTORY_POINTS + 1,
                "{from}..{to}: {}",
                h.t.len()
            );
            assert!(
                h.from >= now - KEEP_HOURS - 3600 && h.to <= now + 3600,
                "{from}..{to}"
            );
        }
    }

    #[test]
    fn an_old_short_range_reads_a_tier_that_still_holds_it() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        let samples: Vec<Sample> = (0..3600).map(|k| s(1, t0 + k, 100, 0)).collect();
        st.add("desk", &samples).unwrap();
        st.rollup(t0 + 3600 + 60, 3600 + 60).unwrap();
        // Three days later the seconds are pruned; an hour from then reads minutes.
        let now = t0 + 3 * 24 * 3600;
        st.rollup(now, 60).unwrap();
        let h = st.history("desk", t0, t0 + 3599, now).unwrap();
        assert_eq!(h.tier_s, 60);
        assert_eq!(h.flows[0].max_us.iter().flatten().count(), 60);
    }

    #[test]
    fn seconds_left_from_before_a_restart_are_rolled_up_on_start() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        let samples: Vec<Sample> = (0..600).map(|k| s(1, t0 + k, 100, 0)).collect();
        st.add("desk", &samples).unwrap();
        // Back after an hour: a normal rollup covers only its window.
        let now = t0 + 3600;
        st.add("desk", &[s(1, now - 30, 100, 0)]).unwrap();
        st.catch_up(now).unwrap();
        let mins: i64 = st
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM minute WHERE t < ?1",
                [t0 + 600],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mins, 10);
    }

    #[test]
    fn a_rollup_near_the_prune_edge_never_replaces_a_whole_minute_with_a_part() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        let samples: Vec<Sample> = (0..120).map(|k| s(1, t0 + k, 100, 0)).collect();
        st.add("desk", &samples).unwrap();
        st.rollup(t0 + 180, 600).unwrap();
        // A day later, 30 s into the first minute: its first 30 seconds are
        // pruned; a catch-up over the whole day must leave the minute whole.
        let now = t0 + KEEP_SECONDS + 30;
        st.rollup(now, 600).unwrap(); // prunes the minute's first 30 seconds
        st.rollup(now, KEEP_SECONDS).unwrap();
        let n: i64 = st
            .conn()
            .query_row("SELECT n FROM minute WHERE t = ?1", [t0], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 60);
    }

    #[test]
    fn catch_up_reaches_each_devices_own_unrolled_seconds() {
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000;
        // B has seconds from before a two-hour stop; A has fresh minutes.
        st.add(
            "b",
            &(0..300).map(|k| s(1, t0 + k, 100, 0)).collect::<Vec<_>>(),
        )
        .unwrap();
        let now = t0 + 7200;
        st.add(
            "a",
            &(0..300)
                .map(|k| s(1, now - 400 + k, 100, 0))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        st.rollup(now, 600).unwrap();
        st.catch_up(now).unwrap();
        let b: i64 = st
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM minute m JOIN device d ON d.id = m.device WHERE d.name = 'b'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(b, 5);
    }

    #[test]
    fn device_rows_split_by_case_are_merged_by_the_schema() {
        // Databases written before the fix may hold "stage-1" and "Stage-1".
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(&format!("{}; PRAGMA user_version = 1;", MIGRATIONS[0]))
            .unwrap();
        db.execute_batch(
            "INSERT INTO device (id, name) VALUES (1, 'Stage-1'), (2, 'stage-1');
             INSERT INTO flow VALUES (1, 1, 10, 1000, 48000, '[]', '[]');
             INSERT INTO second VALUES (2, 1, 20, 400, 3), (1, 1, 20, 100, 1);",
        )
        .unwrap();
        let st = Store::with(db).unwrap();
        let ids: i64 = st
            .conn()
            .query_row("SELECT COUNT(*) FROM device", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ids, 1);
        let h = st.history("stage-1", 0, 100, 100).unwrap();
        assert_eq!(h.flows.len(), 1);
        assert_eq!((h.flows[0].latency_us, h.flows[0].peak_us), (1000, 400));
        // The schema refuses a second spelling from now on.
        assert!(
            st.conn()
                .execute("INSERT INTO device (name) VALUES ('STAGE-1')", [])
                .is_err()
        );
    }

    #[test]
    fn catch_up_builds_the_hours_left_from_before_a_long_stop() {
        // Stopped at :30 with minutes but no hour row; back three days later.
        let st = Store::memory().unwrap();
        let t0 = 1_800_000_000; // a whole hour
        st.add(
            "desk",
            &(0..1800).map(|k| s(1, t0 + k, 100, 1)).collect::<Vec<_>>(),
        )
        .unwrap();
        st.rollup(t0 + 1800, 1800).unwrap();
        let now = t0 + 3 * 24 * 3600;
        st.catch_up(now).unwrap();
        let (n, late): (i64, i64) = st
            .conn()
            .query_row("SELECT n, late FROM hour WHERE t = ?1", [t0], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n, late), (1800, 1800));
    }

    #[test]
    fn a_device_keeps_its_latest_spelling() {
        let st = Store::memory().unwrap();
        st.add("stage-1", &[s(1, 100, 1, 0)]).unwrap();
        st.add("Stage-1", &[s(1, 101, 1, 0)]).unwrap();
        let name: String = st
            .conn()
            .query_row("SELECT name FROM device", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "Stage-1");
        assert_eq!(st.overview(200).unwrap().receivers[0].device, "Stage-1");
    }

    #[test]
    fn time_indexes_serve_the_rollup_and_pruning() {
        let st = Store::memory().unwrap();
        let names: Vec<String> = st
            .conn()
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for i in ["hour_t", "minute_t", "second_t"] {
            assert!(names.contains(&i.to_owned()), "{i} in {names:?}");
        }
    }

    #[test]
    fn the_read_connection_reads_what_the_writer_stored_without_its_lock() {
        let dir = std::env::temp_dir().join(format!("dc-history-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let st = Store::open(&dir.join("h.db")).unwrap();
        st.add("desk", &[s(1, 1_800_000_000, 100, 0)]).unwrap();
        // The writer's lock held: the reader still answers.
        let _w = st.conn();
        let n: i64 = st
            .read_conn()
            .query_row("SELECT COUNT(*) FROM second", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        // It cannot write.
        assert!(st.read_conn().execute("DELETE FROM second", []).is_err());
        drop(_w);
        // Reads while the writer writes, from another thread, never fail.
        let st = std::sync::Arc::new(st);
        let w = std::sync::Arc::clone(&st);
        let writer = std::thread::spawn(move || {
            for i in 0..200 {
                w.add("desk", &[s(1, 1_800_000_001 + i, 100, 0)]).unwrap();
            }
        });
        for _ in 0..200 {
            let n: i64 = st
                .read_conn()
                .query_row("SELECT COUNT(*) FROM second", [], |r| r.get(0))
                .unwrap();
            assert!(n >= 1);
        }
        writer.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_schema_is_migrated_once_and_survives_a_reopen() {
        let dir = std::env::temp_dir().join(format!("dc-history-{}", std::process::id()));
        let path = dir.join("h.db");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let st = Store::open(&path).unwrap();
            st.add("desk", &[s(1, 1_800_000_000, 100, 0)]).unwrap();
        }
        let st = Store::open(&path).unwrap();
        let v: i64 = st
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, i64::try_from(MIGRATIONS.len()).unwrap());
        assert_eq!(
            st.history("desk", 1_800_000_000, 1_800_000_010, 1_800_000_010)
                .unwrap()
                .flows
                .len(),
            1
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
