//! The clock view's rows: each device's PTP role and sync, its master by
//! name where the master is a listed device, and what needs a look. Pure,
//! so it is tested on the host.

pub use dcontroller_api::node_label;
use dcontroller_api::{Clock, ClockNode, Clocks, Devices, DsyncNode};

/// One device's row in the clock view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub device: String,
    /// `None`: no clock status (`error` says why, when read).
    pub clock: Option<Clock>,
    pub error: Option<String>,
    /// The master's device name, else its clock id; `None` for a leader.
    pub master: Option<String>,
    /// A follower that is not synchronized.
    pub warn: bool,
}

/// The role as Dante Controller names it, and `preferred` on a device set
/// as preferred leader (#334).
pub fn role(c: &Clock) -> String {
    let port = c.ports.iter().position(|p| p == "leader");
    let role = match (c.leads(), c.grandmaster, port) {
        (true, true, _) => "Leader (grandmaster)".to_owned(),
        (true, false, _) => "Leader".to_owned(),
        (false, _, Some(p)) => format!("Follower (leads port {})", p + 1),
        (false, _, None) => "Follower".to_owned(),
    };
    if c.preferred == Some(true) {
        format!("{role} · preferred")
    } else {
        role
    }
}

/// The question before a device's preferred leader setting is set.
pub fn leader_question(device: &str, on: bool) -> String {
    let word = if on { "on" } else { "off" };
    format!(
        "Set preferred leader of {device} {word}?\nThe clock may move to another device: receivers can be silent for some seconds."
    )
}

/// The rows, in the server's order.
pub fn rows(d: &Devices) -> Vec<Row> {
    let name_of = |id: &str| {
        d.devices
            .iter()
            .find(|x| x.clock.as_ref().is_some_and(|c| c.id == id))
            .map(|x| x.name.clone())
    };
    d.devices
        .iter()
        .map(|dev| {
            let master = dev
                .clock
                .as_ref()
                .filter(|c| !c.leads())
                .map(|c| name_of(&c.master).unwrap_or_else(|| c.master.clone()));
            Row {
                device: dev.name.clone(),
                clock: dev.clock.clone(),
                error: dev.clock_error.clone(),
                master,
                warn: dev
                    .clock
                    .as_ref()
                    .is_some_and(|c| !c.leads() && c.sync != "synchronized"),
            }
        })
        .collect()
}

/// The names of the leading devices.
pub fn leaders(rows: &[Row]) -> Vec<&str> {
    rows.iter()
        .filter(|r| r.clock.as_ref().is_some_and(Clock::leads))
        .map(|r| r.device.as_str())
        .collect()
}

/// The summary line: who leads, and a warning for none or several.
pub fn summary(rows: &[Row]) -> (String, bool) {
    let l = leaders(rows);
    let followers = rows
        .iter()
        .filter(|r| r.clock.as_ref().is_some_and(|c| !c.leads()))
        .count();
    let off = rows.iter().filter(|r| r.warn).count();
    match l.as_slice() {
        [] => ("No clock leader answers".to_owned(), true),
        [one] => (
            format!(
                "Leader: {one} · {followers} following{}",
                if off > 0 {
                    format!(" · {off} not synchronized")
                } else {
                    String::new()
                }
            ),
            off > 0,
        ),
        many => (format!("Several leaders: {}", many.join(", ")), true),
    }
}

/// The frequency offset as a signed ppb figure.
pub fn ppb(v: i32) -> String {
    format!("{v:+} ppb")
}

/// A time error for reading: `0.85 µs`, `12.3 µs`, `1.20 ms`.
pub fn ns_text(ns: i64) -> String {
    let abs = ns.unsigned_abs();
    let sign = if ns < 0 { "-" } else { "" };
    if abs < 10_000 {
        format!("{sign}{:.2} µs", abs as f64 / 1e3)
    } else if abs < 1_000_000 {
        format!("{sign}{:.1} µs", abs as f64 / 1e3)
    } else {
        format!("{sign}{:.2} ms", abs as f64 / 1e6)
    }
}

