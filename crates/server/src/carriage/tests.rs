use super::*;
use dstack::arc::flows::{MULTICAST, UNICAST};

const RX_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 5);

fn flow(slot: u16, channels: &[u16], to: &str, multicast: bool) -> TxFlow {
    TxFlow {
        id: slot + 100,
        local_id: slot,
        flags: if multicast { MULTICAST } else { UNICAST },
        channels: channels.to_vec(),
        fpp: 16,
        bits: 24,
        destinations: vec![to.parse().unwrap()],
    }
}

fn tx_channels() -> Vec<api::TxChannel> {
    (1..=16)
        .map(|n| api::TxChannel {
            channel: n,
            label: format!("ch {n}"),
        })
        .collect()
}

fn src(channel: &str) -> api::Source {
    api::Source {
        channel: channel.into(),
        device: "iem-mixer".into(),
    }
}

fn verdict(flows: &[TxFlow], channel: &str) -> (Option<u16>, Verdict) {
    let listed = Flows {
        slots: 32,
        flows: flows.to_vec(),
        unread: 0,
    };
    let ch = tx_channels();
    check(
        "tascam",
        &[RX_IP],
        &src(channel),
        Some(Tx {
            device: "iem-mixer",
            channels: &ch,
            flows: Some(&listed),
        }),
    )
}

#[test]
fn a_channel_in_a_slot_of_the_flow_to_the_receiver_is_carried() {
    let f = [flow(2, &[6, 3, 12, 14], "10.0.0.5:4321", false)];
    assert_eq!(
        verdict(&f, "ch 6"),
        (
            Some(6),
            Verdict::Carried("slot 2 unicast 6,3,12,14 -> 10.0.0.5:4321".into())
        )
    );
    // The name's case aside.
    assert!(matches!(verdict(&f, "CH 6").1, Verdict::Carried(_)));
}

#[test]
fn an_empty_slot_in_the_flow_to_the_receiver_is_named() {
    // iemmixer#145: the flow came back as [-,3,12,14].
    let f = [flow(2, &[0, 3, 12, 14], "10.0.0.5:4321", false)];
    let (n, v) = verdict(&f, "ch 6");
    assert_eq!(n, Some(6));
    assert_eq!(
        v,
        Verdict::EmptySlot("slot 2 unicast -,3,12,14 -> 10.0.0.5:4321".into())
    );
    assert!(v.bad());
    assert_eq!(v.state(), "empty-slot");
}

#[test]
fn a_channel_in_no_slot_of_a_full_flow_is_missing() {
    let f = [flow(2, &[5, 3, 12, 14], "10.0.0.5:4321", false)];
    let (_, v) = verdict(&f, "ch 6");
    assert_eq!(
        v,
        Verdict::Missing("slot 2 unicast 5,3,12,14 -> 10.0.0.5:4321".into())
    );
    assert!(v.bad());
}

#[test]
fn no_flow_to_the_receiver_while_subscribed_is_no_flow() {
    // Only a flow to another receiver.
    let f = [flow(1, &[6], "10.0.0.9:4321", false)];
    let (_, v) = verdict(&f, "ch 6");
    assert_eq!(v, Verdict::NoFlow);
    assert!(v.bad());
    assert_eq!(v.flow(), None);
    assert_eq!(verdict(&[], "ch 6").1, Verdict::NoFlow);
}

#[test]
fn a_multicast_flow_or_a_second_flow_to_the_receiver_carries_it() {
    let f = [
        flow(1, &[0, 3, 0, 0], "10.0.0.5:4321", false),
        flow(3, &[6, 7], "239.255.1.2:4321", true),
    ];
    assert_eq!(
        verdict(&f, "ch 6").1,
        Verdict::Carried("slot 3 multicast 6,7 -> 239.255.1.2:4321".into())
    );
    let f = [
        flow(1, &[0, 3, 0, 0], "10.0.0.5:4321", false),
        flow(2, &[6], "10.0.0.5:4322", false),
    ];
    assert_eq!(
        verdict(&f, "ch 6").1,
        Verdict::Carried("slot 2 unicast 6 -> 10.0.0.5:4322".into())
    );
}

#[test]
fn a_flow_to_the_receiver_s_second_address_counts() {
    let f = [flow(2, &[6], "10.1.0.5:4321", false)];
    let listed = Flows {
        slots: 32,
        flows: f.to_vec(),
        unread: 0,
    };
    let ch = tx_channels();
    let (_, v) = check(
        "tascam",
        &[RX_IP, Ipv4Addr::new(10, 1, 0, 5)],
        &src("ch 6"),
        Some(Tx {
            device: "iem-mixer",
            channels: &ch,
            flows: Some(&listed),
        }),
    );
    assert!(matches!(v, Verdict::Carried(_)));
}

