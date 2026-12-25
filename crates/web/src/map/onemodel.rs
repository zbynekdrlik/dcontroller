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
            // A good line's shade (its way, its sender), of no other line.
            let shade = |w: &str| {
                let n = w.strip_prefix(['r', 'l']).and_then(|n| n.parse().ok());
                n.is_some_and(|n: usize| n < SHADES)
            };
            assert_eq!(
                class.split(' ').any(shade),
                class.split(' ').any(|w| w == "ok"),
                "{t}"
            );
            for word in class.split(' ').filter(|w| !shade(w)) {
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
        node_state(&ic, service_node_of(&ic, "10.9.9.9:8790").unwrap()),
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

// ---- A machine and its rows (#260): the same rules, for the frame and for
// every kind of part in it. ----

/// A box's opening tag in a drawing, by its name and a word of its class
/// (`machine`, `row`: a machine may carry the name of one of its rows).
fn tag_of<'a>(tags: &[&'a str], name: &str, word: &str) -> &'a str {
    tags.iter()
        .copied()
        .find(|t| {
            t.contains(&format!(r#"data-node="{name}""#))
                && t.split('"')
                    .nth(1)
                    .is_some_and(|c| c.split(' ').any(|w| w == word))
        })
        .unwrap_or_else(|| panic!("no {word} {name}"))
}

/// A machine's rows in a view, by name.
fn rows_in(g: &Graph, layer: Layer, machine: &str) -> Option<Vec<String>> {
    let v = only(g, layer);
    machine_node_of(&v, machine).map(|m| {
        rows_of(&v, m)
            .into_iter()
            .map(|r| v.nodes[r].name.clone())
            .collect()
    })
}

#[test]
fn a_machine_and_each_of_its_rows_is_dragged_and_chosen_like_every_box() {
    let g = super::testkit::machine_rig();
    let mut seen = Vec::new();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        let tags = node_tags(&s);
        assert_eq!(tags.len(), v.nodes.len(), "{layer:?}");
        for (i, n) in v.nodes.iter().enumerate() {
            // A drag moves the box it hangs from at the top: a row its
            // machine, what hangs from a row the machine too.
            let owner = &v.nodes[root(&v, i)].name;
            assert_eq!(drag_owner(&v, i), owner);
            assert!(
                tags[i].contains(&format!(r#" data-drag="{}""#, esc(owner))),
                "{layer:?} {} ({:?}) moves {owner}: {}",
                n.name,
                n.kind,
                tags[i]
            );
            // A click chooses the thing itself: a machine's head the
            // machine, a row its part, as that part's box does.
            let sel = node_sel(&v, i).unwrap_or_else(|| panic!("{layer:?} {}", n.name));
            assert!(
                tags[i].contains(&format!(r#" data-sel="{}""#, esc(&sel.hash()))),
                "{}",
                tags[i]
            );
            assert_eq!(Sel::from_hash(&sel.hash()), Some(sel.clone()));
            if n.kind != NodeKind::Leg {
                assert_eq!(chosen_box(&v, Some(&sel)), Some(i), "{layer:?} {}", n.name);
                // Every row is the view's own.
                assert!(has(&v, &sel), "{layer:?} {}", n.name);
                assert!(has(&v, &sel), "{layer:?} {}", n.name);
            }
            assert_eq!(tags[i].contains(" data-top"), n.of.is_none(), "{}", tags[i]);
            let class: Vec<&str> = tags[i].split('"').nth(1).unwrap().split(' ').collect();
            // A row: a part of a machine, or a leg's own box inside its
            // service's frame (#280).
            assert_eq!(
                class.contains(&"row"),
                machine_of(&v, i).is_some() || super::machines::rows::framed(&v, i).is_some(),
                "{}",
                tags[i]
            );
            assert!(!class.contains(&"dim"), "{}", tags[i]);
            assert_eq!(class.contains(&"machine"), n.kind == NodeKind::Machine);
            // No look per kind beyond the frame with its rows.
            for word in &class {
                assert!(
                    [
                        "node", "machine", "row", "sub", "down", "off", "missing", "asio", "video",
                        "service", "leg", "rel", "sel", "calm", "hit", "warn", "bad"
                    ]
                    .contains(word),
                    "{layer:?}: {}",
                    tags[i]
                );
            }
            seen.push((n.kind, machine_of(&v, i).is_some()));
        }
    }
    // The rig has a machine, every kind of part as a row, and both kinds
    // of box that hang from a row.
    for (kind, row) in [
        (NodeKind::Machine, false),
        (NodeKind::Device, true),
        (NodeKind::Video, true),
        (NodeKind::Service, true),
        (NodeKind::Asio, false),
        (NodeKind::Leg, false),
        (NodeKind::Missing, false),
        (NodeKind::Video, false),
    ] {
        assert!(seen.contains(&(kind, row)), "{kind:?} row {row}");
    }
    // By name: the machine by its own hash, a row by its part's.
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    let tags = node_tags(&s);
    let head = tag_of(&tags, "strih", "machine");
    assert!(
        head.contains(r##" data-sel="#map/machine/strih""##),
        "{head}"
    );
    assert!(head.contains(r#" data-machine="strih""#), "{head}");
    assert!(head.contains(" data-top"), "{head}");
    let v = only(&g, Layer::Video);
    let video = svg(&v, &layout(&v), None);
    let row = tag_of(&node_tags(&video), "strih", "row").to_owned();
    assert!(row.contains(r##" data-sel="#map/device/strih""##), "{row}");
    assert!(row.contains(r#" data-drag="strih""#), "{row}");
    assert!(!row.contains(" data-top"), "{row}");
    let desk = tag_of(&tags, "desk", "row");
    assert!(desk.contains(r#" data-drag="strih""#), "{desk}");
    // What hangs from a row moves the machine as well.
    assert!(tag_of(&tags, "SoundGrid", "asio").contains(r#" data-drag="daw""#));
    let machine = Sel::Machine {
        name: "strih".into(),
    };
    assert_eq!(machine.hash(), "#map/machine/strih");
    assert!(machine.same(&Sel::Machine {
        name: "STRIH".into()
    }));
    assert_eq!(machine.device(), None);
    assert_eq!(Layer::of(&machine), None);
}

#[test]
fn a_view_shows_of_a_machine_only_the_parts_of_its_own_network() {
    // Owner, 24.12.2026 (#345): "v pc boxoch ukazuje aj riadky servicov
    // ktore sa netykaju audia aj ked mam zaskrtnute audio". (Until then
    // every view drew the whole machine, #280.)
    let g = super::testkit::machine_rig();
    let rows = |layer, machine: &str| rows_in(&g, layer, machine);
    let named = |v: &[&str]| Some(v.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
    assert_eq!(rows(Layer::Audio, "strih"), named(&["desk"]));
    assert_eq!(
        rows(Layer::Video, "strih"),
        named(&["strih", "10.0.7.21:9000"])
    );
    // (The hub has a leg to the vdisplay: the line's other end too.)
    assert_eq!(
        rows(Layer::Intercom, "strih"),
        named(&["10.0.7.21:9000", "10.9.9.9:8790"])
    );
    // `daw` holds Dante devices only: no box where it has nothing.
    assert_eq!(rows(Layer::Audio, "daw"), named(&["bridge", "player"]));
    assert_eq!(rows(Layer::Video, "daw"), None);
    assert_eq!(rows(Layer::Intercom, "daw"), None);
    // The box of a service's own leg stands where its service does; an
    // ASIO side where its bridge does.
    let there = |layer: Layer, name: &str| only(&g, layer).nodes.iter().any(|n| n.name == name);
    for (name, layers) in [
        ("SoundGrid", [true, false, false]),
        ("screen-1", [false, true, true]),
        ("phone-ana", [false, false, true]),
    ] {
        for (layer, want) in Layer::ALL.into_iter().zip(layers) {
            assert_eq!(there(layer, name), want, "{layer:?} {name}");
        }
    }
    // A choice is bright in the view that has it.
    let on = |sel: &Sel| Layer::ALL.map(|l| has(&only(&g, l), sel));
    let hub = Sel::Service {
        id: "10.9.9.9:8790".into(),
    };
    assert_eq!(on(&hub), [false, false, true]);
    assert_eq!(
        on(&Sel::Machine {
            name: "strih".into()
        }),
        [true; 3]
    );
    assert_eq!(
        on(&Sel::Link {
            from: "player".into(),
            to: "desk".into(),
        }),
        [true, false, false]
    );
}

#[test]
fn what_keeps_a_pc_running_is_no_row_until_it_is_in_trouble() {
    // #345: a PC's clock service, its mDNS hub, its listener and its own
    // status service carry no signal: said in the view they matter to, and
    // only while something is wrong.
    let mut g = super::testkit::machine_rig();
    let (desk, vdisplay) = (
        node_of(&g, "desk").unwrap(),
        service_node_of(&g, "10.0.7.21:9000").unwrap(),
    );
    let strih = machine_of(&g, vdisplay).unwrap();
    assert_eq!(machine_of(&g, desk), Some(strih));
    let mut add = |name: &str, app: &str| {
        let mut n = g.nodes[vdisplay].clone();
        n.name = name.into();
        n.app = Some(app.into());
        n.lines = [format!("{app} 1.0"), "ok".into()];
        n.leg_lines.clear();
        g.nodes.push(n);
        g.nodes.len() - 1
    };
    let (dsync, status) = (
        add("10.9.9.9:8898", "dsync"),
        add("10.9.9.9:8893", "machine"),
    );
    let there =
        |g: &Graph, name: &str| Layer::ALL.map(|l| only(g, l).nodes.iter().any(|n| n.name == name));
    for name in ["10.9.9.9:8898", "10.9.9.9:8893"] {
        assert_eq!(there(&g, name), [false; 3], "{name}");
    }
    g.nodes[dsync].health = Some(State::Bad);
    assert_eq!(there(&g, "10.9.9.9:8898"), [true, false, false]);
    // The PC's own trouble stands with whatever part of it a view shows.
    g.nodes[status].health = Some(State::Bad);
    g.nodes[status].lines[1] = "the disk is 98 % full".into();
    assert_eq!(there(&g, "10.9.9.9:8893"), [true; 3]);
    // What it says of one service is that service's view's.
    for (about, want) in [
        ("intercom-cambox: not running", [false, false, true]),
        ("dsync: not running", [true, false, false]),
    ] {
        g.nodes[status].lines[1] = about.into();
        assert_eq!(there(&g, "10.9.9.9:8893"), want, "{about}");
    }
    // Its row is then the service that does not run, with what is wrong.
    let v = only(&g, Layer::Audio);
    let s = svg(&v, &layout(&v), None);
    let said = |words| super::testkit::says(&s, words);
    assert!(said("dsync") && said("not running"), "{s}");
    // A camera standing in the Intercom view as a leg's end: its tally
    // light is the picture's (#345).
    let cam1 = video_node_of(&g, "cam1").unwrap();
    g.nodes[cam1].lamp = Some(crate::lamps::Trouble::Missing);
    let lamp = |l: Layer| {
        only(&g, l)
            .nodes
            .iter()
            .find(|n| n.name == "cam1")
            .map(|n| n.lamp.is_some())
    };
    assert_eq!(lamp(Layer::Video), Some(true));
    assert_eq!(lamp(Layer::Intercom), Some(false));
}

#[test]
fn a_machines_frame_takes_the_colour_of_its_worst_row_in_the_view() {
    // Nothing wrong: no colour word, on the frame or on a row. (The rig's
    // hub has a leg in trouble, cam1: put right here; it is `strih`'s
    // trouble in the Intercom view, no other's.)
    let mut g = super::testkit::machine_rig();
    assert_eq!(
        Layer::ALL.map(|l| {
            let v = only(&g, l);
            in_trouble(&v, machine_node_of(&v, "strih").unwrap())
        }),
        [false, false, true]
    );
    for e in g.edges.iter_mut().filter(|e| e.leg.is_some()) {
        e.state = State::Ok;
        e.trouble = None;
    }
    super::machines::rows::settle(&mut g);
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    let tags = node_tags(&s);
    assert!(
        tag_of(&tags, "strih", "machine").starts_with(r#"<g class="node machine" "#),
        "{}",
        tag_of(&tags, "strih", "machine")
    );
    let m = machine_node_of(&a, "strih").unwrap();
    assert_eq!(node_state(&a, m), (State::Ok, "ok".to_owned()));
    assert!(!in_trouble(&a, m));
    // A part off the network is no trouble and no colour, yet said.
    let mut off = super::testkit::machine_rig();
    let desk = node_of(&off, "desk").unwrap();
    off.nodes[desk].kind = NodeKind::Missing;
    off.nodes[desk].lines = ["not on the network".into(), String::new()];
    let m = machine_node_of(&off, "strih").unwrap();
    assert_eq!(
        node_state(&off, m),
        (State::Ok, "ok · 1 of 4 parts offline".to_owned())
    );
    // Every part off: not on the network.
    let daw = machine_node_of(&off, "daw").unwrap();
    for r in rows_of(&off, daw) {
        off.nodes[r].kind = NodeKind::Missing;
        off.nodes[r].lines = ["not on the network".into(), String::new()];
    }
    assert_eq!(
        node_state(&off, daw),
        (State::Unknown, "not on the network".to_owned())
    );

    // The hub warns: its row says so and the frame is amber, on its own
    // view; the others, which do not show it, stay calm.
    let mut g = super::testkit::machine_rig();
    for e in g.edges.iter_mut().filter(|e| e.leg.is_some()) {
        e.state = State::Ok;
        e.trouble = None;
    }
    super::machines::rows::settle(&mut g);
    let hub = service_node_of(&g, "10.9.9.9:8790").unwrap();
    g.nodes[hub].health = Some(State::Warn);
    g.nodes[hub].lines[1] = "warn".into();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let s = svg(&v, &layout(&v), None);
        let tags = node_tags(&s);
        let head = tag_of(&tags, "strih", "machine");
        let m = machine_node_of(&v, "strih").unwrap();
        if layer != Layer::Intercom {
            assert!(head.starts_with(r#"<g class="node machine" "#), "{head}");
            assert!(!in_trouble(&v, m), "{layer:?}");
            continue;
        }
        assert!(
            head.starts_with(r#"<g class="node machine warn""#),
            "{head}"
        );
        let row = tag_of(&tags, "10.9.9.9:8790", "row");
        assert!(
            row.starts_with(r#"<g class="node service row warn"#),
            "{row}"
        );
        assert_eq!(
            node_state(&v, m),
            (State::Warn, "intercom-hub 1.0: warn".to_owned())
        );
        assert!(in_trouble(&v, m));
        // Its word on the row, in its colour.
        assert!(
            s.contains(r#"<text class="badge warn" data-testid="map-row-words""#),
            "{s}"
        );
    }
    // A worse row wins; each row in trouble is named, in the rows' order.
    let desk = node_of(&g, "desk").unwrap();
    g.nodes[desk].badge = Some(("clock unlocked".into(), false));
    let m = machine_node_of(&g, "strih").unwrap();
    assert_eq!(
        node_state(&g, m),
        (
            State::Bad,
            "desk: clock unlocked · intercom-hub 1.0: warn".to_owned()
        )
    );
    let a = only(&g, Layer::Audio);
    let m = machine_node_of(&a, "strih").unwrap();
    assert_eq!(
        node_state(&a, m),
        (State::Bad, "desk: clock unlocked".to_owned())
    );
    let show = Show {
        problems: true,
        ..Show::default()
    };
    let s = svg_with(&a, &layout(&a), None, &show);
    let tags = node_tags(&s);
    assert!(
        tag_of(&tags, "strih", "machine").starts_with(r#"<g class="node machine bad" "#),
        "{}",
        tag_of(&tags, "strih", "machine")
    );
    // "Problems only": the machine with no trouble steps back, frame and
    // rows.
    assert!(tag_of(&tags, "daw", "machine").contains(" calm"));
    assert!(tag_of(&tags, "bridge", "row").contains(" calm"));
    assert!(!tag_of(&tags, "desk", "row").contains(" calm"));
    // A row's line in trouble is its machine's trouble too.
    let mut g = super::testkit::machine_rig();
    let k = g
        .edges
        .iter()
        .position(|e| {
            e.sel
                == Sel::Link {
                    from: "player".into(),
                    to: "bridge".into(),
                }
        })
        .unwrap();
    g.edges[k].state = State::Bad;
    // (The hub's cam1 leg, in trouble in the rig, put right: `strih` is
    // fine then in every view.)
    for e in g.edges.iter_mut().filter(|e| e.leg.is_some()) {
        e.state = State::Ok;
        e.trouble = None;
    }
    super::machines::rows::settle(&mut g);
    let a = only(&g, Layer::Audio);
    assert!(in_trouble(&a, machine_node_of(&a, "daw").unwrap()));
    assert!(!in_trouble(&a, machine_node_of(&a, "strih").unwrap()));
}

#[test]
fn a_chosen_or_pointed_machine_brings_its_rows_lines_forward() {
    let g = super::testkit::machine_rig();
    let a = only(&g, Layer::Audio);
    let p = layout(&a);
    let daw = Sel::Machine { name: "daw".into() };
    let s = svg(&a, &p, Some(&daw));
    let tags = node_tags(&s);
    assert!(tag_of(&tags, "daw", "machine").contains(" sel"));
    // Its rows stay bright with it.
    assert!(tag_of(&tags, "bridge", "row").contains(" rel"));
    assert!(tag_of(&tags, "player", "row").contains(" rel"));
    // Its lines are its rows': the player's two, the bridge's two ways.
    let of: Vec<&str> = edge_tags(&s)
        .into_iter()
        .filter(|t| t.split('"').nth(1).unwrap().split(' ').any(|w| w == "of"))
        .collect();
    assert_eq!(of.len(), 4, "{of:?}");
    assert!(of.iter().any(|t| t.contains("#map/link/player/desk")));
    assert!(of.iter().any(|t| t.contains("#map/link/player/bridge")));
    assert_eq!(of.iter().filter(|t| t.contains("#map/bridge/")).count(), 2);
    // The far end of such a line stays bright, with its own frame.
    assert!(tag_of(&tags, "desk", "row").contains(" rel"));
    assert!(tag_of(&tags, "strih", "machine").contains(" rel"));
    assert!(!tag_of(&tags, "gone", "missing").contains(" rel"));
    // A chosen row: the row is marked, its frame stays bright.
    let s = svg(
        &a,
        &p,
        Some(&Sel::Device {
            name: "bridge".into(),
        }),
    );
    let tags = node_tags(&s);
    assert!(tag_of(&tags, "bridge", "row").contains(" sel"));
    assert!(tag_of(&tags, "daw", "machine").contains(" rel"));
    assert!(!tag_of(&tags, "daw", "machine").contains(" sel"));
    // Its head pointed at (the page gives its choice's address): the same
    // lines come forward, and their labels go first.
    let focused = |hover: &str| {
        let show = Show {
            hover: Some(hover.into()),
            ..Show::default()
        };
        let s = svg_with(&a, &p, None, &show);
        let lines = edge_tags(&s)
            .into_iter()
            .filter(|t| {
                t.split('"')
                    .nth(1)
                    .unwrap()
                    .split(' ')
                    .any(|w| w == "focus")
            })
            .count();
        let ranks = labels::ranks(&a, None, Some(hover));
        assert_eq!(
            ranks.iter().filter(|r| **r == labels::Rank::Focus).count(),
            lines,
            "{hover}"
        );
        (lines, s.contains(" focus-on"))
    };
    assert_eq!(focused("#map/machine/daw"), (4, true));
    // A row pointed at: its own lines only.
    assert_eq!(focused("bridge"), (3, true));
    // The head: its row's, the desk's.
    assert_eq!(focused("#map/machine/strih"), (2, true));
    // A row that carries its machine's name (`strih`, the video node) is
    // pointed at as itself; in this view it has no row, so nothing is.
    assert_eq!(focused("strih"), (0, false));
    // A name no box has: nothing pointed at.
    assert_eq!(focused("#map/machine/nobody"), (0, false));
    assert_eq!(pointed(&a, "daw"), Vec::<usize>::new());
    assert_eq!(
        labels::ranks(&a, Some(&daw), None)
            .iter()
            .filter(|r| **r == labels::Rank::Focus)
            .count(),
        4
    );
}

#[test]
fn a_machine_takes_its_own_place_else_its_first_parts_and_its_rows_stand_with_it() {
    let mut g = super::testkit::machine_rig();
    // `daw` has no place of its own: it takes its first part's that has
    // one, in its rows' order (the bridge before the player).
    g.places = vec![
        ("player".into(), "Stage".into()),
        ("bridge".into(), "FOH".into()),
    ];
    let titles = |g: &Graph, layer: Layer| -> Vec<String> {
        layout(&only(g, layer))
            .titles
            .into_iter()
            .map(|t| t.1)
            .collect()
    };
    // The player's own place is no column: the player is a row.
    assert_eq!(titles(&g, Layer::Audio), ["FOH", NO_PLACE]);
    let a = only(&g, Layer::Audio);
    let daw = machine_node_of(&a, "daw").unwrap();
    assert_eq!(place_of(&a, daw), Some("FOH"));
    for r in rows_of(&a, daw) {
        assert_eq!(place_of(&a, r), Some("FOH"));
    }
    assert_eq!(place_of(&a, machine_node_of(&a, "strih").unwrap()), None);
    // A box dropped before `daw` lands before the part whose place it
    // takes: that is the name its place is kept under.
    assert_eq!(placed_as(&a, "daw"), "bridge");
    assert_eq!(placed_as(&a, "strih"), "strih");
    assert_eq!(placed_as(&a, "gone"), "gone");
    // Its place taken away: every place it stands by goes (its parts'), or
    // it would stay where the next part puts it. A box alone: its own.
    assert_eq!(placed_under(&a, "daw"), ["bridge", "player"]);
    assert_eq!(placed_under(&a, "strih"), ["strih"]);
    assert_eq!(placed_under(&a, "gone"), ["gone"]);
    // Every box of the machine says the machine's place and moves it.
    let p = layout(&a);
    let s = svg(&a, &p, None);
    let tags = node_tags(&s);
    for (name, word) in [
        ("daw", "machine"),
        ("bridge", "row"),
        ("player", "row"),
        ("SoundGrid", "asio"),
    ] {
        let t = tag_of(&tags, name, word);
        assert!(t.contains(r#" data-place="FOH""#), "{t}");
        assert!(t.contains(r#" data-drag="daw""#), "{t}");
    }
    // Dragged to a place, the machine has its own (kept by its name): it
    // wins over its parts', the same in every view.
    g.places.push(("daw".into(), "Stage".into()));
    assert_eq!(titles(&g, Layer::Audio), ["Stage", NO_PLACE]);
    assert_eq!(placed_as(&only(&g, Layer::Audio), "daw"), "daw");
    assert_eq!(
        placed_under(&only(&g, Layer::Audio), "daw"),
        ["daw", "bridge", "player"]
    );
    // A machine's name compares case aside (a join may spell it anew): its
    // place is still its own.
    let mut spelled = g.clone();
    let daw = machine_node_of(&spelled, "daw").unwrap();
    spelled.nodes[daw].name = "DAW".into();
    assert_eq!(titles(&spelled, Layer::Audio), ["Stage", NO_PLACE]);
    assert_eq!(placed_as(&only(&spelled, Layer::Audio), "DAW"), "daw");
    // Its exact spelling first: a place stored under the name as it is
    // spelled now is the one a drag writes, so it is the one read.
    spelled.places.insert(0, ("Daw".into(), "FOH".into()));
    spelled.places.push(("DAW".into(), "Regie".into()));
    assert_eq!(placed_as(&only(&spelled, Layer::Audio), "DAW"), "DAW");
    assert_eq!(
        place_of(&spelled, machine_node_of(&spelled, "DAW").unwrap()),
        Some("Regie")
    );
    // A part's place too: taking the machine's place away takes the place
    // a part has under another spelling of its name.
    let mut cased = g.clone();
    cased.places = vec![("PLAYER".into(), "Stage".into())];
    let a = only(&cased, Layer::Audio);
    assert_eq!(
        place_of(&a, machine_node_of(&a, "daw").unwrap()),
        Some("Stage")
    );
    assert_eq!(placed_under(&a, "daw"), ["PLAYER"]);
    // And a box alone: `gone` stands in the place kept under `GONE`.
    cased.places = vec![("GONE".into(), "Attic".into())];
    let a = only(&cased, Layer::Audio);
    let gone = a.nodes.iter().position(|n| n.name == "gone").unwrap();
    assert_eq!(place_of(&a, gone), Some("Attic"));
    assert_eq!(titles(&cased, Layer::Audio), ["Attic", NO_PLACE]);
    // `strih` in a place: on every view it stands there, whichever of its
    // parts the view shows; `daw`'s "Stage" is a place of Audio alone.
    g.places.push(("strih".into(), "Regie".into()));
    assert_eq!(titles(&g, Layer::Audio), ["Stage", "Regie", NO_PLACE]);
    for layer in [Layer::Video, Layer::Intercom] {
        assert_eq!(titles(&g, layer), ["Regie", NO_PLACE], "{layer:?}");
    }
}

#[test]
fn a_machine_stands_in_one_place_in_every_view_also_where_the_part_it_stands_by_is_not_drawn() {
    // SNV 24.12.2026: the PC `resolume-snv` has its place by its
    // Dante device, so Audio had it on stage and Video, which draws no
    // Dante device, under "no place set". Here `strih` by the desk's.
    let mut g = super::testkit::machine_rig();
    g.places = vec![("desk".into(), "Regie".into())];
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let strih = machine_node_of(&v, "strih").unwrap();
        assert_eq!(place_of(&v, strih), Some("Regie"), "{layer:?}");
        assert_eq!(placed_as(&v, "strih"), "desk", "{layer:?}");
        assert_eq!(placed_under(&v, "strih"), ["desk"], "{layer:?}");
        for r in rows_of(&v, strih) {
            assert_eq!(place_of(&v, r), Some("Regie"), "{layer:?}");
        }
    }
}