/// The dsync nodes with the troubled ones on top (bad, then limping, then
/// good), each group by name.
pub fn dsync_order(c: &Clocks) -> Vec<&ClockNode> {
    let rank = |n: &ClockNode| match n.health().0 {
        "bad" => 0,
        "warn" => 1,
        _ => 2,
    };
    let mut v: Vec<&ClockNode> = c.nodes.iter().collect();
    v.sort_by_key(|n| (rank(n), n.device.to_lowercase()));
    v
}

/// The listed devices that gave no clock figures, by name.
pub fn dsync_silent(d: &Devices, c: &Clocks) -> Vec<String> {
    d.devices
        .iter()
        .filter(|dev| {
            !c.nodes
                .iter()
                .any(|n| n.device.eq_ignore_ascii_case(&dev.name))
        })
        .map(|dev| dev.name.clone())
        .collect()
}

/// The state of the devices' dsync part: `none` while no device answers.
pub fn dsync_state(c: &Clocks) -> &'static str {
    if c.nodes.is_empty() {
        "none"
    } else if dsync_summary(c).1 {
        "bad"
    } else {
        "ok"
    }
}

/// One line for the dsync part: how many are locked, who is not.
pub fn dsync_summary(c: &Clocks) -> (String, bool) {
    let bad: Vec<&str> = c
        .nodes
        .iter()
        .filter(|n| n.health().0 == "bad")
        .map(|n| n.device.as_str())
        .collect();
    let limping = c.nodes.iter().filter(|n| n.health().0 == "warn").count();
    let good = c.nodes.len() - bad.len() - limping;
    if c.nodes.is_empty() {
        return ("no device gives dsync clock figures".to_owned(), false);
    }
    let mut line = format!("dsync: {good} of {} locked", c.nodes.len());
    if limping > 0 {
        line.push_str(&format!(" · {limping} with a warning"));
    }
    if !bad.is_empty() {
        line.push_str(&format!(" · no usable time: {}", bad.join(", ")));
    }
    (line, !bad.is_empty())
}

/// The dsync service nodes with the troubled ones on top, each group in
/// the config's order.
pub fn service_order(c: &Clocks) -> Vec<&dcontroller_api::DsyncNode> {
    let rank = |n: &dcontroller_api::DsyncNode| match service_now(n).0 {
        "bad" => 0,
        "warn" => 1,
        "none" => 3,
        _ => 2,
    };
    let mut v: Vec<&dcontroller_api::DsyncNode> = c.services.iter().collect();
    v.sort_by_key(|n| rank(n));
    v
}

/// A PC's dsync node by the name the owner knows (#345): the Dante device
/// at its address when it is the only one there, else the node as the
/// box's config names it.
pub fn pc_name(d: &Devices, node: &str) -> String {
    let host = node.rsplit_once(':').map_or(node, |(h, _)| h);
    let mut there = d.devices.iter().filter(|x| {
        x.address
            .rsplit_once(':')
            .map_or(x.address.as_str(), |(h, _)| h)
            == host
    });
    match (there.next(), there.next()) {
        (Some(x), None) => x.name.clone(),
        _ => node_label(node).to_owned(),
    }
}

