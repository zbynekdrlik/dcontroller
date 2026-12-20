//! Whether a production runs (#259 step 5): the box's config names one
//! read that says it (`[alarms] production`, e.g. restreamer's
//! `event_live`), and only during one is a fault an alarm. Pure: the
//! times are given in.

use std::time::Duration;

use dcontroller_api::Production;
use dcontroller_api::service::Service;
use serde::Deserialize;
use serde_json::Value;

use super::START;
use crate::readiness;

/// How long the last answer counts while the service does not answer.
pub const ANSWER_HOLDS: Duration = Duration::from_secs(600);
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
        readiness::check(&[entry], services).map_err(|e| format!("[alarms] {e}"))
    }

    /// What the service's last answer says and how old it is; `None` when
    /// it never answered or its status has no such field.
    pub fn answer(&self, services: &[Service]) -> Option<(bool, Duration)> {
        let id = crate::services::address(&self.service).ok()?;
        let s = services.iter().find(|s| s.id.eq_ignore_ascii_case(&id))?;
        let age = Duration::from_secs(u64::try_from(s.age_s?).ok()?);
        let says = s.status.pointer(&self.pointer)?;
        let runs = self.equals.as_ref().unwrap_or(&Value::Bool(true));
        Some((readiness::same(says, runs), age))
    }
}

/// The production as the looks so far say it.
#[derive(Debug, Default)]
pub struct Watch {
    /// The service's newest answer and when it gave it, on the judge's
    /// own clock.
    last: Option<(bool, Duration)>,
    /// Alarms were open when the server stopped: a production ran.
    ran: bool,
    state: Option<Production>,
    /// Since when the read says it is over.
    over: Option<Duration>,
}

impl Watch {
    /// How long its service has been silent since it last said "yes"
    /// (since the start for one that ran before it); `None` while it
    /// answers or last said "no".
    pub fn silent(&self, _now: Duration) -> Option<Duration> {
        None
    }

    /// A "no" came and the production has not ended yet.
    pub fn ending(&self) -> bool {
        false
    }

    /// After a start; `ran` while alarms of before it are open.
    pub fn new(ran: bool) -> Self {
        Self {
            ran,
            ..Self::default()
        }
    }

