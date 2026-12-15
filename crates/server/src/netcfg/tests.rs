use super::*;
use std::collections::VecDeque;

const MAC: [u8; 6] = [0x00, 0x1d, 0xc1, 0x08, 0x02, 0x14];

fn ip(s: &str) -> Ipv4Addr {
    s.parse().unwrap()
}

/// An interface as a device's network info gives it: running DHCP or the
/// static address (`flags` bit 1), with what is configured.
fn port(
    mac: [u8; 6],
    at: &str,
    mask: &str,
    fixed: bool,
    configured: Option<Addressing>,
) -> NetInterface {
    NetInterface {
        link_mbit: 1000,
        flags: if fixed { 3 } else { 1 },
        mac,
        ip: ip(at),
        netmask: ip(mask),
        gateway: ip("10.77.7.1"),
        dns: ip("10.77.7.1"),
        configured,
    }
}

fn fixed(at: &str) -> Addressing {
    Addressing::Static {
        ip: ip(at),
        netmask: ip("255.255.255.0"),
        gateway: ip("10.77.7.1"),
        dns: ip("10.77.7.1"),
    }
}

/// A stand-in for the device: its reads in turn, what a set (of an
/// addressing, of the port mode) and a reboot answer, and what was asked.
pub(super) struct Stand {
    pub reads: VecDeque<Result<Net, String>>,
    pub set: Result<NetInterface, String>,
    pub set_mode: Result<PortModes, String>,
    pub reboot: Result<(), String>,
    pub sets: Vec<([u8; 6], NetPort, Addressing)>,
    pub mode_sets: Vec<([u8; 6], PortMode)>,
    pub reboots: Vec<[u8; 6]>,
}

impl Stand {
    /// Reads of interfaces with no port mode.
    fn new(reads: Vec<Result<Vec<NetInterface>, String>>) -> Stand {
        Stand::of(reads.into_iter().map(|r| r.map(Net::plain)).collect())
    }

    pub(super) fn of(reads: Vec<Result<Net, String>>) -> Stand {
        Stand {
            reads: reads.into(),
            set: Err("no answer".into()),
            set_mode: Err("no answer".into()),
            reboot: Ok(()),
            sets: Vec::new(),
            mode_sets: Vec::new(),
            reboots: Vec::new(),
        }
    }
}

impl NetDevice for Stand {
    fn read(&mut self) -> Result<Net, String> {
        self.reads.pop_front().unwrap_or(Err("no reply".into()))
    }
    fn set(&mut self, mac: [u8; 6], port: NetPort, a: Addressing) -> Result<NetInterface, String> {
        self.sets.push((mac, port, a));
        self.set.clone()
    }
    fn set_mode(&mut self, mac: [u8; 6], mode: PortMode) -> Result<PortModes, String> {
        self.mode_sets.push((mac, mode));
        self.set_mode.clone()
    }
    fn reboot(&mut self, mac: [u8; 6]) -> Result<(), String> {
        self.reboots.push(mac);
        self.reboot.clone()
    }
}

#[test]
fn an_interface_reads_as_its_mode_address_and_what_the_next_reboot_takes() {
    let dhcp = port(MAC, "10.77.7.104", "255.255.255.0", false, None);
    assert_eq!(port_words(0, &dhcp), "primary DHCP 10.77.7.104/24");
    let pending = port(
        MAC,
        "10.77.7.104",
        "255.255.255.0",
        false,
        Some(fixed("10.77.7.10")),
    );
    assert_eq!(
        port_words(0, &pending),
        "primary DHCP 10.77.7.104/24 (next reboot: static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1)"
    );
    let mut second = port(
        [0, 0x1d, 0xc1, 8, 2, 0x15],
        "10.77.9.230",
        "255.255.254.0",
        true,
        None,
    );
    second.gateway = Ipv4Addr::UNSPECIFIED;
    second.dns = Ipv4Addr::UNSPECIFIED;
    assert_eq!(port_words(1, &second), "secondary static 10.77.9.230/23");
    assert_eq!(
        words(&[dhcp, second]),
        "primary DHCP 10.77.7.104/24; secondary static 10.77.9.230/23"
    );
}

