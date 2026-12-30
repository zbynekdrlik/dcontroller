//! The on-demand rig test (#259 step 3, owner 18.12.2026: "vzdy vsetko
//! pozapiname a dam test, a na poziadanie dostanem report ci je vsetko pod
//! zatazou ok alebo je nejaky problem a aky"): the operator starts the
//! venue's test in the box's page and later reads one report. The test runs
//! on dev1's rig server; the box's server forwards the start and reads the
//! runs back, this box's venue only. Times are unix seconds, read by the
//! server from the rig server's RFC 3339.

use serde::{Deserialize, Serialize};

/// What runs: the venue's test under the event's load, or its check (step
/// 4), which reads the venue in about a minute and changes nothing on it, or
/// the strih's JPEG XS inputs put back on their declared cameras.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Test,
    Check,
    Cameras,
    /// A run of a kind of a newer rig server; `other_kind` says its word.
    /// Never started from here.
    Other,
}

/// Where an input of the strih's OBS is set: its camera, its port and the
/// one address it takes pictures from (empty: any); `None`: not read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputOn {
    pub camera: Option<u32>,
    pub port: Option<u32>,
    pub sender: Option<String>,
}

/// An input of the strih a check found set otherwise than declared: as it
/// stood, and both in the rig server's words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WrongInput {
    pub input: String,
    pub was: InputOn,
    pub from: String,
    pub to: String,
}

impl std::fmt::Display for WrongInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {} \u{2192} {}", self.input, self.from, self.to)
    }
}

/// `POST /api/rigtest/start`: run this box's venue's test for `minutes`,
/// its check, or put its cameras back (`minutes` left out for both).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    pub kind: Kind,
    pub minutes: u32,
    /// What putting the cameras back changes, as it was confirmed: only
    /// these inputs, and only while they stand as they say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<WrongInput>,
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
    /// Who holds the venue now, the earliest first; empty: it is free.
    /// `None`: not read, never to be shown as free (`lease_error` says why
    /// when the rig server answered, else `error`).
    pub lease: Option<Vec<Holder>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease_error: Option<String>,
    /// Who comes next on the venue, the earliest first: the bookings of the
    /// rig that are not in use yet. Empty too when the lease is not read.
    pub next: Vec<Planned>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A holder of the venue's lease, or of a part of it. A text the rig server
/// could not read is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Holder {
    /// Who holds it: a project's `owner/name`.
    pub repo: Option<String>,
    pub run_id: Option<String>,
    pub job: Option<String>,
    pub reason: Option<String>,
    /// Unix seconds; `None` when the time did not read.
    pub since: Option<i64>,
    /// The hold it declared, seconds; `None`: it gave no end.
    pub declared_hold_s: Option<u64>,
    /// The end of the declared hold. Of a holder that gave no end only a
    /// time that moves on with each of its beats, never to be told as its
    /// end.
    pub until: Option<i64>,
    /// Past `until`, by the rig server's clock.
    pub overdue: bool,
    /// It no longer beats: anybody may take the lease.
    pub stale: bool,
    /// The venue's resources it holds.
    pub resources: Vec<String>,
}

/// A booking of the venue, or of a part of it: from then on it is meant for
/// that project, which nobody has to wait for when it does not come.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Planned {
    pub repo: Option<String>,
    pub reason: Option<String>,
    /// Unix seconds; `None` when the time did not read.
    pub from: Option<i64>,
    pub until: Option<i64>,
    /// The venue's resources it is for.
    pub resources: Vec<String>,
}

/// A test running now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub id: String,
    pub venue: String,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_kind: Option<String>,
    /// 0 for a check.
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
    pub kind: Kind,
    /// 0 for a check.
    pub minutes: u32,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    /// `pass` (all OK, under load for a test), `fail` (a problem, named in its step's
    /// lines) or `error` (the test itself could not run).
    pub verdict: String,
    /// In the order the test ran them.
    pub steps: Vec<Step>,
    /// The strih's inputs a check, or a camera put-back at its end, found
    /// with another camera, port or sender than declared; `None`: it did not
    /// say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrong_inputs: Option<Vec<WrongInput>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_kind: Option<String>,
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
        assert_eq!(r.kind, Kind::Test, "a report from before the checks");
        let t: Tests = serde_json::from_str("{}").unwrap();
        assert_eq!(t, Tests::default());
        assert_eq!(t.lease, None, "a lease not said is not a free one");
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
