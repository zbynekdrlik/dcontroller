//! What the drawing leaves out by each device's own setting (#255, owner
//! 14.12.2026, proposal v2): nothing by a blanket rule. A device set "only
//! when on" is not drawn while it is off the network; one set "only on a
//! problem" only while it or one of its lines is amber or red. The page's
//! button "N hidden" draws them too, marked. Applied to the Audio view's drawing only:
//! the tables, the strip and the panel keep the whole view. Pure, so it is
//! tested on the host.

use dcontroller_api::{DeviceShow, MapShow};

use super::places::placed_here;
use super::views::{machine_of, rows_of, sub, unit};
use super::{Graph, NodeKind, State, in_trouble};

/// The graph to lay out and draw, and what the button counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drawn {
    pub graph: Graph,
    /// The devices left out now, in the view's order; drawn all the same
    /// and marked ([`super::Node::shown_hidden`]) while the button is on.
    pub hidden: Vec<String>,
}

/// The words on a receiver's box for its sources left out (#255).
pub fn hidden_words(count: usize) -> String {
    if count == 1 {
        "1 source offline".to_owned()
    } else {
        format!("{count} sources offline")
    }
}

/// A device the owner shows only while it is on is off as a matter of
/// course (#255): a line from it that says its source left the network
/// ([`super::Edge::source_left`]) says nothing wrong (#345).
pub fn expected_off(g: &mut Graph, shows: &[DeviceShow]) {
    for e in &mut g.edges {
        let from = &g.nodes[e.from];
        let course = from.kind == NodeKind::Missing
            && shows
                .iter()
                .any(|s| s.show == MapShow::WhenOn && s.device.eq_ignore_ascii_case(&from.name));
        if course && e.source_left {
            (e.state, e.words, e.trouble, e.lost) = (State::Unknown, None, None, None);
        }
    }
}

/// The hover of a receiver's mark: each source left out with its own
/// words ("not on the network", "on another network", #188).
pub fn hidden_hover(sources: &[(String, String)]) -> String {
    let each: Vec<String> = sources.iter().map(|(n, w)| format!("{n}: {w}")).collect();
    format!("{} · not drawn", each.join("; "))
}

/// Box `i`, the box it hangs from, and so on to the top.
fn with_owners(g: &Graph, i: usize) -> impl Iterator<Item = usize> + '_ {
    // A loop in `of` (none is built) ends after as many steps as boxes.
    std::iter::successors(Some(i), |&k| g.nodes[k].of).take(g.nodes.len())
}