/// What is wrong with the rig's clock (#345), for the Map's strip: no Dante
/// clock leader or several, devices that do not follow it, PCs whose dsync
/// is not locked, does not run or does not answer for a minute (a device's own dsync
/// clock is its box's word), each as `pc` names it. A clock on its backup
/// (NTP only, a fallback) still gives time: the Clock page says it, the
/// Map does not. `None`: nothing.
pub fn trouble(
    rows: &[Row],
    dsync: Option<&Clocks>,
    pc: &dyn Fn(&str) -> String,
) -> Option<(String, &'static str)> {
    let dante = match leaders(rows).as_slice() {
        // No device tells its clock: nothing to judge.
        [] if rows.iter().all(|r| r.clock.is_none()) => None,
        [] => Some("no Dante clock leader answers".to_owned()),
        [_] => {
            let off: Vec<&str> = rows
                .iter()
                .filter(|r| r.warn)
                .map(|r| r.device.as_str())
                .collect();
            (!off.is_empty()).then(|| format!("not synchronized: {}", off.join(", ")))
        }
        many => Some(format!("several Dante clock leaders: {}", many.join(", "))),
    };
    // Each PC once; one that is off is no trouble (its boxes say so).
    let pcs = |what: &str, which: &dyn Fn(&DsyncNode) -> bool| {
        let mut names: Vec<String> = Vec::new();
        for n in dsync.into_iter().flat_map(|c| &c.services) {
            let name = pc(&n.node);
            if service_now(n).0 == "bad" && which(n) && !names.contains(&name) {
                names.push(name);
            }
        }
        (!names.is_empty()).then(|| format!("{what}: {}", names.join(", ")))
    };
    // One on a newer status is not read at all: its lock is not known.
    let newer = |n: &DsyncNode| n.schema.is_some_and(|s| s > dcontroller_api::DSYNC_SCHEMA);
    let pcs: Vec<String> = [
        pcs("dsync not locked", &|n| n.error.is_none() && !newer(n)),
        pcs("dsync newer than dcontroller reads", &|n| {
            n.error.is_none() && newer(n)
        }),
        pcs("dsync not running", &DsyncNode::stopped),
        pcs("dsync not answering", &|n| {
            n.error.is_some() && !n.stopped()
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    let class = if pcs.is_empty() { "warn" } else { "bad" };
    let words: Vec<String> = dante.into_iter().chain(pcs).collect();
    (!words.is_empty()).then(|| (words.join(" · "), class))
}

/// A PC's dsync service as it counts now, on the Clock page as in the tile
/// (#345): only a trouble that lasts, and none (`none`) of a PC that is off.
pub fn service_now(n: &DsyncNode) -> (&'static str, String) {
    if n.gone() {
        ("none", "PC off".to_owned())
    } else {
        n.lasting()
    }
}

/// One line for the service nodes: how many are locked, who is not.
pub fn service_summary(c: &Clocks) -> (String, bool) {
    let is = |word: &'static str| c.services.iter().filter(move |n| service_now(n).0 == word);
    let bad: Vec<&str> = is("bad").map(|n| n.node.as_str()).collect();
    let good = is("ok").count();
    // A travelling node that is away, and one whose PC is off, are not
    // expected: they are not counted.
    let off = c.services.iter().filter(|n| n.gone()).count();
    let away = is("none").count() - off;
    let of = c.services.len() - away - off;
    let mut line = format!(
        "{good} of {of} service node{} locked",
        if of == 1 { "" } else { "s" }
    );
    if !bad.is_empty() {
        line.push_str(&format!(" · in trouble: {}", bad.join(", ")));
    }
    if off > 0 {
        line.push_str(&format!(
            " · {off} PC{} off",
            if off == 1 { "" } else { "s" }
        ));
    }
    if away > 0 {
        line.push_str(&format!(
            " · {away} travelling node{} away",
            if away == 1 { "" } else { "s" }
        ));
    }
    (line, !bad.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::Device;

    fn label(node: &str) -> String {
        node_label(node).to_owned()
    }

    #[test]
    fn a_pc_is_named_by_the_one_device_at_its_address() {
        let at = |name: &str, address: &str| Device {
            name: name.into(),
            address: address.into(),
            ..Device::default()
        };
        let d = Devices {
            devices: vec![
                at("keys", "10.0.0.9:4440"),
                at("player", "10.0.0.5:4440"),
                at("listen", "10.0.0.5:4441"),
            ],
            ..Devices::default()
        };
        assert_eq!(pc_name(&d, "10.0.0.9:8898"), "keys");
        // Two devices on one PC: neither is its name.
        assert_eq!(pc_name(&d, "10.0.0.5:8898"), "10.0.0.5");
        assert_eq!(pc_name(&d, "mixer.lan:8898"), "mixer.lan");
    }

    #[test]
    fn service_nodes_read_troubles_first_in_the_configs_order() {
        use dcontroller_api::DsyncNode;
        let node = |name: &str, locked: bool| DsyncNode {
            node: name.into(),
            ptp_phase_locked: Some(locked),
            ptp_phase_error_us: Some(2.0),
            mode: Some("LOCK".into()),
            ..DsyncNode::default()
        };
        let c = Clocks {
            services: vec![
                node("b:8898", true),
                node("a:8898", true),
                node("lost:8898", false),
            ],
            ..Clocks::default()
        };
        let order: Vec<&str> = service_order(&c).iter().map(|n| n.node.as_str()).collect();
        assert_eq!(order, ["lost:8898", "b:8898", "a:8898"]);
        assert_eq!(
            service_summary(&c),
            (
                "2 of 3 service nodes locked · in trouble: lost:8898".to_owned(),
                true
            )
        );
        assert_eq!(
            trouble(&[], Some(&c), &label),
            Some(("dsync not locked: lost".to_owned(), "bad"))
        );
        assert_eq!(trouble(&[], Some(&Clocks::default()), &label), None);
        // The page names a node without dsync's own port; another port stays.
        assert_eq!(node_label("mixer.lan:8898"), "mixer.lan");
        assert_eq!(node_label("127.0.0.1:18898"), "127.0.0.1:18898");
        // No device answers: nothing to say, not a fault.
        assert_eq!(dsync_state(&Clocks::default()), "none");
        // A travelling node that is away is neither counted nor a fault,
        // and reads last.
        let mut c = c;
        c.services.remove(2);
        c.services.insert(
            0,
            DsyncNode {
                node: "laptop:8898".into(),
                error: Some("timed out".into()),
                may_be_off: true,
                ..DsyncNode::default()
            },
        );
        assert_eq!(
            service_summary(&c),
            (
                "2 of 2 service nodes locked · 1 travelling node away".to_owned(),
                false
            )
        );
        assert_eq!(
            service_order(&c).last().map(|n| n.node.as_str()),
            Some("laptop:8898")
        );
        assert_eq!(trouble(&[], Some(&c), &label), None);
    }

    #[test]
    fn a_pc_that_runs_without_dsync_is_named_so_one_that_may_be_off_too() {
        // cam5, 25.12.2026: its dsync stopped, the strip and the page said
        // a travelling node was away (#259).
        let c = Clocks {
            services: vec![DsyncNode {
                node: "cam5.lan:8898".into(),
                may_be_off: true,
                error: Some("Connect error: Connection refused (os error 111)".into()),
                unwell_ms: Some(dcontroller_api::HELD_MS),
                ..DsyncNode::default()
            }],
            ..Clocks::default()
        };
        assert_eq!(
            trouble(&[], Some(&c), &label),
            Some(("dsync not running: cam5.lan".to_owned(), "bad"))
        );
        assert_eq!(
            service_summary(&c),
            (
                "0 of 1 service node locked · in trouble: cam5.lan:8898".to_owned(),
                true
            )
        );
    }

    #[test]
    fn the_clock_page_and_the_tile_judge_a_pc_alike() {
        use dcontroller_api::{DSYNC_SCHEMA, DsyncNode};
        let at = |n: DsyncNode| {
            let c = Clocks {
                services: vec![
                    DsyncNode {
                        node: "ok.lan:8898".into(),
                        mode: Some("LOCK".into()),
                        ptp_phase_locked: Some(true),
                        ..DsyncNode::default()
                    },
                    DsyncNode {
                        node: "foh.lan:8898".into(),
                        ..n
                    },
                ],
                ..Clocks::default()
            };
            (service_summary(&c), trouble(&[], Some(&c), &label))
        };
        let off = |ms: Option<u64>, e: &str| DsyncNode {
            error: Some(e.into()),
            unwell_ms: ms,
            ..DsyncNode::default()
        };
        let no_host = "Connect error: No route to host (os error 113)";
        // Its PC is off: counted, no fault on the page nor on the tile.
        assert_eq!(
            at(off(Some(60_000), no_host)),
            (
                ("1 of 1 service node locked · 1 PC off".to_owned(), false),
                None
            )
        );
        // For a moment: neither.
        let ((words, bad), tile) = at(off(Some(10_000), "timed out"));
        assert!(!bad && tile.is_none(), "{words}");
        // It lasts: both.
        assert_eq!(
            at(off(Some(60_000), "timed out")),
            (
                (
                    "1 of 2 service nodes locked · in trouble: foh.lan:8898".to_owned(),
                    true
                ),
                Some(("dsync not answering: foh.lan".to_owned(), "bad"))
            )
        );
        // A newer dsync: its lock is not known, dcontroller is behind.
        let newer = DsyncNode {
            schema: Some(DSYNC_SCHEMA + 1),
            ..DsyncNode::default()
        };
        assert_eq!(
            at(newer).1,
            Some((
                "dsync newer than dcontroller reads: foh.lan".to_owned(),
                "bad"
            ))
        );
    }

    #[test]
    fn the_rigs_clock_tile_names_only_a_pc_whose_trouble_lasts() {
        use dcontroller_api::{DsyncNode, HELD_MS};
        let c = |ms: u64| Clocks {
            nodes: vec![ClockNode {
                device: "dsg".into(),
                source: "none".into(),
                ready: true,
                ill_ms: Some(ms),
                ..ClockNode::default()
            }],
            services: vec![DsyncNode {
                node: "foh.lan:8898".into(),
                ptp_phase_locked: Some(false),
                unwell_ms: Some(ms),
                ..DsyncNode::default()
            }],
            ..Clocks::default()
        };
        assert_eq!(trouble(&[], Some(&c(50_000)), &label), None);
        // Two services on one PC: that PC, once.
        let mut two = c(HELD_MS);
        two.services.push(DsyncNode {
            node: "foh.lan:18899".into(),
            ..two.services[0].clone()
        });
        let foh = |_: &str| "foh".to_owned();
        assert_eq!(
            trouble(&[], Some(&two), &foh),
            Some(("dsync not locked: foh".to_owned(), "bad"))
        );
        // One that does not answer is not "not locked"; one whose PC is off
        // is no trouble (24.12.2026: the besiedka's PC, off, stood here red).
        let silent = |e: &str| {
            let mut c = c(HELD_MS);
            c.services[0] = DsyncNode {
                node: "foh.lan:8898".into(),
                error: Some(e.into()),
                unwell_ms: Some(HELD_MS),
                ..DsyncNode::default()
            };
            trouble(&[], Some(&c), &foh)
        };
        assert_eq!(
            silent("connection refused"),
            Some(("dsync not answering: foh".to_owned(), "bad"))
        );
        let off = "Connection Failed: Connect error: No route to host (os error 113)";
        assert_eq!(silent(off), None);
        // A device's own clock (`dsg`) is its box's word.
        assert_eq!(
            trouble(&[], Some(&c(HELD_MS)), &label),
            Some(("dsync not locked: foh.lan".to_owned(), "bad"))
        );
    }

    #[test]
    fn dsync_nodes_read_troubles_first_and_name_the_silent_devices() {
        use dcontroller_api::Follower;
        let node = |name: &str, locked: bool, holdover: bool| ClockNode {
            device: name.into(),
            ready: true,
            source: "follower".into(),
            follower: Some(Follower {
                locked,
                settled: locked,
                holdover,
                ..Follower::default()
            }),
            ..ClockNode::default()
        };
        let c = Clocks {
            now: 0,
            nodes: vec![
                node("b-good", true, false),
                node("a-good", true, false),
                node("limp", true, true),
                node("lost", false, false),
            ],
            services: Vec::new(),
        };
        let order: Vec<&str> = dsync_order(&c).iter().map(|n| n.device.as_str()).collect();
        assert_eq!(order, ["lost", "limp", "a-good", "b-good"]);
        assert_eq!(
            dsync_summary(&c),
            (
                "dsync: 2 of 4 locked · 1 with a warning · no usable time: lost".to_owned(),
                true
            )
        );
        assert!(!dsync_summary(&Clocks::default()).1);
        let d = Devices {
            devices: vec![
                Device {
                    name: "LOST".into(),
                    ..Device::default()
                },
                Device {
                    name: "amp".into(),
                    ..Device::default()
                },
            ],
            ..Devices::default()
        };
        assert_eq!(dsync_silent(&d, &c), ["amp"]);
        assert_eq!(ns_text(850), "0.85 µs");
        assert_eq!(ns_text(-12_300), "-12.3 µs");
        assert_eq!(ns_text(1_200_000), "1.20 ms");
    }

    fn clock(id: &str, master: &str, leader: bool, sync: &str) -> Clock {
        Clock {
            leader,
            grandmaster: leader,
            state: "disciplined".into(),
            sync: sync.into(),
            id: id.into(),
            master: master.into(),
            grandmaster_id: master.into(),
            ports: vec![if leader { "leader" } else { "follower" }.into()],
            ..Clock::default()
        }
    }

    fn dev(name: &str, clock: Option<Clock>, error: Option<&str>) -> Device {
        Device {
            name: name.into(),
            clock,
            clock_error: error.map(str::to_owned),
            ..Device::default()
        }
    }

    fn site() -> Devices {
        Devices {
            devices: vec![
                dev("card", Some(clock("aa", "aa", true, "none")), None),
                dev("desk", Some(clock("bb", "aa", false, "synchronized")), None),
                dev("mic", Some(clock("cc", "zz", false, "servo 5")), None),
                dev("soft", None, Some("no reply")),
            ],
            ..Devices::default()
        }
    }

    #[test]
    fn rows_name_the_master_and_flag_an_unsynchronized_follower() {
        let r = rows(&site());
        assert_eq!(r[0].master, None);
        assert!(!r[0].warn);
        assert_eq!(r[1].master.as_deref(), Some("card"));
        assert!(!r[1].warn);
        // A master that is no listed device shows its clock id.
        assert_eq!(r[2].master.as_deref(), Some("zz"));
        assert!(r[2].warn);
        assert_eq!(r[3].clock, None);
        assert_eq!(r[3].error.as_deref(), Some("no reply"));
        assert!(!r[3].warn);
        assert_eq!(role(r[0].clock.as_ref().unwrap()), "Leader (grandmaster)");
        assert_eq!(role(r[1].clock.as_ref().unwrap()), "Follower");
        let mut c = clock("x", "y", true, "none");
        c.preferred = Some(false);
        assert_eq!(role(&c), "Leader (grandmaster)");
        c.preferred = Some(true);
        assert_eq!(role(&c), "Leader (grandmaster) · preferred");
        c.preferred = None;
        c.grandmaster = false;
        assert_eq!(role(&c), "Leader");
    }

    /// #334: the FOH card follows on the Dante network and leads the
    /// cameras' network on its second port.
    #[test]
    fn a_boundary_clock_is_a_follower_never_a_second_leader() {
        let mut card = clock("fo", "st", true, "synchronized");
        card.grandmaster = false;
        card.ports = vec!["follower".into(), "leader".into()];
        assert_eq!(role(&card), "Follower (leads port 2)");
        let d = Devices {
            devices: vec![
                dev("stage", Some(clock("st", "st", true, "none")), None),
                dev("foh", Some(card.clone()), None),
            ],
            ..Devices::default()
        };
        let r = rows(&d);
        assert_eq!(r[1].master.as_deref(), Some("stage"));
        assert_eq!(
            summary(&r),
            ("Leader: stage · 1 following".to_owned(), false)
        );
        // Out of sync it is a trouble as any follower.
        card.sync = "none".into();
        let d = Devices {
            devices: vec![dev("foh", Some(card), None)],
            ..Devices::default()
        };
        assert!(rows(&d)[0].warn);
    }

    #[test]
    fn summary_names_the_leader_and_warns_on_none_several_or_drift() {
        let r = rows(&site());
        assert_eq!(
            summary(&r),
            (
                "Leader: card · 2 following · 1 not synchronized".to_owned(),
                true
            )
        );
        assert_eq!(
            summary(&r[..2]),
            ("Leader: card · 1 following".to_owned(), false)
        );
        assert_eq!(
            summary(&r[1..]),
            ("No clock leader answers".to_owned(), true)
        );
        let mut two = r.clone();
        let second = two[1].clock.as_mut().unwrap();
        (second.leader, second.ports) = (true, vec!["leader".into()]);
        assert_eq!(
            summary(&two),
            ("Several leaders: card, desk".to_owned(), true)
        );
        assert_eq!(ppb(-1200), "-1200 ppb");
        assert_eq!(ppb(35), "+35 ppb");
    }
}
