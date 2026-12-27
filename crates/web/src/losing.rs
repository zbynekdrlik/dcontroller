//! A Dante device that loses what it receives (#395): `iem-snv` lost 4 % of
//! its packets for an hour (SNV, 27.12.2026) and its lines were green, since
//! a packet that never comes is not late. The server counts it
//! (`/api/losses`, `recent`); here it is one more trouble of the device's
//! box. Pure.

use dcontroller_api::losses::{Losses, Recent};
use dcontroller_api::{Devices, State};

use crate::map::{self, Graph};

/// The devices that lose packets now, by name: all the page keeps of an
/// answer, so the Map is not drawn again for counts that say nothing wrong.
pub fn losing(l: &Losses) -> Vec<(String, Recent)> {
    l.nodes
        .iter()
        .filter_map(|n| Some((n.device.clone(), n.recent.clone()?)))
        .filter(|(_, r)| r.state() >= State::Warn)
        .collect()
}

/// What the box says: `18 400 dropouts in 5 min`.
pub fn words(r: &Recent) -> String {
    let min = r.secs.div_ceil(60).max(1);
    format!("{} dropouts in {min} min", map::num(r.gaps))
}

/// Each of them on its box, while it is on the network.
pub fn with_losing(g: &mut Graph, d: &Devices, all: &[(String, Recent)]) {
    for (name, r) in all {
        let on = d.devices.iter().any(|x| x.name.eq_ignore_ascii_case(name));
        if let Some(i) = map::node_of(g, name).filter(|_| on) {
            g.nodes[i].losing = Some((words(r), r.state()));
        }
    }
}

#[cfg(test)]
mod tests {
    use dcontroller_api::losses::LossNode;

    use super::*;
    use crate::map::testkit::{dev, says, wrong};
    use crate::map::{Layer, Span};

    /// `/api/losses` with one device: its gaps in the last `secs`.
    fn answer(device: &str, gaps: u64, secs: u64) -> Losses {
        Losses {
            now: 0,
            nodes: vec![LossNode {
                device: device.into(),
                recent: Some(Recent {
                    secs,
                    packets: 26_000_000,
                    gaps,
                    lost_frames: 4 * gaps,
                }),
                ..LossNode::default()
            }],
        }
    }

    fn rig() -> Devices {
        Devices {
            devices: vec![
                dev("rack", 4, &[]),
                dev("iem", 0, &[Some("rack"), Some("rack")]),
            ],
            ..Devices::default()
        }
    }

    /// SNV, 27.12.2026: 3680 gaps a second at `iem-snv`, nothing late, every
    /// line green, "38 connections good".
    #[test]
    fn a_device_that_loses_packets_is_red_with_how_many() {
        let d = rig();
        let mut g = map::build(&d, None, Span::default());
        assert!(wrong(&g).is_empty());
        with_losing(&mut g, &d, &losing(&answer("IEM", 1_104_000, 300)));
        let iem = map::node_of(&g, "iem").unwrap();
        assert_eq!(map::node_state(&g, iem).0, State::Bad);
        let said = "1 104 000 dropouts in 5 min";
        assert_eq!(wrong(&g), [("iem".into(), said.into(), State::Bad)]);
        let audio = map::only(&g, Layer::Audio);
        let svg = map::svg(&audio, &map::layout(&audio), None);
        assert!(says(&svg, said), "whole, on its box");
    }

    /// The Map's one rule: a gap a minute is none, more is amber, three red.
    #[test]
    fn a_gap_now_and_then_is_no_colour() {
        let state = |gaps, secs| {
            losing(&answer("iem", gaps, secs))
                .pop()
                .map(|l| l.1.state())
        };
        assert_eq!(state(0, 300), None);
        assert_eq!(state(5, 300), None);
        assert_eq!(state(6, 300), Some(State::Warn));
        assert_eq!(state(15, 300), Some(State::Bad));
        assert_eq!(
            state(1, 5),
            None,
            "a device just read: one is not twelve a minute"
        );
        assert_eq!(losing(&Losses::default()), []);
    }

    /// A device that left the network says so, not what it lost before.
    #[test]
    fn a_device_off_the_network_lost_nothing_now() {
        let mut d = rig();
        let mut g = map::build(&d, None, Span::default());
        d.devices.retain(|x| x.name != "iem");
        with_losing(&mut g, &d, &losing(&answer("iem", 900, 300)));
        assert!(g.nodes.iter().all(|n| n.losing.is_none()));
    }
}