/// `g` (one view) as the drawing shows it with the owner's `shows`; with
/// `all` ("N hidden" is on) what they hide is drawn too, marked. A box attached to one left out (an ASIO side) goes
/// with it; a machine's part left out is no row of its frame, and a
/// machine with no row of the view left is not drawn (#260). A drawn receiver keeps each source left out that is off the
/// network, whichever setting left it out, with its words
/// ([`super::Node::hidden_sources`]): said on its box instead of the
/// lines. A source left out while on leaves no mark.
///
/// On a rig whose boxes have places, an absent device with none is left out
/// too (#345): nobody said where it belongs, so it took a
/// column of its own for a box that is not there. One the event needs, or
/// one the owner set to show always, is drawn; so is one heard on another
/// network (#188): it is there, and plugged in wrong; and one that just
/// left while a receiver takes from it (its line is in trouble).
pub fn apply(g: &Graph, shows: &[DeviceShow], all: bool) -> Drawn {
    let setting = |i: usize| {
        let n = &g.nodes[i];
        shows
            .iter()
            .find(|s| s.device.eq_ignore_ascii_case(&n.name))
            .map_or_else(
                || {
                    let homeless = n.kind == NodeKind::Missing
                        && !g.places.is_empty()
                        && n.ready.is_empty()
                        && !n.elsewhere
                        && !in_trouble(g, i)
                        && !placed_here(g, unit(g, i));
                    if homeless {
                        MapShow::WhenOn
                    } else {
                        MapShow::Always
                    }
                },
                |s| s.show,
            )
    };
    // Each top box its setting leaves out.
    let hidden: Vec<bool> = (0..g.nodes.len())
        .map(|i| {
            let n = &g.nodes[i];
            matches!(n.kind, NodeKind::Device | NodeKind::Missing)
                && match setting(i) {
                    MapShow::Always => false,
                    MapShow::WhenOn => n.kind == NodeKind::Missing,
                    MapShow::OnProblem => !in_trouble(g, i),
                }
        })
        .collect();
    let gone = |i: usize| hidden[i] && !all;
    // A box goes with the box it hangs from, at any depth (an ASIO side
    // with its bridge). A machine (#260) goes when none of its rows is
    // left: a part left out is no row.
    let emptied =
        |m: usize| g.nodes[m].kind == NodeKind::Machine && rows_of(g, m).into_iter().all(gone);
    let left_out = |i: usize| {
        with_owners(g, i).any(|k| gone(k) || emptied(k) || machine_of(g, k).is_some_and(emptied))
    };
    let keep: Vec<bool> = (0..g.nodes.len()).map(|i| !left_out(i)).collect();
    let mut drawn = sub(g, &keep, |_| true);
    // Each drawn receiver's sources left out while off, in its lines' order
    // (`sub` keeps the boxes in order, so `at` follows the kept ones).
    let mut at = 0;
    for (i, kept) in keep.iter().enumerate() {
        if !kept {
            continue;
        }
        let mut sources: Vec<(String, String)> = Vec::new();
        for e in g.edges.iter().filter(|e| e.to == i) {
            let from = &g.nodes[e.from];
            if left_out(e.from)
                && from.kind == NodeKind::Missing
                && !sources.iter().any(|(n, _)| *n == from.name)
            {
                sources.push((from.name.clone(), from.lines[0].clone()));
            }
        }
        drawn.nodes[at].hidden_sources = sources;
        // What hangs from a hidden box came with it, so it is marked too.
        drawn.nodes[at].shown_hidden = with_owners(g, i).any(|k| hidden[k]);
        at += 1;
    }
    Drawn {
        graph: drawn,
        hidden: (g.nodes.iter().zip(&hidden))
            .filter(|(_, h)| **h)
            .map(|(n, _)| n.name.clone())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use dcontroller_api::{Absent, BridgePoint, BridgeSummary, Devices, Links};

    use super::super::testkit::{dev, sum};
    use super::super::{
        Graph, Layer, NodeKind, Sel, Span, State, build, layout, node_of, only, svg,
    };
    use super::*;

    fn set(device: &str, show: MapShow) -> DeviceShow {
        DeviceShow {
            device: device.into(),
            show,
        }
    }

    /// The SNV case (#255): `tascam` and `dsg` off since yesterday, `desk`
    /// takes `dsg` and `tascam`, the choir's speakers `repro` take the desk,
    /// `player` feeds the desk and the bridge `sg`.
    fn rig() -> Devices {
        let gone = |d: dcontroller_api::Device| Absent {
            device: d,
            last_seen: 1000,
            ago_s: 20 * 3600,
            elsewhere: None,
        };
        Devices {
            devices: vec![
                dev("desk", 4, &[Some("dsg"), Some("tascam"), Some("player")]),
                dev("player", 2, &[]),
                dev("repro", 0, &[Some("desk"), Some("desk")]),
                dev("sg", 2, &[Some("player")]),
            ],
            absent: vec![
                gone(dev("tascam", 8, &[Some("desk")])),
                gone(dev("dsg", 2, &[Some("desk")])),
            ],
            ..Devices::default()
        }
    }

    fn links(late: u64) -> Links {
        Links {
            links: vec![
                sum("player", "desk", 1000, 400, 0, 0),
                sum("desk", "repro", 1000, 400, late, late),
                sum("player", "sg", 1000, 400, 0, 0),
            ],
            bridges: vec![BridgeSummary {
                device: "sg".into(),
                last: BridgePoint {
                    driver: Some("SoundGrid".into()),
                    ..BridgePoint::default()
                },
                ..BridgeSummary::default()
            }],
            ..Links::default()
        }
    }

    fn audio(late: u64) -> Graph {
        only(&build(&rig(), Some(&links(late)), Span::H1), Layer::Audio)
    }

    fn names(g: &Graph) -> Vec<&str> {
        g.nodes.iter().map(|n| n.name.as_str()).collect()
    }

    fn has_line(g: &Graph, from: &str, to: &str) -> bool {
        let sel = Sel::Link {
            from: from.into(),
            to: to.into(),
        };
        g.edges.iter().any(|e| e.sel.same(&sel))
    }

    /// The sources a drawn box says are left out (its mark).
    fn marked<'a>(g: &'a Graph, name: &str) -> Vec<&'a str> {
        let i = node_of(g, name).unwrap();
        g.nodes[i]
            .hidden_sources
            .iter()
            .map(|(n, _)| n.as_str())
            .collect()
    }

    /// The boxes drawn by the button.
    fn marks(g: &Graph) -> Vec<&str> {
        (g.nodes.iter().filter(|n| n.shown_hidden))
            .map(|n| n.name.as_str())
            .collect()
    }

    fn unmarked(g: &Graph) -> Graph {
        let mut g = g.clone();
        g.nodes.iter_mut().for_each(|n| n.shown_hidden = false);
        g
    }

    /// Owner, 25.12.2026: "ked to stlacim tak vobec neviem ktore zariadenia
    /// vlastne pribudli na mapu".
    #[test]
    fn what_the_button_brings_stands_out_and_the_rest_steps_back() {
        let g = audio(0);
        let shows = [
            set("dsg", MapShow::WhenOn),
            set("repro", MapShow::OnProblem),
        ];
        let draw = |all| {
            let d = apply(&g, &shows, all);
            svg(&d.graph, &layout(&d.graph), None)
        };
        assert!(!draw(false).contains("shows-hidden") && !draw(false).contains("was-hidden"));
        let s = draw(true);
        assert!(s.contains(r#"<svg class="map shows-hidden""#), "{s}");
        let class = |of: &str| -> String {
            let at = s.find(of).unwrap_or_else(|| panic!("{of} in {s}"));
            let from = s[..at].rfind("<g class=\"").unwrap() + 10;
            s[from..].split('"').next().unwrap().to_owned()
        };
        for name in ["dsg", "repro"] {
            let c = class(&format!(r#"data-testid="map-node" data-node="{name}""#));
            assert!(c.contains(" was-hidden"), "{name}: {c}");
        }
        for name in ["desk", "player", "tascam"] {
            let c = class(&format!(r#"data-testid="map-node" data-node="{name}""#));
            assert!(!c.contains("hidden"), "{name}: {c}");
        }
        let line = |from: &str, to: &str| {
            class(&format!(r#"data-from="{from}" data-to="{to}""#)).contains(" was-hidden")
        };
        assert!(line("dsg", "desk") && line("desk", "repro"));
        assert!(!line("player", "desk"));
    }

    #[test]
    fn with_nothing_set_every_box_and_line_is_drawn_as_before() {
        let g = audio(0);
        let d = apply(&g, &[], false);
        assert_eq!(d.graph, g);
        assert!(d.hidden.is_empty());
        // "always" is the same as nothing set: an absent key device stays,
        // with its dotted line (the owner's correction, 14.12.2026 ~10:20).
        let d = apply(&g, &[set("tascam", MapShow::Always)], false);
        assert_eq!(d.graph, g);
        let t = node_of(&d.graph, "tascam").unwrap();
        assert_eq!(d.graph.nodes[t].kind, NodeKind::Missing);
        assert!(has_line(&d.graph, "tascam", "desk"));
        assert!(d.graph.nodes.iter().all(|n| n.hidden_sources.is_empty()));
    }

    #[test]
    fn an_only_when_on_device_off_is_not_drawn_and_its_receiver_says_so() {
        let g = audio(0);
        let shows = [set("DSG", MapShow::WhenOn), set("player", MapShow::WhenOn)];
        let d = apply(&g, &shows, false);
        // dsg is off: no box, no line; player is on: drawn as before.
        assert_eq!(
            names(&d.graph),
            ["desk", "player", "repro", "sg", "tascam", "SoundGrid"]
        );
        assert!(!has_line(&d.graph, "dsg", "desk"));
        assert!(!has_line(&d.graph, "desk", "dsg"));
        assert!(has_line(&d.graph, "player", "desk"));
        assert!(has_line(&d.graph, "tascam", "desk"));
        assert_eq!(d.hidden, ["dsg"]);
        // The desk takes dsg: its box carries the mark instead of the line.
        assert_eq!(marked(&d.graph, "desk"), ["dsg"]);
        assert_eq!(hidden_words(1), "1 source offline");
        assert_eq!(hidden_words(2), "2 sources offline");
        let both = apply(
            &g,
            &[set("dsg", MapShow::WhenOn), set("tascam", MapShow::WhenOn)],
            false,
        );
        assert_eq!(marked(&both.graph, "desk"), ["dsg", "tascam"]);
        assert_eq!(both.hidden, ["tascam", "dsg"]);
        // The lines left are the drawn ones', each end remapped.
        for e in &both.graph.edges {
            assert!(e.from < both.graph.nodes.len() && e.to < both.graph.nodes.len());
        }
        assert_eq!(both.graph.edges.len(), g.edges.len() - 4);
        let svg = svg(&both.graph, &layout(&both.graph), None);
        assert!(svg.contains(r#"data-testid="map-node-hidden""#));
        assert!(svg.contains("2 sources offline"));
        assert!(svg.contains("dsg: not on the network; tascam: not on the network · not drawn"));
        assert!(!svg.contains(r#"data-node="dsg""#));
        // The button draws them again, with their lines, and the mark goes.
        let on = apply(
            &g,
            &[set("dsg", MapShow::WhenOn), set("tascam", MapShow::WhenOn)],
            true,
        );
        assert_eq!(unmarked(&on.graph), g);
        assert_eq!(marks(&on.graph), ["tascam", "dsg"]);
        assert_eq!(on.hidden, ["tascam", "dsg"]);
    }

    #[test]
    fn an_only_when_on_device_back_on_the_network_is_drawn() {
        let mut d = rig();
        let back = d.absent.remove(1).device;
        d.devices.push(back);
        let g = only(&build(&d, Some(&links(0)), Span::H1), Layer::Audio);
        let drawn = apply(&g, &[set("dsg", MapShow::WhenOn)], false);
        assert_eq!(drawn.graph, g);
        assert!(drawn.hidden.is_empty());
        let i = node_of(&drawn.graph, "dsg").unwrap();
        assert_eq!(drawn.graph.nodes[i].kind, NodeKind::Device);
    }

    #[test]
    fn an_only_on_a_problem_device_is_drawn_only_while_it_or_a_line_is_in_trouble() {
        let shows = [set("repro", MapShow::OnProblem)];
        // Its line is fine: left out, counted by the button.
        let fine = audio(0);
        let d = apply(&fine, &shows, false);
        assert!(node_of(&d.graph, "repro").is_none());
        assert!(!has_line(&d.graph, "desk", "repro"));
        assert_eq!(d.hidden, ["repro"]);
        // A hidden source on the network leaves no mark on its receiver: it
        // is not off (player feeds the desk on a fine line).
        let q = apply(&fine, &[set("player", MapShow::OnProblem)], false);
        assert!(node_of(&q.graph, "player").is_none());
        assert!(!has_line(&q.graph, "player", "desk"));
        assert!(marked(&q.graph, "desk").is_empty());
        assert_eq!(q.hidden, ["player"]);
        // The button draws it again.
        let all = apply(&fine, &shows, true);
        assert_eq!(unmarked(&all.graph), fine);
        assert_eq!(marks(&all.graph), ["repro"]);
        // Its line loses audio (red): drawn, not counted.
        let red = audio(1200);
        let d = apply(&red, &shows, false);
        assert_eq!(d.graph, red);
        assert!(d.hidden.is_empty());
        // Its own trouble (amber) draws it too.
        let mut amber = audio(0);
        let r = node_of(&amber, "repro").unwrap();
        amber.nodes[r].out = Some(("quality 25 fps".into(), State::Warn));
        let d = apply(&amber, &shows, false);
        assert!(node_of(&d.graph, "repro").is_some());
        assert!(d.hidden.is_empty());
        // Off the network it is hidden too: its last lines are not measured.
        // Its receiver still says the source is off (it is, whichever
        // setting left it out).
        let off = apply(&fine, &[set("tascam", MapShow::OnProblem)], false);
        assert!(node_of(&off.graph, "tascam").is_none());
        assert_eq!(off.hidden, ["tascam"]);
        assert_eq!(marked(&off.graph, "desk"), ["tascam"]);
    }

    #[test]
    fn a_device_heard_on_another_network_is_drawn_though_nobody_placed_it() {
        // The rig has places, the two absent devices none: off, they are
        // left out as well. One plugged into the wrong network
        // is there, and wrong (#188): its box says so.
        let placed = |d: &Devices| {
            let mut g = only(&build(d, Some(&links(0)), Span::H1), Layer::Audio);
            g.places = vec![("desk".into(), "Stage".into())];
            apply(&g, &[], false)
        };
        let mut d = rig();
        let off = placed(&d);
        assert_eq!(off.hidden, ["tascam", "dsg"]);
        assert!(node_of(&off.graph, "dsg").is_none());
        d.absent[1].elsewhere = Some(dcontroller_api::Elsewhere {
            address: "10.77.9.20".into(),
            interface: "enp2s0".into(),
        });
        let heard = placed(&d);
        assert_eq!(heard.hidden, ["tascam"]);
        let i = node_of(&heard.graph, "dsg").expect("its box");
        assert_eq!(heard.graph.nodes[i].lines[0], "on another network");
        // The owner's own setting for it still counts.
        let mut g = only(&build(&d, Some(&links(0)), Span::H1), Layer::Audio);
        g.places = vec![("desk".into(), "Stage".into())];
        let set = apply(&g, &[set("dsg", MapShow::WhenOn)], false);
        assert!(node_of(&set.graph, "dsg").is_none());
    }

    #[test]
    fn the_marks_hover_says_each_source_in_its_own_words() {
        // dsg heard on another network (#188: at PP) is not "off the network".
        let mut d = rig();
        d.absent[1].elsewhere = Some(dcontroller_api::Elsewhere {
            address: "10.77.9.20".into(),
            interface: "enp2s0".into(),
        });
        let g = only(&build(&d, Some(&links(0)), Span::H1), Layer::Audio);
        let shows = [set("dsg", MapShow::WhenOn), set("tascam", MapShow::WhenOn)];
        let drawn = apply(&g, &shows, false);
        let desk = node_of(&drawn.graph, "desk").unwrap();
        assert_eq!(
            drawn.graph.nodes[desk].hidden_sources,
            [
                ("dsg".to_owned(), "on another network".to_owned()),
                ("tascam".to_owned(), "not on the network".to_owned())
            ]
        );
        assert_eq!(
            hidden_hover(&drawn.graph.nodes[desk].hidden_sources),
            "dsg: on another network; tascam: not on the network · not drawn"
        );
        let svg = svg(&drawn.graph, &layout(&drawn.graph), None);
        assert!(svg.contains("dsg: on another network; tascam: not on the network · not drawn"));
    }

    #[test]
    fn a_box_attached_to_one_left_out_goes_with_it_and_the_layout_gets_the_room() {
        let g = audio(0);
        let d = apply(&g, &[set("sg", MapShow::OnProblem)], false);
        // The bridge's ASIO side goes with its bridge.
        assert!(node_of(&d.graph, "sg").is_none());
        assert!(!names(&d.graph).contains(&"SoundGrid"));
        assert!(
            d.graph
                .edges
                .iter()
                .all(|e| !matches!(e.sel, Sel::Bridge { .. }))
        );
        // The button brings both, so both are marked.
        let all = apply(&g, &[set("sg", MapShow::OnProblem)], true);
        assert_eq!(marks(&all.graph), ["sg", "SoundGrid"]);
        assert_eq!(all.hidden, ["sg"]);
        // With places set, a place whose boxes are all left out is no
        // column: the drawing is narrower.
        let mut placed = g.clone();
        placed.places = vec![
            ("desk".into(), "FOH".into()),
            ("player".into(), "FOH".into()),
            ("repro".into(), "Choir".into()),
            ("sg".into(), "FOH".into()),
            ("tascam".into(), "Stage".into()),
            ("dsg".into(), "Stage".into()),
        ];
        let before = layout(&placed);
        let shows = [set("tascam", MapShow::WhenOn), set("dsg", MapShow::WhenOn)];
        let after = layout(&apply(&placed, &shows, false).graph);
        assert!(
            after.width < before.width,
            "{} < {}",
            after.width,
            before.width
        );
        assert!(!after.titles.iter().any(|(_, t)| t == "Stage"));
    }

    #[test]
    fn a_device_off_the_network_is_drawn_for_a_place_of_its_own_view_only() {
        // #345: a PC stands by the place of any of its parts, in every
        // view; a place its video node has draws no Dante device that is
        // not there and has none.
        let mut g = super::super::testkit::machine_rig();
        let gone = |g: &Graph, name: &str| {
            let i = g.nodes.iter().position(|n| n.name == name).unwrap();
            (i, g.nodes[i].of)
        };
        let (desk, m) = gone(&g, "desk");
        assert!(m.is_some(), "a row of `strih`");
        g.nodes[desk].kind = NodeKind::Missing;
        g.edges.retain(|e| e.from != desk && e.to != desk);
        let off = |places: &[&str]| {
            let mut g = g.clone();
            g.places = places
                .iter()
                .map(|p| ((*p).to_owned(), "Regie".to_owned()))
                .collect();
            apply(&only(&g, Layer::Audio), &[], false).hidden
        };
        let hidden = off(&["10.9.9.9:8790"]);
        assert!(hidden.contains(&"desk".to_owned()), "{hidden:?}");
        // Its own place, its PC's.
        for place in ["desk", "strih"] {
            let hidden = off(&[place]);
            assert!(!hidden.contains(&"desk".to_owned()), "{place}: {hidden:?}");
        }
    }
}
