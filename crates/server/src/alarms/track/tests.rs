use super::*;
use api::Production::On;

const CONFIRM: u64 = 20;
const CLEAR: u64 = 30;
/// The wall clock at the judge's start.
const UNIX: i64 = 1_000_000;

fn wrong(words: &str) -> Verdict {
    Verdict::Wrong(Wrong {
        words: words.into(),
        project: "obs".into(),
        read: None,
        confirm: Duration::from_secs(CONFIRM),
        clear: Duration::from_secs(CLEAR),
    })
}

fn at(up: u64) -> At {
    At {
        up: Duration::from_secs(up),
        unix: UNIX + i64::try_from(up).unwrap(),
    }
}

/// One look that says `v` of each key.
fn look(t: &mut Tracker, up: u64, v: &[(&str, Verdict)]) -> Vec<Step> {
    let look: Look = v
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    t.look(&look, at(up), On)
}

fn started(steps: &[Step]) -> Vec<&str> {
    steps
        .iter()
        .filter_map(|s| match s {
            Step::Started(a) => Some(a.key.as_str()),
            Step::Ended(_) => None,
        })
        .collect()
}

/// Each end: its key, why, and how long after the judge's start.
fn ended(steps: &[Step]) -> Vec<(&str, &str, i64)> {
    steps
        .iter()
        .filter_map(|s| match s {
            Step::Started(_) => None,
            Step::Ended(a) => Some((
                a.key.as_str(),
                a.reason.as_deref().unwrap(),
                a.end.unwrap() - UNIX,
            )),
        })
        .collect()
}

/// A tracker with an open alarm `x`, started at 0.
fn open() -> Tracker {
    let mut t = Tracker::default();
    for up in (0..=CONFIRM).step_by(5) {
        look(&mut t, up, &[("x", wrong("x wrong"))]);
    }
    assert_eq!(t.open().len(), 1);
    t
}

#[test]
fn a_fault_is_an_alarm_once_it_held_and_ends_once_it_stayed_over() {
    let mut t = Tracker::default();
    for up in [0, 5, 10, 15] {
        assert_eq!(look(&mut t, up, &[("x", wrong("3 lost"))]), [], "{up}");
        assert_eq!(t.open(), []);
    }
    let steps = look(&mut t, 20, &[("x", wrong("9 lost"))]);
    let want = api::Alarm {
        key: "x".into(),
        words: "9 lost".into(),
        last: "9 lost".into(),
        project: "obs".into(),
        // From the first look that saw it.
        start: UNIX,
        end: None,
        reason: None,
        production: On,
        read: None,
    };
    assert_eq!(steps, [Step::Started(want.clone())]);
    // It goes on: no second start, its newest words on it.
    assert_eq!(look(&mut t, 25, &[("x", wrong("90 lost"))]), []);
    assert_eq!(t.open()[0].words, "9 lost");
    assert_eq!(t.open()[0].last, "90 lost");
    // Over: not at once, and its end is the first look that saw it over.
    for up in [30, 35, 59] {
        assert_eq!(look(&mut t, up, &[("x", Verdict::Over(""))]), [], "{up}");
        assert_eq!(t.open().len(), 1);
    }
    let steps = look(&mut t, 60, &[("x", Verdict::Over(""))]);
    assert_eq!(
        steps,
        [Step::Ended(api::Alarm {
            last: "90 lost".into(),
            end: Some(UNIX + 30),
            reason: Some(OVER.into()),
            ..want
        })]
    );
    assert_eq!(t.open(), []);
}

