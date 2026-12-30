//! The watch over the readings of one broadcast (#457), on what was read at
//! Poprad on 30.12.2026, and `[lipsync]` as the config takes it.

use super::*;
use api::LipState::{Fits, Maybe, Measuring, Off, Quiet, Unmeasured};
use serde_json::json;

/// A pass that measured, one that did not.
fn r(at: i64, late: i64) -> Option<Pass> {
    Some(Pass {
        at,
        late: Some(late),
    })
}
fn no_face(at: i64) -> Option<Pass> {
    Some(Pass { at, late: None })
}

fn obs(ms: i64) -> Option<Program> {
    obs_with(ms, 163)
}

fn obs_with(ms: i64, picture_ms: i64) -> Option<Program> {
    Some(Program {
        service: "10.0.0.24:8899".into(),
        label: "obs · stream-pp".into(),
        set: Some(Set {
            ms,
            pictures: json!({"JXS PGM src": {"pin_ms": picture_ms}}),
        }),
        takes: Some(Takes::Within(-950, 20_000)),
    })
}

fn streamer(ms: i64) -> Option<Program> {
    Some(Program {
        service: "10.0.0.24:8785".into(),
        label: "streamer · stream-snv".into(),
        set: Some(Set {
            ms,
            pictures: Value::Null,
        }),
        takes: Some(Takes::Within(65, 9000)),
    })
}

fn said(l: &api::Lipsync) -> (api::LipState, Option<i64>, Option<(i64, i64)>) {
    let fix = l.fix.as_ref().map(|f| (f.before_ms, f.after_ms));
    (l.state, l.late_ms, fix)
}

/// A minute.
const M: i64 = 60;

/// On the air since four minutes before 0: what is read from 0 on counts.
fn on_air(program: Option<Program>) -> Watch {
    let mut w = Watch::default();
    w.look(true, None, program, -SETTLE_S);
    w
}

/// Two readings of `late`, the second at `at`.
fn twice(w: &mut Watch, late: i64, program: &Option<Program>, at: i64) -> api::Lipsync {
    w.look(true, r(at - 3 * M, late), program.clone(), at - 3 * M);
    w.look(true, r(at, late), program.clone(), at).clone()
}

#[test]
fn the_evening_of_30_12_2026_at_poprad() {
    // 17:58 on the air, 18:27 the first clip with a face, 18:30 the second.
    let mut w = on_air(obs(364));
    assert_eq!(
        said(w.look(true, no_face(20 * M), obs(364), 20 * M)),
        (Measuring, None, None)
    );
    assert_eq!(
        said(w.look(true, r(29 * M, 80), obs(364), 29 * M)),
        (Maybe, Some(80), None)
    );
    // The same pass looked at again is no second one.
    assert_eq!(
        said(w.look(true, r(29 * M, 80), obs(364), 30 * M)),
        (Maybe, Some(80), None)
    );
    assert_eq!(
        said(w.look(true, r(32 * M, 80), obs(364), 32 * M)),
        (Off, Some(80), Some((364, 284)))
    );
    // 18:36, somebody sets it by hand: what was read before says nothing
    // any more, and neither does the clip taken just before the change.
    assert_eq!(
        said(w.look(true, r(32 * M, 80), obs(284), 38 * M)),
        (Measuring, None, None)
    );
    assert_eq!(
        said(w.look(true, r(40 * M, 80), obs(284), 40 * M)),
        (Measuring, None, None)
    );
    assert_eq!(
        said(w.look(true, r(43 * M, 0), obs(284), 43 * M)),
        (Fits, Some(0), None)
    );
    // The broadcast ends: nothing is said.
    assert_eq!(
        said(w.look(false, None, None, 100 * M)),
        (Quiet, None, None)
    );
}

#[test]
fn a_short_hole_keeps_the_readings_and_the_next_broadcast_starts_with_none() {
    let mut w = on_air(obs(364));
    twice(&mut w, 80, &obs(364), 3 * M);
    assert_eq!(w.look(false, None, None, 4 * M).state, Quiet);
    // Restreamer started again: 40 s.
    assert_eq!(
        said(w.look(true, r(3 * M, 80), obs(364), 4 * M + 40)),
        (Off, Some(80), Some((364, 284)))
    );
    w.look(false, None, None, 10 * M);
    w.look(false, None, None, 59 * M);
    assert_eq!(
        said(w.look(true, r(58 * M, 80), obs(364), 60 * M)),
        (Measuring, None, None)
    );
}

