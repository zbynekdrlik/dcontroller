//! `readiness.rs`'s tests: the strip's tile, and each entry on its own
//! box, row or line (#294).

use super::*;
use mcontrol_api::ReadyRead;

fn item(name: &str, state: ReadyState, why: &str, kind: ReadKind, target: &str) -> ReadyItem {
    ReadyItem {
        name: name.into(),
        state,
        why: why.into(),
        read: ReadyRead {
            kind,
            target: target.into(),
            pointer: None,
        },
        part_of: None,
        value: None,
    }
}

/// An event set due now: a production runs, or an event is near or runs.
fn set(items: Vec<ReadyItem>) -> Readiness {
    Readiness { items, due: true }
}

/// The same at any other time.
fn week(items: Vec<ReadyItem>) -> Readiness {
    Readiness { items, due: false }
}

/// What the strip says of `r` on a Map that draws none of it: name, words,
/// link.
fn told(r: &Readiness) -> Vec<(String, String, String)> {
    let all = due(r, &Graph::default());
    assert!(all.iter().all(|x| x.bad));
    all.into_iter().map(|x| (x.name, x.words, x.hash)).collect()
}

#[test]
fn no_event_set_and_all_ready_is_no_tile() {
    assert!(tile(&Readiness::default()).is_none());
    let r = week(vec![
        item("cam4", ReadyState::Ok, "answers", ReadKind::Video, "cam4"),
        item(
            "desk",
            ReadyState::Ok,
            "on the Dante network",
            ReadKind::Device,
            "desk",
        ),
    ]);
    assert_eq!(tile(&r), None);
    assert_eq!(told(&set(r.items)), []);
}

#[test]
fn the_due_events_troubles_are_each_said_by_itself_in_words_with_its_place() {
    let r = set(vec![
        item(
            "resolume-pp",
            ReadyState::Ok,
            "on the Dante network",
            ReadKind::Device,
            "songplayer-pp",
        ),
        item(
            "stage display",
            ReadyState::Off,
            "no answer: connection refused",
            ReadKind::Service,
            "10.77.8.50:8792",
        ),
        item(
            "shading notebook",
            ReadyState::Idle,
            "/panels/grading-pp/live is false, wanted true",
            ReadKind::Service,
            "strih-pp:8770",
        ),
        item(
            "resolume-pp graphics",
            ReadyState::Idle,
            "no frames received in the newest read",
            ReadKind::VideoLine,
            "ndi:strih-pp:CG-obs",
        ),
    ]);
    let said = told(&r);
    let said: Vec<(&str, &str, &str)> = said
        .iter()
        .map(|(n, w, h)| (n.as_str(), w.as_str(), h.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "stage display",
                "no answer: connection refused",
                "#map/service/10.77.8.50%3A8792"
            ),
            // A status's path says nothing to an operator: in the hover.
            (
                "shading notebook",
                "not working",
                "#map/service/strih-pp%3A8770"
            ),
            (
                "resolume-pp graphics",
                "no frames received in the newest read",
                "#map/video/ndi%3Astrih-pp%3ACG-obs"
            ),
        ]
    );
    assert_eq!(
        due(&r, &Graph::default())[1].hover,
        "shading notebook not working: /panels/grading-pp/live is false, wanted true"
    );
    // While it is due no tile counts them, at any other time none is said.
    assert_eq!(tile(&r), None);
    assert_eq!(told(&week(r.items)), []);
}

#[test]
fn a_services_reason_is_said_without_what_is_no_words() {
    for (why, words) in [
        (
            "health bad: the picture is black (luma p99 0)",
            "the picture is black",
        ),
        (
            "no answer: connection refused",
            "no answer: connection refused",
        ),
        ("(x)", "(x)"),
        ("health bad: (x)", "(x)"),
        ("2 of 3 (all) sources off", "2 of 3 (all) sources off"),
        (
            "no answer: No route to host (os error 113)",
            "no answer: No route to host",
        ),
        // A part's own words are said whole (#454): only a measure goes.
        (
            "kamera nemá zapojený kábel (USB-C)",
            "kamera nemá zapojený kábel (USB-C)",
        ),
        ("no lock (mode ACQ)", "no lock (mode ACQ)"),
        ("", ""),
    ] {
        assert_eq!(plain(why), words);
    }
}