#[test]
fn a_fault_that_comes_and_goes_is_one_alarm() {
    // Wrong 10 s, over 5 s, for five minutes.
    let mut t = Tracker::default();
    let mut steps = Vec::new();
    for up in (0..300).step_by(5) {
        let v = if up % 15 == 10 {
            Verdict::Over("")
        } else {
            wrong("flaps")
        };
        steps.extend(look(&mut t, up, &[("x", v)]));
    }
    assert_eq!(started(&steps), ["x"]);
    assert_eq!(ended(&steps), []);
    // One look wrong now and then is none: each time alone counts nothing.
    let mut t = Tracker::default();
    for up in (0..300).step_by(5) {
        let v = if up % 20 == 0 {
            wrong("once")
        } else {
            Verdict::Over("")
        };
        assert_eq!(look(&mut t, up, &[("x", v)]), [], "{up}");
    }
    // Over for its clear time on its way: it starts from nothing again.
    let mut t = Tracker::default();
    for up in [0, 5, 10, 15] {
        look(&mut t, up, &[("x", wrong("x"))]);
    }
    for up in [20, 50] {
        look(&mut t, up, &[("x", Verdict::Over(""))]);
    }
    assert_eq!(look(&mut t, 55, &[("x", wrong("x"))]), []);
    assert_eq!(look(&mut t, 60, &[("x", wrong("x"))]), []);
    assert_eq!(t.open(), []);
}

#[test]
fn what_nobody_can_judge_neither_ends_an_alarm_nor_makes_one() {
    let mut t = open();
    for up in [25, 100, 1000] {
        assert_eq!(look(&mut t, up, &[]), []);
    }
    assert_eq!(t.open().len(), 1);
    // On its way: the time nobody saw it does not count.
    let mut t = Tracker::default();
    look(&mut t, 0, &[("x", wrong("x"))]);
    look(&mut t, 5, &[]);
    assert_eq!(look(&mut t, 600, &[("x", wrong("x"))]), []);
    assert_eq!(look(&mut t, 615, &[("x", wrong("x"))]), []);
    assert_eq!(
        started(&look(&mut t, 620, &[("x", wrong("x"))])),
        ["x"],
        "20 s seen in two goes"
    );
}

#[test]
fn a_part_of_another_alarm_is_none_and_an_open_one_ends_under_it() {
    let part = || Verdict::Part("box".into());
    let mut t = Tracker::default();
    // On its way when its box goes silent: forgotten, however long.
    for up in [0, 5, 10] {
        look(&mut t, up, &[("line", wrong("line"))]);
    }
    let mut steps = Vec::new();
    for up in (15..=100).step_by(5) {
        steps.extend(look(
            &mut t,
            up,
            &[("a-line", part()), ("box", wrong("box")), ("line", part())],
        ));
    }
    assert_eq!(started(&steps), ["box"]);
    // The box back, its line still wrong: from nothing, its own alarm.
    let back = [("box", Verdict::Over("")), ("line", wrong("line"))];
    assert_eq!(look(&mut t, 105, &back), []);
    assert_eq!(look(&mut t, 110, &back), []);

    // Open already: it stays while the box is on its way, and ends at the
    // look that makes the box an alarm.
    let mut t = open();
    for up in [25, 30, 35, 40] {
        let v = [("x", part()), ("box", wrong("box: no answer"))];
        assert_eq!(look(&mut t, up, &v), [], "{up}");
    }
    let steps = look(
        &mut t,
        45,
        &[("x", part()), ("box", wrong("box: no answer"))],
    );
    assert_eq!(started(&steps), ["box"]);
    assert_eq!(ended(&steps), [("x", "part of: box: no answer", 45)]);
    assert_eq!(t.open().len(), 1);
}

#[test]
fn an_alarm_open_across_a_restart_goes_on_or_ends_at_the_first_look_that_can_tell() {
    let before = |key: &str| api::Alarm {
        key: key.into(),
        words: "was wrong".into(),
        last: "was wrong".into(),
        project: "obs".into(),
        start: UNIX - 500,
        end: None,
        reason: None,
        production: On,
        read: None,
    };
    let mut t = Tracker::restored(vec![before("gone"), before("same")]);
    assert_eq!(t.open(), [before("gone"), before("same")]);
    // No reader has answered: both stay.
    assert_eq!(look(&mut t, 0, &[]), []);
    let steps = look(
        &mut t,
        5,
        &[("gone", Verdict::Over("")), ("same", wrong("worse"))],
    );
    assert_eq!(started(&steps), Vec::<&str>::new(), "the same row goes on");
    assert_eq!(ended(&steps), [("gone", OVER_WHILE_DOWN, 5)]);
    let left = t.open();
    assert_eq!(left.len(), 1);
    assert_eq!(
        (left[0].start, left[0].last.as_str()),
        (UNIX - 500, "worse")
    );
    // Judged once, it ends as any other: after its clear time.
    assert_eq!(look(&mut t, 10, &[("same", Verdict::Over(""))]), []);
    let steps = look(&mut t, 40, &[("same", Verdict::Over(""))]);
    assert_eq!(ended(&steps), [("same", OVER, 10)]);
}

