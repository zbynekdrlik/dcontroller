//! One row per app and machine (#259): an OBS box's video node and its OBS
//! service are one program, so one row, with SNV's status answers of
//! 20.12.2026.

use dcontroller_api::service::{Service, ServiceMachine};
use dcontroller_api::{Devices, VideoConn, VideoNode, VideoReport};
use serde_json::Value;

use super::super::{
    Graph, Layer, NodeKind, Sel, Span, State, build, chosen_box, has, layout, machine_node_of,
    node_sel, node_state, only, rows_of, svg, with_video,
};
use super::tests::at;
use super::*;

macro_rules! status {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../../e2e/fixtures/rig-status-2026-12-20/",
            $name,
            ".json"
        ))
    };
}

const OBS: &str = "10.77.9.22:8899";

/// The service at `id` as the server gives its status `body`.
fn service(id: &str, body: &str) -> Service {
    let v: Value = serde_json::from_str(body).unwrap();
    let text = |k: &str| v[k].as_str().map(str::to_owned);
    let list = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .map(|x| x.as_str().unwrap().to_owned())
            .collect()
    };
    Service {
        id: id.into(),
        host: id.rsplit_once(':').unwrap().0.into(),
        app: text("app"),
        version: text("version"),
        health: text("health"),
        problems: list(&v["problems"]),
        age_s: Some(1),
        machine: v["machine"]["name"].as_str().map(|name| ServiceMachine {
            name: name.into(),
            addresses: list(&v["machine"]["addresses"]),
        }),
        state: text("state"),
        switchable: v["switchable"].as_bool(),
        status: v.clone(),
        ..Service::default()
    }
}

fn snv() -> (Devices, VideoReport, Vec<Service>) {
    let d = Devices {
        devices: vec![at("strih-snv-obs", "10.77.7.22", 0, &[])],
        ..Devices::default()
    };
    let node = |name: &str, kind: &str, host: &str, port: u16| VideoNode {
        name: name.into(),
        kind: kind.into(),
        host: Some(host.into()),
        port: Some(port),
        ..VideoNode::default()
    };
    let conn = |id: &str, source: &str, sink: &str| VideoConn {
        id: id.into(),
        node: sink.into(),
        source: source.into(),
        sink: sink.into(),
        kind: "jxs".into(),
        direction: "in".into(),
        latency_ms: Some(70.0),
        ..VideoConn::default()
    };
    let v = VideoReport {
        nodes: vec![
            node("cam2", "cambox", "10.77.9.62", 8896),
            node("strih-snv", "obs", "10.77.9.22", 8899),
            node("stream-snv", "obs", "10.77.9.204", 8899),
        ],
        connections: vec![
            conn("v1", "cam2", "strih-snv"),
            conn("v2", "strih-snv", "stream-snv"),
        ],
        ..VideoReport::default()
    };
    let s = vec![
        service("10.77.9.22:8893", status!("strih-snv-machine")),
        service(OBS, status!("strih-snv-obs")),
        service("10.77.9.204:8893", status!("stream-snv-machine")),
        service("10.77.9.204:8899", status!("stream-snv-obs")),
        service("10.77.9.62:8893", status!("cam2-machine")),
    ];
    (d, v, s)
}

/// SNV's Map, with `change` made to what is read before it is drawn.
fn map_with(change: impl FnOnce(&mut VideoReport, &mut Vec<Service>)) -> Graph {
    let (d, mut v, mut s) = snv();
    change(&mut v, &mut s);
    let mut g = build(&d, None, Span::H1);
    with_video(&mut g, &v, Span::H1);
    crate::services::with_services(&mut g, &s, &d, Some(&v));
    with_machines(&g, &d, Some(&v), &s, &[])
}

fn obs(s: &mut [Service]) -> &mut Service {
    s.iter_mut().find(|x| x.id == OBS).unwrap()
}

/// The rows of `machine`'s frame, top to bottom, a part under its service
/// marked, each with its word at the right and its lines under it.
fn rows(g: &Graph, machine: &str) -> Vec<(String, String, Vec<String>)> {
    let m = machine_node_of(g, machine).unwrap();
    super::rows::entries(g, m)
        .into_iter()
        .map(|e| {
            let name = &g.nodes[e.node].name;
            (
                if e.sub {
                    format!("  {name}")
                } else {
                    name.clone()
                },
                super::rows::row_word(g, e.node).0,
                e.under.into_iter().map(|u| u.text).collect(),
            )
        })
        .collect()
}

fn row(name: &str, word: &str, under: &[&str]) -> (String, String, Vec<String>) {
    (
        name.into(),
        word.into(),
        under.iter().map(|u| (*u).to_owned()).collect(),
    )
}