#[test]
fn a_start_in_the_middle_of_a_broadcast_counts_nothing_read_before_it() {
    // Fixed at 0, mcontrol starts again at 50 s: the passes of the setting
    // before the fix are nobody's to judge by now.
    let mut w = Watch::default();
    w.look(true, r(-100, 80), obs(284), 50);
    assert_eq!(w.look(true, r(60, 80), obs(284), 60).state, Measuring);
    assert_eq!(
        said(w.look(true, r(50 + SETTLE_S, 0), obs(284), 5 * M)),
        (Fits, Some(0), None)
    );
}

#[test]
fn a_sound_that_fits_again_ends_the_offer_at_once() {
    let mut w = on_air(obs(364));
    assert!(twice(&mut w, 80, &obs(364), 3 * M).fix.is_some());
    // Something put it right that is no setting of the program's.
    assert_eq!(
        said(w.look(true, r(6 * M, 0), obs(364), 6 * M)),
        (Fits, Some(0), None)
    );
    // The picture held longer is one: the readings start anew.
    let mut w = on_air(obs(364));
    twice(&mut w, 80, &obs(364), 3 * M);
    let longer = obs_with(364, 243);
    assert_eq!(
        said(w.look(true, r(3 * M, 80), longer, 4 * M)),
        (Measuring, None, None)
    );
}

#[test]
fn a_measurement_that_stopped_says_nothing_of_the_sound() {
    let mut w = on_air(obs(364));
    assert!(twice(&mut w, 80, &obs(364), 3 * M).fix.is_some());
    // Passes without a face: the last word stands.
    let at = 3 * M + STALE_S;
    assert_eq!(w.look(true, no_face(at), obs(364), at).state, Off);
    assert_eq!(
        w.look(true, no_face(at), obs(364), at + STALE_S).state,
        Off,
        "just young enough"
    );
    let late = w.look(true, no_face(at), obs(364), at + STALE_S + 1);
    assert_eq!(said(late), (Unmeasured, None, None));
    // It measures again.
    let at = at + 2 * STALE_S;
    assert_eq!(w.look(true, r(at, 80), obs(364), at).state, Off);
    // Never a pass seen: from the first look on.
    let mut w = on_air(obs(364));
    assert_eq!(w.look(true, None, obs(364), 10 * M).state, Measuring);
    assert_eq!(w.look(true, None, obs(364), 20 * M).state, Unmeasured);
    // It stood still before the broadcast began: said at once.
    let mut w = on_air(obs(364));
    let hours = r(-200 * M, 80);
    assert_eq!(w.look(true, hours, obs(364), M).state, Unmeasured);
}

#[test]
fn what_moves_no_sound_starts_no_reading_anew() {
    // streamer's config as SNV's holds it; a command can set `fadeMs`.
    let config = |fade: i64, sound: i64| json!({"version": 2, "fadeMs": fade, "soundMs": sound});
    let with = |c: Value| {
        streamer(0).map(|p| Program {
            set: set(&c, "soundMs"),
            ..p
        })
    };
    let mut w = on_air(with(config(2000, 147)));
    twice(&mut w, 80, &with(config(2000, 147)), 3 * M);
    let faded = w.look(true, None, with(config(500, 147)), 4 * M);
    assert_eq!(said(faded), (Off, Some(80), Some((147, 67))));
    assert_eq!(
        w.look(true, None, with(config(500, 150)), 5 * M).state,
        Measuring
    );
    assert_eq!(
        set(&json!({"soundMs": 147}), "program_audio_offset_ms"),
        None
    );
    // OBS's: the sound, and each picture's own delay.
    let inputs = json!({"JXS PGM src": {"pin_ms": 163}});
    let obs = json!({"version": 1, "inputs": inputs, "program_audio_offset_ms": 364});
    let read = set(&obs, "program_audio_offset_ms").unwrap();
    assert_eq!((read.ms, read.pictures), (364, inputs));
}

