//! The plan of a venue's events (#386, owner 26.12.2026: "ty mas udrizavat
//! info pre projekty kedy su eventy"): what is on a weekday, and what is on
//! one date in its place. From an event's start (its preparation) to its end
//! no project develops on the rig or installs a new version. Pure: the
//! server stores the plan, the page shows it, both read it here.

use serde::{Deserialize, Serialize};
use time::{Date, Duration, Month, Time, Weekday};

use crate::clock;

/// How far ahead `GET /api/events` lists the days, weeks.
pub const EVENT_WEEKS: i64 = 8;
/// The most events of one day, and the longest name of one, characters.
pub const EVENTS_A_DAY: usize = 4;
pub const EVENT_NAME: usize = 60;

/// An event's times as Bratislava's clock shows them, `HH:MM`, and its name.
/// An end not after its start is on the next day.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventTimes {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub name: String,
}

/// One entry of the plan: what is on a weekday (`sunday`) or on a date
/// (`2026-12-27`), whose entry takes the place of its weekday's. No events:
/// none on that date, whatever its weekday has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSlot {
    pub slot: String,
    pub events: Vec<EventTimes>,
}

/// `POST /api/events`: `slot`'s events; `null` takes its entry out (a date
/// has its weekday's again). The key is required, so a request that forgot
/// it takes nothing out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSet {
    pub slot: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub events: Option<Vec<EventTimes>>,
}

/// One event on its day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// `2026-12-27`.
    pub day: String,
    #[serde(flatten)]
    pub times: EventTimes,
    /// Unix seconds.
    pub start: i64,
    pub end: i64,
}

/// A day of the plan with an event, or whose event was taken off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDay {
    pub day: String,
    pub weekday: String,
    pub events: Vec<Event>,
    /// The day has an entry of its own.
    pub own: bool,
}

/// `GET /api/events`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Events {
    pub now: i64,
    /// An event runs, or a production still does: no development on the
    /// rig, no new version, until it is false.
    pub stop: bool,
    pub running: Option<Event>,
    /// The first event that has not started.
    pub next: Option<Event>,
    /// The days of the next [`EVENT_WEEKS`] weeks that have events or an
    /// entry of their own, today first, then each later date with an entry.
    pub upcoming: Vec<EventDay>,
    pub plan: Vec<EventSlot>,
    /// Entries of the stored plan the server could not read and left out:
    /// with any, `running` and `next` may miss an event (#432).
    #[serde(default)]
    pub unread: usize,
}

const DAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];

/// A weekday's word in the plan.
pub fn weekday_word(d: Weekday) -> &'static str {
    DAYS.iter().find(|x| x.1 == d).map_or("", |x| x.0)
}

/// The weekday words, Monday first.
pub fn weekday_words() -> [&'static str; 7] {
    DAYS.map(|x| x.0)
}

