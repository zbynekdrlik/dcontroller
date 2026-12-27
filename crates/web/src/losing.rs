//! A Dante device that loses what it receives (#395): `iem-snv` lost 4 % of
//! its packets for an hour (SNV, 27.12.2026) and its lines were green, since
//! a packet that never comes is not late. The server counts it
//! (`/api/losses`, `recent`), by transmitter too from a device of dstack
//! 1.4.0 (`flows`): then the lines from those that lose say it, else the
//! device's box. Pure.

use dcontroller_api::losses::{Losses, Recent};
use dcontroller_api::{Devices, State};

use crate::map::{self, Graph};

/// A device that loses packets now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Losing {
    pub device: String,
    pub recent: Recent,
    /// The transmitters whose flows lose, by name; `None`: nobody knows it.
    pub from: Vec<(Option<String>, Recent)>,
}

/// The devices that lose packets now: all the page keeps of an answer, so
/// the Map is not drawn again for counts that say nothing wrong.
pub fn losing(l: &Losses) -> Vec<Losing> {
    let wrong = |r: &Recent| r.state() >= State::Warn;
    l.nodes
        .iter()
        .filter_map(|n| {
            Some(Losing {
                device: n.device.clone(),
                recent: n.recent.clone().filter(wrong)?,
                from: n
                    .flows
                    .iter()
                    .flatten()
                    .filter(|f| wrong(&f.recent))
                    .map(|f| (f.from.clone(), f.recent.clone()))
                    .collect(),
            })
        })
        .collect()
}

/// Each of them on the Map while it is on the network: on the lines from
/// the transmitters it names, and on its box what no line says.
pub fn with_losing(g: &mut Graph, d: &Devices, all: &[Losing]) {
    for l in all {
        let on = d
            .devices
            .iter()
            .any(|x| x.name.eq_ignore_ascii_case(&l.device));
        let Some(to) = map::node_of(g, &l.device).filter(|_| on) else {
            continue;
        };
        let mut rest: Vec<&Recent> = Vec::new();
        for (from, r) in &l.from {
            let from = from.as_deref().and_then(|n| map::node_of(g, n));
            let line = |e: &&mut map::Edge| {
                Some(e.from) == from && e.to == to && matches!(e.sel, map::Sel::Link { .. })
            };
            match g.edges.iter_mut().find(line) {
                Some(e) => on_line(e, r),
                None => rest.push(r),
            }
        }
        let on_box = if rest.len() == l.from.len() {
            Some(l.recent.clone())
        } else {
            rest.into_iter().cloned().reduce(|a, b| Recent {
                secs: a.secs.max(b.secs),
                packets: a.packets + b.packets,
                gaps: a.gaps + b.gaps,
                lost_frames: a.lost_frames + b.lost_frames,
            })
        };
        if let Some(r) = on_box {
            g.nodes[to].losing = Some((r.words(), r.state()));
        }
    }
}

/// What never came on line `e`, beside what came late. What a resend link
/// says is still missing is the same loss: that line keeps its words, the
/// count is in its hover.
fn on_line(e: &mut map::Edge, r: &Recent) {
    let says = r.words();
    e.title.push_str(&format!(" · {says}"));
    let own = e.lost.take();
    if own
        .as_deref()
        .is_some_and(|l| l.ends_with(crate::resend::MISSING))
    {
        e.lost = own;
        return;
    }
    let mine = e.words.take().or_else(|| own.clone());
    e.words = Some(match mine.filter(|_| e.state >= State::Warn) {
        Some(own) => format!("{says} · {own}"),
        None => says.clone(),
    });
    e.lost = Some(own.map_or_else(|| says.clone(), |own| format!("{own} · {says}")));
    e.state = e.state.max(r.state());
    e.weight.0 += r.gaps;
}

