//! A wired link of the rig against the speed it should run at (#259 step 3,
//! from camera-box#1554: cam3 at 10 Mbit/s on 6.12.2026, a PC at 100 on
//! 28.11.2026): the switch port the device is on now, wherever it is
//! plugged in, or a port named itself (a trunk). Pure, over the switches
//! as the reader (#215) last read them. RouterOS serves no duplex over
//! SNMP (read 22.12.2026): that is the machine's own status to say.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use api::ReadyState;
use dcontroller_api as api;

use crate::alarms::judge::STUCK;
use crate::switches::{Latest, NOW_S, PortNow, Seen};

/// How long a MAC table says where a device is: the reads the page calls
/// "now". One that no longer reads keeps a moved device on its old port.
const LEARNED_FOR: Duration = Duration::from_secs(NOW_S.unsigned_abs());

/// One switch as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Switch {
    pub name: String,
    /// It answered once.
    pub heard: bool,
    /// It answered its last reads, and they are of now.
    pub answers: bool,
    /// Its last read is old though none failed: the reader stands still.
    pub stuck: bool,
    /// Its MAC table is of now.
    pub learned: bool,
    /// Its ports at its last answer.
    pub ports: Vec<PortNow>,
}

impl Switch {
    fn of(s: &Seen, now: Instant) -> Self {
        let within =
            |at: Option<Instant>, d| at.is_some_and(|t| now.saturating_duration_since(t) <= d);
        let ok = s.state() == api::switch::OK;
        let fresh = within(s.answered, STUCK);
        Self {
            name: s.name.clone(),
            heard: s.answered.is_some(),
            answers: ok && fresh,
            stuck: ok && !fresh,
            learned: within(s.learned, LEARNED_FOR),
            ports: s.ports.clone(),
        }
    }
}

/// What a link is judged from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Links {
    pub switches: Vec<Switch>,
    /// Each Dante device's MACs as last read, by its name in lower case.
    pub macs: BTreeMap<String, BTreeSet<String>>,
}

/// The switches as the reader last read them.
pub fn now(latest: &Latest) -> Links {
    let st = latest.read().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    Links {
        switches: st.switches.values().map(|s| Switch::of(s, now)).collect(),
        macs: st.dante_macs.clone(),
    }
}

/// What a link is judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    pub state: ReadyState,
    pub why: String,
    /// The switches say it now. Seen on no port nobody can tell: what is on
    /// it is off, behind a switch nobody reads, or its switch is silent.
    pub told: bool,
}

impl Links {
    /// The MACs of a Dante device, once one was read.
    fn card(&self, target: &str) -> Option<&BTreeSet<String>> {
        self.macs.get(&target.to_ascii_lowercase())
    }

    /// Whether `target` (an address or a Dante device) is on port `p`. Never
    /// on a port that leads to another switch: the device is behind it.
    fn on(&self, target: &str, p: &PortNow) -> bool {
        let card = self.card(target);
        !p.uplink
            && p.macs.iter().any(|m| {
                m.ip.as_deref() == Some(target) || card.is_some_and(|c| c.contains(&m.mac))
            })
    }

    /// The switches that answered once and are not read now.
    fn unheard(&self) -> impl Iterator<Item = &Switch> {
        self.switches
            .iter()
            .filter(|s| s.heard && !(s.answers && s.learned))
    }
}

/// The switch and the port a target names itself (`<switch>/<port>`).
fn named(target: &str) -> Option<(&str, &str)> {
    target
        .split_once('/')
        .map(|(switch, port)| (switch.trim(), port.trim()))
}

fn is_mac(target: &str) -> bool {
    let parts: Vec<&str> = target.split([':', '-']).collect();
    let hex = |p: &&str| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit());
    parts.len() == 6 && parts.iter().all(hex)
}

/// Why `target` can name no link, if it cannot.
pub fn check(target: &str) -> Result<(), &'static str> {
    if named(target).is_some_and(|(s, p)| s.is_empty() || p.is_empty()) {
        return Err("a port is <switch>/<port>");
    }
    if named(target).is_none() && is_mac(target) {
        return Err("a MAC names no machine: its address, its Dante device or <switch>/<port>");
    }
    Ok(())
}