#[test]
fn an_addressing_from_the_page_is_parsed_for_dstack_and_a_bad_address_is_refused() {
    assert_eq!(parse(&napi::Addressing::Dhcp), Ok(Addressing::Dhcp));
    let page = |ip: &str, gw: &str, dns: &str| napi::Addressing::Static {
        ip: ip.into(),
        netmask: "255.255.255.0".into(),
        gateway: gw.into(),
        dns: dns.into(),
    };
    assert_eq!(
        parse(&page(" 10.77.7.10 ", "10.77.7.1", " 10.77.7.1")),
        Ok(fixed("10.77.7.10"))
    );
    // Neither: both none.
    assert_eq!(
        parse(&page("10.77.7.10", "", "")),
        Ok(Addressing::Static {
            ip: ip("10.77.7.10"),
            netmask: ip("255.255.255.0"),
            gateway: Ipv4Addr::UNSPECIFIED,
            dns: Ipv4Addr::UNSPECIFIED,
        })
    );
    assert_eq!(
        parse(&page("10.77.7.300", "", "")),
        Err("the address is not an IPv4 address: \"10.77.7.300\"".into())
    );
    assert!(parse(&page("", "", "")).unwrap_err().contains("address"));
    // A gateway and a DNS server that differ (one of them none too): their
    // order in dstack's write is not proven on a device, refused.
    for (gw, dns) in [
        ("10.77.7.1", "10.77.7.2"),
        ("10.77.7.1", ""),
        ("", "10.77.7.1"),
    ] {
        let why = parse(&page("10.77.7.10", gw, dns)).unwrap_err();
        assert!(
            why.contains("differ: dstack has not proven their order"),
            "{why}"
        );
    }
    // dstack's view and back.
    assert_eq!(parse(&view(fixed("10.77.7.10"))), Ok(fixed("10.77.7.10")));
}

#[test]
fn a_set_reads_before_sends_with_the_primary_mac_and_reads_back() {
    let now = vec![
        port(MAC, "10.77.7.104", "255.255.255.0", false, None),
        port(
            [0, 0x1d, 0xc1, 8, 2, 0x15],
            "10.77.9.230",
            "255.255.254.0",
            true,
            None,
        ),
    ];
    let mut after = now.clone();
    after[0].configured = Some(fixed("10.77.7.10"));
    let mut dev = Stand::new(vec![Ok(now.clone()), Ok(after.clone())]);
    dev.set = Ok(after[0]);
    let d = set_with(&mut dev, 0, fixed("10.77.7.10"));
    assert_eq!(dev.sets, [(MAC, NetPort::Primary, fixed("10.77.7.10"))]);
    assert!(d.ok);
    assert_eq!(
        d.message,
        "set: primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1; it takes effect at the device's reboot"
    );
    assert_eq!(d.before.as_deref(), Some(words(&now).as_str()));
    assert!(
        d.after
            .unwrap()
            .contains("(next reboot: static 10.77.7.10/24")
    );
    // The static secondary to DHCP, by its own index with the primary's
    // MAC: configured, so a reboot is needed.
    let mut second = now[1];
    second.configured = Some(Addressing::Dhcp);
    let mut dev = Stand::new(vec![Ok(now.clone()), Ok(now.clone())]);
    dev.set = Ok(second);
    let d = set_with(&mut dev, 1, Addressing::Dhcp);
    assert_eq!(dev.sets[0].0, MAC);
    assert_eq!(dev.sets[0].1, NetPort::Secondary);
    assert_eq!(
        d.message,
        "set: secondary DHCP; it takes effect at the device's reboot"
    );
    // The DHCP primary to DHCP (as dstack's own device shows it: running
    // it, nothing configured): nothing for a reboot to do.
    let mut dev = Stand::new(vec![Ok(now.clone()), Ok(now.clone())]);
    dev.set = Ok(now[0]);
    let d = set_with(&mut dev, 0, Addressing::Dhcp);
    assert_eq!(d.message, "set: primary DHCP; the device runs it already");
}

