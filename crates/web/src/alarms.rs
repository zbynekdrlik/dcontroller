//! The venue's open alarms in one line on every page but the Map, whose
//! strip says them (`mapstrip.rs`, #454) (#259 step 5), where
//! the clock alarm stands: what the box judged during a production
//! (`GET /api/alarms`), each alarm by its newest words, a link to its
//! place. Outside a production only a clock's is one, after ten minutes;
//! until then the clock alarm shows as before. Pure: the line from the answer.

use mcontrol_api::{Alarm, Alarms, ReadyRead};

/// The most alarms the line names, the newest; the rest are a count.
pub const SHOWN: usize = 5;
/// The judge looks every 5 s: this long without a look, s, it stopped.
pub const STOPPED_S: u64 = 60;

/// One alarm in the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub words: String,
    /// Its place: its box or line on the Map, the Clock page for a clock.
    pub href: String,
    /// Who can act and since when, unix seconds, for the hover.
    pub project: String,
    pub since: i64,
    /// What it is about ([`Alarm::key`]), and the read that judged it: the
    /// Map's strip says a trouble once.
    pub key: String,
    pub read: Option<ReadyRead>,
}

impl Item {
    /// What the key names, of an alarm of this `kind`.
    pub fn of(&self, kind: &str) -> Option<&str> {
        self.key.strip_prefix(kind)?.strip_prefix(':')
    }
}

/// The line every page shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    /// Every open one, the newest first.
    pub items: Vec<Item>,
    /// For how long the judge has not looked, minutes, once it stopped.
    pub stopped_min: Option<u64>,
    /// A clock's alarm is open: the clock alarm's own line would say it
    /// twice.
    pub clock: bool,
    /// The read that says a production runs never answered: no
    /// production is judged (#259).
    pub unread: bool,
    /// How long it has said nothing, minutes, from 10 on.
    pub unread_min: Option<u64>,
    /// A production runs and its stream is on the air, where the box's
    /// config says who tells it: an event's preparation is none.
    pub on_air: bool,
}

/// The newest answer's line, for the Map's own strip: there each trouble
/// is said once (#454).
#[derive(Clone, Copy)]
pub struct Open(pub leptos::prelude::RwSignal<Line>);

impl Line {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.stopped_min.is_none()
    }

    /// How many are open besides the [`SHOWN`] the line names.
    pub fn more(&self) -> usize {
        self.items.len().saturating_sub(SHOWN)
    }
}

fn item(a: &Alarm) -> Item {
    let href = match &a.read {
        Some(read) => crate::readiness::hash(read),
        None if a.of_clock() => "#clock".to_owned(),
        None => "#map".to_owned(),
    };
    Item {
        words: a.last.clone(),
        href,
        project: a.project.clone(),
        since: a.start,
        key: a.key.clone(),
        read: a.read.clone(),
    }
}

/// The production's read silent this long is said, s, whatever it last
/// said (#259: a stale "no" left a production unjudged).
pub const UNREAD_SAID_S: u64 = 600;

