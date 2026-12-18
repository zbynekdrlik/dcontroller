//! The on-demand rig test (#259 step 3, owner 18.12.2026: "vzdy vsetko
//! pozapiname a dam test, a na poziadanie dostanem report ci je vsetko pod
//! zatazou ok alebo je nejaky problem a aky"): the operator starts the
//! venue's test in the box's page and later reads one report. The test runs
//! on dev1's rig server; the box's server forwards the start and reads the
//! runs back, this box's venue only. Times are unix seconds, read by the
//! server from the rig server's RFC 3339.

use serde::{Deserialize, Serialize};

/// `POST /api/rigtest/start`: run this box's venue's test for `minutes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    pub minutes: u32,
}

/// Its answer, always a 200: `ok` with the run's `id`, else the refusal in
/// words (the rig server's own, or why nothing was sent).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub message: String,
}

/// `GET /api/rigtest`: this box's venue's tests, as the rig server lists
/// them. `venue` is `None` on a box with no rig test (`error` says so);
/// `error` is set too when the rig server did not answer, with nothing
/// listed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tests {
    pub venue: Option<String>,
    pub running: Vec<Running>,
    /// The finished runs' reports, newest first.
    pub runs: Vec<Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A test running now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub id: String,
    pub venue: String,
    pub minutes: u32,
    /// Unix seconds; `None` when the rig server's time did not read.
    pub started: Option<i64>,
}

/// A finished run's one report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub id: String,
    pub venue: String,
    pub minutes: u32,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    /// `pass` (all OK under load), `fail` (a problem, named in its step's
    /// lines) or `error` (the test itself could not run).
    pub verdict: String,
    /// In the order the test ran them.
    pub steps: Vec<Step>,
}

/// One step of a run, each a part of the report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub step: String,
    pub ok: bool,
    pub lines: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_reads_with_its_fields_missing_and_a_reply_without_an_id_drops_it() {
        let r: Report = serde_json::from_str(r#"{"id": "pp-1", "verdict": "fail"}"#).unwrap();
        assert_eq!(r.id, "pp-1");
        assert_eq!((r.started, r.ended, r.steps.len()), (None, None, 0));
        let t: Tests = serde_json::from_str("{}").unwrap();
        assert_eq!(t, Tests::default());
        let none = serde_json::to_value(Reply {
            message: "no rig test on this box".into(),
            ..Reply::default()
        })
        .unwrap();
        assert_eq!(
            none,
            serde_json::json!({"ok": false, "message": "no rig test on this box"})
        );
    }
}