#[test]
fn a_set_dstack_refuses_or_the_device_does_not_show_is_said_and_a_silent_device_gets_none() {
    let now = vec![port(MAC, "10.77.7.104", "255.255.255.0", false, None)];
    let mut dev = Stand::new(vec![Ok(now.clone()), Ok(now.clone())]);
    dev.set = Err(info_words(&InfoError::Invalid {
        ask: info_client::Ask::Network,
        why: "the asking PC is outside the new subnet: it would not reach the device after the reboot",
    }));
    let d = set_with(&mut dev, 0, fixed("10.55.0.10"));
    assert!(!d.ok);
    assert_eq!(
        d.message,
        "refused: the asking PC is outside the new subnet: it would not reach the device after the reboot: nothing sent"
    );
    assert_eq!(d.before, d.after);
    let mut dev = Stand::new(vec![Ok(now.clone()), Ok(now.clone())]);
    dev.set = Err(info_words(&InfoError::NotConfirmed {
        ask: info_client::Ask::Network,
    }));
    let d = set_with(&mut dev, 0, fixed("10.77.7.10"));
    assert!(!d.ok);
    assert_eq!(
        d.message,
        "sent, but the device does not show it (not confirmed)"
    );
    // No network info: nothing is sent.
    let mut dev = Stand::new(vec![Err("no reply".into())]);
    let d = set_with(&mut dev, 0, Addressing::Dhcp);
    assert!(dev.sets.is_empty());
    assert!(!d.ok);
    assert!(
        d.message
            .starts_with("refused: the device does not answer its network info")
    );
}

#[test]
fn a_reboot_is_sent_only_while_a_configuration_is_pending() {
    let plain = vec![port(MAC, "10.77.7.104", "255.255.255.0", false, None)];
    let mut dev = Stand::new(vec![Ok(plain)]);
    let (d, todo) = reboot_with(&mut dev);
    assert!(dev.reboots.is_empty());
    assert!(!d.ok && todo.is_empty());
    assert_eq!(
        d.message,
        "refused: nothing is configured for the next reboot: no reboot needed"
    );
    // Pending: sent with the primary MAC, what it applies said.
    let pending = vec![port(
        MAC,
        "10.77.7.104",
        "255.255.255.0",
        false,
        Some(fixed("10.77.7.10")),
    )];
    let mut dev = Stand::new(vec![Ok(pending.clone())]);
    let (d, todo) = reboot_with(&mut dev);
    assert_eq!(dev.reboots, [MAC]);
    assert!(d.ok);
    assert_eq!(
        todo,
        Todo {
            ports: vec![(0, fixed("10.77.7.10"))],
            mode: None
        }
    );
    assert_eq!(
        d.asked.as_deref(),
        Some("primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1")
    );
    // Its check refused by dstack: nothing to follow.
    let mut dev = Stand::new(vec![Ok(pending)]);
    dev.reboot = Err("refused: another device answers at the address: nothing sent".into());
    let (d, todo) = reboot_with(&mut dev);
    assert!(!d.ok && todo.is_empty());
    let mut dev = Stand::new(vec![]);
    assert!(!reboot_with(&mut dev).0.ok);
}

