//! The clock view's rows: each device's PTP role and sync, its master by
//! name where the master is a listed device, and what needs a look. Pure,
//! so it is tested on the host.

use dcontroller_api::{Clock, ClockNode, Clocks, Devices};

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

/// The role as Dante Controller names it.
pub fn role(c: &Clock) -> &'static str {
    match (c.leader, c.grandmaster) {
        (true, true) => "Leader (grandmaster)",
        (true, false) => "Leader",
        (false, _) => "Follower",
    }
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
                .filter(|c| !c.leader)
                .map(|c| name_of(&c.master).unwrap_or_else(|| c.master.clone()));
            Row {
                device: dev.name.clone(),
                clock: dev.clock.clone(),
                error: dev.clock_error.clone(),
                master,
                warn: dev
                    .clock
                    .as_ref()
                    .is_some_and(|c| !c.leader && c.sync != "synchronized"),
            }
        })
        .collect()
}

/// The names of the leading devices.
pub fn leaders(rows: &[Row]) -> Vec<&str> {
    rows.iter()
        .filter(|r| r.clock.as_ref().is_some_and(|c| c.leader))
        .map(|r| r.device.as_str())
        .collect()
}

/// The summary line: who leads, and a warning for none or several.
pub fn summary(rows: &[Row]) -> (String, bool) {
    let l = leaders(rows);
    let followers = rows
        .iter()
        .filter(|r| r.clock.as_ref().is_some_and(|c| !c.leader))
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

/// The alarm line every page shows while a dsync clock has lost its lock
/// (#124), `None` while none has: a device whose clock has no usable time
/// (its follower not locked, the PC's service it polls not locked or not
/// answering it), and a service node that answers and says it is not
/// locked, has dsync's own clock alarm on, or a phase error at dsync's
/// line. A service node that does not answer is no lost lock (it may be
/// off: the Clock page and its tile say so), so a travelling node that is
/// away never alarms (one that answers does, like any); a device whose
/// service poll has not run yet is not judged, and a node on a newer
/// schema is not misread.
pub fn lock_alarm(c: &Clocks) -> Option<String> {
    let devices = c.nodes.iter().filter_map(|n| {
        if n.source == "service" && n.service.is_none() {
            return None;
        }
        let (state, why) = n.health();
        (state == "bad").then(|| format!("{} ({why})", n.device))
    });
    let services = c.services.iter().filter_map(|n| {
        let newer = n.schema.is_some_and(|s| s > dcontroller_api::DSYNC_SCHEMA);
        let (state, why) = n.health();
        (state == "bad" && n.error.is_none() && !newer)
            .then(|| format!("{} ({why})", node_label(&n.node)))
    });
    let lost: Vec<String> = devices.chain(services).collect();
    (!lost.is_empty()).then(|| format!("dsync clock lost its lock: {}", lost.join(", ")))
}

/// A service node as the page names it: without dsync's own port.
pub fn node_label(node: &str) -> &str {
    node.strip_suffix(":8898").unwrap_or(node)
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
    let rank = |n: &dcontroller_api::DsyncNode| match n.health().0 {
        "bad" => 0,
        "warn" => 1,
        "none" => 3,
        _ => 2,
    };
    let mut v: Vec<&dcontroller_api::DsyncNode> = c.services.iter().collect();
    v.sort_by_key(|n| rank(n));
    v
}

/// The dsync clocks in a few words for the rig's clock tile: empty when
/// there is none to speak of; `true` when one has no usable time.
pub fn rig_summary(c: &Clocks) -> (String, bool) {
    let node_bad: Vec<&str> = c
        .nodes
        .iter()
        .filter(|n| n.health().0 == "bad")
        .map(|n| n.device.as_str())
        .collect();
    let service_bad: Vec<&str> = c
        .services
        .iter()
        .filter(|n| n.health().0 == "bad")
        .map(|n| n.node.as_str())
        .collect();
    let expected = c.services.iter().filter(|n| n.health().0 != "none").count();
    if c.nodes.is_empty() && expected == 0 {
        return (String::new(), false);
    }
    let bad: Vec<&str> = node_bad.into_iter().chain(service_bad).collect();
    if !bad.is_empty() {
        return (format!("dsync not locked: {}", bad.join(", ")), true);
    }
    let locked = c.nodes.iter().filter(|n| n.health().0 == "ok").count()
        + c.services.iter().filter(|n| n.health().0 == "ok").count();
    (
        format!("dsync {locked} of {} locked", c.nodes.len() + expected),
        false,
    )
}

/// One line for the service nodes: how many are locked, who is not.
pub fn service_summary(c: &Clocks) -> (String, bool) {
    let bad: Vec<&str> = c
        .services
        .iter()
        .filter(|n| n.health().0 == "bad")
        .map(|n| n.node.as_str())
        .collect();
    let good = c.services.iter().filter(|n| n.health().0 == "ok").count();
    // A travelling node that is away is not expected: it is not counted.
    let away = c.services.iter().filter(|n| n.health().0 == "none").count();
    let mut line = format!("{good} of {} service nodes locked", c.services.len() - away);
    if !bad.is_empty() {
        line.push_str(&format!(" · in trouble: {}", bad.join(", ")));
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

    #[test]
    fn a_lost_lock_is_an_alarm_and_a_silent_or_travelling_node_is_not() {
        use dcontroller_api::{DsyncNode, Follower};
        let svc = |name: &str, locked: bool| DsyncNode {
            node: name.into(),
            ptp_phase_locked: Some(locked),
            ptp_phase_error_us: Some(2.0),
            mode: Some("LOCK".into()),
            ..DsyncNode::default()
        };
        let dev = |name: &str, locked: bool| ClockNode {
            device: name.into(),
            source: "follower".into(),
            ready: true,
            follower: Some(Follower {
                locked,
                settled: true,
                ..Follower::default()
            }),
            ..ClockNode::default()
        };
        let mut c = Clocks {
            nodes: vec![dev("dsg", true)],
            services: vec![svc("mbc.lan:8898", true)],
            ..Clocks::default()
        };
        assert_eq!(lock_alarm(&c), None);
        assert_eq!(lock_alarm(&Clocks::default()), None);
        // Silent, travelling and away, on a newer schema: no lost lock.
        c.services.push(DsyncNode {
            error: Some("no route".into()),
            ..svc("iem.lan:8898", true)
        });
        c.services.push(DsyncNode {
            error: Some("no route".into()),
            may_be_off: true,
            ..svc("laptop:8898", false)
        });
        c.services.push(DsyncNode {
            schema: Some(2),
            ..svc("newer:8898", true)
        });
        assert_eq!(lock_alarm(&c), None);
        // A service that says it is not locked, one over dsync's phase line,
        // one with its own alarm, and a device whose follower lost it.
        c.services.push(DsyncNode {
            mode: Some("ACQ".into()),
            ..svc("foh.lan:8898", false)
        });
        c.services.push(DsyncNode {
            ptp_phase_error_us: Some(51.0),
            ..svc("far.lan:8898", true)
        });
        c.services.push(DsyncNode {
            alarm: Some("holdover".into()),
            ..svc("alarm.lan:8898", true)
        });
        // A device on the PC's service whose poll has not run yet: not in
        // the line below.
        c.nodes.push(ClockNode {
            device: "sp".into(),
            source: "service".into(),
            ready: true,
            ..ClockNode::default()
        });
        c.nodes.push(dev("mbc-snv", false));
        // A device whose PC's service does not answer it.
        c.nodes.push(ClockNode {
            device: "sp2".into(),
            source: "service".into(),
            ready: true,
            service: Some(dcontroller_api::ServicePoll {
                poll: "no reply".into(),
                ..dcontroller_api::ServicePoll::default()
            }),
            ..ClockNode::default()
        });
        // A travelling node that is there and lost its lock.
        c.services.push(DsyncNode {
            may_be_off: true,
            ..svc("trip:8898", false)
        });
        assert_eq!(
            lock_alarm(&c).unwrap(),
            "dsync clock lost its lock: mbc-snv (follower not locked), sp2 (dsync service: no reply), foh.lan (PTP not locked (mode ACQ)), far.lan (phase error 51.0 µs (dsync alarms at 50)), alarm.lan (clock alarm: holdover), trip (PTP not locked (mode LOCK))"
        );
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
            rig_summary(&c),
            ("dsync not locked: lost:8898".to_owned(), true)
        );
        assert_eq!(rig_summary(&Clocks::default()), (String::new(), false));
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
        assert_eq!(rig_summary(&c), ("dsync 2 of 2 locked".to_owned(), false));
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
        c.grandmaster = false;
        assert_eq!(role(&c), "Leader");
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
        two[1].clock.as_mut().unwrap().leader = true;
        assert_eq!(
            summary(&two),
            ("Several leaders: card, desk".to_owned(), true)
        );
        assert_eq!(ppb(-1200), "-1200 ppb");
        assert_eq!(ppb(35), "+35 ppb");
    }
}
