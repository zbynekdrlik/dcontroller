use std::net::Ipv4Addr;

use dstack::info::client::{Ask, InfoError, NetInterface, PortMode, PortModes};

use super::super::tests::Stand;
use super::super::{Net, NetCfg, Todo, back_with, info_words, is_back, reboot_with};
use super::*;

const MAC: [u8; 6] = [0x00, 0x1d, 0xc1, 0x1a, 0x44, 0x30];

/// An interface as the TEAC ML-32D's network info gives it (dcontroller
/// #268): the primary on DHCP, the secondary with no link.
fn iface(mac: [u8; 6], ip: [u8; 4], mbit: u16) -> NetInterface {
    NetInterface {
        link_mbit: mbit,
        flags: 1,
        mac,
        ip: Ipv4Addr::from(ip),
        netmask: Ipv4Addr::new(255, 255, 255, 0),
        gateway: Ipv4Addr::new(10, 77, 7, 1),
        dns: Ipv4Addr::new(10, 77, 7, 1),
        configured: None,
    }
}

fn rack() -> Vec<NetInterface> {
    vec![
        iface(MAC, [10, 77, 7, 106], 1000),
        iface([0x00, 0x1d, 0xc1, 0x1a, 0x44, 0x31], [172, 31, 17, 18], 0),
    ]
}

fn modes(current: PortMode, configured: PortMode) -> PortModes {
    PortModes {
        current,
        configured,
    }
}

/// The rack read with its port mode.
fn read(current: PortMode, configured: PortMode) -> Net {
    Net {
        list: rack(),
        modes: Some(modes(current, configured)),
        unread: None,
    }
}

use PortMode::{Redundant, Switched};

#[test]
fn a_set_reads_first_sends_with_the_primary_mac_and_reads_back() {
    let mut dev = Stand::of(vec![
        Ok(read(Redundant, Redundant)),
        Ok(read(Redundant, Switched)),
    ]);
    dev.set_mode = Ok(modes(Redundant, Switched));
    let d = set_with(&mut dev, Switched);
    assert_eq!(dev.mode_sets, [(MAC, Switched)]);
    assert!(d.ok);
    assert_eq!(
        d.message,
        "set: ports switched; it takes effect at the device's reboot"
    );
    assert_eq!(d.asked.as_deref(), Some("ports switched"));
    assert_eq!(
        d.before.as_deref(),
        Some("primary DHCP 10.77.7.106/24; secondary DHCP 172.31.17.18/24; ports redundant")
    );
    assert!(
        d.after
            .as_deref()
            .unwrap()
            .ends_with("; ports redundant (next reboot: switched)"),
        "{:?}",
        d.after
    );
    // The answer: the modes read back.
    assert_eq!(
        api_reply(d).value,
        Some(napi::PortModes::new(
            napi::PortMode::Redundant,
            napi::PortMode::Switched
        ))
    );
    // Back to what runs while it waits: dstack writes, nothing waits.
    let mut dev = Stand::of(vec![
        Ok(read(Redundant, Switched)),
        Ok(read(Redundant, Redundant)),
    ]);
    dev.set_mode = Ok(modes(Redundant, Redundant));
    let d = set_with(&mut dev, Redundant);
    assert_eq!(dev.mode_sets, [(MAC, Redundant)]);
    assert_eq!(
        d.message,
        "set: ports redundant; the device runs it already"
    );
}

#[test]
fn a_device_configured_as_asked_gets_no_write() {
    for now in [read(Switched, Switched), read(Redundant, Switched)] {
        let mut dev = Stand::of(vec![Ok(now.clone())]);
        let d = set_with(&mut dev, Switched);
        assert!(dev.mode_sets.is_empty(), "no write");
        assert!(d.ok);
        assert_eq!(
            d.message,
            "ports switched: configured so already, nothing sent"
        );
        assert_eq!(d.before, d.after);
        assert_eq!(d.read, Some(now));
    }
}

#[test]
fn a_set_the_device_cannot_take_is_refused_with_nothing_sent() {
    let refused = |reads: Vec<Result<Net, String>>| {
        let mut dev = Stand::of(reads);
        let d = set_with(&mut dev, Switched);
        assert!(dev.mode_sets.is_empty(), "nothing sent: {}", d.message);
        assert!(!d.ok);
        assert_eq!(d.asked.as_deref(), Some("ports switched"));
        d.message
    };
    assert_eq!(
        refused(vec![Err("no reply".into())]),
        "refused: the device does not answer its network info (no reply): nothing sent"
    );
    // No choice offered (its board info), or a mode word dstack does not
    // read (a bit not known, no descriptor).
    assert_eq!(
        refused(vec![Ok(Net::plain(rack()))]),
        "refused: the device offers no port mode that reads: nothing sent"
    );
    // Its board info not read: not known, never "offers none".
    assert_eq!(
        refused(vec![Ok(unread())]),
        "refused: the device's board info does not read (info Board: no reply within the wait), so its port mode is not known: nothing sent"
    );
    assert_eq!(
        refused(vec![Ok(Net::plain(Vec::new()))]),
        "refused: the device lists no interface: nothing sent"
    );
}