/// The line for the server's answer.
pub fn line(a: &Alarms) -> Line {
    let unread_min = a.unread_s.filter(|s| *s >= UNREAD_SAID_S).map(|s| s / 60);
    Line {
        items: a.open.iter().map(item).collect(),
        stopped_min: a.judged_s.filter(|s| *s >= STOPPED_S).map(|s| s / 60),
        clock: a.open.iter().any(Alarm::of_clock),
        unread: a.production == Some(mcontrol_api::Production::Unknown) || unread_min.is_some(),
        unread_min,
        on_air: a.production == Some(mcontrol_api::Production::On) && a.on_air != Some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcontrol_api::{Production, ReadKind, ReadyRead};

    fn alarm(key: &str, words: &str, read: Option<(ReadKind, &str)>) -> Alarm {
        Alarm {
            key: key.into(),
            words: "as it started".into(),
            last: words.into(),
            project: "obs".into(),
            start: 1_000,
            end: None,
            reason: None,
            production: Production::On,
            read: read.map(|(kind, target)| ReadyRead {
                kind,
                target: target.into(),
                pointer: None,
            }),
        }
    }

    #[test]
    fn each_open_alarm_is_its_newest_words_and_its_place() {
        let a = Alarms {
            judged_s: Some(3),
            open: vec![
                alarm(
                    "lost:jxs:b:in",
                    "cam2 → b: 9 pictures damaged in 5 min",
                    Some((ReadKind::VideoLine, "jxs:b:in")),
                ),
                alarm("silent:b", "b: no answer", Some((ReadKind::Video, "b"))),
                alarm(
                    "event:TV",
                    "TV off: no answer",
                    Some((ReadKind::Service, "10.0.0.5:80")),
                ),
                alarm("reader:video", "video network: not read", None),
            ],
            ..Alarms::default()
        };
        let l = line(&a);
        let got: Vec<(&str, &str)> = l
            .items
            .iter()
            .map(|i| (i.words.as_str(), i.href.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "cam2 → b: 9 pictures damaged in 5 min",
                    "#map/video/jxs%3Ab%3Ain"
                ),
                ("b: no answer", "#map/device/b"),
                ("TV off: no answer", "#map/service/10.0.0.5%3A80"),
                ("video network: not read", "#map"),
            ]
        );
        assert_eq!((l.more(), l.clock, l.stopped_min), (0, false, None));
        let of = |k| l.items.iter().filter_map(|i| i.of(k)).collect::<Vec<_>>();
        assert_eq!((of("lost"), of("event")), (vec!["jxs:b:in"], vec!["TV"]));
        assert_eq!(of("eve"), Vec::<&str>::new());
        assert!(!l.is_empty());
        assert!(line(&Alarms::default()).is_empty());
    }

    #[test]
    fn a_clocks_alarm_links_the_clock_page_and_takes_the_clock_lines_place() {
        let mut a = Alarms {
            open: vec![alarm("clock:dsg", "dsg clock: follower not locked", None)],
            ..Alarms::default()
        };
        let l = line(&a);
        assert_eq!(l.items[0].href, "#clock");
        assert!(l.clock);
        a.open[0].key = "clocks".into();
        assert!(line(&a).clock);
        a.open[0].key = "event:clock tower".into();
        assert!(!line(&a).clock);
    }

    #[test]
    fn more_than_the_line_holds_is_a_count_the_clock_among_them_too() {
        let mut open: Vec<Alarm> = (0..7).map(|i| alarm(&format!("k{i}"), "x", None)).collect();
        open.push(alarm("clock:dsg", "dsg clock", None));
        let l = line(&Alarms {
            open,
            ..Alarms::default()
        });
        assert_eq!((l.items.len(), l.more(), l.clock), (8, 3, true));
    }

    #[test]
    fn a_production_read_that_never_answered_is_said_apart_from_the_alarms() {
        let a = Alarms {
            production: Some(Production::Unknown),
            judged_s: Some(3),
            ..Alarms::default()
        };
        let l = line(&a);
        assert!(l.unread);
        assert!(l.is_empty(), "no alarm line for it");
        assert!(!l.on_air);
        for p in [Production::On, Production::Off] {
            let a = Alarms {
                production: Some(p),
                ..a.clone()
            };
            let l = line(&a);
            assert_eq!((l.unread, l.on_air), (false, p == Production::On), "{p:?}");
        }
        // The preparation of an event is a production before its stream.
        for (says, is) in [(Some(false), false), (Some(true), true), (None, true)] {
            let a = Alarms {
                production: Some(Production::On),
                on_air: says,
                ..Alarms::default()
            };
            assert_eq!(line(&a).on_air, is, "{says:?}");
        }
        assert!(!line(&Alarms::default()).unread);
    }

    #[test]
    fn a_production_read_silent_ten_minutes_whatever_it_last_said_is_said_how_long() {
        let at = |p, s| {
            line(&Alarms {
                production: Some(p),
                unread_s: Some(s),
                ..Alarms::default()
            })
        };
        // A stale "no": restreamer died before the event.
        let l = at(Production::Off, 660);
        assert_eq!((l.unread, l.unread_min), (true, Some(11)));
        assert!(l.is_empty());
        let l = at(Production::Off, 599);
        assert_eq!((l.unread, l.unread_min), (false, None));
        assert_eq!(at(Production::Unknown, 130).unread_min, None);
        assert!(at(Production::Unknown, 130).unread);
        assert_eq!(at(Production::Unknown, 700).unread_min, Some(11));
        assert_eq!(at(Production::On, 900).unread_min, Some(15));
    }

    #[test]
    fn a_judge_that_stopped_is_said() {
        let at = |s| {
            line(&Alarms {
                judged_s: Some(s),
                ..Alarms::default()
            })
        };
        assert!(at(59).is_empty());
        assert_eq!(at(60).stopped_min, Some(1));
        assert_eq!(at(3_700).stopped_min, Some(61));
    }
}
