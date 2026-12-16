//! #164 review: each arrival reads its scene again under the switch lock,
//! so a carried rename confirmed while an earlier arrival held the lock is
//! never undone by a later arrival of the same pass.
use super::*;
use crate::scenes::follow::Target;

const AT: i64 = 1_800_000_000;

/// `snv`: receivers `a` and `b`, each with one row from `Talkback` at
/// `desk`; the last switch went to it.
fn switched() -> (Store, Target) {
    let st = Store::memory().unwrap();
    let row = |d: &str| api::SceneRow {
        rx_device: d.into(),
        rx_channel: 1,
        rx_label: "In".into(),
        source: src("Talkback", "desk"),
    };
    st.add_scene(&api::Scene {
        name: "snv".into(),
        devices: vec!["a".into(), "b".into()],
        rows: vec![row("a"), row("b")],
        ..api::Scene::default()
    })
    .unwrap();
    st.set_last_switch("snv", AT, "op").unwrap();
    let target = Target {
        name: "snv".into(),
        at: AT,
    };
    (st, target)
}

/// The source of `device`'s row in the scene an arrival was given.
fn source_of(scene: &api::Scene, device: &str) -> Option<api::Source> {
    scene
        .rows
        .iter()
        .find(|r| r.rx_device == device)
        .and_then(|r| r.source.clone())
}

#[test]
fn a_label_carried_during_an_arrival_reaches_the_next_arrival_of_the_pass() {
    let (st, target) = switched();
    let scenes = Scenes::default();
    let due = vec!["a".to_string(), "b".to_string()];
    let mut seen = Vec::new();
    scenes
        .arrivals(&st, &target, &due, |scene, device| {
            seen.push((device.to_owned(), source_of(scene, device)));
            if device == "a" {
                // Confirmed while a's arrival held the lock: it ran next.
                st.carry_label("desk", "Talkback", "TB").unwrap();
            }
        })
        .unwrap();
    assert_eq!(
        seen,
        vec![
            ("a".to_string(), src("Talkback", "desk")),
            ("b".to_string(), src("TB", "desk")),
        ]
    );
}

#[test]
fn a_receiver_carried_away_during_an_arrival_has_no_arrival_under_its_old_name() {
    let (st, target) = switched();
    let scenes = Scenes::default();
    let due = vec!["a".to_string(), "b".to_string()];
    let mut seen = Vec::new();
    scenes
        .arrivals(&st, &target, &due, |_, device| {
            seen.push(device.to_owned());
            if device == "a" {
                // A carried device rename of b: the scene names b-2 now.
                st.carry_name("b", "b-2").unwrap();
            }
        })
        .unwrap();
    assert_eq!(seen, vec!["a".to_string()]);
}

#[test]
fn a_switch_made_during_an_arrival_stops_the_rest() {
    let (st, target) = switched();
    let scenes = Scenes::default();
    let due = vec!["a".to_string(), "b".to_string()];
    let mut seen = Vec::new();
    scenes
        .arrivals(&st, &target, &due, |_, device| {
            seen.push(device.to_owned());
            st.set_last_switch("snv", AT + 5, "op").unwrap();
        })
        .unwrap();
    assert_eq!(seen, vec!["a".to_string()]);
}