/// The rack switched, as it reads live since 15.12.2026 20:55 CET (#268):
/// the secondary is a port of the primary's network, so the network info
/// lists the primary alone.
fn switched_rack(configured: PortMode) -> Net {
    Net {
        list: rack()[..1].to_vec(),
        modes: Some(modes(Switched, configured)),
        unread: None,
    }
}

/// The rack read with its board info not answering.
fn unread() -> Net {
    Net {
        list: rack(),
        modes: None,
        unread: Some("info Board: no reply within the wait".into()),
    }
}

#[test]
fn a_board_info_not_read_leaves_the_port_mode_not_known() {
    assert_eq!(
        net_words(&unread()),
        "primary DHCP 10.77.7.106/24; secondary DHCP 172.31.17.18/24; ports not known (board info: info Board: no reply within the wait)"
    );
    assert_eq!(
        api_reply(Done::refused(String::new(), Some(unread()))).value,
        None
    );
    // No reboot: whether a mode waits is not known.
    let mut dev = Stand::of(vec![Ok(unread())]);
    let (d, todo) = reboot_with(&mut dev);
    assert!(dev.reboots.is_empty());
    assert!(!d.ok && todo.is_empty());
    assert_eq!(
        d.message,
        "refused: the device's board info does not read (info Board: no reply within the wait), so whether a port mode waits is not known: no reboot sent"
    );
    // Back from a reboot for a mode, its board info not read: said so,
    // never "not running what was configured".
    let pending = read(Redundant, Switched);
    let todo = Todo {
        ports: Vec::new(),
        mode: Some(Switched),
    };
    assert!(!is_back(&unread(), MAC, &todo));
    let mut dev = Stand::of(vec![Ok(unread())]);
    let back = back_with(&mut dev, MAC, &pending, &todo, || false);
    assert!(!back.ok);
    assert_eq!(
        back.message,
        "back after the reboot, but its port mode is not known (its board info does not read)"
    );
}

#[test]
fn a_switched_device_listing_one_interface_keeps_its_port_mode_and_can_go_back() {
    // Its read says the mode, and the answer carries it (the Map's panel).
    let now = switched_rack(Switched);
    assert_eq!(
        net_words(&now),
        "primary DHCP 10.77.7.106/24; ports switched"
    );
    let shown = |read: Net| {
        api_reply(Done {
            ok: true,
            message: String::new(),
            before: None,
            asked: None,
            after: None,
            read: Some(read),
        })
        .value
    };
    assert_eq!(
        shown(now.clone()),
        Some(napi::PortModes::new(
            napi::PortMode::Switched,
            napi::PortMode::Switched
        ))
    );
    // Set back to redundant: sent with the primary MAC, read back.
    let mut dev = Stand::of(vec![Ok(now), Ok(switched_rack(Redundant))]);
    dev.set_mode = Ok(modes(Switched, Redundant));
    let d = set_with(&mut dev, Redundant);
    assert_eq!(dev.mode_sets, [(MAC, Redundant)], "{}", d.message);
    assert!(d.ok);
    assert_eq!(
        d.message,
        "set: ports redundant; it takes effect at the device's reboot"
    );
    assert_eq!(
        d.after.as_deref(),
        Some("primary DHCP 10.77.7.106/24; ports switched (next reboot: redundant)")
    );
    // The reboot applies it; back, the device lists both interfaces again.
    let pending = switched_rack(Redundant);
    let mut dev = Stand::of(vec![Ok(pending.clone())]);
    let (d, todo) = reboot_with(&mut dev);
    assert_eq!(dev.reboots, [MAC]);
    assert!(d.ok, "{}", d.message);
    assert_eq!(todo.mode, Some(Redundant));
    assert_eq!(d.asked.as_deref(), Some("ports redundant"));
    assert!(!is_back(&pending, MAC, &todo), "not rebooted yet");
    assert!(is_back(&read(Redundant, Redundant), MAC, &todo));
}

