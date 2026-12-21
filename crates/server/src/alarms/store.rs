//! The alarms' rows in the history DB (#259 step 5): one per alarm, written
//! at its start and at its end, nothing in between; and the pictures lost
//! in the Map's newest window, read in one go for every line.

use std::collections::HashMap;

use dcontroller_api as api;
use rusqlite::{Row, params};

use crate::history::Store;

/// Schema step 24, applied by `history::Store` with the other steps: a new
/// table only (a site's DB holds hundreds of MB). `over` is the end, NULL
/// while the alarm is open, at most one open per key; `judged` when the
/// judge last looked at it while open (written once a minute).
pub const SCHEMA: &str = "CREATE TABLE alarm (id INTEGER PRIMARY KEY, key TEXT NOT NULL,
         start INTEGER NOT NULL, over INTEGER, words TEXT NOT NULL, last TEXT NOT NULL,
         reason TEXT, project TEXT NOT NULL, production TEXT NOT NULL, judged INTEGER);
     CREATE UNIQUE INDEX alarm_open ON alarm (key) WHERE over IS NULL;
     CREATE INDEX alarm_over ON alarm (over);";

/// How long an ended alarm is kept, seconds: as the hours of the latency
/// history.
pub const KEEP_S: i64 = crate::history::KEEP_HOURS;
/// The Map's newest window, seconds: what a line's and a camera's loss is
/// judged over.
pub const WINDOW_S: i64 = 300;

/// What was lost in the window: pictures lost, duplicated and skipped, and
/// the time a camera's reads of it covered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lost {
    pub lost: u64,
    /// Pictures OBS took too late, and those that never arrived (#283).
    pub late: u64,
    pub nothing: u64,
    pub duplicated: u64,
    pub skipped: u64,
    pub covered: u64,
    /// The newest read stored in the window, whatever counts (unix).
    pub newest: i64,
}

/// The reads of the window that count: those after `all`, and of a
/// connection in `of` after its own time there (unix seconds).
#[derive(Debug, Default)]
pub struct After {
    pub all: i64,
    pub of: HashMap<String, i64>,
}

/// [`Store::losses`]' query: a few hundred rows by the index on the time
/// (a site keeps 30 days of them), summed here since each line counts from
/// its own time.
const LOSSES: &str = "SELECT conn, t, lost, duplicated, skipped, COALESCE(covered, 0),
         COALESCE(late, 0), COALESCE(no_packet, 0)
     FROM video WHERE t > ?1 AND t <= ?2";

const FIELDS: &str = "key, words, last, project, start, over, reason, production";

fn alarm(r: &Row<'_>) -> rusqlite::Result<api::Alarm> {
    Ok(api::Alarm {
        key: r.get(0)?,
        words: r.get(1)?,
        last: r.get(2)?,
        project: r.get(3)?,
        start: r.get(4)?,
        end: r.get(5)?,
        reason: r.get(6)?,
        // A word of a newer version: nobody knows here.
        production: api::Production::of(&r.get::<_, String>(7)?)
            .unwrap_or(api::Production::Unknown),
        read: None,
    })
}

