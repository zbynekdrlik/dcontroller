//! #325: a channel that stays on "Unexpected system failure" is removed and
//! set again, a few times, and only while it is the scene's.
use std::cell::RefCell;

use super::*;
use crate::scenes::follow::Target;
use crate::scenes::stuck::{Due, Repair, STUCK_PASSES, STUCK_TRIES, Stuck, is_stuck, repair};

const FAILED: &str = "Unexpected system failure";

fn target(at: i64) -> Target {
    Target {
        name: "snv".into(),
        at,
    }
}

fn row(channel: u16, tx: &str) -> api::SceneRow {
    api::SceneRow {
        rx_device: "speakers".into(),
        rx_channel: channel,
        rx_label: format!("out {channel}"),
        source: src(tx, "card"),
    }
}

fn scene() -> api::Scene {
    api::Scene {
        name: "snv".into(),
        devices: vec!["speakers".into()],
        rows: vec![row(1, "PA L"), row(2, "PA R")],
        ..api::Scene::default()
    }
}

/// `speakers` with channel 1 connected and channel 2 from `tx` at `card` in
/// `status`/`state`; `card` listed as `card_on` says.
fn net(tx: &str, status: &str, state: &str, card_on: bool) -> api::Devices {
    let rx = |channel, tx: &str, status: &str, state: &str| api::RxChannel {
        channel,
        label: format!("out {channel}"),
        source: src(tx, "card"),
        status: Some(status.into()),
        state: Some(state.into()),
    };
    let mut devices = vec![api::Device {
        name: "Speakers".into(),
        channels: Some(api::Channels {
            tx: Vec::new(),
            rx: vec![
                rx(1, "PA L", "Subscribed (unicast)", "connected"),
                rx(2, tx, status, state),
            ],
        }),
        ..api::Device::default()
    }];
    if card_on {
        devices.push(api::Device {
            name: "card".into(),
            ..api::Device::default()
        });
    }
    api::Devices {
        devices,
        ..api::Devices::default()
    }
}

fn stuck_net() -> api::Devices {
    net("PA R", FAILED, "error", true)
}

/// `n` passes over `devices`: everything due in them.
fn passes(s: &mut Stuck, n: u32, devices: &api::Devices) -> Vec<(u16, Due)> {
    (0..n)
        .flat_map(|_| s.pass(&target(1), &scene(), devices))
        .map(|(r, d)| (r.rx_channel, d))
        .collect()
}

#[test]
fn a_channel_stuck_for_30_s_is_due_once_and_the_playing_one_beside_it_never() {
    let mut s = Stuck::default();
    assert_eq!(passes(&mut s, STUCK_PASSES - 1, &stuck_net()), vec![]);
    assert_eq!(passes(&mut s, 1, &stuck_net()), vec![(2, Due::Again(1))]);
    assert_eq!(passes(&mut s, STUCK_PASSES - 1, &stuck_net()), vec![]);
}

#[test]
fn a_short_failure_is_not_due_and_counts_anew() {
    let mut s = Stuck::default();
    passes(&mut s, STUCK_PASSES - 1, &stuck_net());
    passes(&mut s, 1, &net("PA R", "Unresolved", "pending", true));
    assert_eq!(passes(&mut s, STUCK_PASSES - 1, &stuck_net()), vec![]);
    assert_eq!(passes(&mut s, 1, &stuck_net()), vec![(2, Due::Again(1))]);
}

#[test]
fn the_tries_end_also_when_the_channel_is_pending_between_them() {
    let mut s = Stuck::default();
    let pending = net("PA R", "Unresolved", "pending", true);
    for n in 1..=STUCK_TRIES {
        assert_eq!(
            passes(&mut s, STUCK_PASSES, &stuck_net()),
            vec![(2, Due::Again(n))]
        );
        assert_eq!(passes(&mut s, 3, &pending), vec![]);
    }
    assert_eq!(
        passes(&mut s, STUCK_PASSES, &stuck_net()),
        vec![(2, Due::GivenUp)]
    );
    // Said once, then left alone.
    assert_eq!(passes(&mut s, 5 * STUCK_PASSES, &stuck_net()), vec![]);
}

#[test]
fn connected_again_or_off_the_network_starts_with_every_try() {
    for well in [
        net("PA R", "Subscribed (unicast)", "connected", true),
        api::Devices::default(),
    ] {
        let mut s = Stuck::default();
        passes(&mut s, (STUCK_TRIES + 1) * STUCK_PASSES, &stuck_net());
        passes(&mut s, 1, &well);
        assert_eq!(
            passes(&mut s, STUCK_PASSES, &stuck_net()),
            vec![(2, Due::Again(1))]
        );
    }
}

