//! The Map's one interaction model (#213, owner 8.12.2026): every rule
//! holds for every kind of box (Dante device, absent device, ASIO side,
//! video node, rig service, leg box) and line (Dante, bridge, video, leg),
//! in every view. Each test walks every kind the test rig has.

use super::testkit::rig;
use super::*;

/// The opening tag of each box in a drawing, in the graph's order.
fn node_tags(svg: &str) -> Vec<&str> {
    svg.match_indices(r#"<g class="node"#)
        .map(|(i, _)| {
            let end = svg[i..].find('>').unwrap();
            &svg[i..i + end]
        })
        .collect()
}

/// The opening tag of each line in a drawing.
fn edge_tags(svg: &str) -> Vec<&str> {
    svg.match_indices(r#"<g class="edge"#)
        .map(|(i, _)| {
            let end = svg[i..].find('>').unwrap();
            &svg[i..i + end]
        })
        .collect()
}

fn names(g: &Graph) -> Vec<(&str, NodeKind)> {
    let mut all: Vec<(&str, NodeKind)> =
        g.nodes.iter().map(|n| (n.name.as_str(), n.kind)).collect();
    all.sort_by_key(|(n, _)| *n);
    all
}

#[test]
fn every_box_can_be_dragged_and_an_attached_one_moves_the_box_it_hangs_from() {
    let g = rig();
    let mut seen = Vec::new();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let p = layout(&v);
        let s = svg(&v, &p, None);
        let tags = node_tags(&s);
        assert_eq!(tags.len(), v.nodes.len(), "{layer:?}");
        for (i, n) in v.nodes.iter().enumerate() {
            let owner = &v.nodes[root(&v, i)].name;
            assert!(
                tags[i].contains(&format!(r#" data-drag="{}""#, esc(owner))),
                "{layer:?} {} ({:?}) moves {owner}: {}",
                n.name,
                n.kind,
                tags[i]
            );
            seen.push(n.kind);
        }
    }
    // The rig has every kind of box.
    for kind in [
        NodeKind::Device,
        NodeKind::Missing,
        NodeKind::Asio,
        NodeKind::Video,
        NodeKind::Service,
        NodeKind::Leg,
    ] {
        assert!(seen.contains(&kind), "{kind:?}");
    }
    // The owners by name, each view: an ASIO side moves its bridge; a
    // service alone in a view (its PC draws no line there) moves itself; a
    // leg's box its service; a box at the top itself.
    let owner = |layer: Layer, name: &str| -> String {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        let tag = node_tags(&s)
            .into_iter()
            .find(|t| t.contains(&format!(r#"data-node="{name}""#)))
            .unwrap_or_else(|| panic!("{layer:?} {name}"))
            .to_owned();
        tag.split(r#"data-drag=""#)
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(owner(Layer::Audio, "SoundGrid"), "bridge");
    assert_eq!(owner(Layer::Audio, "bridge"), "bridge");
    assert_eq!(owner(Layer::Audio, "gone"), "gone");
    assert_eq!(owner(Layer::Video, "10.0.7.21:9000"), "10.0.7.21:9000");
    assert_eq!(owner(Layer::Video, "screen-1"), "10.0.7.21:9000");
    assert_eq!(owner(Layer::Video, "cam1"), "cam1");
    assert_eq!(owner(Layer::Intercom, "10.9.9.9:8790"), "10.9.9.9:8790");
    assert_eq!(owner(Layer::Intercom, "phone-ana"), "10.9.9.9:8790");
    assert_eq!(owner(Layer::Intercom, "desk"), "desk");
    // Under its PC on the Intercom view: it moves the PC.
    assert_eq!(owner(Layer::Intercom, "10.0.7.21:9000"), "desk");
}

#[test]
fn every_box_is_chosen_by_a_click_and_the_choice_names_that_box() {
    let g = rig();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        let tags = node_tags(&s);
        for (i, n) in v.nodes.iter().enumerate() {
            let sel = node_sel(&v, i).unwrap_or_else(|| panic!("{layer:?} {}", n.name));
            // The page reads it off the box and back from the hash.
            assert!(
                tags[i].contains(&format!(r#" data-sel="{}""#, esc(&sel.hash()))),
                "{}",
                tags[i]
            );
            assert_eq!(Sel::from_hash(&sel.hash()), Some(sel.clone()));
            assert!(has(&v, &sel), "{layer:?} {sel:?}");
            match n.kind {
                // A leg's box chooses its leg, a line.
                NodeKind::Leg => {
                    assert!(matches!(sel, Sel::Leg { .. }));
                    assert_eq!(chosen_box(&v, Some(&sel)), None);
                }
                _ => assert_eq!(chosen_box(&v, Some(&sel)), Some(i), "{layer:?} {}", n.name),
            }
            // A box at the top of its column says so.
            assert_eq!(tags[i].contains(" data-top"), n.of.is_none(), "{}", tags[i]);
        }
    }
    // By name: what a click on each box chooses, and which stand at the top.
    let tag = |layer: Layer, name: &str| -> String {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        node_tags(&s)
            .into_iter()
            .find(|t| t.contains(&format!(r#"data-node="{name}""#)))
            .unwrap()
            .to_owned()
    };
    for (layer, name, sel, top) in [
        (Layer::Audio, "desk", "#map/device/desk", true),
        (Layer::Audio, "gone", "#map/device/gone", true),
        (Layer::Audio, "SoundGrid", "#map/asio/bridge", false),
        (Layer::Video, "cam1", "#map/device/cam1", true),
        (
            Layer::Video,
            "10.0.7.21:9000",
            "#map/service/10.0.7.21%3A9000",
            true,
        ),
        (
            Layer::Video,
            "screen-1",
            "#map/leg/10.0.7.21%3A9000/hdmi",
            false,
        ),
        (
            Layer::Intercom,
            "10.0.7.21:9000",
            "#map/service/10.0.7.21%3A9000",
            false,
        ),
        (
            Layer::Intercom,
            "phone-ana",
            "#map/leg/10.9.9.9%3A8790/ana",
            false,
        ),
    ] {
        let t = tag(layer, name);
        assert!(
            t.contains(&format!(r#" data-sel="{sel}""#)),
            "{layer:?} {name}: {t}"
        );
        assert_eq!(t.contains(" data-top"), top, "{layer:?} {name}: {t}");
    }
    // An ASIO side by its bridge, the case aside.
    let a = only(&g, Layer::Audio);
    let asio = Sel::Asio {
        device: "bridge".into(),
    };
    assert_eq!(asio.hash(), "#map/asio/bridge");
    assert!(asio.same(&Sel::Asio {
        device: "BRIDGE".into()
    }));
    assert_eq!(asio.device(), Some("bridge"));
    assert_eq!(Layer::of(&asio), Some(Layer::Audio));
    let i = asio_node_of(&a, "Bridge").unwrap();
    assert_eq!(a.nodes[i].name, "SoundGrid");
    // Chosen, it is drawn chosen and its two lines come forward.
    let s = svg(&a, &layout(&a), Some(&asio));
    assert!(s.contains(r#"<g class="node asio sel""#), "{s}");
    assert_eq!(
        edge_tags(&s)
            .iter()
            .filter(|t| t.contains(" of") && t.contains("#map/bridge/"))
            .count(),
        2
    );
}

#[test]
fn a_box_under_another_adds_no_place_column_of_its_own() {
    // The vdisplay stands alone on the Video view (its PC draws no video
    // line) and was given a place there. On the Intercom view it ends the
    // hub's screen leg under its PC (the desk), in the desk's column: its
    // own place is no empty column there.
    let mut g = rig();
    g.places = vec![
        ("10.0.7.21:9000".into(), "Rack".into()),
        ("desk".into(), "FOH".into()),
    ];
    let titles = |layer: Layer| -> Vec<String> {
        layout(&only(&g, layer))
            .titles
            .into_iter()
            .map(|t| t.1)
            .collect()
    };
    // Video: the vdisplay alone, in its own place.
    assert_eq!(titles(Layer::Video), ["Rack", NO_PLACE]);
    assert_eq!(titles(Layer::Intercom), ["FOH", NO_PLACE]);
}

#[test]
fn every_view_lays_out_by_the_rigs_places_once_it_has_one() {
    let mut g = rig();
    // One place, of a Dante device: the Video view has no box in it, yet
    // it is laid out by places too, its boxes in "no place set".
    g.places = vec![("desk".into(), "FOH".into())];
    let titles = |layer: Layer, g: &Graph| -> Vec<String> {
        layout(&only(g, layer))
            .titles
            .into_iter()
            .map(|t| t.1)
            .collect()
    };
    assert_eq!(titles(Layer::Audio, &g), ["FOH", NO_PLACE]);
    assert_eq!(titles(Layer::Video, &g), [NO_PLACE]);
    assert_eq!(titles(Layer::Intercom, &g), ["FOH", NO_PLACE]);
    for layer in Layer::ALL {
        assert!(!layout(&only(&g, layer)).areas.is_empty(), "{layer:?}");
    }
    // A rig with no place at all: who sends and who receives.
    g.places.clear();
    for layer in Layer::ALL {
        let p = layout(&only(&g, layer));
        assert!(p.areas.is_empty(), "{layer:?}");
        assert!(!p.titles.iter().any(|t| t.1 == NO_PLACE), "{layer:?}");
    }
}

#[test]
fn a_box_shows_in_its_subsystems_view_and_as_the_end_of_a_line_drawn_there() {
    let g = rig();
    use NodeKind::*;
    assert_eq!(
        names(&only(&g, Layer::Audio)),
        [
            ("SoundGrid", Asio),
            ("bridge", Device),
            ("desk", Device),
            ("gone", Missing),
            ("player", Device)
        ]
    );
    // Video: the video nodes and every service that is no intercom, with
    // its legs; the vdisplay's PC (the desk) has no video line, so it
    // stands alone.
    let v = only(&g, Layer::Video);
    assert_eq!(
        names(&v),
        [
            ("10.0.7.21:9000", Service),
            ("cam1", Video),
            ("cam2", Video),
            ("screen-1", Leg),
            ("strih", Video)
        ]
    );
    assert_eq!(v.edges.iter().filter(|e| e.leg.is_some()).count(), 1);
    let vd = service_node_of(&v, "10.0.7.21:9000").unwrap();
    assert_eq!(v.nodes[vd].of, None);
    // Intercom: the hub, its legs and their ends; the vdisplay as the end
    // of the hub's screen leg, under its PC (the desk, an end too).
    let ic = only(&g, Layer::Intercom);
    assert_eq!(
        names(&ic),
        [
            ("10.0.7.21:9000", Service),
            ("10.9.9.9:8790", Service),
            ("cam1", Video),
            ("desk", Device),
            ("phone-ana", Leg)
        ]
    );
    let vd = service_node_of(&ic, "10.0.7.21:9000").unwrap();
    assert_eq!(ic.nodes[ic.nodes[vd].of.unwrap()].name, "desk");
    // A service or a leg names no view of its own: the view that has it.
    let hub = Sel::Service {
        id: "10.9.9.9:8790".into(),
    };
    assert_eq!(Layer::of(&hub), None);
    assert!(!has(&only(&g, Layer::Audio), &hub));
    assert!(!has(&only(&g, Layer::Video), &hub));
    assert!(has(&only(&g, Layer::Intercom), &hub));
    let screen = Sel::Leg {
        service: "10.0.7.21:9000".into(),
        id: "hdmi".into(),
    };
    assert_eq!(Layer::of(&screen), None);
    assert!(has(&only(&g, Layer::Video), &screen));
}

#[test]
fn no_box_and_no_line_is_dashed_but_a_line_not_measured() {
    let css = include_str!("../../public/style.css");
    for rule in css
        .lines()
        .filter(|l| l.starts_with("svg.map") && l.contains("stroke-dasharray"))
    {
        assert!(
            rule.starts_with("svg.map .edge.unknown path.line ")
                || rule.starts_with("svg.map .area"),
            "{rule}"
        );
    }
    // No look per kind: a line carries its state and how it is shown.
    let g = rig();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        for t in edge_tags(&s) {
            let class = t
                .split(r#"class=""#)
                .nth(1)
                .and_then(|c| c.split('"').next())
                .unwrap();
            for word in class.split(' ') {
                assert!(
                    [
                        "edge", "ok", "warn", "bad", "unknown", "sel", "of", "focus", "quiet",
                        "hov", "leg"
                    ]
                    .contains(&word),
                    "{layer:?}: {t}"
                );
            }
            assert!(!class.split(' ').any(|w| w == "video"), "{t}");
        }
    }
}

#[test]
fn a_line_carries_its_latency_when_known_and_no_label_when_not() {
    let g = rig();
    let edge = |sel: &Sel| edge_of(&g, sel).unwrap();
    // Measured: its latency.
    assert_eq!(edge(&Sel::Video { id: "v1".into() }).label, "36 ms");
    assert_eq!(
        edge(&Sel::Link {
            from: "player".into(),
            to: "desk".into()
        })
        .label,
        "1 ms"
    );
    // Not known: no label at all, never a dash.
    let unknown = [
        Sel::Video { id: "v2".into() },
        Sel::Link {
            from: "player".into(),
            to: "bridge".into(),
        },
    ];
    for sel in &unknown {
        assert_eq!(edge(sel).label, "", "{sel:?}");
    }
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        assert!(!s.contains(">–<") && !s.contains(">–</text>"), "{layer:?}");
        for sel in &unknown {
            assert!(
                !s.contains(&format!(
                    r#"data-testid="map-label" data-edge="{}""#,
                    esc(&sel.hash())
                )),
                "{sel:?}"
            );
        }
    }
}

#[test]
fn trouble_with_no_latency_known_says_only_what_is_wrong() {
    let mut g = rig();
    let k = g
        .edges
        .iter()
        .position(|e| e.sel == Sel::Video { id: "v2".into() })
        .unwrap();
    g.edges[k].state = State::Bad;
    g.edges[k].lost = Some("694 lost".into());
    let v = only(&g, Layer::Video);
    let s = svg(&v, &layout(&v), None);
    assert!(s.contains(r#"<tspan class="lost">694 lost</tspan>"#), "{s}");
    assert!(!s.contains("> · 694 lost<"), "{s}");
}

#[test]
fn a_box_shows_its_own_trouble_by_its_frame_and_an_absent_one_is_dimmed() {
    let mut g = rig();
    let desk = node_of(&g, "desk").unwrap();
    g.nodes[desk].badge = Some(("clock unlocked".into(), false));
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    let tags = node_tags(&s);
    let tag = |name: &str| {
        *tags
            .iter()
            .find(|t| t.contains(&format!(r#"data-node="{name}""#)))
            .unwrap()
    };
    assert!(
        tag("desk").starts_with(r#"<g class="node bad""#),
        "{}",
        tag("desk")
    );
    // A box with nothing wrong of its own: no colour word.
    assert!(
        tag("player").starts_with(r#"<g class="node" "#),
        "{}",
        tag("player")
    );
    assert!(
        tag("gone").starts_with(r#"<g class="node missing" "#),
        "{}",
        tag("gone")
    );
    // A service's health is its frame's colour, the same words.
    let mut g = rig();
    let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
    g.nodes[hub].health = Some(State::Warn);
    let ic = only(&g, Layer::Intercom);
    let s = svg(&ic, &layout(&ic), None);
    assert!(
        s.contains(
            r#"<g class="node service warn" data-testid="map-node" data-node="10.9.9.9:8790""#
        ),
        "{s}"
    );
    // Its state's word is its health's, as its panel's chip says it.
    assert_eq!(
        node_state(&ic.nodes[service_node_of(&ic, "10.9.9.9:8790").unwrap()]),
        (State::Warn, "warn".to_owned())
    );
    let mut g = rig();
    let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
    g.nodes[hub].health = Some(State::Ok);
    let ic = only(&g, Layer::Intercom);
    let s = svg(&ic, &layout(&ic), None);
    assert!(
        s.contains(r#"<g class="node service" data-testid="map-node" data-node="10.9.9.9:8790""#),
        "{s}"
    );
}