#[cfg(test)]
mod tests {
    use dcontroller_api::losses::{FromRecent, LossNode};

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
        let said = "1104k dropouts in 5 min";
        assert_eq!(wrong(&g), [("iem".into(), said.into(), State::Bad)]);
        let audio = map::only(&g, Layer::Audio);
        let svg = map::svg(&audio, &map::layout(&audio), None);
        assert!(says(&svg, said), "whole, on its box");
    }

    /// dstack 1.4.0 names the transmitter: its line is red with the count,
    /// the other lines stay green and the box says nothing twice.
    #[test]
    fn the_line_from_the_transmitter_that_loses_says_it() {
        let mut d = rig();
        d.devices.push(dev("band", 2, &[]));
        d.devices[1] = dev("iem", 0, &[Some("rack"), Some("band")]);
        let mut a = answer("iem", 1_104_000, 300);
        let of = |name: Option<&str>, gaps| FromRecent {
            from: name.map(Into::into),
            address: "10.77.7.16:4455".into(),
            recent: Recent {
                gaps,
                ..a.nodes[0].recent.clone().unwrap()
            },
            asked_again: 0,
        };
        let known = vec![of(Some("RACK"), 1_104_000), of(Some("band"), 1)];
        let unknown = vec![of(None, 1_104_000)];
        a.nodes[0].flows = Some(known);
        let mut g = map::build(&d, None, Span::default());
        with_losing(&mut g, &d, &losing(&a));
        let said = "1104k dropouts in 5 min";
        assert_eq!(wrong(&g), [("rack → iem".into(), said.into(), State::Bad)]);
        let audio = map::only(&g, Layer::Audio);
        let svg = map::svg(&audio, &map::layout(&audio), None);
        assert!(says(&svg, said), "on the line's label");
        // What a resend link did not recover is the same loss, said once.
        let mut g = map::build(&d, None, Span::default());
        let e = g.edges.iter_mut().find(|e| e.title.contains("rack"));
        let e = e.unwrap();
        (e.state, e.lost) = (State::Bad, Some("12 missing".into()));
        with_losing(&mut g, &d, &losing(&a));
        let e = g.edges.iter().find(|e| e.lost.is_some()).unwrap();
        assert_eq!(e.lost.as_deref(), Some("12 missing"));
        assert!(e.title.ends_with(said), "{}", e.title);
        assert!(g.nodes.iter().all(|n| n.losing.is_none()));
        // Late packets are another fault: both are said.
        let mut g = map::build(&d, None, Span::default());
        let e = g.edges.iter_mut().find(|e| e.title.contains("rack"));
        let e = e.unwrap();
        (e.state, e.lost) = (State::Bad, Some("308 late".into()));
        with_losing(&mut g, &d, &losing(&a));
        let e = g.edges.iter().find(|e| e.lost.is_some()).unwrap();
        assert_eq!(e.lost, Some(format!("308 late · {said}")));
        assert_eq!(e.words, Some(format!("{said} · 308 late")));
        // A transmitter nobody knows: the box says it, as from an older dstack.
        a.nodes[0].flows = Some(unknown);
        let mut g = map::build(&d, None, Span::default());
        with_losing(&mut g, &d, &losing(&a));
        assert_eq!(wrong(&g), [("iem".into(), said.into(), State::Bad)]);
    }

    /// Two transmitters lose and only one has a line: the other's loss is on
    /// the box, or it would be on no place of the Map.
    #[test]
    fn a_loss_without_a_line_is_on_the_box_beside_the_line_of_another() {
        let d = rig();
        let mut a = answer("iem", 1_104_020, 300);
        let whole = a.nodes[0].recent.clone().unwrap();
        let of = |name: Option<&str>, gaps| FromRecent {
            from: name.map(Into::into),
            address: "10.77.7.99:4455".into(),
            recent: Recent {
                gaps,
                ..whole.clone()
            },
            asked_again: 0,
        };
        for other in [None, Some("gone")] {
            let flows = vec![of(Some("rack"), 20), of(other, 1_104_000)];
            a.nodes[0].flows = Some(flows);
            let mut g = map::build(&d, None, Span::default());
            with_losing(&mut g, &d, &losing(&a));
            let mut said = wrong(&g);
            said.sort();
            assert_eq!(
                said,
                [
                    ("iem".into(), "1104k dropouts in 5 min".into(), State::Bad),
                    (
                        "rack → iem".into(),
                        "20 dropouts in 5 min".into(),
                        State::Bad
                    )
                ],
                "{other:?}"
            );
        }
    }

    /// The Map's one rule: a gap a minute is none, more is amber, three red.
    #[test]
    fn a_gap_now_and_then_is_no_colour() {
        let state = |gaps, secs| {
            losing(&answer("iem", gaps, secs))
                .pop()
                .map(|l| l.recent.state())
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
