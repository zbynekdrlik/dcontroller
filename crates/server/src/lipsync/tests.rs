//! The watch over the readings of one broadcast (#457), on what was read at
//! Poprad on 30.12.2026, and `[lipsync]` as the config takes it.

use super::*;
use api::LipState::{Fits, Maybe, Measuring, Off, Quiet};

fn r(at: i64, late: i64) -> Option<Reading> {
    Some(Reading { at, late })
}

fn obs(ms: i64) -> Option<Program> {
    Some(Program {
        service: "10.0.0.24:8899".into(),
        label: "obs · stream-pp".into(),
        ms: Some(ms),
    })
}

fn said(l: &api::Lipsync) -> (api::LipState, Option<i64>, Option<(i64, i64)>) {
    let fix = l.fix.as_ref().map(|f| (f.before_ms, f.after_ms));
    (l.state, l.late_ms, fix)
}

/// A minute.
const M: i64 = 60;

#[test]
fn the_evening_of_30_12_2026_at_poprad() {
    let mut w = Watch::default();
    // 17:58 on the air, 18:27 the first clip with a face, 18:30 the second.
    assert_eq!(
        said(w.look(true, None, obs(364), 0)),
        (Measuring, None, None)
    );
    assert_eq!(
        said(w.look(true, r(29 * M, 80), obs(364), 29 * M)),
        (Maybe, Some(80), None)
    );
    // The same reading looked at again is no second one.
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
        said(w.look(true, None, obs(284), 38 * M)),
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
    let mut w = Watch::default();
    w.look(true, r(0, 80), obs(364), 0);
    w.look(true, r(3 * M, 80), obs(364), 3 * M);
    assert_eq!(w.look(false, None, None, 4 * M).state, Quiet);
    // Restreamer started again: 40 s.
    assert_eq!(
        said(w.look(true, r(3 * M, 80), obs(364), 4 * M + 40)),
        (Off, Some(80), Some((364, 284)))
    );
    w.look(false, None, None, 10 * M);
    w.look(false, None, None, 11 * M);
    assert_eq!(
        said(w.look(true, r(3 * M, 80), obs(364), 60 * M)),
        (Measuring, None, None)
    );
}

#[test]
fn a_reading_from_long_before_the_start_is_none() {
    let mut w = Watch::default();
    assert_eq!(
        w.look(true, r(0, 80), obs(364), FIRST_S + 1).state,
        Measuring
    );
    let mut w = Watch::default();
    assert_eq!(w.look(true, r(0, 80), obs(364), FIRST_S).state, Maybe);
}

#[test]
fn another_program_starts_anew_and_one_that_is_silent_offers_nothing_new() {
    let mut w = Watch::default();
    w.look(true, r(0, 80), obs(364), 0);
    w.look(true, r(3 * M, 80), obs(364), 3 * M);
    // Its setting is not read for a moment: the last one stands.
    let silent = obs(0).map(|p| Program { ms: None, ..p });
    assert_eq!(
        said(w.look(true, None, silent.clone(), 4 * M)),
        (Off, Some(80), Some((364, 284)))
    );
    // Moved while it was silent.
    assert_eq!(w.look(true, None, obs(300), 5 * M).state, Measuring);
    let streamer = Program {
        service: "10.0.0.24:8785".into(),
        label: "streamer · stream-pp".into(),
        ms: Some(147),
    };
    let mut w = Watch::default();
    w.look(true, r(0, 80), obs(364), 0);
    assert_eq!(
        w.look(true, r(M, 80), Some(streamer.clone()), M).state,
        Measuring
    );
    // Never read: the value of the program before is not its value.
    let unread = Program {
        ms: None,
        ..streamer
    };
    let mut w = Watch::default();
    w.look(true, None, obs(364), 0);
    w.look(true, None, Some(unread.clone()), M);
    w.look(true, r(10 * M, 80), Some(unread.clone()), 10 * M);
    assert_eq!(
        said(w.look(true, r(13 * M, 80), Some(unread), 13 * M)),
        (Off, Some(80), None)
    );
}

#[test]
fn a_change_that_made_it_worse_offers_the_way_back() {
    let mut w = Watch::default();
    w.look(true, r(0, 80), obs(364), 0);
    let fix = w
        .look(true, r(3 * M, 80), obs(364), 3 * M)
        .fix
        .clone()
        .unwrap();
    assert_eq!((fix.before_ms, fix.after_ms, fix.back), (364, 284, false));
    w.made(&fix, 4 * M);
    assert_eq!(said(&w.said), (Measuring, None, None), "nothing twice");
    // A clip of before the change.
    assert_eq!(w.look(true, r(5 * M, 80), obs(284), 5 * M).state, Measuring);
    w.look(true, r(9 * M, 160), obs(284), 9 * M);
    let back = w.look(true, r(12 * M, 160), obs(284), 12 * M).fix.clone();
    let back = back.unwrap();
    assert_eq!((back.before_ms, back.after_ms, back.back), (284, 364, true));
    // Taken back: from here on it is a sound like any other.
    w.made(&back, 13 * M);
    w.look(true, r(18 * M, 80), obs(364), 18 * M);
    let again = w.look(true, r(21 * M, 80), obs(364), 21 * M).fix.clone();
    assert!(!again.unwrap().back);
    // One that only helped a little goes on in the same direction.
    let mut w = Watch::default();
    w.look(true, r(0, 120), obs(364), 0);
    let fix = w.look(true, r(3 * M, 120), obs(364), 3 * M).fix.clone();
    w.made(&fix.unwrap(), 4 * M);
    w.look(true, r(9 * M, 40), obs(244), 9 * M);
    assert_eq!(
        said(w.look(true, r(12 * M, 40), obs(244), 12 * M)),
        (Off, Some(40), Some((244, 204)))
    );
}

#[test]
fn the_config_names_a_service_a_venue_and_what_says_it_is_on_the_air() {
    let ids = ["10.0.0.12:9898".to_owned()];
    let c = |service: &str, venue: &str| Config {
        service: service.into(),
        venue: venue.into(),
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
}