#[test]
fn another_switch_starts_with_every_try() {
    let mut s = Stuck::default();
    passes(&mut s, STUCK_PASSES, &stuck_net());
    for _ in 1..STUCK_PASSES {
        assert_eq!(s.pass(&target(2), &scene(), &stuck_net()), vec![]);
    }
    assert_eq!(
        s.pass(&target(2), &scene(), &stuck_net()),
        vec![(row(2, "PA R"), Due::Again(1))]
    );
}

#[test]
fn only_the_scenes_source_that_is_on_the_network_and_this_one_failure_count() {
    let r = row(2, "PA R");
    assert!(is_stuck(&r, &stuck_net()));
    // Patched to another source by hand: not ours to touch.
    assert!(!is_stuck(&r, &net("Talkback", FAILED, "error", true)));
    // Its source is off: nothing to subscribe to.
    assert!(!is_stuck(&r, &net("PA R", FAILED, "error", false)));
    // Another error does not go away by subscribing again.
    assert!(!is_stuck(
        &r,
        &net("PA R", "No more flows (TX)", "error", true)
    ));
    // The scene asks for no subscription here.
    let none = api::SceneRow { source: None, ..r };
    assert!(!is_stuck(&none, &stuck_net()));
}

fn result(ok: bool, message: &str) -> api::ChangeResult {
    api::ChangeResult {
        ok,
        message: message.into(),
        channel: None,
    }
}

/// Runs a repair with these answers: how it ended, and what was asked.
fn run(
    remove: api::ChangeResult,
    read: Result<Option<api::Source>, String>,
    set: api::ChangeResult,
) -> (Repair, Vec<&'static str>) {
    let asked = RefCell::new(Vec::new());
    let end = repair(
        || {
            asked.borrow_mut().push("remove");
            remove
        },
        || {
            asked.borrow_mut().push("read");
            read
        },
        || {
            asked.borrow_mut().push("set");
            set
        },
    );
    (end, asked.into_inner())
}

#[test]
fn a_repair_removes_then_sets() {
    assert_eq!(
        run(result(true, "done"), Ok(None), result(true, "done")),
        (Repair::Set, vec!["remove", "set"])
    );
}

#[test]
fn a_refused_removal_changes_nothing() {
    assert_eq!(
        run(
            result(false, "another source now"),
            Ok(src("Talkback", "card")),
            result(true, "done")
        ),
        (
            Repair::Left("another source now".into()),
            vec!["remove", "read"]
        )
    );
}

#[test]
fn a_removal_whose_answer_was_lost_is_still_set_again() {
    assert_eq!(
        run(
            result(false, "read back: no reply"),
            Ok(None),
            result(true, "done")
        ),
        (Repair::Set, vec!["remove", "read", "set"])
    );
}

#[test]
fn a_channel_that_may_be_left_without_its_subscription_says_so() {
    let (end, asked) = run(
        result(false, "read back: no reply"),
        Err("no reply".into()),
        result(true, "done"),
    );
    assert!(matches!(end, Repair::Unset(_)), "{end:?}");
    assert_eq!(asked, vec!["remove", "read"]);
    assert_eq!(
        run(result(true, "done"), Ok(None), result(false, "no reply")).0,
        Repair::Unset("no reply".into())
    );
}

#[test]
fn a_receiver_waits_for_its_arrival_only_while_its_channel_is_removed() {
    let st = Store::memory().unwrap();
    st.add_scene(&scene()).unwrap();
    st.set_last_switch("snv", 1, "op").unwrap();
    let scenes = Scenes::default();
    let target = target(1);
    // Not followed yet: nothing is removed.
    assert!(!scenes.wait_for(&st, &target, "speakers").unwrap());
    let step = |scenes: &Scenes| {
        let mut f = scenes.follow.lock().unwrap();
        follow_step(&st, &mut f, &stuck_net(), true).unwrap().due
    };
    assert!(step(&scenes).is_empty());
    assert!(scenes.wait_for(&st, &target, "speakers").unwrap());
    assert_eq!(st.last_waiting().unwrap(), vec!["speakers".to_string()]);
    // An arrival on its way sets the row: no second hand on it.
    assert!(!scenes.wait_for(&st, &target, "Speakers").unwrap());
    // A server that ends here sets it on its next start.
    let next = Scenes::default();
    assert!(step(&next).is_empty());
    assert_eq!(step(&next), vec!["speakers".to_string()]);
    // Set again: it waits no more, and no arrival touches its other rows.
    scenes.waits_no_more(&st, &target, "speakers").unwrap();
    assert!(st.last_waiting().unwrap().is_empty());
    assert!(step(&scenes).is_empty());
    assert!(step(&scenes).is_empty());
}
