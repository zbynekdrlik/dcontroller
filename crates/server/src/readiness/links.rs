//! A wired link of the rig against the speed it should run at (#259 step 3,
//! from camera-box#1554: cam3 at 10 Mbit/s on 6.12.2026, a PC at 100 on
//! 28.11.2026): the switch port the device is on now, wherever it is
//! plugged in, or a port named itself (a trunk). Pure, over the switches
//! as the reader (#215) last read them. RouterOS serves no duplex over
//! SNMP (read 22.12.2026): that is the machine's own status to say.

use api::ReadyState;
use dcontroller_api as api;

use crate::switches::{Latest, PortNow};

/// One switch as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Switch {
    pub name: String,
    /// It answers now.
    pub answers: bool,
    /// Its ports at its last answer.
    pub ports: Vec<PortNow>,
}

/// The switches as the reader last read them.
pub fn now(latest: &Latest) -> Vec<Switch> {
    let st = latest.read().unwrap_or_else(|e| e.into_inner());
    st.switches
        .values()
        .map(|s| Switch {
            name: s.name.clone(),
            answers: s.state() == api::switch::OK,
            ports: s.ports.clone(),
        })
        .collect()
}

/// Whether `target` (an address, a MAC or a Dante device) is on port `p`.
/// Never on a port that leads to another switch: the device is behind it.
fn on(target: &str, p: &PortNow) -> bool {
    !p.uplink
        && p.macs.iter().any(|m| {
            m.ip.as_deref() == Some(target)
                || m.mac.eq_ignore_ascii_case(target)
                || m.dante.iter().any(|d| d.eq_ignore_ascii_case(target))
        })
}

/// The port of `target` on a switch that answers: the one named
/// (`<switch>/<port>`), else the one the device is on. A device on more
/// than one (a primary and a secondary leg) is judged by its slowest.
pub fn port<'a>(target: &str, switches: &'a [Switch]) -> Option<(&'a Switch, &'a PortNow)> {
    let named = target.split_once('/');
    switches
        .iter()
        .filter(|s| s.answers)
        .flat_map(|s| s.ports.iter().map(move |p| (s, p)))
        .filter(|(s, p)| match named {
            Some((switch, port)) => {
                s.name.eq_ignore_ascii_case(switch.trim())
                    && p.name.eq_ignore_ascii_case(port.trim())
            }
            None => on(target, p),
        })
        .min_by_key(|(_, p)| if p.up { p.speed_mbit } else { 0 })
}

/// The link of `target`: ok at `mbit` or faster, idle (it is there but
/// does not do its job) when slower, off when it has no link or is seen on
/// no port: a read that is missing is never ready.
pub fn judge(target: &str, mbit: u32, switches: &[Switch]) -> (ReadyState, String) {
    let Some((s, p)) = port(target, switches) else {
        // One that answered before may be the one it is on.
        let silent: Vec<&str> = switches
            .iter()
            .filter(|s| !s.answers && !s.ports.is_empty())
            .map(|s| s.name.as_str())
            .collect();
        let why = if silent.is_empty() {
            "seen on no switch port".to_owned()
        } else {
            format!(
                "seen on no switch port (no answer from {})",
                silent.join(", ")
            )
        };
        return (ReadyState::Off, why);
    };
    let at = format!("{} {}", s.name, p.name);
    if !p.up {
        return (ReadyState::Off, format!("no link on {at}"));
    }
    if p.speed_mbit < mbit {
        return (
            ReadyState::Idle,
            format!("{} Mbit/s on {at}, wanted {mbit}", p.speed_mbit),
        );
    }
    (ReadyState::Ok, format!("{} Mbit/s on {at}", p.speed_mbit))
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
            answers: true,
            ports,
        }
    }

    const CAM: (&str, &str, &str) = ("aa:00:00:00:00:03", "10.0.0.63", "cam3-snv");

    fn said(target: &str, mbit: u32, s: &[Switch]) -> (ReadyState, String) {
        judge(target, mbit, s)
    }

    #[test]
    fn a_link_slower_than_declared_is_not_working_wherever_it_is_plugged_in() {
        // cam3 on 6.12.2026: moved to another switch, a bad cable.
        for at in ["foh1", "foh2"] {
            let s = [
                switch("stage", vec![port_of("ether1", 1000, &[])]),
                switch(at, vec![port_of("ether4", 10, &[CAM])]),
            ];
            for target in ["10.0.0.63", "AA:00:00:00:00:03", "CAM3-snv"] {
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
                "seen on no switch port (no answer from foh2)".into()
            )
        );
        // One that never answered is no reason.
        s[0].ports.clear();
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
        assert_eq!(
            said("other/sfp-sfpplus1", 10000, &s).1,
            "seen on no switch port"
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
}
