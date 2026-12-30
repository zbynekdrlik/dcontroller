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
/// How long a "not on the air" stands once its service says nothing of it
/// any more: restreamer looks for OBS every 30 s, and OBS needs its time to
/// start.
const SAID_STANDS: Duration = Duration::from_secs(120);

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
    /// as well, and nobody sees that one. Without it `pointer` alone decides.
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

    /// Its service among `services`.
    fn of<'a>(&self, services: &'a [Service]) -> Option<&'a Service> {
        let id = crate::services::address(&self.service).ok()?;
        services.iter().find(|s| s.id.eq_ignore_ascii_case(&id))
    }

    /// Whether the stream is on the air, as the service's last answer says
    /// it; `None` when that says nothing of it.
    pub fn streams(&self, services: &[Service]) -> Option<bool> {
        let pointer = self.on_air.as_ref()?;
        self.of(services)?.status.pointer(pointer)?.as_bool()
    }

    /// Whether the service says now that the stream is on the air: a word it
    /// can no longer give is none (#454). `None`: the config names nothing
    /// that says it.
    pub fn on_air(&self, services: &[Service]) -> Option<bool> {
        self.on_air.as_ref()?;
        let of = self.of(services).filter(|s| heard(s));
        Some(of.is_some() && self.streams(services) == Some(true))
    }

    /// Whether its service answered since the start.
    pub fn asked(&self, services: &[Service]) -> bool {
        self.of(services).is_some_and(|s| s.age_s.is_some())
    }

    /// The services of the programs that can stream, on its service's
    /// machine: OBS and streamer, installed beside each other.
    fn streamers<'a>(&self, services: &'a [Service]) -> Vec<&'a Service> {
        let Some(of) = self.of(services) else {
            return Vec::new();
        };
        let machine = |s: &Service| s.machine.as_ref().map(|m| m.name.to_ascii_lowercase());
        (services.iter())
            .filter(|s| {
                matches!(
                    s.app.as_deref(),
                    Some(mcontrol_api::OBS | mcontrol_api::STREAMER)
                )
            })
            .filter(|s| {
                s.host.eq_ignore_ascii_case(&of.host)
                    || machine(s).is_some_and(|m| Some(m) == machine(of))
            })
            .collect()
    }

    /// The one of them that runs now; `None` while neither says so, both do,
    /// or one that was on a moment ago does not answer.
    pub fn program<'a>(&self, services: &'a [Service]) -> Option<&'a Service> {
        let lately = |s: &Service| {
            let age = s.age_s.and_then(|a| u64::try_from(a).ok());
            age.is_some_and(|a| a <= SILENT_AFTER_YES.as_secs())
        };
        let on = |s: &&Service| !s.off() && (heard(s) || lately(s));
        let mut on = self.streamers(services).into_iter().filter(on);
        (on.next().filter(|s| heard(s))).filter(|_| on.next().is_none())
    }

    /// What the service of the program that streams on its service's
    /// machine says: OBS's own (`app: obs`), or streamer (#434). Of the two,
    /// installed beside each other, the one that runs has the word.
    pub fn obs(&self, services: &[Service]) -> Obs {
        let there = self.streamers(services);
        let of = |app: &str| (there.iter()).find(|s| s.app.as_deref() == Some(app));
        let obs = of(mcontrol_api::OBS).map(|s| match s.health.as_deref() {
            Some("ok") if heard(s) && s.off() => Obs::Off,
            Some("ok") if heard(s) => Obs::Runs,
            _ => Obs::Untold,
        });
        // Its `state` is its own word, whatever its trouble. One that fell
        // silent while on may have crashed in a service; one that did so
        // long ago, or before mcontrol started, has no word.
        let streamer = of(mcontrol_api::STREAMER).and_then(|s| {
            if heard(s) {
                return Some(if s.off() { Obs::Off } else { Obs::Runs });
            }
            let lately = s.age_s.is_some_and(|a| a <= SERVICE_S);
            (s.state.as_deref() == Some("on") && lately).then_some(Obs::Untold)
        });
        match (obs, streamer) {
            (Some(Obs::Runs), _) | (_, Some(Obs::Runs)) => Obs::Runs,
            (Some(Obs::Off), None | Some(Obs::Off)) | (None, Some(Obs::Off)) => Obs::Off,
            _ => Obs::Untold,
        }
    }

    /// What the service's last answer says and how old it is; `None` when
    /// it never answered or its status has no such field.
    pub fn answer(&self, services: &[Service]) -> Option<(bool, Duration)> {
        let s = self.of(services)?;
        let age = Duration::from_secs(u64::try_from(s.age_s?).ok()?);
        let says = s.status.pointer(&self.pointer)?;
        let runs = self.equals.as_ref().unwrap_or(&Value::Bool(true));
        Some((readiness::same(says, runs), age))
    }
}