#[test]
fn a_reboot_is_done_only_once_the_device_went_silent() {
    // dstack v0.6.280 (dstack issue 588): `reboot` sends it once and
    // returns Ok only when the device stops answering, within its wait.
    // A Yamaha card goes down ~10 s after the request (v0.6.284, its
    // CHANGELOG: a wait of 20 s or more).
    assert!(REBOOT_WAIT >= Duration::from_secs(20), "{REBOOT_WAIT:?}");
    let pending = vec![port(
        MAC,
        "10.77.7.104",
        "255.255.255.0",
        false,
        Some(fixed("10.77.7.10")),
    )];
    let mut dev = Stand::new(vec![Ok(pending.clone())]);
    let (d, todo) = reboot_with(&mut dev);
    assert!(d.ok);
    assert_eq!(
        d.message,
        "done, the device went silent: it restarts, its audio stops until it is back"
    );
    assert_eq!(
        todo,
        Todo {
            ports: vec![(0, fixed("10.77.7.10"))],
            mode: None
        }
    );
    // Sent, but not seen going silent within the wait: not confirmed (it
    // may still restart), not sent again, and no return to follow.
    let still = reboot_words(&InfoError::NotConfirmed {
        ask: info_client::Ask::Reboot,
    });
    assert_eq!(
        still,
        "sent, but the device was not seen going silent within the 25 s wait: not confirmed (not sent again)"
    );
    let mut dev = Stand::new(vec![Ok(pending)]);
    dev.reboot = Err(still.clone());
    let (d, todo) = reboot_with(&mut dev);
    assert_eq!(dev.reboots, [MAC]);
    assert!(!d.ok && todo.is_empty());
    assert_eq!(d.message, still);
    // dstack sent nothing: its check found no answer in time, or it
    // refused (the asking interface's MAC not known).
    assert_eq!(
        reboot_words(&InfoError::Timeout {
            ask: info_client::Ask::Network
        }),
        "refused: the device did not answer in time: no reboot sent"
    );
    assert_eq!(
        reboot_words(&InfoError::Invalid {
            ask: info_client::Ask::Reboot,
            why: "the asking interface's MAC is not known",
        }),
        "refused: the asking interface's MAC is not known: no reboot sent"
    );
    // A check whose answer does not read: nothing sent. A socket error may
    // come after the send: it says so.
    assert_eq!(
        reboot_words(&InfoError::Malformed {
            ask: info_client::Ask::Network
        }),
        "refused: the device's answer does not read: no reboot sent"
    );
    assert_eq!(
        reboot_words(&InfoError::Io {
            ask: info_client::Ask::Network,
            kind: std::io::ErrorKind::ConnectionRefused,
        }),
        "socket error (connection refused): the reboot may have been sent, not confirmed"
    );
}

/// `again` for `back_with`: `n` more reads after the first.
fn reads(n: usize) -> impl FnMut() -> bool {
    let mut left = n;
    move || {
        let more = left > 0;
        left = left.saturating_sub(1);
        more
    }
}

#[test]
fn the_return_is_the_device_running_what_was_configured_at_its_new_address() {
    let todo = Todo {
        ports: vec![(0, fixed("10.77.7.10"))],
        mode: None,
    };
    let old = vec![port(
        MAC,
        "10.77.7.104",
        "255.255.255.0",
        false,
        Some(fixed("10.77.7.10")),
    )];
    let new = vec![port(
        MAC,
        "10.77.7.10",
        "255.255.255.0",
        true,
        Some(fixed("10.77.7.10")),
    )];
    let other = vec![port(
        [2, 0, 0, 0, 0, 1],
        "10.77.7.10",
        "255.255.255.0",
        true,
        None,
    )];
    let elsewhere = vec![port(MAC, "10.77.7.150", "255.255.255.0", false, None)];
    let read = |l: &Vec<NetInterface>| Net::plain(l.clone());
    assert!(is_back(&read(&new), MAC, &todo));
    assert!(!is_back(&read(&old), MAC, &todo), "not rebooted yet");
    assert!(
        !is_back(&read(&other), MAC, &todo),
        "another device at the address"
    );
    let no = || Err::<Vec<NetInterface>, String>("no reply".into());
    let run = |seen: Vec<Result<Vec<NetInterface>, String>>, more: usize| {
        let mut dev = Stand::new(seen);
        back_with(&mut dev, MAC, &read(&old), &todo, reads(more))
    };
    // Still up, down for a while, then back as configured.
    let d = run(vec![Ok(old.clone()), no(), no(), Ok(new.clone())], 10);
    assert!(d.ok);
    assert_eq!(
        d.after.as_deref(),
        Some("primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1")
    );
    // A reboot so fast no read failed: back all the same.
    assert!(run(vec![Ok(old.clone()), Ok(new.clone())], 1).ok);
    // Its time up: said by what the last read showed, never guessing
    // whether it rebooted. The same as before it (a reply lost on the way,
    // the first one lost, or a reboot that did not apply it):
    let same = "not back as configured: it runs what it ran before the reboot, the configuration still waits";
    for seen in [
        vec![Ok(old.clone()), Ok(old.clone())],
        vec![Ok(old.clone()), no(), Ok(old.clone())],
        vec![no(), Ok(old.clone())],
        vec![Ok(old.clone()), no(), no(), Ok(old.clone())],
    ] {
        let n = seen.len() - 1;
        let d = run(seen, n);
        assert!(!d.ok);
        assert_eq!(d.message, same);
        assert!(
            d.after
                .unwrap()
                .contains("(next reboot: static 10.77.7.10/24")
        );
    }
    // Something else than configured (DHCP gave it another address),
    // with or without a read that failed: said with what it runs.
    for seen in [
        vec![Ok(old.clone()), no(), Ok(elsewhere.clone())],
        vec![Ok(old.clone()), Ok(elsewhere.clone())],
    ] {
        let n = seen.len() - 1;
        let d = run(seen, n);
        assert_eq!(
            d.message,
            "back after the reboot, but not running what was configured"
        );
        assert_eq!(d.after.as_deref(), Some("primary DHCP 10.77.7.150/24"));
    }
    // No answer at its last read.
    let d = run(vec![Ok(old.clone()), no(), no()], 2);
    assert_eq!(
        d.message,
        "not back after the reboot: the device does not answer"
    );
    assert_eq!(d.after, None);
}