    /// The production at `now` (since the judge started): `None` until the
    /// service answered or had [`START`] to.
    ///
    /// An answer counts for [`ANSWER_HOLDS`]. After it nobody knows
    /// ([`Production::Unknown`], judged as a production: silence never
    /// switches the alarms off), except that a service which last said "no"
    /// (or never spoke) while no OBS box answers either (`rig_on` false) is
    /// a rig that was switched off after its production, as it is most of
    /// the week: no production.
    pub fn look(
        &mut self,
        answer: Option<(bool, Duration)>,
        rig_on: bool,
        now: Duration,
    ) -> Option<Production> {
        if let Some((says, age)) = answer {
            self.last = Some((says, now.saturating_sub(age)));
        }
        let read = match self.last {
            Some((says, at)) if now.saturating_sub(at) <= ANSWER_HOLDS => {
                if says {
                    Production::On
                } else {
                    Production::Off
                }
            }
            None if now < START => return self.state,
            last => {
                if rig_on || last.map_or(self.ran, |(says, _)| says) {
                    Production::Unknown
                } else {
                    Production::Off
                }
            }
        };
        let runs = self.state.map_or(self.ran, |s| s != Production::Off);
        if runs && read == Production::Off {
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
        assert_eq!(read.answer(std::slice::from_ref(&svc)), says(true, 7));
        // Its last answer stays its answer while it is silent.
        svc.error = Some("timed out".into());
        assert_eq!(read.answer(std::slice::from_ref(&svc)), says(true, 7));
        // Compared with what the config says, `true` when it says none.
        let word = Read {
            equals: Some("live".into()),
            ..read.clone()
        };
        assert_eq!(word.answer(std::slice::from_ref(&svc)), says(false, 7));
        let bare = Read {
            equals: None,
            ..read.clone()
        };
        assert_eq!(bare.answer(std::slice::from_ref(&svc)), says(true, 7));
        // No such field, never answered, not listed: no answer.
        let other = crate::services::parse(&ids[0], "{}").unwrap();
        assert_eq!(read.answer(&[other]), None);
        svc.age_s = None;
        assert_eq!(read.answer(&[svc]), None);
        assert_eq!(read.answer(&[]), None);
    }

    #[test]
    fn a_silent_service_counts_ten_minutes_then_nobody_knows_and_that_is_judged() {
        let mut w = Watch::default();
        assert_eq!(w.look(says(true, 1), true, s(100)), Some(On));
        // It falls silent; its last answer ages.
        assert_eq!(w.look(says(true, 600), true, s(699)), Some(On));
        assert_eq!(w.look(says(true, 605), true, s(704)), Some(Unknown));
        // With the whole rig silent too: it ran when it was last heard.
        assert_eq!(w.look(says(true, 9000), false, s(9099)), Some(Unknown));
        // A field gone from the status is no answer: the last one ages.
        let mut w = Watch::default();
        assert_eq!(w.look(says(true, 0), true, s(100)), Some(On));
        assert_eq!(w.look(None, true, s(700)), Some(On));
        assert_eq!(w.look(None, true, s(701)), Some(Unknown));
        // Silent after a "no" with an OBS box on: nobody knows either.
        let mut w = Watch::default();
        assert_eq!(w.look(says(false, 0), true, s(100)), Some(Off));
        assert_eq!(w.look(says(false, 600), true, s(700)), Some(Off));
        assert_eq!(w.look(says(false, 601), true, s(701)), Some(Unknown));
    }

    #[test]
    fn a_rig_switched_off_after_its_production_is_no_production() {
        let mut w = Watch::default();
        assert_eq!(w.look(says(false, 0), true, s(100)), Some(Off));
        assert_eq!(w.look(says(false, 9000), false, s(9100)), Some(Off));
        // Switched on again: its service has to speak up.
        assert_eq!(w.look(says(false, 9005), true, s(9105)), Some(Unknown));
        assert_eq!(w.look(says(false, 1), true, s(9110)), Some(Unknown));
        assert_eq!(w.look(says(false, 1), true, s(9170)), Some(Off));
    }

    #[test]
    fn right_after_a_start_nothing_is_said_until_the_service_had_time_to() {
        let mut w = Watch::new(false);
        assert_eq!(w.look(None, true, s(5)), None);
        assert_eq!(w.look(None, true, START - s(1)), None);
        assert_eq!(w.look(None, true, START), Some(Unknown));
        let mut w = Watch::new(false);
        assert_eq!(w.look(None, false, START), Some(Off));
        // Alarms open from before the start: a production ran, and the
        // silence of the whole rig does not end it.
        let mut w = Watch::new(true);
        assert_eq!(w.look(None, false, s(5)), None);
        assert_eq!(w.look(None, false, START), Some(Unknown));
    }

    #[test]
    fn silence_keeps_the_last_answer_and_says_how_long_after_a_yes() {
        // 20.12.2026: both OBS boxes answer every day; restreamer silent
        // ten minutes on a weekday made a production of 9 alarms.
        let mut w = Watch::default();
        assert_eq!(w.look(says(false, 0), true, s(100)), Some(Off));
        assert_eq!(w.look(says(false, 3600), true, s(3700)), Some(Off));
        assert_eq!(w.silent(s(3700)), None);
        let mut w = Watch::default();
        assert_eq!(w.look(says(true, 0), true, s(100)), Some(On));
        assert_eq!(w.silent(s(100)), None);
        assert_eq!(w.look(says(true, 7200), false, s(7300)), Some(On));
        assert_eq!(w.silent(s(7300)), Some(s(7200)));
    }

    #[test]
    fn a_service_that_never_answered_is_no_production_unless_alarms_were_open() {
        let mut w = Watch::new(false);
        assert_eq!(w.look(None, true, START - s(1)), None);
        assert_eq!(w.look(None, true, START), Some(Unknown));
        assert_eq!(w.silent(START), None);
        // Alarms open from before the start: it said "yes" then.
        let mut w = Watch::new(true);
        assert_eq!(w.look(None, false, s(5)), Some(On));
        assert_eq!(w.silent(s(5)), Some(s(5)));
    }

    #[test]
    fn a_no_is_ending_until_the_production_ended() {
        let mut w = Watch::default();
        w.look(says(true, 0), true, s(5));
        assert!(!w.ending());
        w.look(says(false, 0), true, s(10));
        assert!(w.ending());
        w.look(says(true, 0), true, s(15));
        assert!(!w.ending());
        w.look(says(false, 0), true, s(20));
        assert_eq!(w.look(says(false, 0), true, s(80)), Some(Off));
        assert!(!w.ending());
    }

    #[test]
    fn a_production_starts_at_once_and_ends_when_it_stays_over() {
        let mut w = Watch::default();
        assert_eq!(w.look(says(false, 0), true, s(5)), Some(Off));
        assert_eq!(w.look(says(true, 0), true, s(10)), Some(On));
        // Its service started again and says "no" for a moment.
        assert_eq!(w.look(says(false, 0), true, s(15)), Some(On));
        assert_eq!(w.look(says(false, 0), true, s(74)), Some(On));
        assert_eq!(w.look(says(true, 0), true, s(75)), Some(On));
        assert_eq!(w.look(says(false, 0), true, s(80)), Some(On));
        assert_eq!(w.look(says(false, 0), true, s(139)), Some(On));
        assert_eq!(w.look(says(false, 0), true, s(140)), Some(Off));
        // The same after a restart with alarms open.
        let mut w = Watch::new(true);
        assert_eq!(w.look(says(false, 0), true, s(5)), None);
        assert_eq!(w.look(says(false, 0), true, s(64)), None);
        assert_eq!(w.look(says(false, 0), true, s(65)), Some(Off));
    }
}
