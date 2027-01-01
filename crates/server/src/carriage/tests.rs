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
        Kind::Other,
        Some(Tx {
            device: "iem-mixer",
            channels: &ch,
            flows: Some(&listed),
            unheard: None,
            read_failed: false,
        }),
    )
}

fn verdict_as(flows: &[TxFlow], kind: Kind) -> Verdict {
    let listed = Flows {
        slots: 32,
        flows: flows.to_vec(),
        unread: 0,
    };
    let ch = tx_channels();
    check(
        "tascam",
        &[RX_IP],
        &src("ch 6"),
        kind,
        Some(Tx {
            device: "iem-mixer",
            channels: &ch,
            flows: Some(&listed),
            unheard: None,
            read_failed: false,
        }),
    )
    .1
}

#[test]
fn a_unicast_subscription_is_not_carried_by_a_multicast_flow_to_others() {
    // The iemmixer#145 slot is empty in the flow to the Tascam; the same
    // channel multicast to other receivers does not fill it.
    let f = [
        flow(2, &[0, 3, 12, 14], "10.0.0.5:4321", false),
        flow(3, &[6, 7], "239.255.1.2:4321", true),
    ];
    assert_eq!(
        verdict_as(&f, Kind::Unicast),
        Verdict::EmptySlot("slot 2 unicast -,3,12,14 -> 10.0.0.5:4321".into())
    );
    // A multicast subscription counts only the multicast flows.
    assert!(
        matches!(verdict_as(&f, Kind::Multicast), Verdict::Carried(f) if f.contains("multicast"))
    );
    let only_unicast = [flow(2, &[6, 3], "10.0.0.5:4321", false)];
    assert_eq!(verdict_as(&only_unicast, Kind::Multicast), Verdict::NoFlow);
    // Routed inside the device: never checked.
    assert!(matches!(
        verdict_as(&f, Kind::SelfRouted),
        Verdict::Unknown(_)
    ));
}

#[test]
fn the_status_word_names_how_it_is_taken() {
    assert_eq!(Kind::of(Some("Subscribed (unicast)")), Kind::Unicast);
    assert_eq!(Kind::of(Some("Subscribed (multicast)")), Kind::Multicast);
    assert_eq!(Kind::of(Some("Subscribed (self)")), Kind::SelfRouted);
    assert_eq!(Kind::of(Some("0x9")), Kind::Other);
    assert_eq!(Kind::of(None), Kind::Other);
}