#[test]
fn what_cannot_be_checked_is_unknown_and_never_bad() {
    let ch = tx_channels();
    let listed = Flows::default();
    let tx = |flows| Tx {
        device: "iem-mixer",
        channels: &ch,
        flows,
    };
    // The transmitter is not listed.
    let (_, v) = check("tascam", &[RX_IP], &src("ch 6"), None);
    assert!(matches!(v, Verdict::Unknown(_)) && !v.bad());
    // Its flows were not read.
    let (n, v) = check("tascam", &[RX_IP], &src("ch 6"), Some(tx(None)));
    assert_eq!(n, Some(6));
    assert!(matches!(v, Verdict::Unknown(_)));
    // A record did not read.
    let part = Flows {
        unread: 1,
        ..Flows::default()
    };
    let (_, v) = check("tascam", &[RX_IP], &src("ch 6"), Some(tx(Some(&part))));
    assert!(matches!(v, Verdict::Unknown(_)));
    // The channel's name does not resolve.
    let (n, v) = check("tascam", &[RX_IP], &src("nope"), Some(tx(Some(&listed))));
    assert_eq!(n, None);
    assert!(matches!(v, Verdict::Unknown(_)));
    // Its own channel with no flow to itself (routed inside the device).
    let (_, v) = check("IEM-mixer", &[RX_IP], &src("ch 6"), Some(tx(Some(&listed))));
    assert!(matches!(v, Verdict::Unknown(_)));
}

#[test]
fn a_flow_reads_with_every_slot() {
    assert_eq!(
        slots_text(&flow(2, &[0, 3, 12, 14], "10.0.0.5:4321", false)),
        "slot 2 unicast -,3,12,14 -> 10.0.0.5:4321"
    );
    let mut f = flow(4, &[1, 2], "239.0.0.1:4321", true);
    f.destinations.clear();
    assert_eq!(slots_text(&f), "slot 4 multicast 1,2");
}

fn checked(v: Verdict) -> Checked {
    Checked {
        rx_device: "tascam".into(),
        rx_channel: 2,
        rx_label: "STEVO inear R".into(),
        source: src("ch 6"),
        tx_channel: Some(6),
        verdict: v,
    }
}

fn empty() -> Verdict {
    Verdict::EmptySlot("slot 2 unicast -,3,12,14 -> 10.0.0.5:4321".into())
}

#[test]
fn a_bad_verdict_is_flagged_only_after_both_devices_read_again() {
    let mut t = Tracker::default();
    let mut reads = (10u64, 20u64);
    let counts = |r: (u64, u64)| move |d: &str| if d == "tascam" { r.0 } else { r.1 };
    // First seen: not yet flagged, both read again soon.
    let u = t.update(&[checked(empty())], counts(reads), 100);
    assert!(u.entries.is_empty());
    assert_eq!(
        u.recheck,
        BTreeSet::from(["tascam".to_owned(), "iem-mixer".to_owned()])
    );
    assert!(!u.shown["tascam"][0].flagged);
    assert_eq!(u.shown["tascam"][0].state, "empty-slot");
    // Only the receiver read again: still not flagged.
    reads.0 += 1;
    let u = t.update(&[checked(empty())], counts(reads), 101);
    assert!(u.entries.is_empty());
    assert!(!u.recheck.is_empty());
    // Both read again, still bad: flagged and logged once.
    reads.1 += 1;
    let u = t.update(&[checked(empty())], counts(reads), 103);
    assert_eq!(u.entries.len(), 1);
    let e = &u.entries[0];
    assert_eq!(
        (e.kind.as_str(), e.what.as_str(), e.user.as_str()),
        ("status", FLOW, FLOW_CHECK)
    );
    assert!(!e.ok);
    assert_eq!((e.rx_device.as_str(), e.rx_channel), ("tascam", 2));
    assert_eq!(e.after, Some(src("ch 6")));
    assert_eq!(
        e.message,
        "STEVO inear R ← TX 6 \"ch 6\" @ iem-mixer: not carried, an empty slot in slot 2 unicast -,3,12,14 -> 10.0.0.5:4321"
    );
    assert!(u.shown["tascam"][0].flagged);
    assert!(u.recheck.is_empty());
    // Still bad: no second entry.
    let u = t.update(&[checked(empty())], counts(reads), 106);
    assert!(u.entries.is_empty());
    assert!(u.shown["tascam"][0].flagged);
}