#[test]
fn on_any_other_day_the_tile_is_grey_with_a_count_and_no_box_is_coloured() {
    // Owner 24.12.2026 (#345): "vzdy ked tam pridem prvy dojem je nic
    // nefunguje": what is off between two events is no fault.
    let r = Readiness {
        due: false,
        ..set(vec![
            item("desk", ReadyState::Off, "off", ReadKind::Device, "desk"),
            item("cam", ReadyState::Idle, "x", ReadKind::Video, "cam1"),
            item("tv", ReadyState::Ok, "", ReadKind::Device, "tv"),
        ])
    };
    let t = tile(&r).unwrap();
    assert_eq!((t.class, t.words.as_str()), ("idle", "2 not ready"));
    assert_eq!(t.hover, "desk off: off\ncam not working: x");
    let calm = rig();
    let mut g = rig();
    with_readiness(&mut g, &r);
    assert!(g.nodes.iter().all(|n| n.ready.is_empty()));
    assert_eq!(map::testkit::wrong(&g), map::testkit::wrong(&calm));
    with_readiness(&mut g, &Readiness { due: true, ..r });
    assert!(g.nodes.iter().any(|n| !n.ready.is_empty()));
}

#[test]
fn reads_that_keep_failing_are_an_amber_tile_never_a_ready_event() {
    let off = item(
        "stage display",
        ReadyState::Off,
        "not on the Dante network",
        ReadKind::Device,
        "stage-pp",
    );
    let failed = || Err::<Readiness, String>("server answered 500".into());
    // A good answer, then one failed read (a server restart): the
    // good answer's tile stays.
    let now = Now::default().after(Ok(week(vec![off.clone()])));
    let one = now.after(failed());
    assert_eq!(one.tile().unwrap().words, "1 not ready");
    // Two in a row: amber, with the error.
    let two = one.after(failed());
    let t = two.tile().unwrap();
    assert_eq!(
        (t.id, t.class, t.words.as_str()),
        ("tile-event", "warn", "not read: server answered 500")
    );
    // Read again: its words again, the misses gone.
    let back = two.after(Ok(week(vec![off.clone()])));
    assert_eq!(
        (back.misses, back.tile().unwrap().words.as_str()),
        (0, "1 not ready")
    );
    // The same while the event is due, whose troubles need no tile.
    let live = Now::default().after(Ok(set(vec![off]))).after(failed());
    assert_eq!(live.tile(), None);
    assert_eq!(live.after(failed()).tile().unwrap().class, "warn");
    // Never read at all: amber after the same two.
    assert!(Now::default().after(failed()).tile().is_none());
    assert_eq!(
        Now::default()
            .after(failed())
            .after(failed())
            .tile()
            .unwrap()
            .class,
        "warn"
    );
    // A box with no event set never shows the tile, failing or not.
    let none = Now::default().after(Ok(Readiness::default()));
    assert!(none.tile().is_none());
    assert!(
        none.after(failed())
            .after(failed())
            .after(failed())
            .tile()
            .is_none()
    );
}

#[test]
fn the_tile_links_the_first_one_as_its_box_on_the_map() {
    let first = |kind: ReadKind, target: &str| {
        let r = set(vec![item("x", ReadyState::Off, "off", kind, target)]);
        let said = told(&r)[0].2.clone();
        // The grey tile of any other time links the same.
        assert_eq!(tile(&week(r.items)).unwrap().href, said);
        said
    };
    assert_eq!(first(ReadKind::Device, "stage-pp"), "#map/device/stage-pp");
    assert_eq!(first(ReadKind::Video, "cam4"), "#map/device/cam4");
    assert_eq!(
        first(ReadKind::VideoLine, "ndi:strih-pp:CG-obs"),
        "#map/video/ndi%3Astrih-pp%3ACG-obs"
    );
    // A wired link is read on its switch port.
    assert_eq!(first(ReadKind::Link, "10.77.9.63"), "#switches");
    // Each hash is one the Map reads back as that box or line.
    assert_eq!(
        Sel::from_hash(&first(ReadKind::VideoLine, "ndi:strih-pp:CG-obs")),
        Some(Sel::Video {
            id: "ndi:strih-pp:CG-obs".into()
        })
    );
    assert_eq!(
        Sel::from_hash(&first(ReadKind::Service, "10.77.8.50:8792")),
        Some(Sel::Service {
            id: "10.77.8.50:8792".into()
        })
    );
}

// ---- Each entry on its own box or line (#294, owner 18.12.2026: with
// the rig on, the Map says each missing machine where it stands). The
// rig fixture: Dante devices desk, player, bridge and the absent
// `gone`; video nodes cam1, cam2, strih with lines v1 (cam1) and v2
// (cam2); services vdisplay 10.0.7.21:9000 (under desk) and the
// intercom hub 10.9.9.9:8790. ----

use crate::map::machines::rows;
use crate::map::testkit::{machine_rig_with, need, rig, says};
use crate::map::{Layer, NodeKind};

/// The event set's entries on `g`, as the page puts its answer.
fn put(g: &mut Graph, items: &[ReadyItem]) {
    with_readiness(g, &set(items.to_vec()));
}

fn rig_with(items: &[ReadyItem]) -> Graph {
    let mut g = rig();
    put(&mut g, items);
    g
}

const TV: &str = r#"/stage_displays/tv1/health is "bad", wanted "ok""#;