#[test]
fn a_receiver_s_addresses_are_its_arc_address_and_its_ports() {
    let port = |ip: &str| api::NetPort {
        ip: ip.into(),
        ..api::NetPort::default()
    };
    assert_eq!(addresses(RX_IP, None), vec![RX_IP]);
    assert_eq!(
        addresses(RX_IP, Some(&[port("10.0.0.5"), port("10.1.0.5"), port("")])),
        vec![RX_IP, Ipv4Addr::new(10, 1, 0, 5)]
    );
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
        Kind::Unicast,
        Some(Tx {
            device: "iem-mixer",
            channels: &ch,
            flows: Some(&listed),
            unheard: None,
            read_failed: false,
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
        unheard: None,
        read_failed: false,
    };
    let k = Kind::Other;
    // The transmitter is not listed.
    let (_, v) = check("tascam", &[RX_IP], &src("ch 6"), k, None);
    assert!(matches!(v, Verdict::Unknown(_)) && !v.bad());
    // Its flows were not read.
    let (n, v) = check("tascam", &[RX_IP], &src("ch 6"), k, Some(tx(None)));
    assert_eq!(n, Some(6));
    assert!(matches!(v, Verdict::Unknown(_)));
    // A record did not read.
    let part = Flows {
        unread: 1,
        ..Flows::default()
    };
    let (_, v) = check("tascam", &[RX_IP], &src("ch 6"), k, Some(tx(Some(&part))));
    assert!(matches!(v, Verdict::Unknown(_)));
    // The channel's name does not resolve.
    let (n, v) = check("tascam", &[RX_IP], &src("nope"), k, Some(tx(Some(&listed))));
    assert_eq!(n, None);
    assert!(matches!(v, Verdict::Unknown(_)));
    // Its own channel with no flow to itself (routed inside the device).
    let (_, v) = check(
        "IEM-mixer",
        &[RX_IP],
        &src("ch 6"),
        k,
        Some(tx(Some(&listed))),
    );
    assert!(matches!(v, Verdict::Unknown(_)));
    // The transmitter's last read failed: what is kept may be old.
    let failed = Tx {
        unheard: None,
        read_failed: true,
        ..tx(Some(&listed))
    };
    let (_, v) = check("tascam", &[RX_IP], &src("ch 6"), k, Some(failed));
    assert_eq!(v, Verdict::Unknown("the transmitter's last read failed"));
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
        "2 · STEVO inear R ← iem-mixer 6 · ch 6: not carried, an empty slot in slot 2 unicast -,3,12,14 -> 10.0.0.5:4321"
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
    // An unknown one that never was flagged shows as not checked, and why.
    let mut fresh = Tracker::default();
    let u = fresh.update(&[checked(Verdict::Unknown("x"))], |_| 1, 100);
    assert_eq!(u.shown["tascam"][0].state, "unknown");
    assert_eq!(u.shown["tascam"][0].note.as_deref(), Some("x"));
    assert!(!u.shown["tascam"][0].flagged && u.entries.is_empty());
}

#[test]
fn a_device_that_does_not_read_again_is_rechecked_fast_only_for_the_watch() {
    let mut t = Tracker::default();
    let u = t.update(&[checked(empty())], |_| 1, 100);
    assert!(!u.recheck.is_empty());
    // Its reads fail: the counts stay, it stays unconfirmed.
    let u = t.update(&[checked(empty())], |_| 1, 100 + WATCH.as_secs() - 1);
    assert!(!u.recheck.is_empty() && u.entries.is_empty());
    let u = t.update(&[checked(empty())], |_| 1, 100 + WATCH.as_secs());
    assert!(u.recheck.is_empty() && u.entries.is_empty());
    // Once both read again at their regular reads, it is flagged.
    let u = t.update(&[checked(empty())], |_| 2, 300);
    assert_eq!(u.entries.len(), 1);
}

#[test]
fn a_flagged_channel_patched_to_another_source_ends_the_old_flag() {
    let mut t = Tracker::default();
    flagged(&mut t);
    let mut other = checked(empty());
    other.source.device = "desk".into();
    let u = t.update(&[other.clone()], |_| 3, 140);
    assert_eq!(u.entries.len(), 1);
    assert!(u.entries[0].ok);
    assert_eq!(
        u.entries[0].message,
        "no longer checked: subscribed to another source now"
    );
    assert_eq!(u.entries[0].after.as_ref().unwrap().device, "iem-mixer");
    // The new source is seen anew, then flagged under its own name.
    assert!(!u.shown["tascam"][0].flagged);
    let u = t.update(&[other], |_| 4, 143);
    assert_eq!(u.entries.len(), 1);
    assert!(!u.entries[0].ok && u.entries[0].message.contains("← desk "));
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
        "no longer checked: the subscription is not connected, or its receiver is gone"
    );
    assert_eq!(u.entries[0].rx_label, "STEVO inear R");
    // And it is gone: a later bad read is seen anew.
    let u = t.update(&[checked(empty())], |_| 4, 150);
    assert!(u.entries.is_empty());
}

// The flow check inside the periodic read's state (`dante::State`).
mod in_state {
    use super::*;
    use crate::dante::{Read, State};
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
        assert!(!log[0].ok && log[0].message.contains("iem-mixer 6 · "));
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
    fn a_receiver_whose_last_read_failed_is_not_confirmed() {
        let mut s = state();
        let t0 = Instant::now();
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t0, t0, 10);
        s.record_read(
            &dev("iem-mixer", 6),
            Ok(tx_read(&[0, 3, 12, 14])),
            t0,
            t0,
            10,
        );
        s.check_carriage(t0, 10);
        s.record_read(&dev("tascam", 5), Err("timeout".into()), t0, t0, 12);
        s.record_read(
            &dev("iem-mixer", 6),
            Ok(tx_read(&[0, 3, 12, 14])),
            t0,
            t0,
            12,
        );
        assert!(s.check_carriage(t0, 12).is_empty());
        let shown = shown_of(&s);
        assert_eq!(shown[0].state, "unknown");
        assert_eq!(
            shown[0].note.as_deref(),
            Some("the receiver's last read failed")
        );
    }

    #[test]
    fn the_watch_ends_and_the_regular_read_comes_back() {
        let mut s = state();
        let t0 = Instant::now();
        s.record_read(&dev("tascam", 5), Ok(rx_read("pending")), t0, t0, 10);
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t0, t0, 11);
        // Watched: the next read within FAST.
        assert!(s.due(t0 + FAST).iter().any(|d| d.name == "tascam"));
        // A read after the watch ended: due again only after REFRESH.
        let t1 = t0 + WATCH + FAST;
        s.record_read(&dev("tascam", 5), Ok(rx_read("connected")), t1, t1, 200);
        assert!(!s.due(t1 + FAST).iter().any(|d| d.name == "tascam"));
        assert!(
            s.due(t1 + crate::dante::REFRESH)
                .iter()
                .any(|d| d.name == "tascam")
        );
    }

    #[test]
    fn the_list_form_that_answered_is_kept() {
        let mut s = state();
        let t0 = Instant::now();
        let mut r = tx_read(&[6]);
        if let Some(Ok((_, form))) = r.flows.as_mut() {
            *form = ListForm::V27;
        }
        s.record_read(&dev("iem-mixer", 6), Ok(r), t0, t0, 10);
        assert_eq!(s.flow_form("IEM-mixer"), ListForm::V27);
        assert_eq!(s.flow_form("nobody"), ListForm::V289);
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
        assert_eq!(moved(None, &b), Vec::<String>::new());
        assert_eq!(moved(Some(&b), &b), Vec::<String>::new());
        assert_eq!(moved(Some(&a), &b), vec!["iem-mixer".to_owned()]);
    }
}