/// The link of `target` at `mbit` or faster: ok; slower: idle (it is there
/// but does not do its job); no link, or seen on no port: off, a read that
/// is missing is never ready. A device on more than one port (a primary
/// and a secondary leg) is judged by its slowest.
pub fn judge(target: &str, mbit: u32, links: &Links) -> Judged {
    let judged = |state, why, told| Judged { state, why, told };
    let answering = || links.switches.iter().filter(|s| s.answers);
    let found = match named(target) {
        Some((switch, port)) => {
            let its = answering().find(|s| s.name.eq_ignore_ascii_case(switch));
            let p = its.and_then(|s| {
                let p = s.ports.iter().find(|p| p.name.eq_ignore_ascii_case(port));
                Some((s, p?))
            });
            // One whose names were not read yet has no ports at all.
            if let (Some(s), None) = (its.filter(|s| !s.ports.is_empty()), p) {
                let why = format!("{} has no port {port}", s.name);
                return judged(ReadyState::Off, why, true);
            }
            p
        }
        None => answering()
            .filter(|s| s.learned)
            .flat_map(|s| s.ports.iter().map(move |p| (s, p)))
            .filter(|(_, p)| links.on(target, p))
            .min_by_key(|(_, p)| if p.up { p.speed_mbit } else { 0 }),
    };
    let Some((s, p)) = found else {
        // One that answered before may be the one it is on.
        let silent: Vec<&str> = links.unheard().map(|s| s.name.as_str()).collect();
        let why = if silent.is_empty() {
            "seen on no switch port".to_owned()
        } else {
            format!("seen on no switch port (not read: {})", silent.join(", "))
        };
        return judged(ReadyState::Off, why, false);
    };
    let at = format!("{} {}", s.name, p.name);
    if !p.up {
        judged(ReadyState::Off, format!("no link on {at}"), true)
    } else if p.speed_mbit == 0 {
        judged(ReadyState::Off, format!("{at} says no speed"), false)
    } else if p.speed_mbit < mbit {
        let why = format!("{} Mbit/s on {at}, wanted {mbit}", p.speed_mbit);
        judged(ReadyState::Idle, why, true)
    } else {
        judged(
            ReadyState::Ok,
            format!("{} Mbit/s on {at}", p.speed_mbit),
            true,
        )
    }
}