#[test]
fn a_failed_set_of_a_dstack_device_says_its_address_is_its_pcs() {
    // Refused by dstack (v0.6.282 on: a dstack device's board info lacks
    // the static addressing bit) or not shown after the send.
    for failed in [
        "refused: this device does not support static addressing: nothing sent",
        "sent, but the device does not show it (not confirmed)",
    ] {
        assert_eq!(
            dstack_note(failed.to_owned(), true, false),
            format!("{failed}; a dstack device's address is its PC's")
        );
        // Hardware: as it is.
        assert_eq!(dstack_note(failed.to_owned(), false, false), failed);
    }
    // A taken set: as it is.
    let set = "set: primary DHCP; the device runs it already".to_owned();
    assert_eq!(dstack_note(set.clone(), true, true), set);
}

#[test]
fn a_set_whose_check_got_no_answer_or_none_that_reads_says_nothing_was_sent() {
    // dstack returns both only before the write goes out: the board info
    // (does the device take a static address, v0.6.282) and the device
    // check come first.
    for ask in [info_client::Ask::Board, info_client::Ask::Network] {
        assert_eq!(
            info_words(&InfoError::Timeout { ask }),
            "refused: the device did not answer in time: nothing sent"
        );
        assert_eq!(
            info_words(&InfoError::Malformed { ask }),
            "refused: the device's answer does not read: nothing sent"
        );
    }
}

#[test]
fn a_device_whose_return_is_followed_takes_no_set_and_no_reboot_until_it_is_done() {
    let cfg = std::sync::Arc::new(NetCfg::default());
    let dante: dante::Shared =
        std::sync::Arc::new(std::sync::RwLock::new(dante::State::off(None, None)));
    let log = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let changes = Changes::new(log.to_path_buf());
    let req = napi::SetAddressing {
        device: "amp".into(),
        port: 0,
        addressing: napi::Addressing::Dhcp,
    };
    let held = Following::new(cfg.clone(), "AMP");
    let r = cfg.set(&dante, &changes, "u", &req);
    assert!(!r.ok);
    assert_eq!(
        r.message,
        "refused: amp is rebooting (its return is followed): nothing sent"
    );
    assert_eq!(
        cfg.reboot_refusal("amp").as_deref(),
        Some("refused: amp is rebooting (its return is followed): no reboot sent")
    );
    // The follower gone (ended, panicked or never started): both are
    // asked of the device again (here: not listed, so it does not answer).
    drop(held);
    assert_eq!(cfg.reboot_refusal("amp"), None);
    let r = cfg.set(&dante, &changes, "u", &req);
    assert!(
        r.message
            .starts_with("refused: the device does not answer its network info"),
        "{}",
        r.message
    );
    // Each is in Changes with what was asked.
    let logged = changes.list().unwrap();
    assert_eq!(logged.len(), 2);
    assert!(
        logged
            .iter()
            .all(|e| e.name_asked.as_deref() == Some("primary DHCP"))
    );
}