/// Longer than any service is on the air.
const SERVICE_S: i64 = 6 * 3600;

/// OBS, or streamer in its place, on the stream's PC, as its own service
/// says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Obs {
    /// It runs and is well.
    Runs,
    /// It is switched off.
    Off,
    /// Nobody can tell: its service does not answer, the venue has none, or
    /// it says a trouble, which is one of an OBS that runs or that somebody
    /// closed by hand.
    Untold,
}

/// `s` answers, and its last answer is one of now.
fn heard(s: &Service) -> bool {
    let age = s.age_s.and_then(|a| u64::try_from(a).ok());
    s.error.is_none() && age.is_some_and(|a| a <= super::judge::STUCK.as_secs())
}

/// Whether the stream is on the air, over the looks so far (#422). Its
/// service leaves the word out while it has no connection to OBS: because
/// OBS is closed, or because something is wrong between the two.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stream {
    /// The last word and when it was given or could not have changed.
    word: Option<(bool, Duration)>,
}

impl Stream {
    /// After a start; `ran` while alarms of a production before it are open.
    pub fn new(ran: bool) -> Self {
        Self {
            word: ran.then_some((true, Duration::ZERO)),
        }
    }

    /// What is known of it at `now`: `says` is its service's word, `event`
    /// whether that one's event runs. A "yes" stands to the end of its
    /// event, also when OBS died in it. A "no" is forgotten only while OBS
    /// is seen to run and nobody says what it does. Without an event, an
    /// OBS nobody can tell of does not stream.
    pub fn look(
        &mut self,
        says: Option<bool>,
        event: bool,
        obs: Obs,
        now: Duration,
    ) -> Option<bool> {
        self.word = match (says, self.word, obs) {
            (Some(on), _, _) => Some((on, now)),
            (None, Some((true, at)), _) if event => Some((true, at)),
            (None, Some((false, at)), Obs::Runs) => {
                (now.saturating_sub(at) < SAID_STANDS).then_some((false, at))
            }
            (None, Some(_), _) | (None, None, Obs::Off) => Some((false, now)),
            (None, None, Obs::Untold) if !event => Some((false, now)),
            (None, None, _) => None,
        };
        self.word.map(|(on, _)| on)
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
    fn on_the_air_is_what_the_stream_service_says_now() {
        let bare = "service = \"10.0.0.24:8910\"\npointer = \"/event_live\"\nequals = true";
        let read: Read = toml::from_str(&format!("{bare}\non_air = \"/obs_streaming\"")).unwrap();
        let service = |says: Option<bool>, error: Option<&str>, age: Option<i64>| Service {
            id: "10.0.0.24:8910".into(),
            status: serde_json::json!({"obs_streaming": says}),
            error: error.map(Into::into),
            age_s: age,
            ..Service::default()
        };
        let on = |says, error, age| read.on_air(&[service(says, error, age)]);
        assert_eq!(on(Some(true), None, Some(2)), Some(true));
        assert_eq!(on(Some(false), None, Some(2)), Some(false));
        // No connection to OBS, no answer, an old one, none at all.
        assert_eq!(on(None, None, Some(2)), Some(false));
        assert_eq!(on(Some(true), Some("refused"), Some(20)), Some(false));
        assert_eq!(on(Some(true), None, Some(600)), Some(false));
        assert_eq!(on(Some(true), None, None), Some(false));
        assert_eq!(read.on_air(&[]), Some(false));
        // The config names nothing that says it.
        let read: Read = toml::from_str(bare).unwrap();
        assert_eq!(read.on_air(&[service(Some(true), None, Some(2))]), None);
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
    fn the_stream_is_a_second_field_that_may_say_nothing() {
        let bare = "service = \"10.0.0.24:8910\"\npointer = \"/event_live\"";
        let read: Read = toml::from_str(&format!("{bare}\non_air = \"/obs_streaming\"")).unwrap();
        let ids = ["10.0.0.24:8910".to_owned()];
        read.check(&ids).unwrap();
        let whole = Read {
            on_air: Some("/".into()),
            ..read.clone()
        };
        assert!(whole.check(&ids).unwrap_err().contains("names no field"));
        for (status, says) in [
            (r#"{"obs_streaming": true}"#, Some(true)),
            (r#"{"obs_streaming": false}"#, Some(false)),
            (r#"{"obs_streaming": null}"#, None),
            (r#"{"event_live": true}"#, None),
        ] {
            let svc = [crate::services::parse(&ids[0], status).unwrap()];
            assert_eq!(read.streams(&svc), says, "{status}");
            let without: Read = toml::from_str(bare).unwrap();
            assert_eq!(without.streams(&svc), None);
        }
        assert_eq!(read.streams(&[]), None);
    }

    /// A service of the app `app` on the machine `name`, switched `state`.
    fn service(id: &str, app: &str, name: &str, state: &str, health: &str) -> Service {
        let status = format!(
            r#"{{"app": "{app}", "health": "{health}", "problems": [], "contract": 2,
                "state": "{state}", "machine": {{"name": "{name}", "addresses": []}}}}"#
        );
        let mut s = crate::services::parse(id, &status).unwrap();
        s.age_s = Some(3);
        s
    }

    #[test]
    fn only_the_obs_on_its_own_machine_is_asked() {
        let read: Read =
            toml::from_str("service = \"stream.lan:8910\"\npointer = \"/event_live\"").unwrap();
        let own = service("stream.lan:8910", "restreamer", "stream-snv", "on", "ok");
        // The strih's is off for good since vswitcher cuts there.
        let strih = service("10.0.0.22:8899", "obs", "strih-snv", "off", "ok");
        let says = |obs: Service| read.obs(&[own.clone(), strih.clone(), obs]);
        for (id, name) in [("stream.lan:8899", "x"), ("10.0.0.24:8899", "STREAM-SNV")] {
            for (state, health, is) in [
                ("on", "ok", Obs::Runs),
                ("off", "ok", Obs::Off),
                // An input stands, or OBS was closed by hand; it failed; it
                // runs though it is off.
                ("on", "warn", Obs::Untold),
                ("on", "bad", Obs::Untold),
                ("off", "bad", Obs::Untold),
            ] {
                assert_eq!(says(service(id, "obs", name, state, health)), is, "{id}");
            }
        }
        let runs = service("stream.lan:8899", "obs", "stream-snv", "on", "ok");
        let mut gone = runs.clone();
        gone.error = Some("timed out".into());
        assert_eq!(says(gone), Obs::Untold);
        let mut old = runs.clone();
        old.age_s = Some(181);
        assert_eq!(says(old), Obs::Untold);
        let other = service("stream.lan:8896", "vcapture", "stream-snv", "on", "ok");
        assert_eq!(says(other), Obs::Untold);
        assert_eq!(read.obs(&[runs]), Obs::Untold, "without its own service");
    }

    #[test]
    fn the_program_that_broadcasts_is_named_only_when_it_is_the_only_one() {
        let read: Read =
            toml::from_str("service = \"stream.lan:8910\"\npointer = \"/event_live\"").unwrap();
        let own = service("stream.lan:8910", "restreamer", "stream-snv", "on", "ok");
        let on_pc = |app: &str, state: &str| service(app, app, "stream-snv", state, "ok");
        let named = |obs: &Service, streamer: &Service| {
            let all = [own.clone(), obs.clone(), streamer.clone()];
            read.program(&all).map(|s| s.id.clone())
        };
        let (obs, streamer) = (on_pc("obs", "on"), on_pc("streamer", "on"));
        let off = |app: &str| on_pc(app, "off");
        assert_eq!(named(&obs, &off("streamer")).as_deref(), Some("obs"));
        assert_eq!(named(&off("obs"), &streamer).as_deref(), Some("streamer"));
        assert_eq!(named(&off("obs"), &off("streamer")), None);
        assert_eq!(named(&obs, &streamer), None, "both are on");
        // One that was on fell silent `age` ago: it may broadcast still.
        let silent = |s: &Service, age: i64| {
            let mut s = s.clone();
            (s.error, s.age_s) = (Some("timed out".into()), Some(age));
            s
        };
        assert_eq!(named(&silent(&obs, 30), &streamer), None);
        assert_eq!(named(&obs, &silent(&streamer, 30)), None);
        assert_eq!(named(&silent(&obs, 30), &off("streamer")), None);
        let long = silent(&obs, 601);
        assert_eq!(named(&long, &streamer).as_deref(), Some("streamer"));
        // It was off when it fell silent.
        let gone = silent(&off("obs"), 30);
        assert_eq!(named(&gone, &streamer).as_deref(), Some("streamer"));
    }

    #[test]
    fn of_obs_and_streamer_on_one_pc_the_one_that_runs_has_the_word() {
        // #434: OBS stays installed as the way back.
        let read: Read =
            toml::from_str("service = \"stream.lan:8910\"\npointer = \"/event_live\"").unwrap();
        let on_pc = |id: &str, app: &str, (state, health): (&str, &str)| {
            service(
                &format!("stream.lan:{id}"),
                app,
                "stream-snv",
                state,
                health,
            )
        };
        let says = |obs, streamer| {
            read.obs(&[
                on_pc("8910", "restreamer", ("on", "ok")),
                on_pc("8899", "obs", obs),
                on_pc("8785", "streamer", streamer),
            ])
        };
        let (on, off, bad) = (("on", "ok"), ("off", "ok"), ("on", "bad"));
        for (obs, streamer, is) in [
            (off, on, Obs::Runs),
            (on, off, Obs::Runs),
            // Streamer tried beside OBS, whatever it says.
            (on, bad, Obs::Runs),
            (off, off, Obs::Off),
            // Its broadcast is out: it runs.
            (off, bad, Obs::Runs),
            // OBS's word stands on a log: its trouble is no "off".
            (bad, off, Obs::Untold),
        ] {
            assert_eq!(says(obs, streamer), is, "{obs:?} {streamer:?}");
        }
        // A streamer that fell silent while on may have crashed in a service;
        // one that did so long ago, or was off, or is known only from before
        // the server's start, has no word, with OBS or alone.
        let mut gone = on_pc("8785", "streamer", on);
        gone.error = Some("refused".into());
        let mut lately = gone.clone();
        lately.age_s = Some(SERVICE_S);
        gone.age_s = Some(SERVICE_S + 1);
        let (mut was_off, mut seen) = (lately.clone(), lately.clone());
        was_off.state = Some("off".into());
        seen.state = None;
        let own = on_pc("8910", "restreamer", on);
        let with = |others: &[Service]| read.obs(&[std::slice::from_ref(&own), others].concat());
        assert_eq!(with(&[on_pc("8899", "obs", off), lately]), Obs::Untold);
        for s in [gone.clone(), was_off, seen] {
            assert_eq!(with(&[on_pc("8899", "obs", off), s]), Obs::Off);
        }
        assert_eq!(with(&[gone]), Obs::Untold);
        assert_eq!(with(&[on_pc("8785", "streamer", off)]), Obs::Off);
    }

    #[test]
    fn a_word_that_is_not_given_any_more_stands_as_long_as_it_can_be_true() {
        use Obs::{Off, Runs, Untold};
        let mut st = Stream::default();
        assert_eq!(st.look(None, true, Runs, s(5)), None, "never said");
        assert_eq!(st.look(None, true, Untold, s(6)), None);
        assert_eq!(st.look(None, true, Off, s(10)), Some(false));
        assert_eq!(st.look(Some(false), true, Runs, s(15)), Some(false));
        assert_eq!(st.look(None, true, Runs, s(134)), Some(false));
        assert_eq!(st.look(None, true, Runs, s(135)), None);
        // A trouble of OBS's, or one failed read, brings no old "no" back.
        assert_eq!(st.look(None, true, Untold, s(140)), None);
        assert_eq!(st.look(Some(false), true, Runs, s(145)), Some(false));
        assert_eq!(st.look(None, true, Untold, s(4000)), Some(false));
        assert_eq!(st.look(None, true, Runs, s(4119)), Some(false));
        assert_eq!(st.look(None, true, Runs, s(4120)), None);
        assert_eq!(st.look(Some(true), true, Runs, s(4125)), Some(true));
        assert_eq!(st.look(None, true, Off, s(8000)), Some(true), "in it");
        for obs in [Runs, Off, Untold] {
            let mut st = st;
            assert_eq!(st.look(None, false, obs, s(8005)), Some(false), "over");
            assert_eq!(st.look(None, true, obs, s(8010)), Some(false));
        }
        assert_eq!(
            Stream::new(true).look(None, true, Off, s(5)),
            Some(true),
            "alarms of it were open when the server stopped"
        );
        let mut st = Stream::new(false);
        assert_eq!(st.look(None, false, Runs, s(5)), None);
        assert_eq!(st.look(None, false, Untold, s(10)), Some(false));
        assert_eq!(st.look(None, true, Untold, s(4000)), Some(false));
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