/// Whether the device `target` is on no port, every switch that answered
/// once being read now: switched off, or behind a switch nobody reads. Not
/// known of a Dante device whose card was never read.
pub fn unplugged(target: &str, links: &Links) -> bool {
    let known = target.parse::<std::net::IpAddr>().is_ok() || links.card(target).is_some();
    known
        && links.switches.iter().any(|s| s.answers)
        && links.unheard().next().is_none()
        && !links
            .switches
            .iter()
            .flat_map(|s| &s.ports)
            .any(|p| links.on(target, p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::switch::PortMac;

    fn port_of(name: &str, speed: u32, macs: &[(&str, &str, &str)]) -> PortNow {
        PortNow {
            name: name.into(),
            up: speed > 0,
            speed_mbit: speed,
            macs: macs
                .iter()
                .map(|(mac, ip, dante)| PortMac {
                    mac: (*mac).into(),
                    ip: Some((*ip).into()),
                    dante: vec![(*dante).into()],
                    ..PortMac::default()
                })
                .collect(),
            ..PortNow::default()
        }
    }

    fn switch(name: &str, ports: Vec<PortNow>) -> Switch {
        Switch {
            name: name.into(),
            heard: true,
            answers: true,
            stuck: false,
            learned: true,
            ports,
        }
    }

    const CAM: (&str, &str, &str) = ("aa:00:00:00:00:03", "10.0.0.63", "cam3-snv");

    /// The switches with every card named on their ports known.
    fn links(s: &[Switch]) -> Links {
        let mut l = Links {
            switches: s.to_vec(),
            ..Links::default()
        };
        for m in s.iter().flat_map(|s| &s.ports).flat_map(|p| &p.macs) {
            for d in &m.dante {
                let of = l.macs.entry(d.to_ascii_lowercase()).or_default();
                of.insert(m.mac.clone());
            }
        }
        l
    }

    fn said(target: &str, mbit: u32, s: &[Switch]) -> (ReadyState, String) {
        let j = judge(target, mbit, &links(s));
        (j.state, j.why)
    }

    #[test]
    fn a_link_slower_than_declared_is_not_working_wherever_it_is_plugged_in() {
        // cam3 on 6.12.2026: moved to another switch, a bad cable.
        for at in ["foh1", "foh2"] {
            let s = [
                switch("stage", vec![port_of("ether1", 1000, &[])]),
                switch(at, vec![port_of("ether4", 10, &[CAM])]),
            ];
            for target in ["10.0.0.63", "CAM3-snv"] {
                assert_eq!(
                    said(target, 1000, &s),
                    (
                        ReadyState::Idle,
                        format!("10 Mbit/s on {at} ether4, wanted 1000")
                    )
                );
            }
        }
    }

    #[test]
    fn a_link_at_its_speed_or_faster_is_ok_and_a_slower_one_declared_so_too() {
        let s = [switch("foh2", vec![port_of("ether1", 1000, &[CAM])])];
        for mbit in [100, 1000] {
            assert_eq!(
                said("10.0.0.63", mbit, &s),
                (ReadyState::Ok, "1000 Mbit/s on foh2 ether1".into())
            );
        }
        assert_eq!(said("10.0.0.63", 1001, &s).0, ReadyState::Idle);
    }

    #[test]
    fn a_link_nobody_reads_is_never_ready() {
        let none = (ReadyState::Off, "seen on no switch port".to_owned());
        assert_eq!(said("10.0.0.63", 1000, &[]), none);
        let mut s = vec![switch("foh2", vec![port_of("ether1", 1000, &[CAM])])];
        assert_eq!(said("10.0.0.6", 1000, &s), none);
        // Its switch fell silent: its last read says nothing of now.
        s[0].answers = false;
        assert_eq!(
            said("10.0.0.63", 1000, &s),
            (
                ReadyState::Off,
                "seen on no switch port (not read: foh2)".into()
            )
        );
        // One that never answered is no reason.
        s[0].ports.clear();
        s[0].heard = false;
        assert_eq!(said("10.0.0.63", 1000, &s), none);
    }

    #[test]
    fn a_port_named_itself_is_judged_with_nothing_learned_on_it() {
        let mut trunk = port_of("sfp-sfpplus2 STAGE", 10000, &[]);
        trunk.uplink = true;
        let down = port_of("sfp-sfpplus1", 0, &[]);
        let s = [switch("router_snv", vec![trunk, down])];
        assert_eq!(
            said("ROUTER_snv/sfp-sfpplus2 STAGE", 10000, &s).0,
            ReadyState::Ok
        );
        assert_eq!(
            said("router_snv/sfp-sfpplus1", 10000, &s),
            (ReadyState::Off, "no link on router_snv sfp-sfpplus1".into())
        );
        // Its switch is not read: nobody can tell. One that answers and has
        // no such port says so.
        let other = judge("other/sfp-sfpplus1", 10000, &links(&s));
        assert_eq!(
            (other.why.as_str(), other.told),
            ("seen on no switch port", false)
        );
        let none = judge("router_snv/sfp9", 10000, &links(&s));
        assert_eq!(
            (none.why.as_str(), none.told),
            ("router_snv has no port sfp9", true)
        );
    }

    #[test]
    fn a_device_is_judged_by_its_slowest_leg_and_never_by_a_trunk_it_is_behind() {
        let mut trunk = port_of("sfp1", 100, &[CAM]);
        trunk.uplink = true;
        let s = [
            switch("core", vec![trunk]),
            switch(
                "foh1",
                vec![
                    port_of("ether1", 1000, &[CAM]),
                    port_of(
                        "ether7",
                        100,
                        &[("aa:00:00:00:00:04", "10.7.0.3", "cam3-snv")],
                    ),
                ],
            ),
        ];
        assert_eq!(
            said("cam3-snv", 1000, &s).1,
            "100 Mbit/s on foh1 ether7, wanted 1000"
        );
        assert_eq!(said("10.0.0.63", 1000, &s).0, ReadyState::Ok);
    }

    #[test]
    fn a_moved_device_is_never_judged_by_a_table_that_no_longer_reads() {
        // cam3 left foh1 for foh2 while foh1's tables fail.
        let mut old = switch("foh1", vec![port_of("ether4", 0, &[CAM])]);
        old.learned = false;
        let new = switch("foh2", vec![port_of("ether1", 1000, &[CAM])]);
        let s = [old, new];
        assert_eq!(said("10.0.0.63", 1000, &s).1, "1000 Mbit/s on foh2 ether1");
        // A port named itself needs no table.
        assert_eq!(said("foh1/ether4", 1000, &s).1, "no link on foh1 ether4");
    }

    #[test]
    fn a_port_that_says_no_speed_is_not_slow() {
        let mut p = port_of("ether1", 0, &[CAM]);
        p.up = true;
        let j = judge("10.0.0.63", 1000, &links(&[switch("foh2", vec![p])]));
        assert_eq!((j.state, j.told), (ReadyState::Off, false));
        assert_eq!(j.why, "foh2 ether1 says no speed");
    }

    #[test]
    fn a_device_is_unplugged_only_when_every_switch_is_read() {
        let mut s = [
            switch("foh1", vec![port_of("ether1", 1000, &[])]),
            switch("foh2", vec![port_of("ether1", 1000, &[CAM])]),
        ];
        assert!(!unplugged("10.0.0.63", &links(&s)));
        assert!(unplugged("10.0.0.6", &links(&s)));
        assert!(!unplugged("foh2/ether9", &links(&s)));
        assert!(!unplugged("10.0.0.6", &links(&[])));
        s[0].answers = false;
        assert!(!unplugged("10.0.0.6", &links(&s)));
        s[0].answers = true;
        s[0].learned = false;
        assert!(!unplugged("10.0.0.6", &links(&s)));
    }

    #[test]
    fn a_target_names_a_machine_or_a_whole_port() {
        for good in [
            "10.0.0.63",
            "cam3-snv",
            "foh-pc-1-asio-dante-a",
            "foh2/ether1",
            "a/sfp1 STAGE",
        ] {
            assert_eq!(check(good), Ok(()), "{good}");
        }
        for bad in ["foh2/", "/ether1", "aa:00:00:00:00:03", "AA-00-00-00-00-03"] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_reads_age_counts_as_much_as_its_answer() {
        let now = Instant::now();
        let heard = crate::switches::mndp::Announce {
            identity: "foh2".into(),
            ..Default::default()
        };
        let mut s = Seen::new(heard, std::net::Ipv4Addr::LOCALHOST, now);
        let seen = |s: &Seen, after| {
            let x = Switch::of(s, now + Duration::from_secs(after));
            (x.answers, x.stuck, x.learned)
        };
        assert_eq!(seen(&s, 0), (false, false, false));
        s.answered = Some(now);
        s.learned = Some(now);
        assert_eq!(seen(&s, 10), (true, false, true));
        assert_eq!(seen(&s, 100), (true, false, false));
        assert_eq!(seen(&s, 181), (false, true, false));
        // One that failed its reads is silent, the reader runs.
        s.misses = crate::switches::MISSES;
        s.error = Some("timed out".into());
        assert_eq!(seen(&s, 181), (false, false, false));
    }

    #[test]
    fn a_dante_device_that_left_keeps_its_card_and_one_never_read_is_unknown() {
        let s = [switch("foh2", vec![port_of("ether1", 100, &[CAM])])];
        let mut l = links(&s);
        // Its app was closed: the port names no Dante device any more.
        l.switches[0].ports[0].macs[0].dante.clear();
        assert_eq!(judge("cam3-SNV", 1000, &l).state, ReadyState::Idle);
        assert!(!unplugged("cam3-snv", &l));
        l.switches[0].ports[0].macs.clear();
        assert!(unplugged("cam3-snv", &l));
        assert!(!unplugged("never-read", &l));
    }

    #[test]
    fn a_switch_whose_tables_never_read_says_nothing_of_its_ports() {
        let s = [Switch {
            learned: false,
            ..switch("foh2", Vec::new())
        }];
        let j = judge("foh2/ether3", 1000, &links(&s));
        assert_eq!(j.why, "seen on no switch port (not read: foh2)");
        assert!(!j.told && !unplugged("10.0.0.63", &links(&s)));
        // One that never answered (SNMP off) is not waited for.
        let mut two = [
            switch("foh1", vec![port_of("ether1", 1000, &[])]),
            Switch::default(),
        ];
        assert!(unplugged("10.0.0.63", &links(&two)));
        two[1].heard = true;
        assert!(!unplugged("10.0.0.63", &links(&two)));
    }
}