#[test]
fn nothing_is_offered_while_it_is_not_known_who_broadcasts() {
    let mut w = on_air(obs(364));
    twice(&mut w, 80, &obs(364), 3 * M);
    // OBS and streamer both on, or neither answers: the lateness and why
    // there is no button.
    let l = w.look(true, None, None, 4 * M);
    assert_eq!(said(l), (Off, Some(80), None));
    let why = "not known which program broadcasts now";
    assert_eq!(l.why_not.as_deref(), Some(why));
    // It is there again, its settings not read for a moment: nothing false
    // is said of it.
    let silent = |p: Option<Program>| {
        p.map(|p| Program {
            set: None,
            takes: None,
            ..p
        })
    };
    let l = w.look(true, None, silent(obs(0)), 5 * M);
    assert_eq!(said(l), (Off, Some(80), Some((364, 284))));
    // Moved while it was silent.
    assert_eq!(w.look(true, None, obs(300), 6 * M).state, Measuring);
    // Another program: its own readings.
    let mut w = on_air(obs(364));
    twice(&mut w, 80, &obs(364), 3 * M);
    let other = w.look(true, r(3 * M, 80), streamer(147), 4 * M);
    assert_eq!(said(other), (Measuring, None, None));
    // One whose setting was never read offers nothing, least of all with
    // the other one's value.
    let unread = silent(streamer(0));
    let mut w = on_air(obs(364));
    w.look(true, None, unread.clone(), 0);
    let l = twice(&mut w, 80, &unread, 13 * M);
    assert_eq!(said(&l), (Off, Some(80), None));
    let why = "the settings of streamer · stream-snv not read";
    assert_eq!(l.why_not.as_deref(), Some(why));
}

#[test]
fn what_the_program_takes_is_asked_once_and_while_the_sound_is_late() {
    let unread = obs(364).map(|p| Program { takes: None, ..p });
    let mut w = Watch::default();
    assert!(w.asks(), "nothing known yet");
    w.look(true, None, unread, -SETTLE_S);
    assert!(w.asks(), "its schema did not come");
    w.look(true, r(0, 0), obs(364), 0);
    assert!(!w.asks());
    w.look(true, r(3 * M, 80), obs(364), 3 * M);
    assert!(w.asks());
}

#[test]
fn a_program_that_takes_no_such_change_now_is_named_in_place_of_a_button() {
    // OBS's service refused every save while it streams (30.12.2026): its
    // schema has no word of taking this one.
    let refuses = obs(364).map(|p| Program {
        takes: Some(Takes::Nothing),
        ..p
    });
    let mut w = on_air(refuses.clone());
    let l = twice(&mut w, 80, &refuses, 3 * M);
    assert_eq!(said(&l), (Off, Some(80), None));
    let why = "obs · stream-pp takes no change while it broadcasts";
    assert_eq!(l.why_not.as_deref(), Some(why));
    // Past its limits: SNV's streamer stands at 147 and takes 65 at least.
    let mut w = on_air(streamer(147));
    let l = twice(&mut w, 120, &streamer(147), 3 * M);
    assert_eq!(said(&l), (Off, Some(120), None));
    let why = "streamer · stream-snv holds the sound 147 ms, 65 ms is the least";
    assert_eq!(l.why_not.as_deref(), Some(why));
    let mut w = on_air(streamer(147));
    let l = twice(&mut w, 80, &streamer(147), 3 * M);
    assert_eq!((said(&l).2, l.why_not), (Some((147, 67)), None));
}

/// `late` twice from `at` on, after `w`'s change was made.
fn after(w: &mut Watch, late: i64, ms: i64, at: i64) -> api::LipFix {
    twice(w, late, &obs(ms), at).fix.unwrap()
}

#[test]
fn a_change_that_helped_nothing_offers_the_way_back() {
    for late in [160, 80] {
        let mut w = on_air(obs(364));
        let fix = after(&mut w, 80, 364, 3 * M);
        assert_eq!((fix.before_ms, fix.after_ms, fix.back), (364, 284, false));
        w.made(&fix, 80, 4 * M);
        assert_eq!(said(&w.said), (Measuring, None, None), "nothing twice");
        // A clip of before the change.
        assert_eq!(w.look(true, r(5 * M, 80), obs(284), 5 * M).state, Measuring);
        let back = after(&mut w, late, 284, 12 * M);
        assert_eq!((back.before_ms, back.after_ms, back.back), (284, 364, true));
        // Taken back: from here on it is a sound like any other.
        w.made(&back, late, 13 * M);
        assert!(!after(&mut w, 80, 364, 21 * M).back);
    }
    // One that only helped a little goes on in the same direction.
    let mut w = on_air(obs(364));
    let fix = after(&mut w, 120, 364, 3 * M);
    w.made(&fix, 120, 4 * M);
    let more = after(&mut w, 40, 244, 12 * M);
    assert_eq!(
        (more.before_ms, more.after_ms, more.back),
        (244, 204, false)
    );
}