#[test]
fn dstacks_refusal_or_a_write_not_shown_is_said() {
    // dstack refuses unsent (its own read found another device at the
    // address), or sent it and the configured bit did not follow.
    let cases = [
        (
            InfoError::Invalid {
                ask: Ask::SetPortMode(Switched),
                why: "another device answers at the address (its primary MAC is not the one given)",
            },
            "refused: another device answers at the address (its primary MAC is not the one given): nothing sent",
        ),
        (
            InfoError::NotConfirmed {
                ask: Ask::SetPortMode(Switched),
            },
            "sent, but the device does not show it (not confirmed)",
        ),
    ];
    for (e, said) in cases {
        let mut dev = Stand::of(vec![
            Ok(read(Redundant, Redundant)),
            Ok(read(Redundant, Redundant)),
        ]);
        dev.set_mode = Err(info_words(&e));
        let d = set_with(&mut dev, Switched);
        assert_eq!(dev.mode_sets, [(MAC, Switched)]);
        assert!(!d.ok);
        assert_eq!(d.message, said);
        assert_eq!(d.before, d.after);
    }
}

#[test]
fn the_reboot_applies_a_pending_port_mode_and_its_return_waits_for_it() {
    let pending = read(Redundant, Switched);
    let mut dev = Stand::of(vec![Ok(pending.clone())]);
    let (d, todo) = reboot_with(&mut dev);
    assert_eq!(dev.reboots, [MAC]);
    assert!(d.ok);
    assert_eq!(
        todo,
        Todo {
            ports: Vec::new(),
            mode: Some(Switched)
        }
    );
    assert_eq!(d.asked.as_deref(), Some("ports switched"));
    // Nothing waits: no reboot.
    let mut dev = Stand::of(vec![Ok(read(Switched, Switched))]);
    let (d, idle) = reboot_with(&mut dev);
    assert!(dev.reboots.is_empty());
    assert!(!d.ok && idle.is_empty());
    // Its return: the mode asked runs, nothing waits.
    assert!(is_back(&read(Switched, Switched), MAC, &todo));
    assert!(
        !is_back(&pending, MAC, &todo),
        "not rebooted yet: it runs redundant"
    );
    assert!(!is_back(&Net::plain(rack()), MAC, &todo), "no mode read");
    assert!(
        !is_back(&read(Switched, Redundant), MAC, &todo),
        "switched, but redundant waits again"
    );
    // Back running another mode than asked (taken back before the
    // reboot): said so, never as the configuration still waiting.
    let mut dev = Stand::of(vec![Ok(read(Redundant, Redundant))]);
    let back = back_with(&mut dev, MAC, &pending, &todo, || false);
    assert!(!back.ok);
    assert_eq!(
        back.message,
        "back after the reboot, but not running what was configured"
    );
    let mut dev = Stand::of(vec![
        Ok(pending.clone()),
        Err("no reply".into()),
        Ok(read(Switched, Switched)),
    ]);
    let back = back_with(&mut dev, MAC, &pending, &todo, || true);
    assert!(back.ok);
    assert!(
        back.after.as_deref().unwrap().ends_with("; ports switched"),
        "{:?}",
        back.after
    );
    // Still the same after its time: the configuration still waits.
    let mut dev = Stand::of(vec![Ok(pending.clone()), Ok(pending.clone())]);
    let mut more = 1;
    let back = back_with(&mut dev, MAC, &pending, &todo, || {
        more -= 1;
        more >= 0
    });
    assert!(!back.ok);
    assert_eq!(
        back.message,
        "not back as configured: it runs what it ran before the reboot, the configuration still waits"
    );
}

#[test]
fn a_port_mode_set_of_a_device_rebooting_or_not_listed_is_refused_and_logged() {
    let cfg = std::sync::Arc::new(NetCfg::default());
    let dante: dante::Shared =
        std::sync::Arc::new(std::sync::RwLock::new(dante::State::off(None, None)));
    let log = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let changes = Changes::new(log.to_path_buf());
    let req = napi::SetPortMode {
        device: "rack".into(),
        mode: napi::PortMode::Switched,
    };
    let held = super::super::Following::new(cfg.clone(), "RACK");
    let r = cfg.set_ports(&dante, &changes, "u", &req);
    assert!(!r.ok);
    assert_eq!(
        r.message,
        "refused: rack is rebooting (its return is followed): nothing sent"
    );
    assert_eq!(r.value, None);
    drop(held);
    let r = cfg.set_ports(&dante, &changes, "u", &req);
    assert!(
        r.message
            .starts_with("refused: the device does not answer its network info"),
        "{}",
        r.message
    );
    let logged = changes.list().unwrap();
    assert_eq!(logged.len(), 2);
    for e in &logged {
        assert_eq!(
            (e.kind.as_str(), e.what.as_str(), e.rx_device.as_str()),
            ("addressing", "ports", "rack")
        );
        assert_eq!((e.user.as_str(), e.ok), ("u", false));
        assert_eq!(e.name_asked.as_deref(), Some("ports switched"));
    }
}
