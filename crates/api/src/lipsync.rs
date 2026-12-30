//! Whether the broadcast's sound fits its picture (#457): the readings the
//! lip-sync service makes of the running broadcast, judged together, and
//! the one change that puts a sound beside its picture right. The server
//! judges (`lipsync.rs`); `GET /api/lipsync` gives it, the Map's head says
//! it, `POST /api/lipsync/fix` makes the confirmed change.

use serde::{Deserialize, Serialize};

/// How far the sound may be from the picture either way, ms (the owner's
/// ruling of 17.9.2026: one tolerance everywhere).
pub const BAND_MS: i64 = 30;
/// The step SyncNet reads in, ms (a picture of its 25 a second).
pub const STEP_MS: i64 = 40;
/// The newest readings a verdict comes from.
pub const COUNTED: usize = 5;
/// From how many readings beyond the band on a change is offered.
pub const SURE: usize = 2;

/// `GET /api/lipsync`: nothing (`Quiet`) while nothing is broadcast.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lipsync {
    pub state: LipState,
    /// How late the sound comes after its picture, ms; negative: too early.
    /// `None` before the first reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late_ms: Option<i64>,
    /// How many readings it comes from.
    pub readings: usize,
    /// The newest one's time, unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// The change that puts it right, while one is offered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<LipFix>,
    /// Why none is offered for a sound that is off, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// The measuring service, by its id, while what it calls wrong is the
    /// lateness said here, or one from before the last change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covers: Option<String>,
}

impl Lipsync {
    /// The event's entry `item` says only that the measuring service calls
    /// the lateness said here wrong.
    pub fn says(&self, item: &crate::ReadyItem) -> bool {
        let of = |id: &String| item.read.target.eq_ignore_ascii_case(id);
        self.covers.as_ref().is_some_and(of)
            && (item.read.pointer.as_deref()).is_some_and(|p| p.starts_with("/venues/"))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LipState {
    /// Nothing is broadcast, or nothing measures it here.
    #[default]
    Quiet,
    /// On the air, no reading that counts yet.
    Measuring,
    /// On the air, and the measuring service measures nothing any more.
    Unmeasured,
    Fits,
    /// One reading beyond the band: said, nothing offered.
    Maybe,
    /// Beyond the band, reading after reading.
    Off,
}

/// How long the program that makes the broadcast holds its sound: as it is
/// and as it should be. The page sends back what it showed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LipFix {
    /// The program's service, by its id.
    pub service: String,
    /// The program and its machine, for the eye.
    pub program: String,
    pub before_ms: i64,
    pub after_ms: i64,
    /// The last change made it worse: this one takes it back.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub back: bool,
}

/// The answer to a fix: `ok: false` with the reason in words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LipFixed {
    pub ok: bool,
    pub message: String,
}

