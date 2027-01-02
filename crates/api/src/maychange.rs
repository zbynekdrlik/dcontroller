//! May a computer of the venue change a program now (#478)? The computers
//! bring themselves to the pinned versions (owner, 1.1.2027), so each asks
//! before it restarts anything: the plan of events, who holds it in the
//! rig's lease and who has it booked, in one answer. Pure; the contract is
//! in `docs/may-change.md`.

use serde::{Deserialize, Serialize};

use crate::Events;
use crate::rigtest::{Holder, Planned};

/// How long before an event no computer changes by itself any more, s: one
/// change takes `CHANGE_MINUTES` at most and goes back by itself when it is
/// not well, and then somebody has time for a look. Twelve hours wasted the
/// days of a week with a service every evening (owner, 2.1.2027, #484).
pub const QUIET_BEFORE_S: i64 = 2 * 3600;
/// The longest hold a computer takes for itself: what nobody has to ask for
/// in the rig's lease.
pub const CHANGE_MINUTES: i64 = 15;

/// `GET /api/may-change/<computer>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MayChange {
    pub computer: String,
    pub may: bool,
    /// Why not.
    pub why: Option<String>,
    /// It may: until when nothing is in the way. It may not: when that is
    /// over by the plan. `None`: nothing in sight, or nobody can say.
    pub until: Option<i64>,
    /// Who holds the computer now, whoever it is; `None`: nobody.
    pub hold: Option<ChangeHold>,
    pub now: i64,
}

/// A holder of a computer in the rig's lease. Times are unix seconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeHold {
    pub who: String,
    pub reason: String,
    pub since: Option<i64>,
    pub until: Option<i64>,
}

/// `POST /api/may-change/<computer>/take`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTake {
    pub minutes: i64,
    /// Whose updater asks: a project's `owner/name`.
    pub who: String,
    /// What changes: `vswitcher 1.14.4`.
    pub reason: String,
}

/// The computer is the asker's until `until`; `lease` gives it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTaken {
    pub lease: String,
    pub until: i64,
}

/// Every refusal: why, and when that is over by the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRefused {
    pub why: String,
    pub until: Option<i64>,
}

/// `POST /api/may-change/give`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeGive {
    pub lease: String,
}

/// Whether `computer`, the part `part` of the lease, may change now, with
/// the `plan` of events and the venue's `holders` and bookings as read.
/// `who` asks, by its project's name: a booking of its own that runs is a
/// yes, also in the quiet hours before an event, because whoever made the
/// booking decided that hour (#484).
pub fn may_change(
    computer: &str,
    part: &str,
    who: Option<&str>,
    plan: &Events,
    holders: &[Holder],
    next: &[Planned],
) -> MayChange {
    let now = plan.now;
    let of = |parts: &[String]| parts.iter().any(|p| p == part);
    // Nobody beats for a stale one: anybody may take the lease.
    let hold = (holders.iter().find(|h| !h.stale && of(&h.resources))).map(|h| ChangeHold {
        who: h.repo.clone().unwrap_or_else(|| "somebody".to_owned()),
        reason: h.reason.clone().unwrap_or_default(),
        since: h.since,
        // One that gave no end, or is past it, has none to tell.
        until: (h.until).filter(|u| h.declared_hold_s.is_some() && *u > now),
    });
    let of_who = |p: &Planned| who.is_some() && p.repo.as_deref() == who;
    // The asker's own, where its hours read; every other may have begun.
    let (mine, others): (Vec<_>, Vec<_>) = (next.iter().filter(|p| of(&p.resources)))
        .partition(|p| of_who(p) && p.from.is_some() && p.until.is_some());
    let begun = (others.iter())
        .find(|p| p.from.is_none_or(|f| f <= now) && p.until.is_none_or(|u| u > now));
    let own_hours = (mine.iter().filter(|p| p.from.is_some_and(|f| f <= now)))
        .filter_map(|p| p.until)
        .filter(|u| *u > now)
        .max();
    let first = others.iter().filter_map(|p| p.from);
    let event = plan.next.as_ref();
    let quiet = event.map(|e| e.start - QUIET_BEFORE_S);
    let no = |why: String, until: Option<i64>| (false, Some(why), until);
    let (may, why, until) = if let Some(e) = &plan.running {
        no(format!("an event runs: {}", e.times.words()), Some(e.end))
    } else if plan.stop {
        no("a production runs".to_owned(), None)
    } else if let Some(h) = &hold {
        let reason = Some(h.reason.as_str()).filter(|r| !r.is_empty());
        let why = reason.map_or(String::new(), |r| format!(": {r}"));
        no(format!("held by {}{why}", h.who), h.until)
    } else if let Some(p) = begun {
        let who = p.repo.as_deref().unwrap_or("somebody");
        no(format!("booked by {who}"), p.until)
    } else if let Some(end) = own_hours {
        let end = first.chain(event.map(|e| e.start)).chain([end]).min();
        (true, None, end)
    } else if let Some(e) = event.filter(|e| e.start - QUIET_BEFORE_S <= now) {
        let min = (e.start - now) / 60;
        let why = format!("an event begins in {} h {} min", min / 60, min % 60);
        no(why, Some(e.end))
    } else {
        (true, None, first.chain(quiet).min())
    };
    MayChange {
        computer: computer.to_owned(),
        may,
        why,
        until,
        hold,
        now,
    }
}

