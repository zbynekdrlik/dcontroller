//! #325: a channel that stays on "Unexpected system failure" is removed and
//! set again, a few times, and only while it is the scene's.
use super::*;
use crate::change::renew::Renewed;
use crate::scenes::follow::Target;
use crate::scenes::stuck::{Due, STUCK_PASSES, STUCK_TRIES, Stuck};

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

/// `n` passes over `devices`, each renewal due ending in `end`: everything
/// due in them.
fn passes_ending(s: &mut Stuck, n: u32, devices: &api::Devices, end: &Renewed) -> Vec<(u16, Due)> {
    let mut all = Vec::new();
    for _ in 0..n {
        for (r, d) in s.pass(&target(1), &scene(), devices) {
            if d != Due::GivenUp {
                s.renewed(&r, end);
            }
            all.push((r.rx_channel, d));
        }
    }
    all
}

/// [`passes_ending`] in a new subscription.
fn passes(s: &mut Stuck, n: u32, devices: &api::Devices) -> Vec<(u16, Due)> {
    passes_ending(s, n, devices, &Renewed::Set)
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
    let due = |devices: api::Devices| passes(&mut Stuck::default(), 3 * STUCK_PASSES, &devices);
    assert!(!due(stuck_net()).is_empty());
    // Patched to another source by hand: not ours to touch.
    assert_eq!(due(net("Talkback", FAILED, "error", true)), vec![]);
    // Its source is off: nothing to subscribe to.
    assert_eq!(due(net("PA R", FAILED, "error", false)), vec![]);
    // Another error does not go away by subscribing again.
    assert_eq!(
        due(net("PA R", "No more flows (TX)", "error", true)),
        vec![]
    );
    // The scene asks for no subscription here.
    let mut none = scene();
    none.rows[1].source = None;
    let mut s = Stuck::default();
    for _ in 0..3 * STUCK_PASSES {
        assert_eq!(s.pass(&target(1), &none, &stuck_net()), vec![]);
    }
}

#[test]
fn a_renewal_that_sent_nothing_is_no_try() {
    let mut s = Stuck::default();
    for end in [Renewed::Left("".into()), Renewed::Unread("".into())] {
        assert_eq!(
            passes_ending(&mut s, 5 * STUCK_PASSES, &stuck_net(), &end),
            vec![(2, Due::Again(1)); 5]
        );
    }
}

#[test]
fn a_channel_left_empty_is_set_until_it_has_its_source_and_keeps_its_tries() {
    let mut s = Stuck::default();
    let empty = Renewed::Empty("no reply".into());
    passes_ending(&mut s, STUCK_PASSES, &stuck_net(), &empty);
    // The list shows it without a subscription now, or as it was.
    let mut gone = stuck_net();
    gone.devices[0].channels.as_mut().unwrap().rx[1].source = None;
    for devices in [&gone, &stuck_net()] {
        assert_eq!(
            passes_ending(&mut s, 5 * STUCK_PASSES, devices, &empty),
            vec![(2, Due::Owed); 5]
        );
    }
    // Off for a moment, or silent: it is owed still.
    passes(&mut s, 1, &api::Devices::default());
    let silent = Renewed::Unread("no reply".into());
    assert_eq!(
        passes_ending(&mut s, STUCK_PASSES, &gone, &silent),
        vec![(2, Due::Owed)]
    );
    assert_eq!(passes(&mut s, STUCK_PASSES, &gone), vec![(2, Due::Owed)]);
    // Stuck again after all: the second try, not the first.
    assert_eq!(
        passes(&mut s, STUCK_PASSES, &stuck_net()),
        vec![(2, Due::Again(2))]
    );
}

#[test]
fn many_stuck_channels_are_renewed_one_a_pass_and_each_has_its_turn() {
    let mut scene = scene();
    scene.rows = (1..=20).map(|n| row(n, "PA R")).collect();
    let mut devices = stuck_net();
    let rx = &mut devices.devices[0].channels.as_mut().unwrap().rx;
    let one = rx[1].clone();
    *rx = (1..=20)
        .map(|channel| api::RxChannel {
            channel,
            ..one.clone()
        })
        .collect();
    let mut s = Stuck::default();
    let mut turns = Vec::new();
    for _ in 0..STUCK_PASSES - 1 + 20 {
        let due = s.pass(&target(1), &scene, &devices);
        assert!(due.len() <= 1, "{due:?}");
        for (r, _) in due {
            // They never answer: no try is used up, and still none waits
            // behind the first ones.
            s.renewed(&r, &Renewed::Unread("no reply".into()));
            turns.push(r.rx_channel);
        }
    }
    assert_eq!(turns, (1..=20).collect::<Vec<u16>>());
}