/// The row of part `name` as `g`'s Video view draws it.
fn drawn(g: &Graph, name: &str) -> String {
    let v = only(g, Layer::Video);
    let drawing = svg(&v, &layout(&v), None);
    drawing
        .split("<g ")
        .map(|t| t.split("</g>").next().unwrap())
        .find(|t| t.contains(" row") && t.contains(&format!(r#"data-node="{name}""#)))
        .unwrap_or_else(|| panic!("{name} is no row"))
        .to_owned()
}

fn summary(g: &Graph, machine: &str) -> (String, &'static str) {
    super::rows::summary(g, machine_node_of(g, machine).unwrap())
}

#[test]
fn an_obs_box_has_one_row_for_its_video_node_and_its_obs_service() {
    let g = map_with(|_, _| {});
    // Its Dante device under it, then the machine service.
    assert_eq!(
        rows(&g, "strih-snv"),
        [
            row("strih-snv", "ok", &[]),
            row("  strih-snv-obs", "", &[]),
            row("10.77.9.22:8893", "ok", &[]),
        ]
    );
    assert_eq!(
        rows(&g, "stream-snv"),
        [
            row("stream-snv", "ok", &[]),
            row("10.77.9.204:8893", "ok", &[]),
        ]
    );
    assert_eq!(summary(&g, "strih-snv"), ("ok".to_owned(), "ok"));
    // What it showed, and the service's version; the page finds it by the
    // service's id too.
    let r = drawn(&g, "strih-snv");
    assert!(
        r.contains(r#">obs<tspan class="ver"> v0.4.90</tspan>"#),
        "{r}"
    );
    assert!(r.contains(r#" data-service="10.77.9.22:8899""#), "{r}");
    assert!(r.contains(r##" data-sel="#map/device/strih-snv""##), "{r}");
    // Every line still ends at it.
    let i = g
        .nodes
        .iter()
        .position(|n| n.name == "strih-snv" && n.kind == NodeKind::Video)
        .unwrap();
    assert!(g.edges.iter().any(|e| e.to == i) && g.edges.iter().any(|e| e.from == i));
    // Its links, the node's and the service's, choose the one row; the
    // Dante device's and the line's are there.
    let service = Sel::Service { id: OBS.into() };
    let node = Sel::Device {
        name: "strih-snv".into(),
    };
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let k = chosen_box(&v, Some(&node)).unwrap();
        assert_eq!(chosen_box(&v, Some(&service)), Some(k), "{layer:?}");
        assert_eq!(node_sel(&v, k), Some(node.clone()));
        for sel in [
            &service,
            &node,
            &Sel::Device {
                name: "strih-snv-obs".into(),
            },
        ] {
            assert!(has(&v, sel), "{layer:?} {sel:?}");
        }
        let p = layout(&v);
        assert!(
            svg(&v, &p, Some(&service))
                .contains(r#" sel" data-testid="map-node" data-node="strih-snv" data-service="#)
        );
    }
    assert!(has(&g, &Sel::Video { id: "v1".into() }));
}

#[test]
fn an_obs_row_says_its_services_trouble_beside_its_nodes_own() {
    // The service's problem: in its colour, once, in its own words.
    let g = map_with(|_, s| {
        let o = obs(s);
        o.health = Some("warn".into());
        o.problems = vec!["the recording disk is 95 % full".into()];
    });
    assert_eq!(
        rows(&g, "strih-snv")[0],
        row("strih-snv", "warning", &["the recording disk is 95 % full"])
    );
    assert_eq!(summary(&g, "strih-snv"), ("1 problem".to_owned(), "warn"));
    let i = chosen_box(&g, Some(&Sel::Service { id: OBS.into() })).unwrap();
    assert_eq!(
        node_state(&g, i),
        (State::Warn, "the recording disk is 95 % full".to_owned())
    );
    // The node's own trouble (its program encoder) keeps its line; the
    // worse of the two is the row's state.
    let encoder = |v: &mut VideoReport| {
        v.connections.push(VideoConn {
            id: "pgm".into(),
            node: "strih-snv".into(),
            sink: "strih-snv".into(),
            kind: "jxs".into(),
            direction: "out".into(),
            bpp: Some(8.0),
            quality_health: Some("warn".into()),
            quality_problems: vec!["20.0 fps, below 27".into()],
            ..VideoConn::default()
        });
    };
    let own = rows(&map_with(|v, _| encoder(v)), "strih-snv")[0].2.clone();
    assert_eq!(own.len(), 1, "{own:?}");
    let g = map_with(|v, s| {
        encoder(v);
        let o = obs(s);
        o.health = Some("bad".into());
        o.problems = vec!["no scene is on air".into()];
    });
    assert_eq!(
        rows(&g, "strih-snv")[0],
        row(
            "strih-snv",
            "fault",
            &[own[0].as_str(), "no scene is on air"]
        )
    );
    assert_eq!(summary(&g, "strih-snv"), ("1 problem".to_owned(), "bad"));
    // Said by both in the same words: once.
    let g = map_with(|v, s| {
        encoder(v);
        let o = obs(s);
        o.health = Some("warn".into());
        o.problems = vec![own[0].clone()];
    });
    assert_eq!(rows(&g, "strih-snv")[0].2, own);
    // A bare word says nothing the row's word does not.
    let g = map_with(|_, s| obs(s).health = Some("warn".into()));
    assert_eq!(rows(&g, "strih-snv")[0], row("strih-snv", "warning", &[]));
    // A status that names no health changes nothing of the node's.
    let g = map_with(|_, s| obs(s).health = None);
    assert_eq!(rows(&g, "strih-snv")[0], row("strih-snv", "ok", &[]));
}

#[test]
fn an_obs_row_says_its_service_is_off_or_does_not_answer() {
    let g = map_with(|_, s| obs(s).state = Some("off".into()));
    assert_eq!(rows(&g, "strih-snv")[0], row("strih-snv", "off", &[]));
    let r = drawn(&g, "strih-snv");
    assert!(r.contains(r#"class="dot off""#), "{r}");
    let g = map_with(|_, s| obs(s).error = Some("refused".into()));
    assert_eq!(
        rows(&g, "strih-snv")[0],
        row("strih-snv", "not answering", &[])
    );
    assert_eq!(summary(&g, "strih-snv"), ("1 problem".to_owned(), "bad"));
    // Switched on and off from its machine's panel, by its app.
    let (_, _, s) = snv();
    let g = map_with(|_, _| {});
    let switches: Vec<(String, String)> = crate::svcswitch::rows(&g, &s, "strih-snv")
        .into_iter()
        .map(|r| (r.id, r.name))
        .collect();
    assert_eq!(
        switches,
        [
            (OBS.to_owned(), "obs v0.4.90".to_owned()),
            ("10.77.9.22:8893".to_owned(), "machine 1.8.37".to_owned()),
        ]
    );
}

#[test]
fn a_machine_says_every_problem_of_its_machine_service_in_amber() {
    // cam2: its intercom is switched off and another unit failed. Neither
    // has a row of its own, so the machine's row says both.
    let g = map_with(|_, _| {});
    assert_eq!(
        rows(&g, "cam2"),
        [
            row("cam2", "ok", &[]),
            row(
                "10.77.9.62:8893",
                "warning",
                &[
                    "intercom-cambox: intercom-cambox.service is inactive although it starts at boot (enabled)",
                    "mediabox-status: rig-awake.service is failed although it starts at boot (enabled)",
                ]
            ),
        ]
    );
    assert_eq!(summary(&g, "cam2"), ("1 problem".to_owned(), "warn"));
    let rows = rows_of(&g, machine_node_of(&g, "cam2").unwrap());
    assert_eq!(rows.len(), 2);
}

#[test]
fn the_event_sets_words_lead_an_obs_rows_lines_and_say_nothing_twice() {
    let (d, v, mut s) = snv();
    let o = obs(&mut s);
    o.health = Some("bad".into());
    o.problems = vec!["no scene is on air".into()];
    let lines = |ready: &[&str]| {
        let mut g = build(&d, None, Span::H1);
        with_video(&mut g, &v, Span::H1);
        crate::services::with_services(&mut g, &s, &d, Some(&v));
        let i = chosen_box(&g, Some(&Sel::Service { id: OBS.into() })).unwrap();
        g.nodes[i].ready = ready
            .iter()
            .map(|w| ("not working", (*w).to_owned()))
            .collect();
        rows(&with_machines(&g, &d, Some(&v), &s, &[]), "strih-snv")
            .remove(0)
            .2
    };
    assert_eq!(
        lines(&["OBS: no frames"]),
        ["OBS: no frames", "no scene is on air"]
    );
    // Its why is the service's own problem: one line.
    assert_eq!(
        lines(&["OBS: no scene is on air"]),
        ["OBS: no scene is on air"]
    );
}

#[test]
fn an_obs_box_whose_service_names_no_machine_is_one_box() {
    // An older OBS service: its node stands alone, as one box with both.
    let (d, v, mut s) = snv();
    s.retain(|x| x.id == OBS);
    s[0].machine = None;
    s[0].health = Some("warn".into());
    s[0].problems = vec!["the recording disk is full".into()];
    let map = |s: &[Service]| {
        let mut g = build(&d, None, Span::H1);
        with_video(&mut g, &v, Span::H1);
        crate::services::with_services(&mut g, s, &d, Some(&v));
        let g = only(&with_machines(&g, &d, Some(&v), s, &[]), Layer::Video);
        let i = chosen_box(&g, Some(&Sel::Service { id: OBS.into() })).unwrap();
        assert_eq!(g.nodes[i].name, "strih-snv");
        let drawing = svg(&g, &layout(&g), None);
        let boxes: Vec<String> = drawing
            .split("<g ")
            .map(|t| t.split("</g>").next().unwrap().to_owned())
            .filter(|t| t.contains(r#"data-testid="map-node""#))
            .collect();
        assert_eq!(boxes.len(), 3, "{boxes:?}");
        boxes
            .into_iter()
            .find(|t| t.contains(r#"data-node="strih-snv""#))
            .unwrap()
    };
    let b = map(&s);
    assert!(b.starts_with(r#"class="node video warn"#), "{b}");
    assert!(b.contains(r#" data-service="10.77.9.22:8899""#), "{b}");
    assert!(b.contains(">video · obs v0.4.90</text>"), "{b}");
    assert!(b.contains(">the recording disk is full</text>"), "{b}");
    s[0].health = Some("ok".into());
    s[0].problems.clear();
    s[0].state = Some("off".into());
    let b = map(&s);
    assert!(b.starts_with(r#"class="node video off"#), "{b}");
    assert!(b.contains(">off</text>"), "{b}");
}

#[test]
fn an_obs_stands_in_its_pc_while_only_its_dante_audio_is_lost() {
    // No video line ends at the OBS's node; its Dante input lost samples,
    // so it has a box: a row of its PC, as with a line.
    let lost = |l: [u64; 4]| VideoConn {
        id: "dante".into(),
        node: "strih-snv".into(),
        sink: "strih-snv".into(),
        sink_input: "dante-input".into(),
        kind: "dante".into(),
        direction: "in".into(),
        lost_5m: l[0],
        lost_1h: l[1],
        lost_3h: l[2],
        lost_6h: l[3],
        ..VideoConn::default()
    };
    let (d, mut v, s) = snv();
    for l in [[7, 7, 7, 7], [0, 0, 0, 7], [0, 0, 0, 0]] {
        v.connections = vec![lost(l)];
        for span in [Span::M5, Span::H1, Span::H3, Span::H6] {
            let mut g = build(&d, None, span);
            with_video(&mut g, &v, span);
            crate::services::with_services(&mut g, &s, &d, Some(&v));
            // The page's video boxes and the grouping's are the same.
            let boxes: Vec<&str> = g
                .nodes
                .iter()
                .filter(|n| n.kind == NodeKind::Video)
                .map(|n| n.name.as_str())
                .collect();
            let all = parts_of(&d, Some(&v), &s);
            let parts: Vec<&str> = all
                .iter()
                .filter(|p| p.kind == Kind::Video)
                .map(|p| p.name.as_str())
                .collect();
            assert_eq!(boxes, parts, "{l:?} {span:?}");
            // So the OBS is a row of its PC, whichever box it is.
            let g = with_machines(&g, &d, Some(&v), &s, &[]);
            let i = super::super::service_node_of(&g, OBS).unwrap();
            assert_eq!(g.nodes[i].of, machine_node_of(&g, "strih-snv"));
        }
    }
}

#[test]
fn a_machine_service_that_does_not_answer_says_only_that() {
    // What it last said of its machine is old news, also under the event
    // set's word for it.
    const CAM2: &str = "10.77.9.62:8893";
    let (d, v, mut s) = snv();
    let lines = |s: &[Service], ready: &[&str]| {
        let mut g = build(&d, None, Span::H1);
        with_video(&mut g, &v, Span::H1);
        crate::services::with_services(&mut g, s, &d, Some(&v));
        let i = chosen_box(&g, Some(&Sel::Service { id: CAM2.into() })).unwrap();
        g.nodes[i].ready = ready
            .iter()
            .map(|w| ("not working", (*w).to_owned()))
            .collect();
        rows(&with_machines(&g, &d, Some(&v), s, &[]), "cam2").remove(1)
    };
    let entry = ["cam2: no answer: refused"];
    assert_eq!(lines(&s, &entry).2.len(), 3);
    s.iter_mut().find(|x| x.id == CAM2).unwrap().error = Some("refused".into());
    assert_eq!(lines(&s, &[]), row(CAM2, "not answering", &[]));
    assert_eq!(lines(&s, &entry).2, entry);
}
