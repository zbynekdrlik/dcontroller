//! Whether a production runs (#259 step 5): the box's config names one
//! read that says it (`[alarms] production`, e.g. restreamer's
//! `event_live`), and only during one is a fault an alarm. Pure: the
//! times are given in.

use std::time::Duration;

use mcontrol_api::Production;
use mcontrol_api::service::Service;
use serde::Deserialize;
use serde_json::Value;

use super::START;
use crate::readiness;

/// How long its service may be silent after a "yes" before that is an
/// alarm of its own.
pub const SILENT_AFTER_YES: Duration = Duration::from_secs(600);
/// How long a production must be over before it ended: a service that
/// starts again says "no" for a moment.
pub const ENDS_AFTER: Duration = Duration::from_secs(60);

/// `[alarms] production = { service, pointer, equals }`: the read, as an
/// `[[event]]` entry names one. A site fact.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    /// A rig service by its id, as `[[services]]` names it.
    pub service: String,
    /// The field of its status that says it (a JSON pointer).
    pub pointer: String,
    /// What that field equals while a production runs (default `true`).
    #[serde(default)]
    pub equals: Option<Value>,
    /// A second field of that status, `true` while the stream is on the air
    /// (restreamer's `/obs_streaming`). Outside the plan's events it has to
    /// say so too (#422): the service starts an event for a check of its own
    /// as well, and nobody sees that one. Without it, or in a status that
    /// lacks it, `pointer` alone decides.
    #[serde(default)]
    pub on_air: Option<String>,
}

impl Read {
    /// Checked as an event entry is (`readiness::check`).
    pub fn check(&self, services: &[String]) -> Result<(), String> {
        let entry = readiness::Entry {
            name: "production".to_owned(),
            service: Some(self.service.clone()),
            pointer: Some(self.pointer.clone()),
            equals: self.equals.clone(),
            ..readiness::Entry::default()
        };
        let on_air = self.on_air.as_ref().map(|pointer| readiness::Entry {
            pointer: Some(pointer.clone()),
            equals: None,
            ..entry.clone()
        });
        let entries: Vec<readiness::Entry> = std::iter::once(entry).chain(on_air).collect();
        (entries.iter())
            .try_for_each(|e| readiness::check(std::slice::from_ref(e), services))
            .map_err(|e| format!("[alarms] {e}"))
    }

    /// What the service's last answer says and how old it is; `None` when
    /// it never answered or its status has no such field. `planned`: an
    /// event of the plan runs now.
    pub fn answer(&self, services: &[Service], planned: bool) -> Option<(bool, Duration)> {
        let id = crate::services::address(&self.service).ok()?;
        let s = services.iter().find(|s| s.id.eq_ignore_ascii_case(&id))?;
        let age = Duration::from_secs(u64::try_from(s.age_s?).ok()?);
        let says = s.status.pointer(&self.pointer)?;
        let runs = self.equals.as_ref().unwrap_or(&Value::Bool(true));
        // What of it anybody can see, asked only outside the plan's events.
        let on_air = (self.on_air.as_ref())
            .filter(|_| !planned)
            .and_then(|p| s.status.pointer(p))
            .is_none_or(|v| readiness::same(v, &Value::Bool(true)));
        Some((readiness::same(says, runs) && on_air, age))
    }
}

/// The production as the looks so far say it.
#[derive(Debug, Default)]
pub struct Watch {
    /// The service's newest answer and when it gave it, on the judge's
    /// own clock.
    last: Option<(bool, Duration)>,
    /// Alarms were open when the server stopped: it said "yes" then.
    ran: bool,
    state: Option<Production>,
    /// Since when the read says it is over.
    over: Option<Duration>,
}

impl Watch {
    /// After a start; `ran` while alarms of before it are open.
    pub fn new(ran: bool) -> Self {
        Self {
            ran,
            state: ran.then_some(Production::On),
            ..Self::default()
        }
    }

    /// How long its service has been silent since it last said "yes"
    /// (since the start for one that ran before it); `None` while it
    /// answers or last said "no".
    pub fn silent(&self, now: Duration) -> Option<Duration> {
        let since = match self.last {
            Some((true, at)) => at,
            Some((false, _)) => return None,
            None if self.ran => Duration::ZERO,
            None => return None,
        };
        Some(now.saturating_sub(since)).filter(|d| !d.is_zero())
    }