#[test]
fn each_kind_of_read_lands_on_its_own_box_bad_with_its_words() {
    let g = rig_with(&[
        // The stage display: presenter answers, its own health ok, the
        // TV's field not as the event needs it.
        item(
            "stage display",
            ReadyState::Idle,
            TV,
            ReadKind::Service,
            "10.9.9.9:8790",
        ),
        item(
            "mixer",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "DESK",
        ),
        item(
            "stage",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "gone",
        ),
        item(
            "cam1",
            ReadyState::Off,
            "not read: timed out",
            ReadKind::Video,
            "cam1",
        ),
    ]);
    // A cameraman's screen stands on its camera's box.
    let screen = rig_with(&[item(
        "cam1 screen",
        ReadyState::Off,
        "no monitor connected",
        ReadKind::Screen,
        "cam1",
    )]);
    assert_eq!(
        map::node_state(&screen, map::video_node_of(&screen, "cam1").unwrap()),
        (State::Bad, "cam1 screen: no monitor connected".to_owned())
    );
    let hub = map::service_node_of(&g, "10.9.9.9:8790").unwrap();
    let desk = map::node_of(&g, "desk").unwrap();
    let gone = map::node_of(&g, "gone").unwrap();
    let cam1 = map::video_node_of(&g, "cam1").unwrap();
    assert_eq!(g.nodes[hub].health, Some(State::Ok), "its own health stays");
    assert_eq!(
        map::node_state(&g, hub),
        (State::Bad, "stage display: not working".to_owned())
    );
    assert_eq!(
        map::node_state(&g, desk),
        (State::Bad, "mixer: not on the Dante network".to_owned())
    );
    // A status's path and value say nothing to an operator (#345): the
    // state's word on the box, the whole why in its hover.
    assert_eq!(g.nodes[hub].ready[0].whole, format!("stage display: {TV}"));
    // An absent device is its box too (no colour of its own before).
    assert_eq!(g.nodes[gone].kind, NodeKind::Missing);
    assert_eq!(
        map::node_state(&g, gone),
        (State::Bad, "stage: not on the Dante network".to_owned())
    );
    assert_eq!(
        map::node_state(&g, cam1),
        (State::Bad, "cam1: not read: timed out".to_owned())
    );
    for (i, n) in g.nodes.iter().enumerate() {
        assert_eq!(
            n.ready.is_empty(),
            ![hub, desk, gone, cam1].contains(&i),
            "{}",
            n.name
        );
        assert!(map::in_trouble(&g, i) || n.ready.is_empty(), "{}", n.name);
    }
    // Idle (answers, not doing its job) is as bad as off: the event
    // needs it. A judge with no why says the state's word.
    let g = rig_with(&[item("cam2", ReadyState::Idle, "", ReadKind::Video, "cam2")]);
    let cam2 = map::video_node_of(&g, "cam2").unwrap();
    assert_eq!(
        map::node_state(&g, cam2),
        (State::Bad, "cam2: not working".to_owned())
    );
}

#[test]
fn a_box_already_in_trouble_takes_the_worse_and_says_both() {
    let mut g = rig();
    let cam1 = map::video_node_of(&g, "cam1").unwrap();
    let desk = map::node_of(&g, "desk").unwrap();
    let hub = map::service_node_of(&g, "10.9.9.9:8790").unwrap();
    g.nodes[cam1].capture = Some(("capture 2 lost".into(), State::Warn));
    g.nodes[desk].badge = Some(("clock unlocked".into(), false));
    g.nodes[hub].health = Some(State::Warn);
    put(
        &mut g,
        &[
            item(
                "cam1",
                ReadyState::Idle,
                "health bad: black",
                ReadKind::Video,
                "cam1",
            ),
            item("mixer", ReadyState::Off, "off", ReadKind::Device, "desk"),
            // Two TVs of one presenter: both on its box, in order.
            item(
                "stage",
                ReadyState::Idle,
                TV,
                ReadKind::Service,
                "10.9.9.9:8790",
            ),
            item(
                "lobby",
                ReadyState::Off,
                "no answer",
                ReadKind::Service,
                "10.9.9.9:8790",
            ),
        ],
    );
    assert_eq!(
        map::node_state(&g, cam1),
        (
            State::Bad,
            "cam1: health bad: black · capture 2 lost".to_owned()
        )
    );
    assert_eq!(
        map::node_state(&g, desk),
        (State::Bad, "mixer: off · clock unlocked".to_owned())
    );
    // A bare state word ("warn") says nothing more.
    assert_eq!(
        map::node_state(&g, hub),
        (
            State::Bad,
            "stage: not working · lobby: no answer".to_owned()
        )
    );
    // A service that does not answer: its entry says it, the word
    // "unreachable" is not said again (its row's word says it).
    let mut g = rig();
    let hub = map::service_node_of(&g, "10.9.9.9:8790").unwrap();
    g.nodes[hub].unreachable = true;
    put(
        &mut g,
        &[item(
            "intercom",
            ReadyState::Off,
            "no answer",
            ReadKind::Service,
            "10.9.9.9:8790",
        )],
    );
    assert_eq!(
        map::node_state(&g, hub),
        (State::Bad, "intercom: no answer".to_owned())
    );
}