#[test]
fn the_wall_clock_set_back_moves_no_wait_and_no_end_before_its_start() {
    let mut t = open();
    let over: Look = [("x".to_owned(), Verdict::Over("no longer reported"))].into();
    let back = |up| At {
        up: Duration::from_secs(up),
        unix: UNIX - 3600 + i64::try_from(up).unwrap(),
    };
    assert_eq!(t.look(&over, back(25), On), []);
    let steps = t.look(&over, back(55), On);
    assert_eq!(ended(&steps), [("x", "no longer reported", 0)]);
}

#[test]
fn a_production_that_ends_ends_its_open_alarms_and_forgets_the_rest() {
    let mut t = open();
    look(&mut t, 25, &[("x", wrong("x")), ("y", wrong("y"))]);
    let steps = t.end_production("the production ended", at(30).unix);
    assert_eq!(ended(&steps), [("x", "the production ended", 30)]);
    assert_eq!(t.open(), []);
    // `y` starts from nothing in the next one.
    assert_eq!(look(&mut t, 45, &[("y", wrong("y"))]), []);
}

#[test]
fn nothing_new_starts_while_the_production_ends_and_what_is_open_goes_on() {
    // The crew switches the rig off after the event: what goes silent then
    // is no alarm of the production.
    let mut t = open();
    t.set_starts(false);
    for up in (25..=120).step_by(5) {
        let steps = look(&mut t, up, &[("x", wrong("x")), ("y", wrong("y"))]);
        assert_eq!(started(&steps), Vec::<&str>::new(), "{up}");
    }
    assert_eq!(t.open().len(), 1);
    // What is open still ends.
    let mut steps = Vec::new();
    for up in (125..=160).step_by(5) {
        steps.extend(look(&mut t, up, &[("x", Verdict::Over(""))]));
    }
    assert_eq!(ended(&steps), [("x", OVER, 125)]);
    // Starts again once allowed, from nothing.
    t.set_starts(true);
    for up in (165..=180).step_by(5) {
        assert_eq!(look(&mut t, up, &[("y", wrong("y"))]), []);
    }
    assert_eq!(started(&look(&mut t, 185, &[("y", wrong("y"))])), ["y"]);
}

#[test]
fn a_row_open_across_a_long_stop_ends_when_it_was_last_judged() {
    // The box was off a week: the alarm it left open is over, and its end
    // is when the server before last looked at it, not a week later.
    let a = api::Alarm {
        key: "x".into(),
        words: "x".into(),
        last: "x".into(),
        project: "obs".into(),
        start: UNIX - 9000,
        end: None,
        reason: None,
        production: On,
        read: None,
    };
    let mut t = Tracker::restored(vec![a.clone()]).judged(Some(UNIX - 7 * 86_400 + 60));
    let steps = look(&mut t, 0, &[("x", Verdict::Over(""))]);
    assert_eq!(steps.len(), 1);
    let Step::Ended(e) = &steps[0] else { panic!() };
    assert_eq!(
        (e.end, e.reason.as_deref()),
        (Some(UNIX - 9000), Some(OVER_WHILE_DOWN)),
        "never before its start"
    );
    let mut t = Tracker::restored(vec![a]).judged(Some(UNIX - 600));
    let steps = look(&mut t, 0, &[("x", Verdict::Over(""))]);
    assert_eq!(ended(&steps), [("x", OVER_WHILE_DOWN, -600)]);
}

#[test]
fn the_open_ones_are_given_newest_first() {
    let mut t = open();
    for up in (30..=50).step_by(5) {
        look(
            &mut t,
            up,
            &[("x", wrong("x")), ("z", wrong("z")), ("y", wrong("y"))],
        );
    }
    let keys: Vec<String> = t.open().into_iter().map(|a| a.key).collect();
    assert_eq!(keys, ["y", "z", "x"]);
}
