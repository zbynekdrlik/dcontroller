//! Who works in a set of the venue (#406, owner 28.12.2026: "zamikanie prace
//! v band abletone by mal byt nejaky zamok co manazuje dcontroller"): a lock
//! a person takes at once and with no end, a program for some minutes, and
//! an event of the plan by itself. Pure: the server keeps the holds, the
//! page and every program read who has what here.

use serde::{Deserialize, Serialize};

use crate::{Event, Events};

/// The longest a program holds a lock, minutes.
pub const LOCK_MINUTES: i64 = 240;
/// The longest name and reason, characters.
pub const LOCK_TEXT: usize = 200;

/// One lock of the box's config (`[[lock]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockSpec {
    /// `band-live`: what a program names.
    pub id: String,
    /// `Band Ableton`: what a person reads.
    pub name: String,
    /// The machine the set runs on.
    #[serde(default)]
    pub machine: Option<String>,
}

/// Who has a lock. `free` alone lets a program in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LockState {
    Free,
    Person,
    Program,
    Event,
}

/// One hold: whose, why, since when and until when (unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockHold {
    pub who: String,
    pub reason: String,
    /// `null`: a production that runs past its event.
    pub since: Option<i64>,
    /// `null`: no end; a person gives it back.
    pub until: Option<i64>,
}

/// A lock as it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    #[serde(flatten)]
    pub spec: LockSpec,
    pub state: LockState,
    pub holder: Option<LockHold>,
    /// A program whose lock a person or an event took, until it gives it
    /// back or its time is over: it may still be at work.
    pub leaving: Option<LockHold>,
}

/// `GET /api/locks`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locks {
    pub now: i64,
    pub locks: Vec<Lock>,
    /// The start of the next event: no program's hold reaches past it.
    pub next_event: Option<i64>,
}

/// `POST /api/locks/take`: a program takes all of `locks` or none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockTake {
    pub locks: Vec<String>,
    /// `<owner>/<repo>`.
    pub who: String,
    pub reason: String,
    pub minutes: i64,
}

/// What a program got: `lease` gives it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockTaken {
    pub lease: String,
    pub until: i64,
}

/// `409` to a take: why, and the lock in the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockRefused {
    pub why: String,
    pub lock: Box<Lock>,
}

/// `POST /api/locks/give`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockGive {
    pub lease: String,
}

/// `false`: the hold was over already.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockGiven {
    pub given: bool,
}

/// `POST /api/locks/person`: a person takes a lock or gives it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockPerson {
    pub lock: String,
    pub held: bool,
    /// `sound engineer`, `owner`.
    pub who: String,
    /// Where it was pressed, or who writes it on whose word.
    pub by: String,
    /// To give it back: the `since` of the hold that was seen, so that a
    /// page that is behind never ends another person's.
    #[serde(default)]
    pub since: Option<i64>,
}

/// The configured locks: ids of lower-case words, each once, and a name.
pub fn check_locks(specs: &[LockSpec]) -> Result<(), String> {
    for (i, s) in specs.iter().enumerate() {
        let word = |w: &str| {
            !w.is_empty() && (w.bytes()).all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        };
        if !s.id.split('-').all(word) {
            return Err(format!(
                "lock {:?}: an id is lower-case words with dashes",
                s.id
            ));
        }
        if s.name.trim().is_empty() {
            return Err(format!("lock {:?}: no name", s.id));
        }
        if specs[..i].iter().any(|o| o.id == s.id) {
            return Err(format!("lock {:?} is there twice", s.id));
        }
    }
    Ok(())
}

fn text(what: &str, s: &str) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err(format!("no {what}"));
    }
    if s.chars().count() > LOCK_TEXT || s.chars().any(char::is_control) {
        return Err(format!(
            "{what}: at most {LOCK_TEXT} characters on one line"
        ));
    }
    Ok(())
}

fn known(specs: &[LockSpec], id: &str) -> Result<(), String> {
    if specs.iter().any(|s| s.id == id) {
        return Ok(());
    }
    let ids: Vec<&str> = specs.iter().map(|s| s.id.as_str()).collect();
    Err(format!("no lock {id:?} here, there is: {}", ids.join(", ")))
}

