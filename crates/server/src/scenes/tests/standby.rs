//! #375: a scene's way back by itself, when its source falls silent.
use std::time::{Duration, Instant};

use super::*;
use crate::latency::{Pulse, PulseFlow};
use crate::scenes::standby::{self, Config, USER, Watch, Watched, check, watched};

const SOURCE: &str = "mixer";

/// A heartbeat at `s` with a flow per entry: its source (`None`: not read
/// yet) and its lateness.
fn beat(t0: Instant, s: u64, flows: &[(Option<&str>, u32)]) -> Pulse {
    Pulse {
        receiver: "stream".into(),
        at: t0 + Duration::from_secs(s),
        flows: flows
            .iter()
            .map(|(from, lateness)| PulseFlow {
                sources: from.map(|f| vec![f.to_owned()]),
                lateness: *lateness,
            })
            .collect(),
    }
}

/// The silence said after each of `beats`, a second apart.
fn silences(w: &mut Watch, t0: Instant, from: u64, beats: &[&[(Option<&str>, u32)]]) -> Vec<u32> {
    (from..)
        .zip(beats)
        .map(|(s, flows)| w.beat(&beat(t0, s, flows), SOURCE))
        .collect()
}

#[test]
fn a_source_heard_before_counts_its_seconds_of_silence() {
    let (mut w, t0) = (Watch::default(), Instant::now());
    let on: &[(Option<&str>, u32)] = &[(Some("Mixer"), 90)];
    let off: &[(Option<&str>, u32)] = &[(Some("mixer"), 0)];
    assert_eq!(
        silences(&mut w, t0, 0, &[on, off, off, on, off, off, off, off]),
        [0, 1, 2, 0, 1, 2, 3, 4]
    );
    assert!(w.heard());
    // Its flow is gone from the receiver's list: as silent as a flow at 0.
    assert_eq!(
        silences(&mut w, t0, 8, &[&[], &[(Some("live"), 50)]]),
        [5, 6]
    );
}

#[test]
fn a_source_never_heard_is_not_missed() {
    let (mut w, t0) = (Watch::default(), Instant::now());
    let off: &[(Option<&str>, u32)] = &[(Some("mixer"), 0), (Some("live"), 40)];
    assert_eq!(silences(&mut w, t0, 0, &[off; 5]), [0; 5]);
    assert!(!w.heard());
    // Nor one forgotten since: after a switch it has to be heard again.
    silences(&mut w, t0, 5, &[&[(Some("mixer"), 9)]]);
    w.reset();
    assert_eq!(silences(&mut w, t0, 6, &[off; 5]), [0; 5]);
}

#[test]
fn a_flow_not_read_yet_may_be_the_source() {
    // The source started again and comes on a new slot: its flow is read
    // within a minute, and until then it is no silence, and not heard either.
    let (mut w, t0) = (Watch::default(), Instant::now());
    let new: &[(Option<&str>, u32)] = &[(Some("mixer"), 0), (None, 70)];
    assert_eq!(silences(&mut w, t0, 0, &[new; 4]), [0; 4]);
    assert!(!w.heard());
    let on: &[(Option<&str>, u32)] = &[(Some("mixer"), 80)];
    let off: &[(Option<&str>, u32)] = &[(Some("mixer"), 0), (None, 0)];
    assert_eq!(
        silences(&mut w, t0, 4, &[on, off, off, new, new, off]),
        [0, 1, 2, 0, 0, 1]
    );
}

#[test]
fn a_receiver_that_started_again_has_to_hear_it_anew() {
    let (mut w, t0) = (Watch::default(), Instant::now());
    let on: &[(Option<&str>, u32)] = &[(Some("mixer"), 80)];
    let off: &[(Option<&str>, u32)] = &[(Some("mixer"), 0)];
    silences(&mut w, t0, 0, &[on, off]);
    // Its heartbeats stop for 4 s; its flows are not up yet.
    assert_eq!(silences(&mut w, t0, 5, &[off; 6]), [0; 6]);
    assert!(!w.heard());
    // One or two lost on the way are no restart.
    silences(&mut w, t0, 11, &[on]);
    assert_eq!(silences(&mut w, t0, 14, &[off, off, off]), [1, 2, 3]);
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
        config("", "mix b", 3),
        config("mix a", " mix b", 3),
        config("mix a", "mix b", 2),
        config("mix a", "mix b", 61),
    ] {
        assert!(check(&wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn the_last_switch_says_the_way_back_of_its_own_scene_only() {
    let scenes = Scenes::default().with_standby(Some(config("mix a", "mix b", 5)));
    assert_eq!(scenes.standby.of("mix b"), None);
    let s = scenes.standby.of("mix a").unwrap();
    assert_eq!((s.back.as_str(), s.after_s, s.heard), ("mix b", 5, false));
    assert_eq!(Scenes::default().standby.of("mix a"), None);
}

#[test]
fn it_went_back_until_a_person_switches() {
    let store = Store::memory().unwrap();
    let scenes = Scenes::default().with_standby(Some(config("mix a", "mix b", 3)));
    assert_eq!(scenes.went_back(&store), Ok(None));
    // 26.12.2026 10:12:46 CET.
    store.set_last_switch("mix b", 1_798_276_366, USER).unwrap();
    assert_eq!(
        scenes.went_back(&store).unwrap().as_deref(),
        Some("\"mix a\" fell silent: \"mix b\" since 10:12 by itself")
    );
    assert_eq!(Scenes::default().went_back(&store), Ok(None));
    for (name, user) in [("mix b", "op@x"), ("mix a", USER)] {
        store.set_last_switch(name, 1_798_276_400, user).unwrap();
        assert_eq!(scenes.went_back(&store), Ok(None), "{name} {user}");
    }
}

#[test]
fn another_scene_switched_to_ends_it_with_nothing_sent() {
    let store = Store::memory().unwrap();
    let log = std::env::temp_dir().join("dc-standby-nothing-is-logged.jsonl");
    let changes = Changes::new(log.clone());
    let dante = Shared::default();
    let c = config("mix a", "mix b", 3);
    let scenes = Scenes::default().with_standby(Some(c.clone()));
    store.set_last_switch("other", 5, "op@x").unwrap();
    let w = Watched {
        receiver: "stream".into(),
        source: "mixer".into(),
    };
    assert_eq!(
        scenes.go_back((&store, &changes, &dante), &c, &w),
        Ok(standby::Went::Over("another scene was switched to"))
    );
    assert_eq!(store.last_switch().unwrap().unwrap().0, "other");
    assert!(!log.exists());
}

#[test]
fn a_way_back_is_named_with_the_local_time() {
    assert_eq!(standby::label(1_798_276_366), "2026-12-26 10:12:46");
}