#[test]
fn a_change_that_worked_is_no_way_back_an_hour_later() {
    let mut w = on_air(obs(364));
    let fix = after(&mut w, 80, 364, 3 * M);
    w.made(&fix, 80, 4 * M);
    assert_eq!(w.look(true, r(9 * M, 0), obs(284), 9 * M).state, Fits);
    // Late again for a reason of its own, and more than then.
    let next = after(&mut w, 120, 284, 70 * M);
    assert_eq!(
        (next.before_ms, next.after_ms, next.back),
        (284, 164, false)
    );
}

#[test]
fn a_clock_set_back_does_not_stop_the_judging() {
    let mut w = on_air(obs(364));
    twice(&mut w, 80, &obs(364), 60 * M);
    // An hour back: the readings of the time ahead say nothing.
    assert_eq!(w.look(true, None, obs(364), M).state, Measuring);
    assert!(twice(&mut w, 80, &obs(364), 12 * M).fix.is_some());
}

#[test]
fn a_program_says_what_it_takes_while_it_broadcasts() {
    let schema = |live: Value| json!({"properties": {"soundMs": {"minimum": 65, "maximum": 9000, "x-live": live}}});
    let bare = json!({"properties": {"soundMs": {"minimum": 65, "maximum": 9000}}});
    let within = Takes::Within(65, 9000);
    let t = |s: &Value, live: bool| takes(s, "soundMs", live);
    assert_eq!(t(&schema(json!(true)), false), within);
    assert_eq!(t(&schema(json!(false)), false), Takes::Nothing);
    assert_eq!(t(&bare, false), Takes::Nothing);
    // streamer 0.15.1: only the hall's config knows it, and the program's
    // own word counts for more.
    assert_eq!(t(&bare, true), within);
    assert_eq!(t(&schema(json!(false)), true), Takes::Nothing);
    assert_eq!(t(&json!({}), true), Takes::Nothing);
    let obs = takes(&schema(json!(true)), "program_audio_offset_ms", false);
    assert_eq!(obs, Takes::Nothing);
}

#[test]
fn what_the_measuring_service_calls_wrong_is_said_once() {
    // 30.12.2026, reviewed: after a press its sentence stood in red beside
    // "being measured", as if the change had failed.
    let late = |at: i64| Pass { at, late: Some(80) };
    let mut w = on_air(obs(364));
    // At a broadcast's beginning its word is its own.
    w.look(true, r(-100, 80), obs(364), -90);
    assert!(!w.covers(late(-100), -90));
    let fix = after(&mut w, 80, 364, 3 * M);
    assert!(w.covers(late(3 * M), 3 * M));
    let fits = Pass {
        at: 3 * M,
        late: Some(0),
    };
    assert!(!w.covers(fits, 3 * M), "it calls something else wrong");
    assert!(
        !w.covers(late(3 * M), 3 * M + STALE_S + 1),
        "it stands still"
    );
    w.made(&fix, 80, 4 * M);
    w.look(true, r(3 * M, 80), obs(284), 5 * M);
    assert_eq!(w.said.state, Measuring);
    assert!(w.covers(late(3 * M), 5 * M), "read before the change");
    // So it is after a change somebody else made.
    let mut other = on_air(obs(364));
    twice(&mut other, 80, &obs(364), 3 * M);
    other.look(true, r(3 * M, 80), obs(284), 4 * M);
    assert_eq!(other.said.state, Measuring);
    assert!(other.covers(late(3 * M), 4 * M));
    // The broadcast ended.
    w.look(false, None, None, 6 * M);
    assert!(!w.covers(late(3 * M), 6 * M));
}

#[test]
fn the_config_names_a_service_a_venue_and_what_says_it_is_on_the_air() {
    let ids = ["10.0.0.12:9898".to_owned()];
    let c = |service: &str, venue: &str| Config {
        service: service.into(),
        venue: venue.into(),
        live: vec!["streamer".into()],
    };
    assert_eq!(check(&c("10.0.0.12:9898", "pp"), &ids, true), Ok(()));
    for (config, on_air, why) in [
        (c("10.0.0.13:9898", "pp"), true, "is not in [[services]]"),
        (c("10.0.0.12:9898", ""), true, "is no venue's name"),
        (c("10.0.0.12:9898", "a/b"), true, "is no venue's name"),
        (c("10.0.0.12:9898", "pp"), false, "needs [alarms]"),
    ] {
        let e = check(&config, &ids, on_air).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    let typo = Config {
        live: vec!["Streamer".into()],
        ..c("10.0.0.12:9898", "pp")
    };
    let e = check(&typo, &ids, true).unwrap_err();
    assert!(e.contains("\"Streamer\" has no setting"), "{e}");
}