/// The verdict over `late`, each reading's lateness in ms, oldest first: the
/// state and the lateness it says. A sound between two of SyncNet's steps
/// reads now as one, now as the other, so one step ([`STEP_MS`]) is beyond
/// the band only when the mean of the last [`COUNTED`] is too, or when it is
/// read twice in a row with more than a step among the two. The newest one within the band is a
/// sound that fits, whatever was read before: something put it right.
pub fn verdict(late: &[i64]) -> (LipState, Option<i64>) {
    let last = &late[late.len().saturating_sub(COUNTED)..];
    let Some(&newest) = last.last() else {
        return (LipState::Measuring, None);
    };
    let beyond = |m: i64| m.abs() > BAND_MS;
    let n = i64::try_from(last.len()).unwrap_or(1);
    let twice = &last[last.len().saturating_sub(SURE)..];
    let off = twice.len() == SURE
        && (twice.iter()).all(|&m| beyond(m) && m.signum() == newest.signum())
        && twice.iter().any(|m| m.abs() > STEP_MS);
    let steady = beyond(last.iter().sum::<i64>() / n) || off;
    if !beyond(newest) || !steady && last.len() > SURE {
        return (LipState::Fits, Some(newest));
    }
    let mut same: Vec<i64> = (last.iter().rev().copied())
        .take_while(|&m| beyond(m) && m.signum() == newest.signum())
        .collect();
    if same.len() < SURE || !steady {
        return (LipState::Maybe, Some(newest));
    }
    same.sort_unstable();
    let mid = same.len() / 2;
    let median = if same.len() % 2 == 1 {
        same[mid]
    } else {
        i64::midpoint(same[mid - 1], same[mid])
    };
    (LipState::Off, Some(median))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_reading_beside_the_band_is_said_and_two_offer_the_change() {
        let v = |late: &[i64]| verdict(late);
        assert_eq!(v(&[]), (LipState::Measuring, None));
        assert_eq!(v(&[0]), (LipState::Fits, Some(0)));
        // Poprad, 30.12.2026, 18:27 and 18:30.
        assert_eq!(v(&[80]), (LipState::Maybe, Some(80)));
        assert_eq!(v(&[80, 80]), (LipState::Off, Some(80)));
        assert_eq!(v(&[-80, -120]), (LipState::Off, Some(-100)));
        // Two that contradict each other: what the newest one read.
        assert_eq!(v(&[0, 80]), (LipState::Maybe, Some(80)));
        assert_eq!(v(&[80, -80]), (LipState::Maybe, Some(-80)));
        // One stray reading among good ones.
        assert_eq!(v(&[0, 0, 80, 0]), (LipState::Fits, Some(0)));
        assert_eq!(v(&[0, 0, 0, 80]).0, LipState::Fits);
        // It goes late in the middle of a broadcast.
        assert_eq!(v(&[0, 0, 0, 80, 80]), (LipState::Off, Some(80)));
        assert_eq!(v(&[0, 0, 0, 0, 0, 0, 80, 80]), (LipState::Off, Some(80)));
        // About 60 ms late reads as two steps and as one in turn.
        assert_eq!(v(&[0, 0, 0, 80, 40]), (LipState::Off, Some(60)));
        assert_eq!(v(&[-40, -40, 80, 40, 80]), (LipState::Off, Some(80)));
        assert_eq!(v(&[0, 0, 0, 40, 40]), (LipState::Fits, Some(40)));
        // Earlier readings on the other side take nothing from it (SNV,
        // 20.12.2026, read from +40 to -80 in one service).
        for before in [&[-40, 0, 0][..], &[-40, -40, -40], &[-80, -80, 80]] {
            let late = [before, &[80, 80]].concat();
            assert_eq!(v(&late), (LipState::Off, Some(80)), "{late:?}");
        }
    }

    #[test]
    fn a_step_of_40_ms_is_a_fault_only_when_it_stays() {
        // About 20 ms late reads as 0 and as 40.
        for late in [&[0, 40, 0, 40][..], &[0, 40, 0, 40, 40], &[0, 0, 0, 40, 40]] {
            assert_eq!(verdict(late).0, LipState::Fits, "{late:?}");
        }
        assert_eq!(verdict(&[40, 40]), (LipState::Off, Some(40)));
        assert_eq!(verdict(&[0, 40, 40, 40, 40]), (LipState::Off, Some(40)));
    }

    #[test]
    fn a_good_reading_after_late_ones_ends_the_offer_at_once() {
        assert_eq!(verdict(&[80, 80, 80, 0]), (LipState::Fits, Some(0)));
        assert_eq!(verdict(&[80, 80, 0, 0]), (LipState::Fits, Some(0)));
    }

    #[test]
    fn the_measuring_services_own_red_word_is_said_here_only_while_it_is_the_lateness() {
        let item = |target: &str, pointer: Option<&str>| crate::ReadyItem {
            name: "lip-sync".into(),
            read: crate::ReadyRead {
                target: target.into(),
                pointer: pointer.map(Into::into),
                ..crate::ReadyRead::default()
            },
            ..crate::ReadyItem::default()
        };
        let lip = item("10.0.0.12:9898", Some("/venues/pp/health"));
        let l = Lipsync {
            state: LipState::Off,
            covers: Some("10.0.0.12:9898".into()),
            ..Lipsync::default()
        };
        assert!(l.says(&lip));
        assert!(!l.says(&item("10.0.0.13:8780", Some("/venues/pp/health"))));
        assert!(!l.says(&item("10.0.0.12:9898", None)), "it does not answer");
        // Its newest word is another one: no sound in the broadcast.
        assert!(
            !Lipsync {
                covers: None,
                ..l.clone()
            }
            .says(&lip)
        );
    }

    #[test]
    fn a_page_reads_an_answer_that_says_nothing_as_quiet() {
        let l: Lipsync = serde_json::from_str("{}").unwrap();
        assert_eq!(l, Lipsync::default());
        assert_eq!(l.state, LipState::Quiet);
        let l: Lipsync = serde_json::from_str(
            r#"{"state": "off", "late_ms": 80, "readings": 2, "at": 5,
                "fix": {"service": "a:1", "program": "obs", "before_ms": 364, "after_ms": 284}}"#,
        )
        .unwrap();
        assert_eq!((l.state, l.late_ms), (LipState::Off, Some(80)));
        assert!(!l.fix.unwrap().back);
    }
}