/// Whether a program's request can be read at all.
pub fn validate_take(specs: &[LockSpec], req: &LockTake) -> Result<(), String> {
    if req.locks.is_empty() {
        return Err("no locks".to_owned());
    }
    for (i, id) in req.locks.iter().enumerate() {
        known(specs, id)?;
        if req.locks[..i].contains(id) {
            return Err(format!("lock {id:?} is named twice"));
        }
    }
    text("who", &req.who)?;
    text("reason", &req.reason)?;
    let repo = req.who.split_once('/');
    if !repo.is_some_and(|(o, r)| !o.is_empty() && !r.is_empty() && !r.contains('/')) {
        return Err("who: a program is <owner>/<repo>".to_owned());
    }
    if !(1..=LOCK_MINUTES).contains(&req.minutes) {
        return Err(format!("minutes: 1 to {LOCK_MINUTES}"));
    }
    Ok(())
}

pub fn validate_person(specs: &[LockSpec], req: &LockPerson) -> Result<(), String> {
    known(specs, &req.lock)?;
    text("who", &req.who)?;
    text("by", &req.by)?;
    if !req.held && req.since.is_none() {
        return Err("since: which hold it gives back".to_owned());
    }
    Ok(())
}

/// What the plan of events holds now: its event, or the production that
/// still runs.
fn event_hold(e: &Events) -> Option<LockHold> {
    let hold = |reason: String, r: Option<&Event>| LockHold {
        who: "event".to_owned(),
        reason,
        since: r.map(|r| r.start),
        until: r.map(|r| r.end),
    };
    match &e.running {
        Some(r) => Some(hold(r.times.words(), Some(r))),
        None => e.stop.then(|| hold("production runs".to_owned(), None)),
    }
}

/// A lock as it stands at the events' `now`, from the holds that are kept.
/// A person comes first, then an event, then a program whose time is not
/// over.
pub fn lock_now(
    spec: LockSpec,
    person: Option<LockHold>,
    program: Option<LockHold>,
    e: &Events,
) -> Lock {
    let program = program.filter(|p| p.until.is_some_and(|u| u > e.now));
    let event = event_hold(e);
    let (state, holder, leaving) = match (person, event, program) {
        (Some(p), _, left) => (LockState::Person, Some(p), left),
        (None, Some(e), left) => (LockState::Event, Some(e), left),
        (None, None, Some(p)) => (LockState::Program, Some(p), None),
        (None, None, None) => (LockState::Free, None, None),
    };
    Lock {
        spec,
        state,
        holder,
        leaving,
    }
}