#[test]
fn a_port_mode_is_kept_only_where_the_board_info_offers_the_choice() {
    // dstack v0.6.297 (dstack issue 607): the board info's primary
    // capabilities (u32 at 0x14) carry 0x2000 on a device that offers the
    // choice, as Dante Controller's "Dante Redundancy" box reads it.
    let board = |caps: u32| {
        let mut b = vec![0u8; 200];
        b[0x14..0x18].copy_from_slice(&caps.to_be_bytes());
        b
    };
    let switched = PortModes {
        current: PortMode::Switched,
        configured: PortMode::Switched,
    };
    // The TEAC ML-32D (0x2000 set): kept, whatever it lists.
    assert_eq!(
        offered(Some(switched), || Ok(board(0x0000_6218))),
        Ok(Some(switched))
    );
    // Not offered: dstack's own device (0x00001218), a board with the
    // static addressing bit alone (0x4000, as the AIC128-D's; the
    // Sennheiser EW-DX EM 2 reports a mode and lacks both bits).
    for caps in [0x0000_1218, 0x0000_4000, 0] {
        assert_eq!(offered(Some(switched), || Ok(board(caps))), Ok(None));
    }
    // No mode reported: the board info is not asked.
    assert_eq!(
        offered(None, || -> Result<Vec<u8>, InfoError> {
            panic!("board info asked")
        }),
        Ok(None)
    );
    // A board info that does not answer or read: an error, said by the
    // caller (the interfaces stay).
    let late = InfoError::Timeout {
        ask: info_client::Ask::Board,
    };
    assert_eq!(offered(Some(switched), || Err(late)), Err(late));
    assert_eq!(
        offered(Some(switched), || Ok(vec![0u8; 0x14])),
        Err(InfoError::Malformed {
            ask: info_client::Ask::Board
        })
    );
}

#[test]
fn a_reboot_whose_port_mode_is_not_known_says_so_and_its_return_checks_the_addressing() {
    // An addressing waits; the board info of a device that reports a mode
    // does not read: the reboot goes (it applies what waits), its asked
    // says the mode is not known.
    let pending = Net {
        list: vec![port(
            MAC,
            "10.77.7.104",
            "255.255.255.0",
            false,
            Some(fixed("10.77.7.10")),
        )],
        modes: None,
        unread: Some("info Board: no reply within the wait".into()),
    };
    let mut dev = Stand::of(vec![Ok(pending.clone())]);
    let (d, todo) = reboot_with(&mut dev);
    assert_eq!(dev.reboots, [MAC]);
    assert!(d.ok);
    assert_eq!(
        d.asked.as_deref(),
        Some("primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1; ports not known")
    );
    // Back with a mode asked and the board info unread: "its port mode is
    // not known" only once the addressing runs, else as any other read.
    let todo = Todo {
        ports: todo.ports,
        mode: Some(PortMode::Switched),
    };
    let unread = |list| Net {
        list,
        modes: None,
        unread: Some("info Board: no reply within the wait".into()),
    };
    let running = unread(vec![port(MAC, "10.77.7.10", "255.255.255.0", true, None)]);
    let mut dev = Stand::of(vec![Ok(running)]);
    let back = back_with(&mut dev, MAC, &pending, &todo, || false);
    assert_eq!(
        back.message,
        "back after the reboot, but its port mode is not known (its board info does not read)"
    );
    let other = unread(vec![port(MAC, "10.77.7.99", "255.255.255.0", true, None)]);
    let mut dev = Stand::of(vec![Ok(other)]);
    let back = back_with(&mut dev, MAC, &pending, &todo, || false);
    assert_eq!(
        back.message,
        "back after the reboot, but not running what was configured"
    );
}