impl Store {
    /// The judge looked at `at` with these alarms open: what their end is
    /// when the server stops and they are over by its next start.
    pub fn judged(&self, at: i64) -> Result<(), String> {
        self.conn()
            .execute("UPDATE alarm SET judged = ?1 WHERE over IS NULL", [at])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// When the judge last looked at the open alarms, as stored.
    pub fn last_judged(&self) -> Result<Option<i64>, String> {
        self.conn()
            .query_row(
                "SELECT MAX(judged) FROM alarm WHERE over IS NULL",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// An alarm started, judged at its start. One open under its key
    /// already keeps its row.
    pub fn open_alarm(&self, a: &api::Alarm) -> Result<(), String> {
        self.conn()
            .execute(
                "INSERT OR IGNORE INTO alarm (key, start, words, last, project, production, judged)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?2)",
                params![
                    a.key,
                    a.start,
                    a.words,
                    a.last,
                    a.project,
                    a.production.word()
                ],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// An alarm ended (`a.end`); those that ended more than [`KEEP_S`]
    /// before it go.
    pub fn end_alarm(&self, a: &api::Alarm) -> Result<(), String> {
        let end = a.end.unwrap_or(a.start);
        let db = self.conn();
        db.execute(
            "UPDATE alarm SET over = ?2, last = ?3, reason = ?4 WHERE key = ?1 AND over IS NULL",
            params![a.key, end, a.last, a.reason],
        )
        .map_err(|e| e.to_string())?;
        db.execute("DELETE FROM alarm WHERE over < ?1", [end - KEEP_S])
            .map(|_| ())
            .map_err(|e| format!("prune: {e}"))
    }

    /// The alarms no end was written of.
    pub fn open_alarms(&self) -> Result<Vec<api::Alarm>, String> {
        let db = self.conn();
        let mut q = db
            .prepare(&format!(
                "SELECT {FIELDS} FROM alarm WHERE over IS NULL ORDER BY start DESC, id DESC"
            ))
            .map_err(|e| e.to_string())?;
        q.query_map([], alarm)
            .and_then(|rows| rows.collect())
            .map_err(|e| e.to_string())
    }

    /// The newest `most` alarms that ended at `since` or later.
    pub fn ended_alarms(&self, since: i64, most: usize) -> Result<Vec<api::Alarm>, String> {
        let db = self.read_conn();
        let mut q = db
            .prepare(&format!(
                "SELECT {FIELDS} FROM alarm WHERE over >= ?1 ORDER BY over DESC, id DESC LIMIT ?2"
            ))
            .map_err(|e| e.to_string())?;
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        q.query_map([since, most], alarm)
            .and_then(|rows| rows.collect())
            .map_err(|e| e.to_string())
    }

    /// What every video connection and every camera's capture
    /// (`video::capture_id`) lost in the Map's newest window before `now`,
    /// from the stored reads `/api/video` sums, in one query; only the
    /// reads that count ([`After`]).
    pub fn losses(&self, now: i64, after: &After) -> Result<HashMap<String, Lost>, String> {
        let db = self.read_conn();
        let mut q = db.prepare_cached(LOSSES).map_err(|e| e.to_string())?;
        let rows = q
            .query_map([now - WINDOW_S, now], |r| {
                let u = |k| r.get::<_, i64>(k).map(|v| u64::try_from(v).unwrap_or(0));
                let l = Lost {
                    lost: u(2)?,
                    duplicated: u(3)?,
                    skipped: u(4)?,
                    covered: u(5)?,
                    late: u(6)?,
                    nothing: u(7)?,
                    ..Lost::default()
                };
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, l))
            })
            .map_err(|e| e.to_string())?;
        let mut out: HashMap<String, Lost> = HashMap::new();
        for row in rows {
            let (conn, t, l) = row.map_err(|e| e.to_string())?;
            let sum = out.entry(conn.clone()).or_default();
            sum.newest = sum.newest.max(t);
            if t <= after.all || after.of.get(&conn).is_some_and(|a| t <= *a) {
                continue;
            }
            sum.lost += l.lost;
            sum.late += l.late;
            sum.nothing += l.nothing;
            sum.duplicated += l.duplicated;
            sum.skipped += l.skipped;
            sum.covered += l.covered;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(key: &str, start: i64) -> api::Alarm {
        api::Alarm {
            key: key.into(),
            words: format!("{key} wrong"),
            last: format!("{key} wrong"),
            project: "obs".into(),
            start,
            end: None,
            reason: None,
            production: api::Production::On,
            read: None,
        }
    }

    fn ended(key: &str, start: i64, end: i64) -> api::Alarm {
        api::Alarm {
            end: Some(end),
            last: format!("{key} worse"),
            reason: Some("over".into()),
            ..a(key, start)
        }
    }

    #[test]
    fn an_alarm_is_one_row_open_until_its_end_is_written() {
        let st = Store::memory().unwrap();
        st.open_alarm(&a("x", 100)).unwrap();
        // Started again while open: its row stays as it is.
        st.open_alarm(&a("x", 900)).unwrap();
        st.open_alarm(&a("y", 200)).unwrap();
        assert_eq!(st.open_alarms().unwrap(), [a("y", 200), a("x", 100)]);
        assert_eq!(st.ended_alarms(0, 10).unwrap(), []);
        st.end_alarm(&ended("x", 100, 400)).unwrap();
        assert_eq!(st.open_alarms().unwrap(), [a("y", 200)]);
        assert_eq!(st.ended_alarms(0, 10).unwrap(), [ended("x", 100, 400)]);
        // The same thing wrong again is another row; its end is its own.
        st.open_alarm(&a("x", 500)).unwrap();
        st.end_alarm(&ended("x", 500, 600)).unwrap();
        assert_eq!(
            st.ended_alarms(0, 10).unwrap(),
            [ended("x", 500, 600), ended("x", 100, 400)]
        );
        // Newest first, from the time asked on, at most the count asked.
        assert_eq!(st.ended_alarms(401, 10).unwrap().len(), 1);
        assert_eq!(st.ended_alarms(400, 10).unwrap().len(), 2);
        assert_eq!(st.ended_alarms(0, 1).unwrap(), [ended("x", 500, 600)]);
    }

    #[test]
    fn when_the_judge_last_looked_at_the_open_alarms_is_kept_for_the_next_start() {
        let st = Store::memory().unwrap();
        assert_eq!(st.last_judged().unwrap(), None);
        st.open_alarm(&a("x", 100)).unwrap();
        st.open_alarm(&a("y", 200)).unwrap();
        st.judged(500).unwrap();
        assert_eq!(st.last_judged().unwrap(), Some(500));
        st.end_alarm(&ended("x", 100, 600)).unwrap();
        st.judged(700).unwrap();
        assert_eq!(st.last_judged().unwrap(), Some(700));
        // Over ones keep the time they had.
        let judged: Option<i64> = st
            .conn()
            .query_row("SELECT judged FROM alarm WHERE key = 'x'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(judged, Some(500));
        st.end_alarm(&ended("y", 200, 800)).unwrap();
        assert_eq!(st.last_judged().unwrap(), None, "none open");
    }

    #[test]
    fn an_alarm_over_for_a_year_goes_and_an_open_one_never_does() {
        let st = Store::memory().unwrap();
        st.open_alarm(&a("old", 100)).unwrap();
        st.end_alarm(&ended("old", 100, 200)).unwrap();
        st.open_alarm(&a("open", 100)).unwrap();
        st.open_alarm(&a("new", 300)).unwrap();
        st.end_alarm(&ended("new", 300, 200 + KEEP_S)).unwrap();
        assert_eq!(st.ended_alarms(0, 10).unwrap().len(), 2);
        st.open_alarm(&a("new", 400)).unwrap();
        st.end_alarm(&ended("new", 400, 201 + KEEP_S)).unwrap();
        let keys = |v: Vec<api::Alarm>| v.into_iter().map(|a| a.key).collect::<Vec<_>>();
        assert_eq!(keys(st.ended_alarms(0, 10).unwrap()), ["new", "new"]);
        assert_eq!(keys(st.open_alarms().unwrap()), ["open"]);
    }

    #[test]
    fn the_losses_are_the_maps_newest_window_read_by_the_time_index() {
        let st = Store::memory().unwrap();
        let p = |t, lost, covered| api::VideoPoint {
            t,
            lost,
            duplicated: 2,
            skipped: 1,
            covered,
            ..api::VideoPoint::default()
        };
        st.add_video("line", &p(700, 50, None)).unwrap();
        st.add_video("line", &p(701, 3, None)).unwrap();
        st.add_video("line", &p(1000, 4, None)).unwrap();
        st.add_video("line", &p(1001, 80, None)).unwrap();
        st.add_video("capture:cam2", &p(990, 6, Some(10))).unwrap();
        let l = st.losses(1000, &After::default()).unwrap();
        let line = Lost {
            lost: 7,
            duplicated: 4,
            skipped: 2,
            covered: 0,
            newest: 1000,
            ..Lost::default()
        };
        assert_eq!(l["line"], line);
        assert_eq!((l["capture:cam2"].lost, l["capture:cam2"].covered), (6, 10));
        // The figures `/api/video` gives the Map.
        assert_eq!(st.video_windows("line", 1000).unwrap()[0], (7, 4, 2));
        // Only what came after a time given, of all or of one.
        let after = |all, of: &[(&str, i64)]| After {
            all,
            of: of.iter().map(|(k, t)| ((*k).to_owned(), *t)).collect(),
        };
        let lost = |a: &After| {
            let l = st.losses(1000, a).unwrap();
            ["line", "capture:cam2"].map(|k| l.get(k).map(|l| l.lost))
        };
        assert_eq!(lost(&after(701, &[])), [Some(4), Some(6)]);
        assert_eq!(lost(&after(0, &[("line", 701)])), [Some(4), Some(6)]);
        // Read, nothing of it counts: there, with nothing lost.
        assert_eq!(
            lost(&after(0, &[("capture:cam2", 990)])),
            [Some(7), Some(0)]
        );
        let plan: Vec<String> = st
            .conn()
            .prepare(&format!("EXPLAIN QUERY PLAN {LOSSES}"))
            .unwrap()
            .query_map([700, 1000], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|s| s.contains("SEARCH video USING INDEX video_t (t>? AND t<?)")),
            "{plan:?}"
        );
    }
}