/// Until when the program that asks has the locks, or the first in the way.
/// `locks` has every lock of the box; the request was validated.
pub fn may_take(locks: &Locks, req: &LockTake) -> Result<i64, LockRefused> {
    let until = locks.now + req.minutes * 60;
    for lock in (locks.locks.iter()).filter(|l| req.locks.contains(&l.spec.id)) {
        let refused = |why: String| LockRefused {
            why,
            lock: Box::new(lock.clone()),
        };
        if let Some(h) = &lock.holder {
            return Err(refused(format!(
                "{} is held by {}: {}",
                lock.spec.name, h.who, h.reason
            )));
        }
        if let Some(start) = locks.next_event.filter(|s| *s < until) {
            let min = (start - locks.now) / 60;
            return Err(refused(format!("an event begins in {min} min")));
        }
    }
    Ok(until)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventSlot, EventTimes, events_at};

    /// 26.12.2026 22:27 CET, a Saturday, and 27.12.2026 08:00 CET.
    const SATURDAY: i64 = 1_798_320_420;
    const EIGHT: i64 = 1_798_354_800;

    fn at(now: i64, production: bool) -> Events {
        let sunday = EventSlot {
            slot: "sunday".into(),
            events: vec![EventTimes {
                from: "08:00".into(),
                to: "13:00".into(),
                name: "Sunday service".into(),
            }],
        };
        events_at(vec![sunday], now, production)
    }

    fn spec(id: &str) -> LockSpec {
        LockSpec {
            id: id.into(),
            name: format!("{id} set"),
            machine: None,
        }
    }

    fn hold(who: &str, since: i64, until: Option<i64>) -> LockHold {
        LockHold {
            who: who.into(),
            reason: "work".into(),
            since: Some(since),
            until,
        }
    }

    fn engineer() -> Option<LockHold> {
        Some(hold("sound engineer", 5, None))
    }

    fn dasio(until: i64) -> Option<LockHold> {
        Some(hold("zbynekdrlik/dasio", 5, Some(until)))
    }

    #[test]
    fn a_person_comes_before_a_program_and_the_program_is_seen_leaving() {
        let now = |person, program| lock_now(spec("band"), person, program, &at(SATURDAY, false));
        assert_eq!(now(None, None).state, LockState::Free);
        let p = now(None, dasio(SATURDAY + 60));
        assert_eq!((p.state, p.leaving), (LockState::Program, None));
        let both = now(engineer(), dasio(SATURDAY + 60));
        assert_eq!(both.state, LockState::Person);
        assert_eq!(
            (both.holder, both.leaving),
            (engineer(), dasio(SATURDAY + 60))
        );
        // Its time is over: it is not there any more, held or leaving.
        assert_eq!(now(None, dasio(SATURDAY)).state, LockState::Free);
        assert_eq!(now(engineer(), dasio(SATURDAY)).leaving, None);
    }

    #[test]
    fn a_person_has_no_end_even_a_month_later() {
        let l = lock_now(
            spec("band"),
            engineer(),
            None,
            &at(SATURDAY + 30 * 86_400, false),
        );
        assert_eq!(
            (l.state, l.holder.unwrap().until),
            (LockState::Person, None)
        );
    }

    #[test]
    fn an_event_holds_every_lock_from_its_start_to_its_end() {
        let now = |t, production| {
            lock_now(
                spec("band"),
                None,
                dasio(EIGHT + 86_400),
                &at(t, production),
            )
        };
        assert_eq!(now(EIGHT - 1, false).state, LockState::Program);
        let l = now(EIGHT, false);
        assert_eq!(
            (l.state, l.leaving),
            (LockState::Event, dasio(EIGHT + 86_400))
        );
        let h = l.holder.unwrap();
        assert_eq!(
            (h.who.as_str(), h.since, h.until),
            ("event", Some(EIGHT), Some(EIGHT + 5 * 3600))
        );
        assert!(h.reason.contains("Sunday service"), "{}", h.reason);
        assert_eq!(now(EIGHT + 5 * 3600, false).state, LockState::Program);
        // A production that runs past the event still holds it.
        let late = now(EIGHT + 5 * 3600, true);
        assert_eq!(
            (late.state, late.holder.unwrap().until),
            (LockState::Event, None)
        );
        // The engineer who works during the event is named, not the event.
        let own = lock_now(spec("band"), engineer(), None, &at(EIGHT, false));
        assert_eq!(own.state, LockState::Person);
    }

    fn ask(locks: &[&str], minutes: i64) -> LockTake {
        LockTake {
            locks: locks.iter().map(|s| (*s).to_owned()).collect(),
            who: "zbynekdrlik/dasio".into(),
            reason: "driver 1.0.23".into(),
            minutes,
        }
    }

    #[test]
    fn a_program_gets_free_locks_only_all_of_them_or_none() {
        let e = at(SATURDAY, false);
        let locks = |band| Locks {
            now: e.now,
            locks: vec![
                lock_now(spec("master"), None, None, &e),
                lock_now(spec("band"), band, None, &e),
            ],
            next_event: e.next.as_ref().map(|n| n.start),
        };
        assert_eq!(
            may_take(&locks(None), &ask(&["band", "master"], 30)),
            Ok(SATURDAY + 1800)
        );
        let r = may_take(&locks(engineer()), &ask(&["band", "master"], 30)).unwrap_err();
        assert_eq!(r.lock.spec.id, "band");
        assert_eq!(r.why, "band set is held by sound engineer: work");
        // The other set is worked in apart.
        assert!(may_take(&locks(engineer()), &ask(&["master"], 30)).is_ok());
    }

    #[test]
    fn no_program_holds_a_lock_into_an_event() {
        let e = at(EIGHT - 1800, false);
        let l = Locks {
            now: e.now,
            locks: vec![lock_now(spec("band"), None, None, &e)],
            next_event: e.next.as_ref().map(|n| n.start),
        };
        assert!(may_take(&l, &ask(&["band"], 30)).is_ok(), "to its start");
        let r = may_take(&l, &ask(&["band"], 31)).unwrap_err();
        assert_eq!(r.why, "an event begins in 30 min");
    }

    #[test]
    fn what_cannot_be_read_is_refused_in_words() {
        let specs = [spec("band"), spec("master")];
        let no = |r: LockTake| validate_take(&specs, &r).unwrap_err();
        assert!(validate_take(&specs, &ask(&["band"], 240)).is_ok());
        assert_eq!(no(ask(&[], 5)), "no locks");
        assert_eq!(
            no(ask(&["bend"], 5)),
            "no lock \"bend\" here, there is: band, master"
        );
        assert_eq!(
            no(ask(&["band", "band"], 5)),
            "lock \"band\" is named twice"
        );
        assert_eq!(no(ask(&["band"], 0)), "minutes: 1 to 240");
        assert_eq!(no(ask(&["band"], 241)), "minutes: 1 to 240");
        for who in ["dasio", "/dasio", "zbynekdrlik/", "a/b/c"] {
            let r = LockTake {
                who: who.into(),
                ..ask(&["band"], 5)
            };
            assert_eq!(no(r), "who: a program is <owner>/<repo>", "{who}");
        }
        let r = LockTake {
            reason: " ".into(),
            ..ask(&["band"], 5)
        };
        assert_eq!(no(r), "no reason");
        let r = LockTake {
            reason: "a\nb".into(),
            ..ask(&["band"], 5)
        };
        assert!(no(r).starts_with("reason: at most 200"));
        let person = |who: &str, by: &str, held, since| {
            let r = LockPerson {
                lock: "band".into(),
                held,
                who: who.into(),
                by: by.into(),
                since,
            };
            validate_person(&specs, &r)
        };
        assert!(person("sound engineer", "fohmixer tablet", true, None).is_ok());
        assert!(person("sound engineer", "fohmixer tablet", false, Some(5)).is_ok());
        assert_eq!(
            person("owner", "x", false, None).unwrap_err(),
            "since: which hold it gives back"
        );
        assert_eq!(person("", "x", true, None).unwrap_err(), "no who");
        assert_eq!(person("owner", "", true, None).unwrap_err(), "no by");
    }

    #[test]
    fn a_lock_is_read_back_as_it_was_sent() {
        let l = lock_now(
            spec("band"),
            engineer(),
            dasio(SATURDAY + 60),
            &at(SATURDAY, false),
        );
        let v = serde_json::to_value(&l).unwrap();
        assert_eq!(
            (v["id"].as_str(), v["state"].as_str()),
            (Some("band"), Some("person"))
        );
        assert!(v["holder"]["until"].is_null());
        assert_eq!(serde_json::from_value::<Lock>(v).unwrap(), l);
    }

    #[test]
    fn a_config_names_each_lock_once_by_a_word_id() {
        assert!(check_locks(&[spec("band-live"), spec("master-live")]).is_ok());
        assert!(check_locks(&[]).is_ok());
        for bad in ["", "Band", "band live", "-band", "band--live"] {
            assert!(check_locks(&[spec(bad)]).is_err(), "{bad:?}");
        }
        assert!(
            check_locks(&[spec("band"), spec("band")])
                .unwrap_err()
                .contains("twice")
        );
        let blank = LockSpec {
            name: " ".into(),
            ..spec("band")
        };
        assert!(check_locks(&[blank]).is_err());
    }
}