/// The date a slot or a day names, `2026-12-27`; `None` for any other text.
pub fn date_of(text: &str) -> Option<Date> {
    let mut parts = text.split('-');
    let mut number = |len: usize| {
        let p = parts.next().filter(|p| p.len() == len)?;
        p.bytes().all(|b| b.is_ascii_digit()).then_some(p)
    };
    let (y, m, d) = (number(4)?, number(2)?, number(2)?);
    if parts.next().is_some() {
        return None;
    }
    let month = Month::try_from(m.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

fn day_text(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// `HH:MM`.
fn time_of(text: &str) -> Option<Time> {
    let (h, m) = text.split_once(':')?;
    let two = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !two(h) || !two(m) {
        return None;
    }
    Time::from_hms(h.parse().ok()?, m.parse().ok()?, 0).ok()
}

impl EventTimes {
    /// `08:00–13:00 Sunday service`.
    pub fn words(&self) -> String {
        let times = format!("{}\u{2013}{}", self.from, self.to);
        match self.name.as_str() {
            "" => times,
            name => format!("{times} {name}"),
        }
    }

    fn on(&self, day: Date) -> Option<Event> {
        let (from, to) = (time_of(&self.from)?, time_of(&self.to)?);
        let last = if to > from { day } else { day.next_day()? };
        Some(Event {
            day: day_text(day),
            times: self.clone(),
            start: clock::unix_of(day, from)?,
            end: clock::unix_of(last, to)?,
        })
    }
}

/// A slot's events in words.
pub fn event_words(events: &[EventTimes]) -> String {
    if events.is_empty() {
        return "no event".to_owned();
    }
    let all: Vec<String> = events.iter().map(EventTimes::words).collect();
    all.join(", ")
}

/// What is wrong with a request on the date `today`, if anything.
pub fn validate_events(req: &EventSet, today: Date) -> Result<(), String> {
    match date_of(&req.slot) {
        Some(d) if d < today => return Err(format!("{} is over", req.slot)),
        Some(d) if d > today + Duration::days(730) => {
            return Err(format!("{} is more than two years away", req.slot));
        }
        Some(_) => {}
        None if weekday_words().contains(&req.slot.as_str()) => {}
        None => return Err(format!("{:?} is no date and no weekday", req.slot)),
    }
    let events = req.events.as_deref().unwrap_or_default();
    if events.len() > EVENTS_A_DAY {
        return Err(format!("at most {EVENTS_A_DAY} events a day"));
    }
    for e in events {
        let (Some(from), Some(to)) = (time_of(&e.from), time_of(&e.to)) else {
            return Err(format!("{}\u{2013}{}: times are HH:MM", e.from, e.to));
        };
        if from == to {
            return Err(format!("{}: ends when it starts", e.words()));
        }
        if e.name != e.name.trim() || e.name.chars().any(char::is_control) {
            return Err("a name is plain text with no space at its ends".to_owned());
        }
        if e.name.chars().count() > EVENT_NAME {
            return Err(format!("a name has at most {EVENT_NAME} characters"));
        }
    }
    let mut starts: Vec<&str> = events.iter().map(|e| e.from.as_str()).collect();
    starts.sort_unstable();
    if starts.windows(2).any(|w| w[0] == w[1]) {
        return Err("two events start at the same time".to_owned());
    }
    Ok(())
}

/// `slot`'s own entry in `plan`.
pub fn slot_events<'a>(plan: &'a [EventSlot], slot: &str) -> Option<&'a [EventTimes]> {
    (plan.iter().find(|s| s.slot == slot)).map(|s| s.events.as_slice())
}

/// `day` by `plan`: its own entry, else its weekday's; by their starts.
fn on(plan: &[EventSlot], day: Date) -> EventDay {
    let (text, weekday) = (day_text(day), weekday_word(day.weekday()));
    let own = slot_events(plan, &text);
    let times = own.or_else(|| slot_events(plan, weekday));
    let mut events: Vec<Event> = (times.unwrap_or_default().iter())
        .filter_map(|t| t.on(day))
        .collect();
    events.sort_by_key(|e| e.start);
    EventDay {
        day: text,
        weekday: weekday.to_owned(),
        events,
        own: own.is_some(),
    }
}

/// How long before an event's start the venue is to be ready, s (the owner,
/// 31.12.2026, #454: what nobody has switched on yet is no trouble earlier).
pub const READY_BEFORE_S: i64 = 2 * 3600;

/// The venue is to be ready for an event of the plan at `unix`: from
/// [`READY_BEFORE_S`] before the start of one until that one's end.
pub fn event_due(plan: &[EventSlot], unix: i64) -> bool {
    let near = |e: &Event| e.start - READY_BEFORE_S <= unix && unix < e.end;
    // One of yesterday may go on, one of tomorrow may start at 00:30.
    let days = clock::local(unix).map(|t| {
        let d = t.date();
        [d.previous_day(), Some(d), d.next_day()]
    });
    (days.into_iter().flatten().flatten()).any(|d| on(plan, d).events.iter().any(near))
}

/// The plan as it stands at `now`; `production`: one runs (so an event that
/// takes longer still stops the work).
pub fn events_at(plan: Vec<EventSlot>, now: i64, production: bool) -> Events {
    let today = clock::local(now).map(|t| t.date());
    let from = |d: i64| today.and_then(|t| t.checked_add(Duration::days(d)));
    let end = from(EVENT_WEEKS * 7);
    let mut later: Vec<Date> = (plan.iter())
        .filter_map(|s| date_of(&s.slot))
        .filter(|d| end.is_some_and(|e| *d >= e))
        .collect();
    later.sort_unstable();
    let days: Vec<EventDay> = (0..EVENT_WEEKS * 7)
        .filter_map(from)
        .chain(later)
        .map(|d| on(&plan, d))
        .collect();
    let yesterday = from(-1).map(|d| on(&plan, d).events).unwrap_or_default();
    let all = || yesterday.iter().chain(days.iter().flat_map(|d| &d.events));
    // Of two that overlap the one that ends last.
    let running = all()
        .filter(|e| e.start <= now && now < e.end)
        .max_by_key(|e| e.end)
        .cloned();
    let next = all().find(|e| e.start > now).cloned();
    Events {
        now,
        stop: running.is_some() || production,
        running,
        next,
        upcoming: (days.iter())
            .filter(|d| d.own || !d.events.is_empty())
            .cloned()
            .collect(),
        plan,
        unread: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(from: &str, to: &str, name: &str) -> EventTimes {
        EventTimes {
            from: from.into(),
            to: to.into(),
            name: name.into(),
        }
    }

    fn slot(slot: &str, events: &[EventTimes]) -> EventSlot {
        EventSlot {
            slot: slot.into(),
            events: events.to_vec(),
        }
    }

    fn sundays() -> Vec<EventSlot> {
        vec![slot("sunday", &[times("08:00", "13:00", "Sunday service")])]
    }

    /// 26.12.2026 22:27 CET, a Saturday.
    const SATURDAY: i64 = 1_798_320_420;
    /// 27.12.2026 08:00 CET.
    const EIGHT: i64 = 1_798_354_800;

    #[test]
    fn the_weekly_plan_gives_the_next_sundays_and_stops_the_work_in_the_event() {
        let e = events_at(sundays(), SATURDAY, false);
        assert!(!e.stop && e.running.is_none());
        let next = e.next.unwrap();
        assert_eq!((next.day.as_str(), next.start), ("2026-12-27", EIGHT));
        assert_eq!(next.end, EIGHT + 5 * 3600);
        assert_eq!(e.upcoming.len(), 8);
        assert!(e.upcoming.iter().all(|d| d.weekday == "sunday" && !d.own));
        // From the first second to the last.
        let stop = |now: i64| events_at(sundays(), now, false).stop;
        assert!(!stop(EIGHT - 1) && stop(EIGHT));
        assert!(stop(EIGHT + 5 * 3600 - 1) && !stop(EIGHT + 5 * 3600));
        // Longer than planned: the production still runs.
        let late = events_at(sundays(), EIGHT + 5 * 3600, true);
        assert!(late.stop && late.running.is_none());
        assert_eq!(late.next.unwrap().day, "2027-01-03");
    }

    #[test]
    fn a_dates_own_entry_takes_the_place_of_its_weekdays() {
        let mut plan = sundays();
        plan.push(slot("2026-12-27", &[times("14:00", "18:00", "")]));
        plan.push(slot("2027-01-03", &[]));
        plan.push(slot("2026-12-31", &[times("20:00", "01:00", "New Year")]));
        // Later than the weeks ahead: listed all the same, in its order.
        plan.push(slot("2027-06-20", &[times("09:00", "12:00", "")]));
        plan.push(slot("2027-04-04", &[]));
        let e = events_at(plan.clone(), SATURDAY, false);
        let last: Vec<&str> = (e.upcoming.iter().rev().take(3))
            .map(|d| d.day.as_str())
            .collect();
        assert_eq!(last, ["2027-06-20", "2027-04-04", "2027-02-14"]);
        assert_eq!(e.next.as_ref().unwrap().start, EIGHT + 6 * 3600);
        let days: Vec<(&str, bool, usize)> = (e.upcoming.iter())
            .map(|d| (d.day.as_str(), d.own, d.events.len()))
            .collect();
        assert_eq!(
            &days[..4],
            [
                ("2026-12-27", true, 1),
                ("2026-12-31", true, 1),
                ("2027-01-03", true, 0),
                ("2027-01-10", false, 1)
            ]
        );
        // Over midnight: it runs on the next day until its end.
        let one = 1_798_761_600; // 1.1.2027 01:00 CET
        let at = |now: i64| events_at(plan.clone(), now, false);
        assert_eq!(at(one - 1).running.unwrap().times.name, "New Year");
        assert!(at(one).running.is_none());
        assert!(event_due(&plan, one - 1) && !event_due(&plan, one));
        // The cancelled Sunday has no event to be ready for, the moved one
        // at its new hour (14:00).
        assert!(!event_due(&plan, EIGHT + 7 * 86_400));
        assert!(!event_due(&plan, EIGHT) && event_due(&plan, EIGHT + 6 * 3600));
        assert!(!event_due(&plan, SATURDAY));
    }

    /// SNV, 27.12.2026 15:46 CET: "Event: stage TV SD3 not working" in red
    /// nearly three hours after the event's end, because it was Sunday; and
    /// 31.12.2026, nine red things all morning before a service at 17:00,
    /// because nobody had switched them on yet (#454).
    #[test]
    fn an_event_is_due_from_two_hours_before_its_start_until_its_end() {
        let (six, end) = (EIGHT - 2 * 3600, EIGHT + 5 * 3600);
        assert!(!event_due(&sundays(), EIGHT - 8 * 3600), "its midnight");
        assert!(!event_due(&sundays(), six - 1));
        assert!(event_due(&sundays(), six) && event_due(&sundays(), end - 1));
        assert!(!event_due(&sundays(), end));
        // Each event of a day for itself: 08:00 to 13:00, 18:00 to 20:00.
        let two = [slot(
            "sunday",
            &[times("08:00", "13:00", ""), times("18:00", "20:00", "")],
        )];
        let four = EIGHT + 8 * 3600;
        assert!(!event_due(&two, end) && !event_due(&two, four - 1));
        assert!(event_due(&two, four) && event_due(&two, EIGHT + 12 * 3600 - 1));
        assert!(!event_due(&two, EIGHT + 12 * 3600));
        // One that starts just after midnight is due the evening before.
        let early = [slot("sunday", &[times("00:30", "02:00", "")])];
        let half_ten = EIGHT - 9 * 3600 - 1800;
        assert!(!event_due(&early, half_ten - 1) && event_due(&early, half_ten));
    }

    #[test]
    fn a_request_is_a_weekday_or_a_date_to_come_with_whole_times() {
        let today = date_of("2026-12-26").unwrap();
        let ask = |slot: &str, events: Option<Vec<EventTimes>>| {
            let req = EventSet {
                slot: slot.into(),
                events,
            };
            validate_events(&req, today)
        };
        let one = |from: &str, to: &str, name: &str| Some(vec![times(from, to, name)]);
        for slot in ["sunday", "2026-12-26", "2028-02-29"] {
            assert_eq!(ask(slot, one("08:00", "13:00", "Bohoslužba")), Ok(()));
            assert_eq!(ask(slot, Some(vec![])), Ok(()));
            assert_eq!(ask(slot, None), Ok(()));
        }
        for slot in [
            "",
            "Sunday",
            "nedela",
            "2026-12-25",
            "2026-2-1",
            "2027-02-29",
            "2027-01-01-1",
            "2030-01-01",
            "+026-12-27",
        ] {
            assert!(ask(slot, None).is_err(), "{slot:?}");
        }
        for (from, to) in [
            ("8:00", "13:00"),
            ("08:00", "24:00"),
            ("08:00", "08:00"),
            ("", ""),
        ] {
            assert!(ask("sunday", one(from, to, "")).is_err(), "{from} {to}");
        }
        assert!(ask("sunday", one("08:00", "13:00", " x")).is_err());
        assert!(ask("sunday", one("08:00", "13:00", "a\nb")).is_err());
        assert!(ask("sunday", one("08:00", "13:00", &"x".repeat(61))).is_err());
        let twice = vec![times("08:00", "13:00", ""), times("08:00", "09:00", "")];
        assert!(ask("sunday", Some(twice)).is_err());
        let five = (8..13).map(|h| times(&format!("{h:02}:00"), "20:00", ""));
        assert!(ask("sunday", Some(five.collect())).is_err());
        // A request that forgot its events takes nothing out.
        assert!(serde_json::from_str::<EventSet>(r#"{"slot":"sunday"}"#).is_err());
        let none: EventSet = serde_json::from_str(r#"{"slot":"sunday","events":null}"#).unwrap();
        assert_eq!(none.events, None);
    }

    #[test]
    fn a_slots_words_say_its_times_and_that_there_is_none() {
        assert_eq!(event_words(&[]), "no event");
        let two = [
            times("08:00", "13:00", "Service"),
            times("17:00", "21:00", ""),
        ];
        assert_eq!(
            event_words(&two),
            "08:00\u{2013}13:00 Service, 17:00\u{2013}21:00"
        );
        let e = events_at(sundays(), SATURDAY, false);
        let json = serde_json::to_value(e.next.unwrap()).unwrap();
        assert_eq!(json["from"], "08:00");
        assert_eq!(json["day"], "2026-12-27");
    }
}