/// dstack 1.9.0 (#476): a transmitter names the receiver its sound does not
/// reach, `dstack_unheard=<address>:<port>`.
fn told(flows: &[TxFlow], channel: &str, kind: Kind, told: &str) -> Verdict {
    let listed = Flows {
        slots: 32,
        flows: flows.to_vec(),
        unread: 0,
    };
    let ch = tx_channels();
    let tx = Tx {
        device: "iem-mixer",
        channels: &ch,
        flows: Some(&listed),
        unheard: told.parse().ok(),
        read_failed: false,
    };
    check("tascam", &[RX_IP], &src(channel), kind, Some(tx)).1
}

#[test]
fn a_flow_its_transmitter_says_is_not_heard_gets_nothing() {
    let one = [flow(1, &[6, 0], "10.0.0.5:14597", false)];
    let silent = Verdict::Silent("slot 1 unicast 6,- -> 10.0.0.5:14597".into());
    assert_eq!(told(&one, "ch 6", Kind::Unicast, "10.0.0.5:14597"), silent);
    // The port it was first told of: the card names a new one each time,
    // and there is no other flow it could mean.
    assert_eq!(told(&one, "ch 6", Kind::Unicast, "10.0.0.5:14593"), silent);
    // Another receiver's.
    assert!(!told(&one, "ch 6", Kind::Unicast, "10.0.0.9:14597").bad());
    // Of two flows to it only the one at that port; neither when the port
    // is of none: a sound that is well is never called silent.
    let two = [
        flow(1, &[6, 0], "10.0.0.5:14597", false),
        flow(2, &[7, 0], "10.0.0.5:14599", false),
    ];
    assert_eq!(told(&two, "ch 6", Kind::Unicast, "10.0.0.5:14597"), silent);
    assert!(!told(&two, "ch 7", Kind::Unicast, "10.0.0.5:14597").bad());
    assert!(!told(&two, "ch 6", Kind::Unicast, "10.0.0.5:14501").bad());
    // A multicast flow asks nobody whether it is heard.
    let group = [flow(1, &[6], "239.255.0.1:4321", true)];
    assert!(!told(&group, "ch 6", Kind::Multicast, "10.0.0.5:14597").bad());
}

#[test]
fn a_receiver_that_looks_for_a_channel_it_is_sent_gets_nothing() {
    let ch = tx_channels();
    let of = |channel: &str, unheard: Option<&str>| {
        let tx = Tx {
            device: "iem-mixer",
            channels: &ch,
            flows: None,
            unheard: unheard.map(|a| a.parse().unwrap()),
            read_failed: false,
        };
        unresolved(&[RX_IP], &src(channel), Some(tx))
    };
    assert_eq!(
        of("ch 6", Some("10.0.0.5:14401")),
        Some((Some(6), Verdict::Silent("unicast -> 10.0.0.5:14401".into())))
    );
    // Its transmitter says nothing of it, or has no such channel: that it
    // finds none is the receiver's own word.
    assert_eq!(of("ch 6", None), None);
    assert_eq!(of("ch 6", Some("10.0.0.9:14401")), None);
    assert_eq!(of("gone", Some("10.0.0.5:14401")), None);
    assert_eq!(unresolved(&[RX_IP], &src("ch 6"), None), None);
}