#[test]
fn a_bad_verdict_that_clears_before_it_is_confirmed_logs_nothing() {
    let mut t = Tracker::default();
    let u = t.update(&[checked(empty())], |_| 1, 100);
    assert!(u.entries.is_empty());
    let carried = Verdict::Carried("slot 2 unicast 6,3,12,14 -> 10.0.0.5:4321".into());
    let u = t.update(&[checked(carried)], |_| 2, 102);
    assert!(u.entries.is_empty());
    assert_eq!(u.shown["tascam"][0].state, "carried");
    // Bad again later: seen anew, not flagged at once.
    let u = t.update(&[checked(empty())], |_| 3, 104);
    assert!(u.entries.is_empty());
}

fn flagged(t: &mut Tracker) {
    t.update(&[checked(empty())], |_| 1, 100);
    let u = t.update(&[checked(empty())], |_| 2, 103);
    assert_eq!(u.entries.len(), 1);
}

#[test]
fn a_flagged_subscription_carried_again_is_logged_back() {
    let mut t = Tracker::default();
    flagged(&mut t);
    let carried = Verdict::Carried("slot 2 unicast 6,3,12,14 -> 10.0.0.5:4321".into());
    let u = t.update(&[checked(carried)], |_| 3, 140);
    assert_eq!(u.entries.len(), 1);
    let e = &u.entries[0];
    assert!(e.ok);
    assert_eq!(
        e.message,
        "carried again: slot 2 unicast 6,3,12,14 -> 10.0.0.5:4321"
    );
    assert_eq!(
        e.name_after.as_deref(),
        Some("slot 2 unicast 6,3,12,14 -> 10.0.0.5:4321")
    );
    assert!(!u.shown["tascam"][0].flagged);
}

#[test]
fn a_flagged_subscription_stays_flagged_while_its_flows_cannot_be_read() {
    let mut t = Tracker::default();
    flagged(&mut t);
    let u = t.update(
        &[checked(Verdict::Unknown(
            "the transmitter's flows are not read",
        ))],
        |_| 3,
        140,
    );
    assert!(u.entries.is_empty());
    assert!(u.shown["tascam"][0].flagged);
    assert_eq!(u.shown["tascam"][0].state, "empty-slot");
    // An unknown one that never was flagged is not shown.
    let mut fresh = Tracker::default();
    let u = fresh.update(&[checked(Verdict::Unknown("x"))], |_| 1, 100);
    assert!(u.shown.is_empty());
}

#[test]
fn a_flagged_subscription_that_is_no_longer_connected_is_logged_back() {
    let mut t = Tracker::default();
    flagged(&mut t);
    let u = t.update(&[], |_| 3, 140);
    assert_eq!(u.entries.len(), 1);
    assert!(u.entries[0].ok);
    assert_eq!(
        u.entries[0].message,
        "no longer checked: the subscription is not connected"
    );
    assert_eq!(u.entries[0].rx_label, "STEVO inear R");
    // And it is gone: a later bad read is seen anew.
    let u = t.update(&[checked(empty())], |_| 4, 150);
    assert!(u.entries.is_empty());
}

// The flow check inside the periodic read's state (`dante::State`).
mod in_state {
    use super::*;
    use crate::dante::{Read, State, moved_subscriptions};
    use dstack::arc::flows::ListForm;
    use dstack::discover::{Change, Device};
    use std::net::SocketAddrV4;
    use std::time::Instant;