/// Until when the asker may have the computer for its minutes, or why not:
/// all of it is to be over before what comes next.
pub fn may_take_computer(now: &MayChange, req: &ChangeTake) -> Result<i64, ChangeRefused> {
    let until = now.now + req.minutes * 60;
    if !now.may {
        return Err(ChangeRefused {
            why: now.why.clone().unwrap_or_default(),
            until: now.until,
        });
    }
    match now.until.filter(|u| *u < until) {
        None => Ok(until),
        Some(u) => Err(ChangeRefused {
            why: format!("only {} min are free", (u - now.now) / 60),
            until: None,
        }),
    }
}

/// What is wrong with a take, if anything; its words are judged where the
/// lease is.
pub fn validate_change(req: &ChangeTake) -> Result<(), String> {
    if (1..=CHANGE_MINUTES).contains(&req.minutes) {
        return Ok(());
    }
    Err(format!("minutes: 1 to {CHANGE_MINUTES}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventSlot, EventTimes, events_at};

    /// Saturday 26.12.2026 15:00 CET; the service is on Sunday 08:00-13:00.
    const SATURDAY: i64 = 1_798_293_600;
    const H: i64 = 3600;

    fn plan(now: i64, production: bool) -> Events {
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

    fn holder(part: &str) -> Holder {
        Holder {
            repo: Some("o/test".into()),
            reason: Some("a soak".into()),
            since: Some(SATURDAY - 60),
            until: Some(SATURDAY + 600),
            declared_hold_s: Some(660),
            resources: vec![part.into()],
            ..Holder::default()
        }
    }

    fn booking(from: i64, until: i64, part: &str) -> Planned {
        Planned {
            repo: Some("o/night".into()),
            reason: Some("its release".into()),
            from: Some(from),
            until: Some(until),
            resources: vec![part.into()],
        }
    }

    fn at(now: i64, holders: &[Holder], next: &[Planned]) -> MayChange {
        may_change("cam2", "snv-cams", None, &plan(now, false), holders, next)
    }

    /// The same, asked by the updater of `o/night`, whose the bookings are.
    fn by_night(now: i64, holders: &[Holder], next: &[Planned]) -> MayChange {
        let who = Some("o/night");
        may_change("cam2", "snv-cams", who, &plan(now, false), holders, next)
    }

    #[test]
    fn a_free_computer_may_change_until_what_comes_next() {
        let free = at(SATURDAY, &[], &[]);
        assert_eq!((free.may, free.why.as_deref()), (true, None));
        assert_eq!(free.until, Some(SATURDAY + 15 * H), "06:00, 2 h before it");
        assert_eq!((free.computer.as_str(), free.now), ("cam2", SATURDAY));
        let tests = [
            booking(SATURDAY + 3 * H, SATURDAY + 4 * H, "snv-cams"),
            booking(SATURDAY + H, SATURDAY + 2 * H, "stream-snv"),
        ];
        assert_eq!(at(SATURDAY, &[], &tests).until, Some(SATURDAY + 3 * H));
        // With nothing planned nobody can say an end.
        let never = may_change(
            "x",
            "x",
            None,
            &events_at(vec![], SATURDAY, false),
            &[],
            &[],
        );
        assert_eq!((never.may, never.until), (true, None));
    }

    #[test]
    fn never_from_two_hours_before_an_event_to_its_end() {
        let end = SATURDAY + 22 * H;
        // The owner, 2.1.2027: twelve hours were a waste of the evening.
        assert!(at(SATURDAY + 15 * H - 1, &[], &[]).may);
        let early = at(SATURDAY + 15 * H, &[], &[]);
        assert_eq!((early.may, early.until), (false, Some(end)));
        assert_eq!(early.why.as_deref(), Some("an event begins in 2 h 0 min"));
        let morning = at(SATURDAY + 16 * H + 1800, &[], &[]);
        assert_eq!(
            morning.why.as_deref(),
            Some("an event begins in 0 h 30 min")
        );
        let in_it = at(SATURDAY + 18 * H, &[], &[]);
        assert_eq!((in_it.may, in_it.until), (false, Some(end)));
        assert!(in_it.why.unwrap().starts_with("an event runs: "));
        assert!(at(end, &[], &[]).may, "right after it");
        // A production that goes on past its event, or that no plan has.
        let late = may_change("cam2", "snv-cams", None, &plan(end, true), &[], &[]);
        assert_eq!((late.may, late.until), (false, None));
        assert_eq!(late.why.as_deref(), Some("a production runs"));
    }

    #[test]
    fn who_holds_it_or_has_it_booked_now_is_in_the_way() {
        let held = at(SATURDAY, &[holder("strih-snv"), holder("snv-cams")], &[]);
        assert_eq!((held.may, held.until), (false, Some(SATURDAY + 600)));
        assert_eq!(held.why.as_deref(), Some("held by o/test: a soak"));
        let hold = held.hold.unwrap();
        assert_eq!(
            (hold.who.as_str(), hold.reason.as_str()),
            ("o/test", "a soak")
        );
        assert_eq!(
            (hold.since, hold.until),
            (Some(SATURDAY - 60), Some(SATURDAY + 600))
        );
        let other = at(SATURDAY, &[holder("strih-snv")], &[]);
        assert_eq!((other.may, other.hold), (true, None));
        // Past its time it holds on, and nobody knows how long; one that
        // gave no end never did.
        let late = at(SATURDAY + 900, &[holder("snv-cams")], &[]);
        assert_eq!((late.may, late.until), (false, None));
        let endless = Holder {
            declared_hold_s: None,
            ..holder("snv-cams")
        };
        assert_eq!(at(SATURDAY, &[endless], &[]).until, None);
        let gone = Holder {
            stale: true,
            ..holder("snv-cams")
        };
        assert_eq!(at(SATURDAY, &[gone], &[]).hold, None);
        // Nothing of it reads: held all the same.
        let torn = Holder {
            resources: vec!["snv-cams".into()],
            ..Holder::default()
        };
        assert_eq!(
            at(SATURDAY, &[torn], &[]).why.as_deref(),
            Some("held by somebody")
        );

        let hours = [booking(SATURDAY, SATURDAY + H, "snv-cams")];
        let booked = at(SATURDAY, &[], &hours);
        assert_eq!((booked.may, booked.until), (false, Some(SATURDAY + H)));
        assert_eq!(booked.why.as_deref(), Some("booked by o/night"));
        assert_eq!(booked.hold, None);
        assert!(at(SATURDAY + H, &[], &hours).may, "its hours are over");
        let unread = Planned {
            resources: vec!["snv-cams".into()],
            ..Planned::default()
        };
        assert!(!at(SATURDAY, &[], &[unread]).may);
    }

    #[test]
    fn in_its_own_booked_hours_an_updater_may_also_shortly_before_an_event() {
        // Sunday 06:30 to 07:30, the service is at 08:00.
        let from = SATURDAY + 15 * H + H / 2;
        let until = from + H;
        let hours = [booking(from, until, "snv-cams")];
        let mine = by_night(from, &[], &hours);
        assert_eq!(
            (mine.may, mine.why.as_deref(), mine.until),
            (true, None, Some(until))
        );
        // Only in them, only its own, only that computer's, only by name.
        assert!(!by_night(from - 1, &[], &hours).may);
        let after = by_night(until, &[], &hours);
        assert_eq!(after.why.as_deref(), Some("an event begins in 0 h 30 min"));
        assert_eq!(
            at(from, &[], &hours).why.as_deref(),
            Some("booked by o/night")
        );
        let other = [booking(from, until, "stream-snv")];
        assert!(!by_night(from, &[], &other).may);
        let unnamed = [Planned {
            repo: None,
            ..booking(from, until, "snv-cams")
        }];
        assert!(!at(from, &[], &unnamed).may, "nobody is nobody's name");
        // Hours that do not read are no consent.
        for unread in [
            Planned {
                from: None,
                ..hours[0].clone()
            },
            Planned {
                until: None,
                ..hours[0].clone()
            },
        ] {
            assert!(!by_night(from, &[], &[unread]).may);
        }
        // A hold is in the way, whoever's; so is somebody else's booking.
        let held = by_night(from, &[holder("snv-cams")], &hours);
        assert_eq!(held.why.as_deref(), Some("held by o/test: a soak"));
        let others = |from, until| Planned {
            repo: Some("o/day".into()),
            ..booking(from, until, "snv-cams")
        };
        let both = [hours[0].clone(), others(from, until)];
        let refused = by_night(from, &[], &both);
        assert_eq!(refused.why.as_deref(), Some("booked by o/day"));
        let next = [hours[0].clone(), others(from + H / 2, until + H)];
        assert_eq!(by_night(from, &[], &next).until, Some(from + H / 2));
    }

    #[test]
    fn its_own_hours_never_reach_into_an_event() {
        let start = SATURDAY + 17 * H;
        let long = [booking(start - H, start + H, "snv-cams")];
        assert_eq!(by_night(start - H, &[], &long).until, Some(start));
        let in_it = by_night(start, &[], &long);
        assert!(in_it.why.unwrap().starts_with("an event runs: "));
        let p = plan(start - H, true);
        let live = may_change("cam2", "snv-cams", Some("o/night"), &p, &[], &long);
        assert_eq!(live.why.as_deref(), Some("a production runs"));
    }

    #[test]
    fn hours_of_its_own_later_are_not_in_an_updaters_way() {
        let later = [booking(SATURDAY + H, SATURDAY + 2 * H, "snv-cams")];
        let quiet = Some(SATURDAY + 15 * H);
        assert_eq!(by_night(SATURDAY, &[], &later).until, quiet);
        assert_eq!(at(SATURDAY, &[], &later).until, Some(SATURDAY + H));
    }

    #[test]
    fn a_hold_is_over_before_what_comes_next() {
        let take = |minutes| ChangeTake {
            minutes,
            who: "o/boxes".into(),
            reason: "vswitcher 1.14.4".into(),
        };
        let quiet = SATURDAY + 15 * H;
        let near = at(quiet - 600, &[], &[]);
        assert_eq!(may_take_computer(&near, &take(10)), Ok(quiet));
        let refused = may_take_computer(&near, &take(11)).unwrap_err();
        assert_eq!(refused.why, "only 10 min are free");
        let held = at(SATURDAY, &[holder("snv-cams")], &[]);
        let refused = may_take_computer(&held, &take(1)).unwrap_err();
        assert_eq!(refused.why, "held by o/test: a soak");
        assert_eq!(refused.until, Some(SATURDAY + 600));
        for (minutes, ok) in [(0, false), (1, true), (15, true), (16, false)] {
            assert_eq!(validate_change(&take(minutes)).is_ok(), ok, "{minutes}");
        }
    }
}