    /// How long its service has said nothing (its last answer's age, or
    /// since the start when it never answered).
    pub fn unread(&self, now: Duration) -> Option<Duration> {
        let since = self.last.map_or(Duration::ZERO, |(_, at)| at);
        Some(now.saturating_sub(since)).filter(|d| !d.is_zero())
    }

    /// A "no" came and the production has not ended yet.
    pub fn ending(&self) -> bool {
        self.over.is_some()
    }

    /// The production at `now` (since the judge started). Its service's
    /// last answer stands however long it is silent (#259, decided after
    /// the review of 14 days of SNV: two OBS boxes answer every day, so
    /// silence proves nothing either way); how long a "yes" has been
    /// silent is its own alarm ([`Watch::silent`]). A service that never
    /// answered is no production ([`Production::Unknown`], said on the
    /// page), unless alarms were open when the server stopped. `None`
    /// until the service answered or had [`START`] to. A production starts
    /// at once and ends after [`ENDS_AFTER`] of "no".
    pub fn look(&mut self, answer: Option<(bool, Duration)>, now: Duration) -> Option<Production> {
        if let Some((says, age)) = answer {
            self.last = Some((says, now.saturating_sub(age)));
        }
        let read = match self.last {
            Some((true, _)) => Production::On,
            Some((false, _)) => Production::Off,
            None if self.ran => Production::On,
            None if now < START => return self.state,
            None => Production::Unknown,
        };
        if self.state == Some(Production::On) && read != Production::On {
            let since = *self.over.get_or_insert(now);
            if now.saturating_sub(since) < ENDS_AFTER {
                return self.state;
            }
        }
        self.over = None;
        self.state = Some(read);
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Production::{Off, On, Unknown};

    const fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A read `age` old.
    fn says(v: bool, age: u64) -> Option<(bool, Duration)> {
        Some((v, s(age)))
    }

    #[test]
    fn the_read_is_one_field_of_one_service_the_config_lists() {
        let read: Read = toml::from_str(
            "service = \"10.0.0.24:8910\"\npointer = \"/event_live\"\nequals = true",
        )
        .unwrap();
        let ids = ["10.0.0.24:8910".to_owned()];
        read.check(&ids).unwrap();
        let e = read.check(&[]).unwrap_err();
        assert!(
            e.starts_with("[alarms] event \"production\": service 10.0.0.24:8910 is not in"),
            "{e}"
        );
        let whole = Read {
            pointer: "/".into(),
            ..read.clone()
        };
        assert!(whole.check(&ids).unwrap_err().contains("names no field"));
        let mut svc = crate::services::parse(&ids[0], r#"{"event_live": true}"#).unwrap();
        svc.age_s = Some(7);
        assert_eq!(
            read.answer(std::slice::from_ref(&svc), false),
            says(true, 7)
        );
        // Its last answer stays its answer while it is silent.
        svc.error = Some("timed out".into());
        assert_eq!(
            read.answer(std::slice::from_ref(&svc), false),
            says(true, 7)
        );
        // Compared with what the config says, `true` when it says none.
        let word = Read {
            equals: Some("live".into()),
            ..read.clone()
        };
        assert_eq!(
            word.answer(std::slice::from_ref(&svc), false),
            says(false, 7)
        );
        let bare = Read {
            equals: None,
            ..read.clone()
        };
        assert_eq!(
            bare.answer(std::slice::from_ref(&svc), false),
            says(true, 7)
        );
        // No such field, never answered, not listed: no answer.
        let other = crate::services::parse(&ids[0], "{}").unwrap();
        assert_eq!(read.answer(&[other], false), None);
        svc.age_s = None;
        assert_eq!(read.answer(&[svc], false), None);
        assert_eq!(read.answer(&[], false), None);
    }

    // #422, SNV 29.12.2026 01:43: restreamer checked its keys with an event of
    // its own, OBS sent nothing, and seven alarms of a production opened.
    #[test]
    fn outside_the_plan_an_event_that_sends_nothing_is_no_production() {
        let read: Read = toml::from_str(
            "service = \"10.0.0.24:8910\"\npointer = \"/event_live\"\non_air = \"/obs_streaming\"",
        )
        .unwrap();
        let ids = ["10.0.0.24:8910".to_owned()];
        read.check(&ids).unwrap();
        let whole = Read {
            on_air: Some("/".into()),
            ..read.clone()
        };
        assert!(whole.check(&ids).unwrap_err().contains("names no field"));
        let status = |live: bool, streams: Option<bool>| {
            let streams = streams.map_or(String::new(), |s| format!(", \"obs_streaming\": {s}"));
            let text = format!("{{\"event_live\": {live}{streams}}}");
            let mut svc = crate::services::parse(&ids[0], &text).unwrap();
            svc.age_s = Some(0);
            [svc]
        };
        // Its check at night, and the hour before a planned service begins.
        assert_eq!(
            read.answer(&status(true, Some(false)), false),
            says(false, 0)
        );
        assert_eq!(read.answer(&status(true, Some(false)), true), says(true, 0));
        // A stream nobody planned is one, and so is a status that does not say.
        assert_eq!(read.answer(&status(true, Some(true)), false), says(true, 0));
        assert_eq!(read.answer(&status(true, None), false), says(true, 0));
        // No event: OBS alone makes none.
        assert_eq!(
            read.answer(&status(false, Some(true)), true),
            says(false, 0)
        );
    }

    #[test]
    fn silence_keeps_the_last_answer_and_says_how_long_after_a_yes() {
        // 20.12.2026: both OBS boxes answer every day; restreamer silent
        // ten minutes on a weekday made a production of 9 alarms.
        let mut w = Watch::default();
        assert_eq!(w.look(says(false, 0), s(100)), Some(Off));
        assert_eq!(w.look(says(false, 3600), s(3700)), Some(Off));
        assert_eq!(w.silent(s(3700)), None);
        let mut w = Watch::default();
        assert_eq!(w.look(says(true, 0), s(100)), Some(On));
        assert_eq!(w.silent(s(100)), None);
        assert_eq!(w.look(says(true, 7200), s(7300)), Some(On));
        assert_eq!(w.silent(s(7300)), Some(s(7200)));
    }

    #[test]
    fn a_service_that_never_answered_is_no_production_unless_alarms_were_open() {
        let mut w = Watch::new(false);
        assert_eq!(w.look(None, START - s(1)), None);
        assert_eq!(w.look(None, START), Some(Unknown));
        assert_eq!(w.silent(START), None);
        // Alarms open from before the start: it said "yes" then.
        let mut w = Watch::new(true);
        assert_eq!(w.look(None, s(5)), Some(On));
        assert_eq!(w.silent(s(5)), Some(s(5)));
    }

    #[test]
    fn how_long_the_read_has_said_nothing_is_kept_whatever_it_last_said() {
        let mut w = Watch::default();
        assert_eq!(
            w.unread(s(50)),
            Some(s(50)),
            "never answered: since the start"
        );
        w.look(says(false, 0), s(100));
        assert_eq!(w.unread(s(100)), None);
        // Restreamer's PC died before the event: its "no" stays, and how
        // old it is is said.
        assert_eq!(w.look(None, s(800)), Some(Off));
        assert_eq!(w.unread(s(800)), Some(s(700)));
        assert_eq!(w.look(says(true, 3), s(810)), Some(On));
        assert_eq!(w.unread(s(810)), Some(s(3)));
    }

    #[test]
    fn a_no_is_ending_until_the_production_ended() {
        let mut w = Watch::default();
        w.look(says(true, 0), s(5));
        assert!(!w.ending());
        w.look(says(false, 0), s(10));
        assert!(w.ending());
        w.look(says(true, 0), s(15));
        assert!(!w.ending());
        w.look(says(false, 0), s(20));
        assert_eq!(w.look(says(false, 0), s(80)), Some(Off));
        assert!(!w.ending());
    }

    #[test]
    fn a_production_starts_at_once_and_ends_when_it_stays_over() {
        let mut w = Watch::default();
        assert_eq!(w.look(says(false, 0), s(5)), Some(Off));
        assert_eq!(w.look(says(true, 0), s(10)), Some(On));
        // Its service started again and says "no" for a moment.
        assert_eq!(w.look(says(false, 0), s(15)), Some(On));
        assert_eq!(w.look(says(false, 0), s(74)), Some(On));
        assert_eq!(w.look(says(true, 0), s(75)), Some(On));
        assert_eq!(w.look(says(false, 0), s(80)), Some(On));
        assert_eq!(w.look(says(false, 0), s(139)), Some(On));
        assert_eq!(w.look(says(false, 0), s(140)), Some(Off));
        // The same after a restart with alarms open.
        let mut w = Watch::new(true);
        assert_eq!(w.look(says(false, 0), s(5)), Some(On));
        assert_eq!(w.look(says(false, 0), s(64)), Some(On));
        assert_eq!(w.look(says(false, 0), s(65)), Some(Off));
    }
}