    fn dev(name: &str, last: u8) -> Device {
        Device {
            name: name.into(),
            arc: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, last), 4440),
            dbc: None,
            cmc: None,
            device_id: None,
            txt: Default::default(),
        }
    }

    fn rx_read(state: &str) -> Read {
        Read {
            channels: api::Channels {
                tx: vec![],
                rx: vec![api::RxChannel {
                    channel: 2,
                    label: "STEVO inear R".into(),
                    source: Some(src("ch 6")),
                    status: Some("Subscribed (unicast)".into()),
                    state: Some(state.into()),
                }],
            },
            ..Read::default()
        }
    }

    fn tx_read(slots: &[u16]) -> Read {
        Read {
            channels: api::Channels {
                tx: tx_channels(),
                rx: vec![],
            },
            flows: Some(Ok((
                Flows {
                    slots: 32,
                    flows: vec![flow(2, slots, "10.0.0.5:4321", false)],
                    unread: 0,
                },
                ListForm::V289,
            ))),
            ..Read::default()
        }
    }

    fn shown_of(s: &State) -> Vec<api::Carriage> {
        s.view()
            .devices
            .into_iter()
            .find(|d| d.name == "tascam")
            .unwrap()
            .carriage
    }

    fn state() -> State {
        let mut s = State::on("eth1".into(), Ipv4Addr::new(10, 0, 0, 100));
        s.apply_at(Change::Added(dev("tascam", 5)), 1);
        s.apply_at(Change::Added(dev("iem-mixer", 6)), 1);
        s
    }

    #[test]
    fn a_receiver_s_empty_slot_is_flagged_after_both_are_read_again_and_cleared_when_carried() {
        let mut s = state();
        let t0 = Instant::now();
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t0, t0, 10);
        // The transmitter's flows are read only once a receiver listens.
        assert_eq!(s.flows_wanted(&dev("iem-mixer", 6)), Some(ListForm::V289));
        assert_eq!(s.flows_wanted(&dev("tascam", 5)), None);
        s.record_read(
            &dev("iem-mixer", 6),
            Ok(tx_read(&[0, 3, 12, 14])),
            t0,
            t0,
            10,
        );
        assert!(s.check_carriage(t0, 10).is_empty());
        let shown = shown_of(&s);
        assert_eq!(shown.len(), 1);
        assert_eq!(
            (shown[0].state.as_str(), shown[0].flagged),
            ("empty-slot", false)
        );
        // Both made due within the recheck.
        assert!(s.due(t0 + RECHECK).len() == 2);
        // Read again, still empty: flagged, one log entry.
        let t1 = t0 + RECHECK;
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t1, t1, 12);
        s.record_read(
            &dev("iem-mixer", 6),
            Ok(tx_read(&[0, 3, 12, 14])),
            t1,
            t1,
            12,
        );
        let log = s.check_carriage(t1, 12);
        assert_eq!(log.len(), 1);
        assert!(!log[0].ok && log[0].message.contains("TX 6"));
        let shown = shown_of(&s);
        assert!(shown[0].flagged);
        assert_eq!(
            shown[0].flow.as_deref(),
            Some("slot 2 unicast -,3,12,14 -> 10.0.0.5:4321")
        );
        // Watched: read again every FAST, not every 30 s.
        assert_eq!(s.due(t1 + FAST).len(), 2);
        // The slot comes back: cleared and logged.
        let t2 = t1 + FAST;
        s.record_read(
            &dev("iem-mixer", 6),
            Ok(tx_read(&[6, 3, 12, 14])),
            t2,
            t2,
            15,
        );
        let log = s.check_carriage(t2, 15);
        assert_eq!(log.len(), 1);
        assert!(log[0].ok);
        assert_eq!(
            log[0].message,
            "carried again: slot 2 unicast 6,3,12,14 -> 10.0.0.5:4321"
        );
    }

    #[test]
    fn a_pending_subscription_is_not_checked() {
        let mut s = state();
        let t0 = Instant::now();
        s.record_read(&dev("tascam", 5), Ok(rx_read("pending")), t0, t0, 10);
        s.record_read(
            &dev("iem-mixer", 6),
            Ok(tx_read(&[0, 3, 12, 14])),
            t0,
            t0,
            10,
        );
        assert!(s.check_carriage(t0, 10).is_empty());
        assert!(s.view().devices.iter().all(|d| d.carriage.is_empty()));
    }

    #[test]
    fn a_subscription_that_comes_up_or_a_transmitter_that_re_announces_is_watched() {
        let mut s = state();
        let t0 = Instant::now();
        s.record_read(&dev("tascam", 5), Ok(rx_read("pending")), t0, t0, 10);
        s.record_read(&dev("iem-mixer", 6), Ok(tx_read(&[6])), t0, t0, 10);
        assert!(s.due(t0 + FAST).is_empty());
        // Pending -> connected: the receiver and its transmitter are read
        // within FAST.
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t0, t0, 11);
        assert_eq!(s.due(Instant::now() + FAST).len(), 2);
        // A transmitter that re-announces: it and its receivers.
        let mut s = state();
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t0, t0, 10);
        s.record_read(&dev("iem-mixer", 6), Ok(tx_read(&[6])), t0, t0, 10);
        s.apply_at(Change::Changed(dev("iem-mixer", 6)), 20);
        let soon = s.due(Instant::now() + FAST);
        assert!(soon.iter().any(|d| d.name == "tascam"), "{soon:?}");
    }

    #[test]
    fn moved_subscriptions_names_the_transmitters_of_changed_rows() {
        let a = rx_read("pending").channels;
        let b = rx_read("connected").channels;
        assert_eq!(moved_subscriptions(None, &b), Vec::<String>::new());
        assert_eq!(moved_subscriptions(Some(&b), &b), Vec::<String>::new());
        assert_eq!(
            moved_subscriptions(Some(&a), &b),
            vec!["iem-mixer".to_owned()]
        );
    }
}
