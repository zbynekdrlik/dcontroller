//! Any box left out by its own setting, in every view (#385, owner
//! 26.12.2026: "vidim tam dev2 a nemozem ho schovat ako sa mi to da v
//! audiu"): a PC, a rig service, a video node; and a row whose lines make
//! it higher than its words.

use dcontroller_api::service::{Service, ServiceMachine};
use dcontroller_api::{DeviceShow, MapShow, machine_key};

use super::super::{
    Graph, Layer, Node, NodeKind, Rect, Span, State, build, layout, machine_node_of, only, rows_of,
    show, svg, with_video,
};
use super::tests::{snv_devices, snv_services, snv_video};
use super::*;

/// SNV with dev2: a PC with one service that carries no line.
fn snv() -> Graph {
    let (d, video) = (snv_devices(), snv_video());
    let mut services = snv_services();
    services.push(Service {
        id: "10.77.9.12:9898".into(),
        host: "10.77.9.12".into(),
        app: Some("lipsync".into()),
        version: Some("1.8".into()),
        health: Some("ok".into()),
        age_s: Some(1),
        machine: Some(ServiceMachine {
            name: "dev2".into(),
            addresses: vec!["10.77.9.12".into()],
        }),
        contract: Some(2),
        state: Some("on".into()),
        ..Service::default()
    });
    let mut g = build(&d, None, Span::H1);
    with_video(&mut g, &video, Span::H1);
    crate::services::with_services(&mut g, &services, &d, Some(&video));
    with_machines(&g, &d, Some(&video), &services, &[])
}

fn set(device: &str, show: MapShow) -> DeviceShow {
    DeviceShow {
        device: device.into(),
        show,
    }
}

fn service<'a>(g: &'a mut Graph, id: &str) -> &'a mut Node {
    let i = g.nodes.iter().position(|n| n.name == id).unwrap();
    &mut g.nodes[i]
}

const LIPSYNC: &str = "10.77.9.12:9898";

#[test]
fn a_pc_left_out_goes_with_its_rows_and_counts_once() {
    let mut g = snv();
    let shows = [set(&machine_key("DEV2"), MapShow::OnProblem)];
    let v = only(&g, Layer::Video);
    assert!(machine_node_of(&v, "dev2").is_some());
    let d = show::apply(&v, &shows, false);
    assert!(machine_node_of(&d.graph, "dev2").is_none());
    assert!(!d.graph.nodes.iter().any(|n| n.name == LIPSYNC));
    assert_eq!(d.hidden, ["dev2"]);
    // Every other box and line as it was.
    assert_eq!(d.graph.nodes.len(), v.nodes.len() - 2);
    assert_eq!(d.graph.edges.len(), v.edges.len());
    // Its row set too is still one box gone.
    let both = [shows[0].clone(), set(LIPSYNC, MapShow::OnProblem)];
    assert_eq!(show::apply(&v, &both, false).hidden, ["dev2"]);
    // The button draws both, marked.
    let all = show::apply(&v, &shows, true);
    let marked: Vec<&str> = (all.graph.nodes.iter().filter(|n| n.shown_hidden))
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(marked, ["dev2", LIPSYNC]);
    // Its service in trouble brings it back by itself.
    service(&mut g, LIPSYNC).health = Some(State::Bad);
    let d = show::apply(&only(&g, Layer::Video), &shows, false);
    assert!(machine_node_of(&d.graph, "dev2").is_some());
    assert!(d.hidden.is_empty());
}

#[test]
fn a_pcs_setting_is_its_own_not_its_rows_of_the_same_name() {
    // The PC strih-snv and its video node carry one name.
    let v = only(&snv(), Layer::Video);
    let left = |device: &str| {
        let mut calm = v.clone();
        calm.edges.clear();
        show::apply(&calm, &[set(device, MapShow::OnProblem)], false)
    };
    let row = left("strih-snv");
    assert!(machine_node_of(&row.graph, "strih-snv").is_some());
    assert!(!(row.graph.nodes.iter()).any(|n| n.name == "strih-snv" && n.kind == NodeKind::Video));
    let pc = left(&machine_key("strih-snv"));
    assert!(!pc.graph.nodes.iter().any(|n| n.name == "strih-snv"));
}

#[test]
fn a_pc_with_its_only_row_left_out_is_not_drawn() {
    let v = only(&snv(), Layer::Video);
    let d = show::apply(&v, &[set(LIPSYNC, MapShow::OnProblem)], false);
    assert!(machine_node_of(&d.graph, "dev2").is_none());
    assert_eq!(d.hidden, [LIPSYNC]);
}