#[test]
fn a_video_line_is_bad_with_its_why_and_a_line_already_bad_keeps_its_own_words() {
    let why = "no frames received in the newest read";
    let mut g = rig();
    let at = |g: &Graph, id: &str| {
        g.edges
            .iter()
            .position(|e| e.sel == Sel::Video { id: id.into() })
            .unwrap()
    };
    let (v1, v2) = (at(&g, "v1"), at(&g, "v2"));
    g.edges[v1].state = State::Bad;
    g.edges[v1].words = Some("25 fps".into());
    g.edges[v1].trouble = Some("25 fps".into());
    let title = g.edges[v2].title.clone();
    assert!(g.edges[v2].state < State::Bad);
    put(
        &mut g,
        &[
            item("graphics", ReadyState::Idle, why, ReadKind::VideoLine, "v2"),
            item(
                "cam1 line",
                ReadyState::Off,
                "not reported for 45 s",
                ReadKind::VideoLine,
                "v1",
            ),
        ],
    );
    let e = &g.edges[v2];
    assert_eq!(
        (e.state, e.words.as_deref(), e.wrong()),
        (State::Bad, Some(why), Some(why))
    );
    assert_eq!(e.title, format!("{title} · graphics: {why}"));
    let e = &g.edges[v1];
    assert_eq!((e.state, e.words.as_deref()), (State::Bad, Some("25 fps")));
    assert!(e.title.ends_with(" · cam1 line: not reported for 45 s"));
    // No box takes a line's entry; the strip names the line with its words.
    assert!(g.nodes.iter().all(|n| n.ready.is_empty()));
    assert!(map::testkit::wrong(&g).contains(&(
        "cam2 → strih".to_owned(),
        why.to_owned(),
        State::Bad
    )));
    // Drawn on the Video view: red, its why on its label.
    let v = map::only(&g, Layer::Video);
    let svg = map::svg(&v, &map::layout(&v), None);
    assert!(
        svg.contains(&format!(r#"<tspan class="trouble bad">{why}</tspan>"#)),
        "{svg}"
    );
}

#[test]
fn an_entry_ok_or_one_the_map_draws_nothing_for_changes_nothing() {
    let before = rig();
    let mut g = before.clone();
    put(
        &mut g,
        &[
            item(
                "hub",
                ReadyState::Ok,
                "answers, health ok",
                ReadKind::Service,
                "10.9.9.9:8790",
            ),
            item(
                "mixer",
                ReadyState::Ok,
                "on the Dante network",
                ReadKind::Device,
                "desk",
            ),
            item("cam1", ReadyState::Ok, "answers", ReadKind::Video, "cam1"),
            item(
                "line",
                ReadyState::Ok,
                "30 frames received",
                ReadKind::VideoLine,
                "v1",
            ),
            // Not on the Map: no box, no line of that kind and name.
            item(
                "tv",
                ReadyState::Off,
                "no answer",
                ReadKind::Service,
                "10.1.1.1:80",
            ),
            item(
                "pc",
                ReadyState::Off,
                "not on the Dante network",
                ReadKind::Device,
                "nobody",
            ),
            item(
                "cam9",
                ReadyState::Off,
                "not in the video node list",
                ReadKind::Video,
                "cam9",
            ),
            item(
                "graphics",
                ReadyState::Off,
                "no video node reports it",
                ReadKind::VideoLine,
                "v9",
            ),
            // A leg's own box (screen-1) or an ASIO side is no device and
            // no video node.
            item(
                "screen",
                ReadyState::Off,
                "not on the Dante network",
                ReadKind::Device,
                "screen-1",
            ),
            item(
                "soundgrid",
                ReadyState::Off,
                "not in the video node list",
                ReadKind::Video,
                "SoundGrid",
            ),
        ],
    );
    assert_eq!(g, before);
}

#[test]
fn an_entry_lands_on_the_box_its_tiles_link_chooses() {
    // A device or a video node is one choice on the Map (`Sel::Device`, a
    // video node named like a Dante device is that device's box): the
    // entry goes where a click on the strip's tile goes.
    let r = |kind, target: &str| set(vec![item("x", ReadyState::Off, "off", kind, target)]);
    for (kind, target, at) in [
        (ReadKind::Device, "cam1", "cam1"),
        (ReadKind::Video, "desk", "desk"),
        (ReadKind::Device, "GONE", "gone"),
        (ReadKind::Service, "10.0.7.21:9000", "10.0.7.21:9000"),
    ] {
        let mut g = rig();
        with_readiness(&mut g, &r(kind, target));
        let marked: Vec<&str> = g
            .nodes
            .iter()
            .filter(|n| !n.ready.is_empty())
            .map(|n| n.name.as_str())
            .collect();
        assert_eq!(marked, [at], "{kind:?} {target}");
        let hash = due(&r(kind, target), &g)[0].hash.clone();
        assert_eq!(
            map::chosen_box(&g, Sel::from_hash(&hash).as_ref()).map(|b| g.nodes[b].name.as_str()),
            Some(at),
            "{kind:?} {target}"
        );
    }
}

#[test]
fn a_lone_box_says_it_whole_under_its_name_and_in_its_hover() {
    let words = "stage display: not on the Dante network";
    let g = rig_with(&[item(
        "stage display",
        ReadyState::Off,
        "not on the Dante network",
        ReadKind::Device,
        "gone",
    )]);
    let a = map::only(&g, Layer::Audio);
    let svg = map::svg(&a, &map::layout(&a), None);
    assert!(
        svg.contains(r#"<g class="node missing bad" data-testid="map-node" data-node="gone""#),
        "{svg}"
    );
    assert!(
        svg.contains(r#"data-testid="map-node-ready""#)
            && says(&svg, "stage display: not on the Dante network"),
        "{svg}"
    );
    assert!(
        svg.contains(&format!(
            r##"data-sel="#map/device/gone"><title>{}</title>"##,
            map::esc(&format!("gone · not on the network\n{words}"))
        )),
        "{svg}"
    );
    assert_eq!(svg.matches(r#"data-testid="map-node-ready""#).count(), 1);
    // A box with none says nothing of it.
    let svg = map::svg(
        &map::only(&rig(), Layer::Audio),
        &map::layout(&map::only(&rig(), Layer::Audio)),
        None,
    );
    assert!(!svg.contains("map-node-ready"), "{svg}");
}

#[test]
fn a_pc_row_says_it_in_red_under_its_row_and_its_frame_is_bad() {
    // The vdisplay under the desk is a row of `strih`, switched off,
    // and the event needs it (its row read before the machines, as the
    // page does).
    let g = machine_rig_with(|g| {
        let vd = map::service_node_of(g, "10.0.7.21:9000").unwrap();
        g.nodes[vd].off = true;
        put(
            g,
            &[item(
                "screen",
                ReadyState::Off,
                "switched off",
                ReadKind::Service,
                "10.0.7.21:9000",
            )],
        );
    });
    let vd = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
    let m = map::machine_node_of(&g, "strih").unwrap();
    assert_eq!(map::machine_of(&g, vd), Some(m));
    assert_eq!(rows::row_word(&g, vd), ("off".to_owned(), State::Bad));
    assert_eq!(rows::shown_state(&g, vd), State::Bad);
    let under: Vec<rows::Under> = rows::entries(&g, m)
        .into_iter()
        .find(|e| e.node == vd)
        .unwrap()
        .under;
    assert_eq!(
        under,
        [rows::Under {
            state: State::Bad,
            text: "screen: switched off".into()
        }]
    );
    let (state, words) = map::node_state(&g, m);
    assert_eq!(state, State::Bad);
    assert!(
        words.contains("vdisplay 1.0: screen: switched off"),
        "{words}"
    );
    assert!(map::in_trouble(&g, m));
    // Drawn: the row red (its word, the line under it), its dot still
    // hollow (it is off), the frame red, the words whole in its hover.
    let a = map::only(&g, Layer::Video);
    let svg = map::svg(&a, &map::layout(&a), None);
    let row = svg
        .split("<g ")
        .find(|t| t.contains(r#"data-node="10.0.7.21:9000""#) && t.contains(" row"))
        .unwrap();
    let classes: Vec<&str> = row.split('"').nth(1).unwrap().split(' ').collect();
    assert_eq!(classes, ["node", "service", "row", "bad", "off"], "{row}");
    assert!(row.contains(r#"<circle class="dot off""#), "{row}");
    assert!(
        row.contains(r#"<text class="badge bad" data-testid="map-row-words""#)
            && row.contains(">off</text>"),
        "{row}"
    );
    assert!(
        row.contains(r#"<text class="why bad" data-testid="map-row-why""#)
            && says(row, "screen: switched off"),
        "{row}"
    );
    assert!(row.contains("screen: switched off</title>"), "{row}");
    assert!(svg.contains(r#"<g class="node machine bad""#), "{svg}");
}

#[test]
fn a_row_off_or_offline_is_grey_until_the_event_needs_it() {
    let mut g = rig();
    let gone = map::node_of(&g, "gone").unwrap();
    let vd = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
    for name in ["van", "rack"] {
        g.nodes.push(map::Node::new(
            name,
            NodeKind::Machine,
            [String::new(), String::new()],
        ));
    }
    let (van, rack) = (g.nodes.len() - 2, g.nodes.len() - 1);
    g.nodes[vd].of = Some(van);
    g.nodes[vd].off = true;
    g.nodes[gone].of = Some(rack);
    assert_eq!(rows::row_word(&g, vd), ("off".to_owned(), State::Unknown));
    assert_eq!(
        rows::row_word(&g, gone),
        ("offline".to_owned(), State::Unknown)
    );
    assert_eq!(
        crate::map::testkit::summary(&g, van),
        ("off".to_owned(), "off")
    );
    assert!(!map::in_trouble(&g, rack));
    g.nodes[vd].ready = vec![need("off", "screen: switched off")];
    g.nodes[gone].ready = vec![need("off", "stage: not on the Dante network")];
    assert_eq!(rows::row_word(&g, vd), ("off".to_owned(), State::Bad));
    assert_eq!(rows::row_word(&g, gone), ("offline".to_owned(), State::Bad));
    // Every row off: the head says "off", red.
    assert_eq!(
        crate::map::testkit::summary(&g, van),
        ("off".to_owned(), "bad")
    );
    assert!(map::in_trouble(&g, rack));
    assert_eq!(
        rows::entries(&g, rack)[0].under,
        [rows::Under {
            state: State::Bad,
            text: "stage: not on the Dante network".into()
        }]
    );
}

#[test]
fn the_boxes_follow_the_answer_the_tile_shows() {
    let r = set(vec![item(
        "tv",
        ReadyState::Off,
        "off",
        ReadKind::Device,
        "tv",
    )]);
    let failed = || Err::<Readiness, String>("server answered 500".into());
    let now = Now::default().after(Ok(r.clone()));
    assert_eq!(now.shown(), Some(&r));
    // One failed read (a server restart) keeps it, as the tile does.
    let one = now.after(failed());
    assert_eq!(one.shown(), Some(&r));
    // Two: the tile says "not read", and no box keeps an old entry.
    let two = one.after(failed());
    assert_eq!(two.shown(), None);
    assert_eq!(two.tile().unwrap().words, "not read: server answered 500");
    assert_eq!(two.after(Ok(r.clone())).shown(), Some(&r));
    assert_eq!(Now::default().shown(), None);
}

/// The opening tag of box `name` in a drawing (`row`: a machine's row of
/// that name, else a box that is no row and no machine head).
fn tag<'a>(svg: &'a str, name: &str, row: bool) -> &'a str {
    svg.match_indices(r#"<g class="node"#)
        .map(|(i, _)| &svg[i..i + svg[i..].find('>').unwrap()])
        .find(|t| {
            let classes: Vec<&str> = t.split('"').nth(1).unwrap().split(' ').collect();
            t.contains(&format!(r#"data-node="{name}""#))
                && classes.contains(&"row") == row
                && !classes.contains(&"machine")
        })
        .unwrap_or_else(|| panic!("no box {name}"))
}

fn classes(tag: &str) -> Vec<&str> {
    tag.split('"').nth(1).unwrap().split(' ').collect()
}

#[test]
fn every_kind_of_box_and_row_the_event_needs_is_bad_in_every_view_that_has_it() {
    // One look (#213): an entry is a box's own trouble through
    // `node_state`, the same for every kind; no class or look of its own.
    for (name, layer) in [
        ("desk", Layer::Audio),
        ("gone", Layer::Audio),
        ("cam1", Layer::Video),
        ("10.9.9.9:8790", Layer::Intercom),
        ("10.0.7.21:9000", Layer::Video),
    ] {
        let mut g = rig();
        let i = g.nodes.iter().position(|n| n.name == name).unwrap();
        g.nodes[i].ready = vec![need("off", &format!("{name}: off"))];
        let v = map::only(&g, layer);
        let svg = map::svg(&v, &map::layout(&v), None);
        let t = tag(&svg, name, false);
        assert!(classes(t).contains(&"bad"), "{name}: {t}");
        assert_eq!(
            classes(t).iter().filter(|c| **c == "bad").count(),
            1,
            "{name}: {t}"
        );
    }
    // Every kind of row (a Dante device, a video node, a service, a
    // service under a device): the row and its frame, in the view it
    // stands in (#345).
    for (name, layer) in [
        ("desk", Layer::Audio),
        ("strih", Layer::Video),
        ("10.9.9.9:8790", Layer::Intercom),
        ("10.0.7.21:9000", Layer::Video),
    ] {
        let g = machine_rig_with(|g| {
            let i = g.nodes.iter().position(|n| n.name == name).unwrap();
            g.nodes[i].ready = vec![need("off", &format!("{name}: off"))];
        });
        let v = map::only(&g, layer);
        let svg = map::svg(&v, &map::layout(&v), None);
        assert!(classes(tag(&svg, name, true)).contains(&"bad"), "{name}");
        assert!(
            svg.contains(r#"<g class="node machine bad" data-testid="map-node" data-node="strih""#),
            "{name}"
        );
        assert!(
            says(&svg, &format!("{name}: off")),
            "{name}: its words under its row"
        );
    }
}

#[test]
fn a_rows_word_is_the_entrys_while_it_is_fine_else_its_own_and_its_problem_is_said_once() {
    // As the server says them (`crates/server/src/readiness.rs`): a
    // pointer's field not as wanted (idle) on a service that answers, its
    // health bad with no pointer (idle, its first problem), no answer
    // (off, the service unreachable).
    const HDMI: &str = "/screens/HDMI-A-1/connected is false, wanted true";
    let rows_of = |own: State, problem: &str, unreachable: bool, why: &str| {
        let g = machine_rig_with(|g| {
            let vd = map::service_node_of(g, "10.0.7.21:9000").unwrap();
            g.nodes[vd].health = Some(own);
            g.nodes[vd].lines[1] = problem.into();
            g.nodes[vd].unreachable = unreachable;
            let state = if unreachable {
                ReadyState::Off
            } else {
                ReadyState::Idle
            };
            put(
                g,
                &[item(
                    "screen",
                    state,
                    why,
                    ReadKind::Service,
                    "10.0.7.21:9000",
                )],
            );
        });
        let vd = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
        let m = map::machine_node_of(&g, "strih").unwrap();
        let under: Vec<(State, String)> = rows::entries(&g, m)
            .into_iter()
            .find(|e| e.node == vd)
            .unwrap()
            .under
            .into_iter()
            .map(|u| (u.state, u.text))
            .collect();
        (rows::row_word(&g, vd), under)
    };
    let s = |t: &str| t.to_owned();
    // Fine of its own (a presenter whose stage TV is off is no fault of
    // the presenter's): the entry's word.
    assert_eq!(
        rows_of(State::Ok, "ok", false, HDMI),
        (
            (s("not working"), State::Bad),
            vec![(State::Bad, s("screen: not working"))]
        )
    );
    // A warning or a fault of its own: its own word, its problem on a line
    // of its own in its own colour, so neither cuts the other.
    assert_eq!(
        rows_of(State::Warn, "1 receiver late", false, HDMI),
        (
            (s("warning"), State::Bad),
            vec![
                (State::Bad, s("screen: not working")),
                (State::Warn, s("1 receiver late"))
            ]
        )
    );
    assert_eq!(
        rows_of(State::Bad, "NDI source not found", false, HDMI).0,
        (s("fault"), State::Bad)
    );
    // The entry's why is its own first problem: said once.
    assert_eq!(
        rows_of(
            State::Bad,
            "NDI source not found",
            false,
            "health bad: NDI source not found"
        ),
        (
            (s("fault"), State::Bad),
            vec![(State::Bad, s("screen: health bad: NDI source not found"))]
        )
    );
    // Not answering: its word says so, the entry under it once, without
    // "unreachable" again.
    assert_eq!(
        rows_of(
            State::Bad,
            "no answer: connection refused",
            true,
            "no answer: connection refused"
        ),
        (
            (s("not answering"), State::Bad),
            vec![(State::Bad, s("screen: no answer: connection refused"))]
        )
    );
}

#[test]
fn a_lone_boxs_hover_says_what_it_is_and_its_entrys_whole_why() {
    const HDMI: &str = "/screens/HDMI-A-1/connected is false, wanted true";
    let hover = |g: &Graph, layer: Layer, name: &str| {
        let v = map::only(g, layer);
        let svg = map::svg(&v, &map::layout(&v), None);
        let at = svg.find(&format!(r#"data-node="{name}""#)).unwrap();
        let from = at + svg[at..].find("<title>").unwrap() + "<title>".len();
        let to = from + svg[from..].find("</title>").unwrap();
        svg[from..to].to_owned()
    };
    let vdisplay = |own: State, problem: &str, why: &str| {
        let mut g = rig();
        let vd = map::service_node_of(&g, "10.0.7.21:9000").unwrap();
        g.nodes[vd].health = Some(own);
        g.nodes[vd].lines[1] = problem.into();
        put(
            &mut g,
            &[item(
                "screen",
                ReadyState::Idle,
                why,
                ReadKind::Service,
                "10.0.7.21:9000",
            )],
        );
        hover(&g, Layer::Video, "10.0.7.21:9000")
    };
    // Its app, its own problem, then the entry with the status's path and
    // value, which the box itself does not say.
    assert_eq!(
        vdisplay(State::Warn, "NDI source not found", HDMI),
        map::esc(&format!(
            "10.0.7.21:9000 · vdisplay 1.0 · NDI source not found\nscreen: {HDMI}"
        ))
    );
    assert_eq!(
        vdisplay(
            State::Bad,
            "NDI source not found",
            "health bad: NDI source not found"
        ),
        map::esc(
            "10.0.7.21:9000 · vdisplay 1.0 · NDI source not found\nscreen: health bad: NDI source not found"
        )
    );
    assert_eq!(
        vdisplay(State::Ok, "ok", HDMI),
        map::esc(&format!(
            "10.0.7.21:9000 · vdisplay 1.0 · ok\nscreen: {HDMI}"
        ))
    );
    // An absent receiver (its box kept with its subscriptions).
    let mut g = rig();
    let desk = map::node_of(&g, "desk").unwrap();
    g.nodes[desk].kind = NodeKind::Missing;
    g.nodes[desk].lines = ["not on the network".into(), "last seen 2 min ago".into()];
    put(
        &mut g,
        &[item(
            "mixer",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "desk",
        )],
    );
    assert_eq!(
        hover(&g, Layer::Audio, "desk"),
        map::esc(
            "desk · not on the network · last seen 2 min ago\nmixer: not on the Dante network"
        )
    );
    // A box with nothing more to say adds nothing.
    let mut g = rig();
    put(
        &mut g,
        &[item(
            "cam1",
            ReadyState::Off,
            "not read: timed out",
            ReadKind::Video,
            "cam1",
        )],
    );
    assert_eq!(
        hover(&g, Layer::Video, "cam1"),
        "cam1 · video · cambox\ncam1: not read: timed out"
    );
}

#[test]
fn a_state_s_word_is_said_and_its_place_stands_in_the_hover() {
    // SNV, 31.12.2026 (#454): "cam3 shading control not working" said not why.
    let whole = "/cameras/cam3/control is \"relay-unreachable\", wanted \"ok\"";
    let with = |why: &str, pointer: &str, value: &str| {
        let mut i = item(
            "cam3 shading control",
            ReadyState::Idle,
            why,
            ReadKind::Service,
            "strih:8770",
        );
        i.read.pointer = Some(pointer.into());
        i.value = Some(value.into());
        i
    };
    let i = with(whole, "/cameras/cam3/control", "relay-unreachable");
    let need = Need::of(&i);
    assert_eq!(need.says, "cam3 shading control: relay unreachable");
    assert_eq!(need.whole, format!("cam3 shading control: {whole}"));
    let said = due(&set(vec![i]), &Graph::default());
    assert_eq!(said[0].words, "relay unreachable");
    assert!(said[0].hover.ends_with(whole), "{}", said[0].hover);
    // The part's own words come first, whole.
    let own = "disk (/srv/rec) is full (98 %)";
    let need = Need::of(&with(own, "/disks/rec/state", "full"));
    assert_eq!(need.says, format!("cam3 shading control: {own}"));
    // Own words that begin with a path are no place in the status.
    let own = "/srv/rec is full";
    let need = Need::of(&with(own, "/disks/rec/state", "full"));
    assert_eq!(need.says, format!("cam3 shading control: {own}"));
    // A health's word says no more than the state does.
    let bad = "/tv/3/health is \"bad\", wanted \"ok\"";
    let need = Need::of(&with(bad, "/tv/3/health", "bad"));
    assert_eq!(need.says, "cam3 shading control: not working");
}

#[test]
fn what_hangs_on_an_entry_that_is_not_ok_is_named_nowhere_but_in_the_hover() {
    // PP, 30.12.2026 (#454): cam1 and cam4 were off, and so was their
    // shading control, which the strih's service answers for.
    let camera = |name| {
        let why = "health bad: the picture is black";
        item(name, ReadyState::Idle, why, ReadKind::Service, "cam4:8896")
    };
    let mut control = item(
        "cam4 shading control",
        ReadyState::Idle,
        "/cameras/cam4/control is \"no-camera-link\", wanted \"ok\"",
        ReadKind::Service,
        "strih-pp:8770",
    );
    control.part_of = Some("cam4".into());
    let r = set(vec![camera("cam4"), control.clone()]);
    let said = due(&r, &Graph::default());
    assert_eq!(told(&r).len(), 1);
    assert_eq!(
        (said[0].name.as_str(), said[0].words.as_str()),
        ("cam4", "the picture is black")
    );
    let control_says = "cam4 shading control not working: /cameras/cam4/control is";
    assert!(
        said[0].hover.starts_with(&format!(
            "cam4 not working: health bad: the picture is black\n{control_says}"
        )),
        "{}",
        said[0].hover
    );
    let t = tile(&week(r.items)).unwrap();
    assert_eq!(t.words, "1 not ready");
    assert!(t.hover.contains(control_says));
    // On its service's box: only a control whose camera gives a picture.
    control.read.target = "10.0.7.21:9000".into();
    let named = |c: &ReadyItem| {
        let g = rig_with(std::slice::from_ref(c));
        g.nodes.iter().filter(|n| !n.ready.is_empty()).count()
    };
    assert_eq!(named(&control), 0);
    control.part_of = None;
    assert_eq!(named(&control), 1);
}
