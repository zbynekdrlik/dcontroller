//! The venue's alarms (#259 step 5): what went wrong during a production
//! (without one: a clock long without its lock), judged by the venue's own box from the readers' live state, each with
//! its start and its end. `GET /api/alarms` gives them, every page shows
//! the open ones.

use serde::{Deserialize, Serialize};

use crate::ReadyRead;

/// Whether a production runs, by the one read the box's config names
/// (`[alarms] production`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Production {
    On,
    Off,
    /// The read did not answer for too long: taken as a production.
    Unknown,
}

impl Production {
    /// `on`, `off`, `unknown`: the API's and the store's word.
    pub fn word(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Unknown => "unknown",
        }
    }

    /// Its word read back; `None` for a word it does not know.
    pub fn of(word: &str) -> Option<Self> {
        [Self::On, Self::Off, Self::Unknown]
            .into_iter()
            .find(|p| p.word() == word)
    }
}

/// `GET /api/alarms`: the open alarms and those that ended in the last
/// [`ALARMS_DAYS`] days, each list newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alarms {
    /// `None`: not known yet (right after a start), or the box's config
    /// has no `[alarms]` and judges nothing.
    pub production: Option<Production>,
    /// Whether the stream's service says now that it is on the air; `None`:
    /// the config names nothing that says it (`on_air`). An event's
    /// preparation is a production too, and not on the air.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_air: Option<bool>,
    /// Seconds since the judge last looked (every 5 s) or started; `None`
    /// without `[alarms]`. One that grows is a judge that stopped.
    pub judged_s: Option<u64>,
    /// How long the read that says a production runs has said nothing,
    /// s: since its last answer, or since the start when it never
    /// answered; `None` while it answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread_s: Option<u64>,
    pub open: Vec<Alarm>,
    /// At most [`ALARMS_MOST`].
    pub ended: Vec<Alarm>,
    /// Why the ended ones did not read; `None` when they did.
    pub error: Option<String>,
}

/// How far back the ended alarms go, days, and the most of them.
pub const ALARMS_DAYS: i64 = 7;
pub const ALARMS_MOST: usize = 500;

/// One alarm: one thing wrong, from its start to its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    /// What it is about, the same while it lasts and the next time it
    /// comes (`lost:<connection id>`); at most one open alarm per key.
    pub key: String,
    /// What was wrong when it started, its thing's name first.
    pub words: String,
    /// The newest words it was said with: now while it is open, as it
    /// last was once it ended.
    pub last: String,
    /// Who can act: the project's name.
    pub project: String,
    /// Unix seconds: when it was first seen wrong, and first seen over.
    pub start: i64,
    pub end: Option<i64>,
    /// Why it ended; `None` while it is open.
    pub reason: Option<String>,
    /// Whether the production was known to run when it started.
    pub production: Production,
    /// Where it is on the page; `None` for a clock and after the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadyRead>,
}

/// The start of the key of every alarm of a clock's lost lock.
pub const CLOCK_KEY: &str = "clock";

impl Alarm {
    /// A clock lost its lock: the Clock page tells more.
    pub fn of_clock(&self) -> bool {
        self.key.starts_with(CLOCK_KEY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_reads_back_and_an_empty_one_is_a_box_that_judges_nothing() {
        let a = Alarm {
            key: "lost:jxs:strih:cam2".into(),
            words: "cam2 → strih: 3 pictures damaged in 5 min".into(),
            last: "cam2 → strih: 90 pictures damaged in 5 min".into(),
            project: "obs".into(),
            start: 100,
            end: None,
            reason: None,
            production: Production::Unknown,
            read: None,
        };
        let all = Alarms {
            production: Some(Production::On),
            judged_s: Some(2),
            open: vec![a.clone()],
            ..Alarms::default()
        };
        let v = serde_json::to_value(&all).unwrap();
        assert_eq!(v["production"], "on");
        assert_eq!(v["open"][0]["production"], "unknown");
        assert_eq!(serde_json::from_value::<Alarms>(v).unwrap(), all);
        let none: Alarms = serde_json::from_str("{}").unwrap();
        assert_eq!((none.production, none.judged_s), (None, None));
        for p in [Production::On, Production::Off, Production::Unknown] {
            assert_eq!(Production::of(p.word()), Some(p));
        }
        assert_eq!(Production::of("yes"), None);
        assert!(!a.of_clock());
    }
}
