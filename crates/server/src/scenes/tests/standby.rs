//! #375: a scene's way back by itself, when its source falls silent.
use std::time::{Duration, Instant};

use super::*;
use crate::latency::{Pulse, PulseFlow};
use crate::scenes::standby::{
    self, Config, USER, Watch, Watched, Went, by_hand, check, hindrance, pair, watched,
};

const SOURCE: &str = "mixer";
/// A flow's source ("": not read yet) and its lateness.
type Flow = (&'static str, u32);

/// A heartbeat at `s` with `flows`.
fn beat(t0: Instant, s: u64, flows: &[Flow]) -> Pulse {
    Pulse {
        receiver: "stream".into(),
        at: t0 + Duration::from_secs(s),
        flows: flows
            .iter()
            .map(|(from, lateness)| PulseFlow {
                sources: (!from.is_empty())
                    .then(|| (*from).to_owned())
                    .into_iter()
                    .collect(),
                lateness: *lateness,
            })
            .collect(),
    }
}

/// The silence said after each of `beats`, a second apart.
fn silences(w: &mut Watch, t0: Instant, from: u64, beats: &[&[Flow]]) -> Vec<u32> {
    (from..)
        .zip(beats)
        .map(|(s, flows)| w.beat(&beat(t0, s, flows), SOURCE))
        .collect()
}

const ON: &[Flow] = &[("Mixer", 90)];
const OFF: &[Flow] = &[("mixer", 0), ("", 0)];

#[test]
fn a_source_heard_before_counts_its_seconds_of_silence() {
    let (mut w, t0) = (Watch::default(), Instant::now());
    assert_eq!(
        silences(&mut w, t0, 0, &[ON, OFF, OFF, ON, OFF, OFF, OFF, OFF]),
        [0, 1, 2, 0, 1, 2, 3, 4]
    );
    assert!(w.heard());
    // Its flows are gone from the receiver: as silent as flows at 0.
    assert_eq!(silences(&mut w, t0, 8, &[&[], &[]]), [5, 6]);
}

#[test]
fn a_source_never_heard_is_not_missed() {
    let (mut w, t0) = (Watch::default(), Instant::now());
    assert_eq!(silences(&mut w, t0, 0, &[OFF; 5]), [0; 5]);
    // Another one is heard: that says nothing of the mixer.
    assert_eq!(silences(&mut w, t0, 5, &[&[("live", 40)], OFF]), [0, 0]);
    assert!(!w.heard());
    // Nor one forgotten since: after a switch it has to be heard again.
    silences(&mut w, t0, 7, &[ON]);
    w.reset();
    assert_eq!(silences(&mut w, t0, 8, &[OFF; 5]), [0; 5]);
}

#[test]
fn any_sound_ends_the_silence_whatever_its_flow_is_known_to_carry() {
    // The mixer started again and comes on a slot not read yet, or on one
    // that still reads as Live's: for up to a minute.
    let (mut w, t0) = (Watch::default(), Instant::now());
    let new: &[Flow] = &[("mixer", 0), ("", 70)];
    let old: &[Flow] = &[("live", 70), ("mixer", 0)];
    assert_eq!(silences(&mut w, t0, 0, &[new, old]), [0, 0]);
    assert!(!w.heard(), "not known to be the mixer");
    assert_eq!(
        silences(&mut w, t0, 2, &[ON, OFF, OFF, new, OFF, OFF, old, OFF]),
        [0, 1, 2, 0, 1, 2, 0, 1]
    );
}

#[test]
fn a_receiver_that_started_again_has_to_hear_it_anew() {
    let (mut w, t0) = (Watch::default(), Instant::now());
    silences(&mut w, t0, 0, &[ON, OFF]);
    assert!(!w.stale(t0 + Duration::from_secs(4)));
    assert!(w.stale(t0 + Duration::from_secs(5)));
    // Its heartbeats stop for 4 s; its flows are not up yet.
    assert_eq!(silences(&mut w, t0, 5, &[OFF; 6]), [0; 6]);
    assert!(!w.heard());
    // One or two lost on the way are no restart.
    silences(&mut w, t0, 11, &[ON]);
    assert_eq!(silences(&mut w, t0, 14, &[OFF, OFF, OFF]), [1, 2, 3]);
}

fn scene(devices: &[&str], sources: &[Option<&str>]) -> api::Scene {
    api::Scene {
        name: "main".into(),
        devices: devices.iter().map(|d| (*d).to_owned()).collect(),
        rows: (1..)
            .zip(sources)
            .map(|(ch, s)| row(devices[0], ch, "in", s.and_then(|s| src("OUT", s))))
            .collect(),
        ..api::Scene::default()
    }
}

#[test]
fn only_a_scene_of_one_receiver_and_one_source_is_watched() {
    assert_eq!(
        watched(&scene(&["stream"], &[Some("mixer"), None, Some("Mixer")])),
        Ok(Watched {
            receiver: "stream".into(),
            source: "mixer".into(),
        })
    );
    let no = |s: &api::Scene| watched(s).unwrap_err();
    assert!(no(&scene(&["stream"], &[Some("mixer"), Some("live")])).contains("2 source(s)"));
    assert!(no(&scene(&["stream"], &[None])).contains("0 source(s)"));
    assert!(no(&scene(&["stream", "hall"], &[Some("mixer")])).contains("2 receiver(s)"));
    let mut with = scene(&["stream"], &[Some("mixer")]);
    with.settings = vec![api::SceneSetting::default()];
    assert!(no(&with).contains("1 service(s)"));
}

fn config(scene: &str, back: &str, after_s: u32) -> Config {
    Config {
        scene: scene.into(),
        back: back.into(),
        after_s,
    }
}

#[test]
fn the_config_names_two_scenes_and_a_silence_long_enough() {
    let c: Config = toml::from_str("scene = \"mix a\"\nback = \"mix b\"").unwrap();
    assert_eq!(c, config("mix a", "mix b", 3));
    assert_eq!(check(&c), Ok(()));
    assert!(toml::from_str::<Config>("scene = \"a\"\nback = \"b\"\nafter = 3").is_err());
    for wrong in [
        config("mix a", "mix a", 3),
        config("mix a", "Mix A", 3),
        config("", "mix b", 3),
        config("mix a", " mix b", 3),
        config("mix a", "mix b", 2),
        config("mix a", "mix b", 31),
    ] {
        assert!(check(&wrong).is_err(), "{wrong:?}");
    }
}

/// `mix a` (from the mixer) and `mix b` (from Live) of the receiver
/// `stream`.
fn scenes_of(back_receiver: &str, back_source: &str) -> (api::Scene, api::Scene) {
    let of = |name: &str, rx: &str, source: &str| api::Scene {
        name: name.into(),
        ..scene(&[rx], &[Some(source), Some(source)])
    };
    (
        of("mix a", "stream", "mixer"),
        of("mix b", back_receiver, back_source),
    )
}

#[test]
fn the_two_scenes_are_of_one_receiver_and_of_two_sources() {
    let c = config("mix a", "mix b", 3);
    let (a, b) = scenes_of("Stream", "live");
    assert_eq!(pair(Some(&a), Some(&b), &c).unwrap().source, "mixer");
    let no = |a: Option<&api::Scene>, b: Option<&api::Scene>| pair(a, b, &c).unwrap_err();
    assert_eq!(no(None, Some(&b)), "no scene named \"mix a\"");
    assert_eq!(no(Some(&a), None), "no scene named \"mix b\"");
    for (receiver, source) in [("hall", "live"), ("stream", "MIXER")] {
        let (a, b) = scenes_of(receiver, source);
        assert!(no(Some(&a), Some(&b)).contains("is no way back"));
    }
}

/// The receiver as it stands: each channel from `source`; `None` when it
/// did not answer.
fn receiver(source: Option<[&str; 2]>) -> api::Devices {
    let channels = source.map(|s| api::Channels {
        tx: vec![],
        rx: (1..)
            .zip(s)
            .map(|(ch, s)| rx(ch, "in", src("OUT", s), Some("connected")))
            .collect(),
    });
    net(vec![
        api::Device {
            channels,
            ..dev("stream", "10.0.0.2:4440", vec![])
        },
        dev("live", "10.0.0.3:4440", vec![]),
    ])
}

fn hindered(on: &api::Devices) -> Option<Went> {
    let (a, b) = scenes_of("stream", "live");
    hindrance(&preview(&a, on, &[]), &preview(&b, on, &[]), on)
}

#[test]
fn it_goes_back_only_from_the_scene_as_it_was_switched_to() {
    // The mixer is off the network already: no hindrance.
    assert_eq!(hindered(&receiver(Some(["mixer", "Mixer"]))), None);
    // One channel set by hand since.
    let by_hand = Some(Went::Over("the receiver was changed by hand"));
    assert_eq!(hindered(&receiver(Some(["mixer", "songs"]))), by_hand);
    assert_eq!(hindered(&receiver(Some(["live", "live"]))), by_hand);
    // A receiver that does not answer may have been changed: not now.
    let later = |on: &api::Devices, words: &str| match hindered(on) {
        Some(Went::Later(m)) => assert!(m.contains(words), "{m}"),
        other => panic!("{other:?}"),
    };
    later(&receiver(None), "stream does not answer");
    // Nor to a source that is off itself.
    let mut on = receiver(Some(["mixer", "mixer"]));
    on.devices.pop();
    later(&on, "live is not on the network");
}

#[test]
fn the_last_switch_says_the_way_back_of_its_own_scene_only() {
    let scenes = Scenes::default().with_standby(Some(config("mix a", "mix b", 5)));
    let now = Instant::now();
    assert_eq!(scenes.standby.of("mix b", now), None);
    assert_eq!(Scenes::default().standby.of("mix a", now), None);
    let of = |now| scenes.standby.of("Mix A", now).unwrap();
    let s = of(now);
    assert_eq!((s.back.as_str(), s.after_s, s.heard), ("mix b", 5, false));
    assert_eq!(s.cannot, "nobody listens");
    scenes.standby.say(|said| said.heard = true);
    let now = Instant::now();
    assert_eq!((of(now).heard, of(now).cannot), (true, String::new()));
    // The thread is gone: never said to be in force.
    let s = of(now + Duration::from_secs(15));
    assert_eq!((s.heard, s.cannot.as_str()), (false, "nobody listens"));
}

/// 26.12.2026 10:12:46 CET.
const AT: i64 = 1_798_276_366;

#[test]
fn it_went_back_until_a_person_switches() {
    let store = Store::memory().unwrap();
    let scenes = Scenes::default().with_standby(Some(config("mix a", "mix b", 3)));
    let said = || scenes.went_back(&store).unwrap();
    assert_eq!(said(), None);
    store.set_last_switch("mix b", AT, USER).unwrap();
    let words = "\"mix a\" fell silent: \"mix b\" since 10:12 by itself";
    assert_eq!(said().as_deref(), Some(words));
    scenes
        .standby
        .say(|s| s.partly = "1 of 2 channels came right".into());
    let partly = format!("{words}, 1 of 2 channels came right");
    assert_eq!(said(), Some(partly));
    assert_eq!(Scenes::default().went_back(&store), Ok(None));
    for (name, user) in [("mix b", "op@x"), ("mix a", USER)] {
        store.set_last_switch(name, AT + 34, user).unwrap();
        assert_eq!(said(), None, "{name} {user}");
    }
}

#[test]
fn between_two_tries_a_channel_set_by_hand_is_left_alone() {
    let (a, b) = scenes_of("stream", "live");
    let hand = |on: &api::Devices| by_hand(&preview(&a, on, &[]), &preview(&b, on, &[]));
    // On the way: one channel over, the other not yet.
    assert!(!hand(&receiver(Some(["Live", "mixer"]))));
    assert!(!hand(&receiver(Some(["mixer", "mixer"]))));
    assert!(hand(&receiver(Some(["live", "songs"]))));
    // Not read says nothing.
    assert!(!hand(&receiver(None)));
}

#[test]
fn a_scene_that_has_no_way_back_after_all_is_said() {
    let store = Store::memory().unwrap();
    let scenes = Scenes::default().with_standby(Some(config("mix a", "mix b", 3)));
    scenes
        .standby
        .say(|s| s.cannot = "no scene named \"mix b\"".into());
    store.set_last_switch("other", AT, "op@x").unwrap();
    assert_eq!(scenes.went_back(&store), Ok(None));
    store.set_last_switch("Mix A", AT, "op@x").unwrap();
    assert_eq!(
        scenes.went_back(&store).unwrap().as_deref(),
        Some("\"mix a\" cannot go back by itself: no scene named \"mix b\"")
    );
}

#[test]
fn a_silence_nothing_could_be_done_about_is_said_too() {
    let store = Store::memory().unwrap();
    let scenes = Scenes::default().with_standby(Some(config("mix a", "mix b", 3)));
    store.set_last_switch("mix a", AT, "op@x").unwrap();
    scenes
        .standby
        .say(|s| s.stuck = Some((AT + 60, "live is not on the network".into())));
    assert_eq!(
        scenes.went_back(&store).unwrap().as_deref(),
        Some("\"mix a\" fell silent, not switched: live is not on the network")
    );
    // Switched to by a person since, or away from it.
    for name in ["mix a", "mix b"] {
        store.set_last_switch(name, AT + 90, "op@x").unwrap();
        assert_eq!(scenes.went_back(&store), Ok(None), "{name}");
    }
}

/// `go_back` with `last` switched to at [`AT`], the source heard after the
/// switch of `heard_at` and `still` silent; with nothing on the network.
fn asked(last: &str, heard_at: i64, still: bool) -> Went {
    let store = Store::memory().unwrap();
    let log = std::env::temp_dir().join(format!("dc-standby-{}.jsonl", std::process::id()));
    let changes = Changes::new(log.clone());
    let c = config("mix a", "mix b", 3);
    let (a, b) = scenes_of("stream", "live");
    let w = pair(Some(&a), Some(&b), &c).unwrap();
    store.add_scene(&a).unwrap();
    store.add_scene(&b).unwrap();
    store.set_last_switch(last, AT, "op@x").unwrap();
    let scenes = Scenes::default().with_standby(Some(c.clone()));
    let site = (&store, &changes, &Shared::default());
    let under = Some(("mix a".to_owned(), heard_at));
    let went = scenes.go_back(site, &c, &w, &under, || still).unwrap();
    // Nothing was sent, switched or logged.
    assert_eq!(store.last_switch().unwrap().unwrap().1, AT);
    assert!(!log.exists());
    went
}

#[test]
fn what_happened_while_the_lock_was_held_ends_it() {
    let other = Went::Over("another scene was switched to");
    assert_eq!(asked("mix b", AT, true), other);
    // A person switched to the same scene again: the source was heard
    // before that, not since.
    let again = Went::Over("switched to again since it was heard");
    assert_eq!(asked("mix a", AT - 5, true), again);
    // The source came back while the lock was waited for.
    assert_eq!(asked("mix a", AT, false), Went::Over("heard again"));
    // Else the receiver decides: here it is not on the network.
    assert!(matches!(asked("mix a", AT, true), Went::Later(_)));
}

#[test]
fn a_way_back_is_named_with_the_local_time() {
    assert_eq!(standby::label(AT), "2026-12-26 10:12:46");
}