#[test]
fn only_when_on_leaves_out_what_is_off_never_what_does_not_answer() {
    let shows = [set(&machine_key("dev2"), MapShow::WhenOn)];
    let drawn = |change: &dyn Fn(&mut Node)| {
        let mut g = snv();
        change(service(&mut g, LIPSYNC));
        let d = show::apply(&only(&g, Layer::Video), &shows, false);
        machine_node_of(&d.graph, "dev2").is_some()
    };
    assert!(drawn(&|_| {}));
    // Its PC is off the network; it was switched off.
    assert!(!drawn(&|n| n.gone = true));
    assert!(!drawn(&|n| n.off = true));
    // The PC is on and the service does not answer: a trouble.
    assert!(drawn(&|n| n.unreachable = true));
    // One row still on keeps a PC.
    let mut g = snv();
    service(&mut g, "10.77.9.202:9240").off = true;
    let shows = [set(&machine_key("strih-snv"), MapShow::WhenOn)];
    let d = show::apply(&only(&g, Layer::Video), &shows, false);
    assert!(machine_node_of(&d.graph, "strih-snv").is_some());
}

#[test]
fn with_nothing_set_every_view_is_drawn_as_it_is() {
    let g = snv();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let d = show::apply(&v, &[], false);
        assert_eq!(d.graph, v, "{layer:?}");
        assert!(d.hidden.is_empty(), "{layer:?}");
    }
}

#[test]
fn a_service_never_read_on_a_pc_that_is_off_is_no_row_beside_others() {
    // SNV, 26.12.2026: mediabox-besiedka-snv, off since the server started,
    // had a row "port 8893".
    let rows = |known: bool, gone: bool, alone: bool| {
        let mut g = snv();
        let m = machine_node_of(&g, "strih-snv").unwrap();
        for i in rows_of(&g, m) {
            if g.nodes[i].name == "10.77.9.202:9240" {
                g.nodes[i].gone = gone;
                if !known {
                    g.nodes[i].app = None;
                }
            } else if alone {
                g.nodes[i].of = None;
            }
        }
        let v = only(&g, Layer::Video);
        v.nodes.iter().any(|n| n.name == "10.77.9.202:9240")
    };
    assert!(!rows(false, true, false));
    // Known, on, or all its PC has: said.
    assert!(rows(true, true, false));
    assert!(rows(false, false, false));
    assert!(rows(false, true, true));
}

#[test]
fn a_rows_web_address_stands_right_under_its_name_however_many_lines_end_there() {
    // SNV, 26.12.2026: four cameras' lines made vswitcher's row higher and
    // its address stood below the gap.
    let g = snv();
    let page = |g: &mut Graph| {
        service(g, "10.77.9.202:9240").pages = vec![dcontroller_api::Page {
            url: "https://tally.example/".into(),
            ..dcontroller_api::Page::default()
        }];
    };
    let gap = |g: &Graph| {
        let v = only(g, Layer::Video);
        let p = layout(&v);
        let s = svg(&v, &p, None);
        let i = v.nodes.iter().position(|n| n.name == "10.77.9.202:9240");
        let row = s
            .split("<g class=\"node")
            .find(|r| r.contains(r#"data-node="10.77.9.202:9240""#));
        let y = |class: &str| -> f64 {
            let at = row
                .unwrap()
                .split(&format!(r#"class="{class}""#))
                .nth(1)
                .unwrap();
            at.split("y=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        let r: Rect = p.nodes[i.unwrap()];
        (y("page") - y("name"), r.h, r.y + r.h - y("page"))
    };
    let mut few = g.clone();
    page(&mut few);
    let mut many = few.clone();
    let row = many
        .nodes
        .iter()
        .position(|n| n.name == "10.77.9.202:9240")
        .unwrap();
    let cam = many
        .nodes
        .iter()
        .position(|n| n.kind == NodeKind::Video && n.name == "cam2")
        .unwrap();
    let e = many.edges[0].clone();
    for k in 0..8 {
        many.edges.push(super::super::Edge {
            from: cam,
            to: row,
            sel: super::super::Sel::Video {
                id: format!("x{k}"),
            },
            ..e.clone()
        });
    }
    let (near, low, _) = gap(&few);
    let (far, high, under) = gap(&many);
    assert!(high > low + 20.0, "the lines make it higher: {low} {high}");
    assert!((near - far).abs() < 0.2, "{near} {far}");
    assert!(under > 0.0, "inside the row: {under}");
}
