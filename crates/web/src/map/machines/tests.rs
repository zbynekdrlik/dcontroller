//! The grouping of machines (#260), with SNV's shape as read 14.12.2026:
//! one PC is a video node and two rig services on the control network and
//! two Dante devices on the Dante network; another PC three Dante devices
//! at one address; the Yamaha card a Dante device alone.

use dcontroller_api::service::Service;
use dcontroller_api::{Absent, Devices, MachineJoin, VideoConn, VideoNode, VideoReport};

use super::super::testkit::{dev, machine_rig, rig_facts};
use super::super::{Graph, NodeKind, Sel, Span, State, build, edge_of, with_video};
use super::*;

fn at(name: &str, ip: &str, tx: usize, rx: &[Option<&str>]) -> dcontroller_api::Device {
    let mut d = dev(name, tx, rx);
    d.address = format!("{ip}:4440");
    d
}

fn snv_devices() -> Devices {
    Devices {
        devices: vec![
            at(
                "strih-snv-obs",
                "10.77.7.115",
                0,
                &[Some("foh-abl-yamaha-accelerator")],
            ),
            at(
                "strih-snv-intercom",
                "10.77.7.115",
                0,
                &[Some("band-asio-dante")],
            ),
            at(
                "ABLETON-FOH-dlisten",
                "10.77.7.30",
                0,
                &[Some("foh-abl-yamaha-accelerator")],
            ),
            at("ABLETON-FOH-dsend", "10.77.7.30", 2, &[]),
            at(
                "band-asio-dante",
                "10.77.7.30",
                2,
                &[Some("ABLETON-FOH-dsend")],
            ),
            at("foh-abl-yamaha-accelerator", "10.77.7.10", 4, &[]),
        ],
        ..Devices::default()
    }
}

fn snv_video() -> VideoReport {
    let node = |name: &str, kind: &str, host: &str| VideoNode {
        name: name.into(),
        kind: kind.into(),
        host: Some(host.into()),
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
    VideoReport {
        nodes: vec![
            node("strih-snv", "obs", "10.77.9.202"),
            node("stream-snv", "obs", "10.77.9.204"),
            node("cam2", "cambox", "10.77.9.62"),
        ],
        connections: vec![
            conn("v1", "cam2", "strih-snv"),
            conn("v2", "strih-snv", "stream-snv"),
        ],
        ..VideoReport::default()
    }
}

fn snv_services() -> Vec<Service> {
    let service = |id: &str, app: &str, version: &str| Service {
        id: id.into(),
        host: id.rsplit_once(':').map_or(id, |(h, _)| h).into(),
        app: Some(app.into()),
        version: Some(version.into()),
        health: Some("ok".into()),
        status: serde_json::json!({"app": app, "health": "ok"}),
        age_s: Some(1),
        ..Service::default()
    };
    vec![
        service("10.77.9.202:8790", "intercom-hub", "1.9.58"),
        service("10.77.9.202:9240", "strih-tally", "1.0"),
    ]
}

/// The rig's graph before its machines.
fn snv_boxes(d: &Devices) -> Graph {
    let mut g = build(d, None, Span::H1);
    with_video(&mut g, &snv_video(), Span::H1);
    crate::services::with_services(&mut g, &snv_services(), d);
    g
}

fn join(part: &str, machine: &str) -> MachineJoin {
    MachineJoin {
        part: part.into(),
        machine: machine.into(),
    }
}

/// SNV's machines with `joins`: each as (name, named, its parts' names in
/// its order, its addresses).
fn snv(joins: &[MachineJoin]) -> Vec<(String, bool, Vec<String>, String)> {
    let d = snv_devices();
    let g = snv_boxes(&d);
    let (parts, _) = facts(&g, &d, Some(&snv_video()), &snv_services());
    group(&parts, joins)
        .into_iter()
        .map(|m| {
            (
                m.name,
                m.named,
                m.parts.iter().map(|&p| parts[p].name.clone()).collect(),
                m.addresses,
            )
        })
        .collect()
}

fn names(m: &[(String, bool, Vec<String>, String)]) -> Vec<&str> {
    m.iter().map(|x| x.0.as_str()).collect()
}

fn of<'a>(
    m: &'a [(String, bool, Vec<String>, String)],
    name: &str,
) -> &'a (String, bool, Vec<String>, String) {
    m.iter()
        .find(|x| x.0 == name)
        .unwrap_or_else(|| panic!("no machine {name}: {:?}", names(m)))
}

#[test]
fn a_machine_is_the_dante_devices_at_one_address_or_a_video_node_with_the_services_at_its_host() {
    let m = snv(&[]);
    // In the order of their first part: the Dante side of the strih PC, the
    // Ableton PC's three devices, the strih PC's control side.
    assert_eq!(names(&m), ["10.77.7.115", "10.77.7.30", "strih-snv"]);
    // The control side: the video node first, then its services by id; it
    // carries its video node's name.
    let strih = of(&m, "strih-snv");
    assert!(strih.1, "named by its video node");
    assert_eq!(
        strih.2,
        ["strih-snv", "10.77.9.202:8790", "10.77.9.202:9240"]
    );
    assert_eq!(strih.3, "10.77.9.202");
    // The Dante side of the same PC: nothing says it is the same PC (two
    // networks), so it is a machine of its own, named by its address until
    // the operator joins it.
    let dante = of(&m, "10.77.7.115");
    assert!(!dante.1, "its address stands for its name");
    assert_eq!(dante.2, ["strih-snv-intercom", "strih-snv-obs"]);
    assert_eq!(dante.3, "Dante 10.77.7.115");
    // Three Dante devices of one PC, by name, the case aside.
    let abl = of(&m, "10.77.7.30");
    assert!(!abl.1);
    assert_eq!(
        abl.2,
        [
            "ABLETON-FOH-dlisten",
            "ABLETON-FOH-dsend",
            "band-asio-dante"
        ]
    );
    // One part is no machine: the Yamaha card, each other video node.
    for alone in ["foh-abl-yamaha-accelerator", "stream-snv", "cam2"] {
        assert!(
            m.iter().all(|x| !x.2.iter().any(|p| p == alone)),
            "{alone} stays a box"
        );
    }
}

#[test]
fn a_join_makes_the_two_sides_of_a_pc_one_machine_and_names_one() {
    // The Dante side joined to the control side's machine, as the page
    // sends it (the part, and the machine's own parts).
    let m = snv(&[
        join("strih-snv-obs", "strih-snv"),
        join("strih-snv", "strih-snv"),
    ]);
    assert_eq!(names(&m), ["strih-snv", "10.77.7.30"]);
    let strih = of(&m, "strih-snv");
    assert!(strih.1);
    // Its video node, its Dante devices by name (the one at the joined
    // one's address comes with it), its services.
    assert_eq!(
        strih.2,
        [
            "strih-snv",
            "strih-snv-intercom",
            "strih-snv-obs",
            "10.77.9.202:8790",
            "10.77.9.202:9240"
        ]
    );
    assert_eq!(strih.3, "10.77.9.202 · Dante 10.77.7.115");

    // A name for the Ableton PC: one join names the whole address group;
    // the Yamaha card in that PC joins it by its own join.
    let m = snv(&[
        join("band-asio-dante", "fohabl"),
        join("FOH-ABL-YAMAHA-ACCELERATOR", "FohAbl"),
    ]);
    let abl = of(&m, "fohabl");
    assert!(abl.1);
    assert_eq!(
        abl.2,
        [
            "ABLETON-FOH-dlisten",
            "ABLETON-FOH-dsend",
            "band-asio-dante",
            "foh-abl-yamaha-accelerator"
        ]
    );
    assert_eq!(abl.3, "Dante 10.77.7.30, 10.77.7.10");
    assert_eq!(names(&m), ["10.77.7.115", "fohabl", "strih-snv"]);
}

#[test]
fn one_part_is_no_machine_and_a_name_that_looks_alike_joins_nothing() {
    // A join of a part that stands alone makes no machine: nothing to
    // group it with.
    let m = snv(&[join("foh-abl-yamaha-accelerator", "fohabl")]);
    assert_eq!(names(&m), ["10.77.7.115", "10.77.7.30", "strih-snv"]);
    // Names that share a prefix, at two addresses: never grouped.
    let d = Devices {
        devices: vec![
            at("strih-snv-obs", "10.77.7.115", 0, &[]),
            at("strih-snv-intercom", "10.77.7.116", 0, &[]),
            at("strih-snv", "10.77.7.117", 0, &[]),
        ],
        ..Devices::default()
    };
    let g = build(&d, None, Span::H1);
    let (parts, _) = facts(&g, &d, None, &[]);
    assert_eq!(parts.len(), 3);
    assert!(group(&parts, &[]).is_empty());
    // With no machine the graph is as it was.
    assert_eq!(with_machines(&g, &d, None, &[], &[]), g);
    // Two video nodes at one host (a stand-in) with no service there are
    // not one machine: only a node and a service at its host are.
    let mut v = snv_video();
    v.nodes[1].host = Some("10.77.9.202".into());
    let d = snv_devices();
    let g = snv_boxes(&d);
    let (parts, _) = facts(&g, &d, Some(&v), &[]);
    let m = group(&parts, &[]);
    assert!(
        m.iter()
            .all(|x| !x.parts.iter().any(|&p| parts[p].kind == Kind::Video)),
        "{m:?}"
    );
}

fn part(name: &str, kind: Kind, dante: Option<&str>, host: Option<&str>) -> Part {
    Part {
        name: name.into(),
        kind,
        dante: dante.map(Into::into),
        host: host.map(Into::into),
        under: None,
    }
}

#[test]
fn a_machine_is_named_by_its_join_else_its_video_node_else_its_one_named_part_else_its_address() {
    let parts = [
        part("pc-obs", Kind::Video, None, Some("10.0.9.2")),
        part("10.0.9.2:8790", Kind::Service, None, Some("10.0.9.2")),
        part("pc-dante", Kind::Dante, Some("10.0.7.2"), None),
    ];
    // Its video node's.
    let m = group(&parts, &[]);
    assert_eq!((m[0].name.as_str(), m[0].named), ("pc-obs", true));
    // The join's, before the video node's; a join of the first part in the
    // machine's order when two parts name two machines.
    let m = group(&parts, &[join("10.0.9.2:8790", "regie")]);
    assert_eq!((m[0].name.as_str(), m[0].named), ("regie", true));
    let m = group(
        &parts,
        &[join("10.0.9.2:8790", "regie"), join("PC-OBS", "obs-pc")],
    );
    assert_eq!(m[0].name, "obs-pc");
    // Joined to one name: one machine, also the part with no address in
    // common.
    let m = group(
        &parts,
        &[join("pc-obs", "regie"), join("pc-dante", "REGIE")],
    );
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].parts, [0, 2, 1]);
    assert_eq!(m[0].addresses, "10.0.9.2 · Dante 10.0.7.2");

    // No video node, one Dante device with a service that hangs from it:
    // the device's name (a service is named by its address).
    let mut hung = [
        part("desk", Kind::Dante, Some("10.0.7.21"), None),
        part("player", Kind::Dante, Some("10.0.7.21"), None),
        part("10.0.7.21:9000", Kind::Service, None, Some("10.0.7.21")),
    ];
    hung[2].under = Some(0);
    // Two named parts: the address most parts share.
    let m = group(&hung, &[]);
    assert_eq!((m[0].name.as_str(), m[0].named), ("10.0.7.21", false));
    assert_eq!(m[0].parts, [0, 1, 2]);
    let one = [hung[0].clone(), {
        let mut s = hung[2].clone();
        s.under = Some(0);
        s
    }];
    // The device alone with its service: no machine, as today.
    assert!(group(&one, &[]).is_empty());
    // Joined with it by the operator: named by the join; were the join's
    // name gone, by its one named part.
    let m = group(
        &one,
        &[join("desk", "foh-pc"), join("10.0.7.21:9000", "foh-pc")],
    );
    assert_eq!((m[0].name.as_str(), m[0].named), ("foh-pc", true));
    let none = |_: usize| -> Option<&str> { None };
    assert_eq!(name_of(&one, &[0, 1], &none), ("desk".to_owned(), true));
    // The most shared address, the smallest of equals.
    let two = [
        part("a", Kind::Dante, Some("10.0.7.9"), None),
        part("b", Kind::Dante, Some("10.0.7.8"), None),
    ];
    assert_eq!(
        name_of(&two, &[0, 1], &none),
        ("10.0.7.8".to_owned(), false)
    );
}

#[test]
fn a_service_that_hangs_from_a_box_goes_where_that_box_goes() {
    // The test rig: the vdisplay at the desk's address hangs from the desk
    // (`services::host_box`). Alone the two are no machine: as today.
    let (g, d, v, services) = rig_facts();
    assert_eq!(with_machines(&g, &d, Some(&v), &services, &[]), g);
    // The desk joined to a machine: its vdisplay is a row of that machine,
    // never a box hanging from a row.
    let m = with_machines(
        &g,
        &d,
        Some(&v),
        &services,
        &[join("desk", "regie"), join("player", "regie")],
    );
    let regie = super::super::machine_node_of(&m, "regie").unwrap();
    let rows: Vec<(&str, NodeKind)> = rows_of(&m, regie)
        .into_iter()
        .map(|r| (m.nodes[r].name.as_str(), m.nodes[r].kind))
        .collect();
    assert_eq!(
        rows,
        [
            ("desk", NodeKind::Device),
            ("player", NodeKind::Device),
            ("10.0.7.21:9000", NodeKind::Service)
        ]
    );
    // The hub at an address no box has stays a box of its own.
    let hub = super::super::service_node_of(&m, "10.9.9.9:8790").unwrap();
    assert_eq!(m.nodes[hub].of, None);
}

#[test]
fn an_absent_device_is_a_part_at_its_last_address() {
    // A PC switched off: its devices are remembered at the address they
    // had, so the PC stays one box.
    let mut d = snv_devices();
    let gone: Vec<Absent> = d
        .devices
        .drain(..2)
        .map(|device| Absent {
            device,
            last_seen: 1000,
            ago_s: 3600,
            elsewhere: None,
        })
        .collect();
    d.absent = gone;
    let g = build(&d, None, Span::H1);
    let (parts, boxes) = facts(&g, &d, None, &[]);
    let m = group(&parts, &[]);
    assert_eq!(m[0].name, "10.77.7.30");
    let off = m.iter().find(|x| x.name == "10.77.7.115").unwrap();
    assert!(
        off.parts
            .iter()
            .all(|&p| g.nodes[boxes[p]].kind == NodeKind::Missing)
    );
    // A source nobody has ever listed has no address: no part of anything.
    let unknown = Devices {
        devices: vec![at("desk", "10.0.7.21", 0, &[Some("never-seen")])],
        ..Devices::default()
    };
    let g = build(&unknown, None, Span::H1);
    let (parts, _) = facts(&g, &unknown, None, &[]);
    assert_eq!(
        parts.iter().find(|p| p.name == "never-seen").unwrap().dante,
        None
    );
}

#[test]
fn a_machine_stands_before_its_parts_which_hang_from_it_and_keep_their_lines() {
    let d = snv_devices();
    let before = snv_boxes(&d);
    let g = with_machines(
        &before,
        &d,
        Some(&snv_video()),
        &snv_services(),
        &[
            join("strih-snv-obs", "strih-snv"),
            join("strih-snv", "strih-snv"),
        ],
    );
    assert_eq!(g.nodes.len(), before.nodes.len() + 2);
    let strih = super::super::machine_node_of(&g, "strih-snv").unwrap();
    let rows = rows_of(&g, strih);
    // Right after its machine, in the machine's order.
    assert_eq!(rows, (strih + 1..=strih + 5).collect::<Vec<_>>());
    let names: Vec<&str> = rows.iter().map(|&r| g.nodes[r].name.as_str()).collect();
    assert_eq!(
        names,
        [
            "strih-snv",
            "strih-snv-intercom",
            "strih-snv-obs",
            "10.77.9.202:8790",
            "10.77.9.202:9240"
        ]
    );
    assert_eq!(g.nodes[strih].kind, NodeKind::Machine);
    assert_eq!(g.nodes[strih].of, None);
    assert_eq!(
        g.nodes[strih].lines,
        ["10.77.9.202 · Dante 10.77.7.115".to_owned(), String::new()]
    );
    assert!(!unnamed(&g.nodes[strih]));
    // Named by its address until the operator names it.
    let abl = super::super::machine_node_of(&g, "10.77.7.30").unwrap();
    assert!(unnamed(&g.nodes[abl]));
    assert_eq!(g.nodes[abl].lines[1], NO_NAME);
    // Its channels are its parts'.
    assert_eq!((g.nodes[abl].tx, g.nodes[abl].rx), (4, 2));
    // Every line is the same line between the same two boxes.
    assert_eq!(g.edges.len(), before.edges.len());
    for (was, now) in before.edges.iter().zip(&g.edges) {
        assert_eq!(was.sel, now.sel);
        assert_eq!(before.nodes[was.from].name, g.nodes[now.from].name);
        assert_eq!(before.nodes[was.to].name, g.nodes[now.to].name);
        assert_eq!(before.nodes[was.to].kind, g.nodes[now.to].kind);
    }
    // A box that is no part hangs from what it hung from.
    let yamaha = super::super::node_of(&g, "foh-abl-yamaha-accelerator").unwrap();
    assert_eq!(g.nodes[yamaha].of, None);
    assert_eq!(machine_of(&g, yamaha), None);
    // What hangs from a part hangs from it still: the bridge's ASIO side,
    // a leg's own box.
    let rig = machine_rig();
    let asio = rig
        .nodes
        .iter()
        .position(|n| n.kind == NodeKind::Asio)
        .unwrap();
    assert_eq!(rig.nodes[rig.nodes[asio].of.unwrap()].name, "bridge");
    let phone = rig
        .nodes
        .iter()
        .position(|n| n.name == "phone-ana")
        .unwrap();
    assert_eq!(
        rig.nodes[rig.nodes[phone].of.unwrap()].name,
        "10.9.9.9:8790"
    );
    let daw = super::super::machine_node_of(&rig, "daw").unwrap();
    assert_eq!(machine_of(&rig, rig.nodes[asio].of.unwrap()), Some(daw));
    assert!(
        edge_of(
            &rig,
            &Sel::Bridge {
                device: "bridge".into(),
                to_dante: true
            }
        )
        .is_some()
    );
}

#[test]
fn a_row_says_the_parts_name_and_only_what_is_notable() {
    let mut g = machine_rig();
    let at = |g: &Graph, name: &str, kind: NodeKind| {
        g.nodes
            .iter()
            .position(|n| n.name == name && n.kind == kind)
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let calm = |label: &str, words: &str| Row {
        label: label.into(),
        words: words.into(),
        state: State::Ok,
        hidden: false,
    };
    // A device with nothing to say: its name.
    let desk = at(&g, "desk", NodeKind::Device);
    assert_eq!(row(&g, desk), calm("desk", ""));
    // The part that carries the machine's name says what it is.
    let strih = at(&g, "strih", NodeKind::Video);
    assert_eq!(row(&g, strih), calm("video · obs", ""));
    // A service: its app and version, as its box's name line.
    let hub = at(&g, "10.9.9.9:8790", NodeKind::Service);
    assert_eq!(row(&g, hub), calm("intercom-hub 1.0", ""));
    // The grandmaster, an output's bpp: notable while fine.
    g.nodes[desk].badge = Some(("PTP GM".into(), true));
    assert_eq!(row(&g, desk), calm("desk", "PTP GM"));
    g.nodes[desk].badge = Some(("clock ok".into(), true));
    assert_eq!(row(&g, desk), calm("desk", ""));
    g.nodes[strih].out = Some(("out 8 bpp".into(), State::Ok));
    assert_eq!(row(&g, strih), calm("video · obs", "out 8 bpp"));
    // Its sources the drawing leaves out (#255), as on its box.
    g.nodes[desk].hidden_sources = vec![("gone".into(), "not on the network".into())];
    assert_eq!(
        row(&g, desk),
        Row {
            hidden: true,
            ..calm("desk", "1 source offline")
        }
    );
    // Trouble first, in its colour: a clock, a capture, a service's health.
    g.nodes[desk].badge = Some(("clock unlocked".into(), false));
    assert_eq!(
        row(&g, desk),
        Row {
            state: State::Bad,
            ..calm("desk", "clock unlocked")
        }
    );
    g.nodes[strih].capture = Some(("capture 3 lost".into(), false));
    assert_eq!(row(&g, strih).words, "capture 3 lost");
    g.nodes[hub].health = Some(State::Warn);
    assert_eq!(
        row(&g, hub),
        Row {
            state: State::Warn,
            ..calm("intercom-hub 1.0", "warn")
        }
    );
    // A part off the network.
    g.nodes[desk].kind = NodeKind::Missing;
    g.nodes[desk].badge = None;
    g.nodes[desk].hidden_sources.clear();
    assert_eq!(row(&g, desk), calm("desk", "offline"));
}

#[test]
fn a_join_to_a_machine_on_the_map_names_that_machines_parts_too() {
    let g = machine_rig();
    // A box joined to a machine the Map shows: with that machine's rows,
    // so the machine is one whatever named it before.
    assert_eq!(join_parts(&g, "cam1", "daw"), ["cam1", "bridge", "player"]);
    // The name of a box that stands alone: with that box.
    assert_eq!(join_parts(&g, "cam1", "CAM2"), ["cam1", "cam2"]);
    // A new name: the part alone. Its own name: itself, once.
    assert_eq!(join_parts(&g, "cam1", "ob-van"), ["cam1"]);
    assert_eq!(join_parts(&g, "cam1", "cam1"), ["cam1"]);
    // A machine named like one of its rows (`strih`): its rows, each once.
    assert_eq!(
        join_parts(&g, "cam1", "strih"),
        ["cam1", "strih", "desk", "10.0.7.21:9000", "10.9.9.9:8790"]
    );
    // A machine's new name: all its rows; the name of another machine:
    // that one's rows too (the two become one).
    let daw = super::super::machine_node_of(&g, "daw").unwrap();
    assert_eq!(name_parts(&g, daw, "studio"), ["bridge", "player"]);
    assert_eq!(
        name_parts(&g, daw, "strih"),
        [
            "bridge",
            "player",
            "strih",
            "desk",
            "10.0.7.21:9000",
            "10.9.9.9:8790"
        ]
    );
    // An empty name (taking it away): its rows.
    assert_eq!(name_parts(&g, daw, ""), ["bridge", "player"]);
    // The machine a part stands in, for its panel; none for a box alone
    // and for what only hangs from a row.
    assert_eq!(standing_in(&g, "Player"), Some("daw"));
    assert_eq!(standing_in(&g, "10.9.9.9:8790"), Some("strih"));
    assert_eq!(standing_in(&g, "cam1"), None);
    assert_eq!(standing_in(&g, "SoundGrid"), None);
}

// ---- The drawing: a frame with a row per part, each line at its row. ----

use super::super::show::{self, Reveal};
use super::super::{Layer, Placed, ROW_H, Rect, layout, machine_node_of, only, svg};

/// A path's first and last point.
fn ends(d: &str) -> ((f64, f64), (f64, f64)) {
    let point = |t: &str| {
        let (x, y) = t.split_once(',').unwrap();
        (x.parse::<f64>().unwrap(), y.parse::<f64>().unwrap())
    };
    let first = d.trim_start_matches('M').split(' ').next().unwrap();
    let last = d.rsplit(' ').next().unwrap().trim_start_matches('L');
    (point(first), point(last))
}

/// `(x, y)` is on `r`'s left or right side.
fn on_side(r: &Rect, (x, y): (f64, f64)) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 0.11;
    (near(x, r.x) || near(x, r.x + r.w)) && y > r.y - 0.11 && y < r.y + r.h + 0.11
}

/// The frame of `machine` and its rows' rects, in a view.
fn frame(g: &Graph, p: &Placed, machine: &str) -> (Rect, Vec<Rect>) {
    let m = machine_node_of(g, machine).unwrap();
    (
        p.nodes[m],
        rows_of(g, m).into_iter().map(|r| p.nodes[r]).collect(),
    )
}

#[test]
fn a_machines_frame_holds_a_row_per_part_and_every_line_ends_at_its_row() {
    let g = machine_rig();
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let p = layout(&v);
        for (m, n) in v.nodes.iter().enumerate() {
            if n.kind != NodeKind::Machine {
                continue;
            }
            let (f, rows) = (p.nodes[m], rows_of(&v, m));
            // The head, then a row per part, each as wide as the frame.
            assert_eq!(
                f.h,
                28.0 + rows.len() as f64 * ROW_H + 5.0,
                "{layer:?} {}",
                n.name
            );
            for (k, &r) in rows.iter().enumerate() {
                assert_eq!(
                    p.nodes[r],
                    Rect {
                        x: f.x,
                        y: f.y + 28.0 + k as f64 * ROW_H,
                        w: f.w,
                        h: ROW_H
                    },
                    "{layer:?} {}",
                    v.nodes[r].name
                );
            }
            // Its frame is as wide as every box.
            assert_eq!(f.w, p.nodes.iter().map(|r| r.w).fold(0.0, f64::max));
            // What hangs from a row stands under the frame, in its column.
            for (i, x) in v.nodes.iter().enumerate() {
                if x.of.is_some_and(|o| rows.contains(&o)) {
                    assert!(p.nodes[i].y >= f.y + f.h, "{layer:?} {}", x.name);
                    assert_eq!(p.nodes[i].x, f.x, "{layer:?} {}", x.name);
                }
            }
        }
        // No box lies over another (a row lies in its frame only).
        for a in 0..v.nodes.len() {
            for b in a + 1..v.nodes.len() {
                let inside = machine_of(&v, b) == Some(a) || machine_of(&v, a) == Some(b);
                let (ra, rb) = (p.nodes[a], p.nodes[b]);
                let hits = ra.x < rb.x + rb.w
                    && rb.x < ra.x + ra.w
                    && ra.y < rb.y + rb.h
                    && rb.y < ra.y + ra.h;
                assert_eq!(
                    hits, inside,
                    "{layer:?} {} / {}",
                    v.nodes[a].name, v.nodes[b].name
                );
            }
        }
        // Every line leaves its box and enters the other at their sides,
        // within the box's own height: a part's line at its row, never at
        // the frame's head or another row.
        for (e, geo) in v.edges.iter().zip(&p.edges) {
            if e.from == e.to {
                continue;
            }
            let (a, z) = ends(&geo.d);
            assert!(
                on_side(&p.nodes[e.from], a),
                "{layer:?} {:?} from {:?} {:?}",
                e.sel,
                p.nodes[e.from],
                a
            );
            assert!(
                on_side(&p.nodes[e.to], z),
                "{layer:?} {:?} to {:?} {:?}",
                e.sel,
                p.nodes[e.to],
                z
            );
        }
    }
    // The Audio view by name: `daw` holds the bridge and the player; the
    // bridge's ASIO side stands under the frame and its two ways run as
    // arcs at the frame's two sides, not down through the player's row.
    // (Laid out by places: a place's column has room at its left.)
    let mut placed = g.clone();
    placed.places = vec![("daw".into(), "FOH".into())];
    let a = only(&placed, Layer::Audio);
    let p = layout(&a);
    let (f, rows) = frame(&a, &p, "daw");
    assert_eq!(rows.len(), 2);
    let asio = a
        .nodes
        .iter()
        .position(|n| n.kind == NodeKind::Asio)
        .unwrap();
    assert!(p.nodes[asio].y > f.y + f.h);
    let way = |to_dante: bool| {
        let k = a
            .edges
            .iter()
            .position(|e| {
                e.sel
                    == Sel::Bridge {
                        device: "bridge".into(),
                        to_dante,
                    }
            })
            .unwrap();
        (ends(&p.edges[k].d), p.edges[k].d.contains(" C"))
    };
    let ((from, to), curved) = way(true);
    assert!(curved, "an arc, not a straight line");
    assert_eq!((from.0, to.0), (f.x, f.x), "into Dante at the left side");
    let ((from, to), curved) = way(false);
    assert!(curved);
    assert_eq!(
        (from.0, to.0),
        (f.x + f.w, f.x + f.w),
        "out of Dante at the right"
    );
    // A line between two rows of one frame is an arc at the frame's side.
    let k = a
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
    let (from, to) = ends(&p.edges[k].d);
    assert_eq!(from.0, to.0);
    assert!(on_side(&rows[1], from) && on_side(&rows[0], to));
    // With no place at all `daw` stands in the first column, at the
    // canvas' left edge: an arc there would leave the drawing, so both
    // ways run at the right side.
    let a = only(&g, Layer::Audio);
    let p = layout(&a);
    let (f, _) = frame(&a, &p, "daw");
    for to_dante in [true, false] {
        let k = a
            .edges
            .iter()
            .position(|e| {
                e.sel
                    == Sel::Bridge {
                        device: "bridge".into(),
                        to_dante,
                    }
            })
            .unwrap();
        let (from, to) = ends(&p.edges[k].d);
        assert_eq!((from.0, to.0), (f.x + f.w, f.x + f.w), "{to_dante}");
    }
}

#[test]
fn the_drawing_says_a_machines_name_on_its_head_and_each_part_on_its_row() {
    let d = snv_devices();
    let g = with_machines(
        &snv_boxes(&d),
        &d,
        Some(&snv_video()),
        &snv_services(),
        &[
            join("strih-snv-obs", "strih-snv"),
            join("strih-snv", "strih-snv"),
        ],
    );
    let v = only(&g, Layer::Video);
    let s = svg(&v, &layout(&v), None);
    // The machine's head: its name; a click chooses the machine.
    assert!(
        s.contains(r#"<g class="node machine" data-testid="map-node" data-node="strih-snv" data-machine="strih-snv""#),
        "{s}"
    );
    // No service is named by its address: its row says its app.
    assert!(s.contains(r#"<text class="name" "#) && s.contains(">intercom-hub 1.9.58</text>"));
    assert!(s.contains(">strih-tally 1.0</text>"), "{s}");
    assert!(!s.contains(">10.77.9.202:8790</text>"), "{s}");
    // Its video node's row says what it is (its name is on the head).
    assert!(s.contains(">video · obs</text>"), "{s}");
    // On the Video view its Dante devices and the hub are dimmed rows.
    for (name, class) in [
        ("strih-snv-obs", "node row dim"),
        ("strih-snv-intercom", "node row dim"),
        ("10.77.9.202:8790", "node service row dim"),
        ("10.77.9.202:9240", "node service row"),
    ] {
        assert!(
            s.contains(&format!(
                r#"<g class="{class}" data-testid="map-node" data-node="{name}""#
            )),
            "{name}: {s}"
        );
    }
    // A service's row carries its id, as its box does.
    assert!(s.contains(r#"data-node="10.77.9.202:9240" data-service="10.77.9.202:9240""#));
    // A machine with no name yet: its address, marked, on the Audio view.
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    assert!(
        s.contains(r#"<text class="name unnamed" "#) && s.contains(">10.77.7.30</text>"),
        "{s}"
    );
    assert!(s.contains("<title>10.77.7.30 · no name set</title>"), "{s}");
    assert!(s.contains("<title>strih-snv · 10.77.9.202 · Dante 10.77.7.115</title>"));
    // The Yamaha card, a part of no machine: its box as ever.
    assert!(
        s.contains(r#"<g class="node" data-testid="map-node" data-node="foh-abl-yamaha-accelerator" data-place="""#),
        "{s}"
    );
    // A row's words: an absent part is "offline", dimmed as an absent box.
    let mut off = snv_devices();
    let gone = off.devices.remove(1);
    off.absent = vec![Absent {
        device: gone,
        last_seen: 1,
        ago_s: 3600,
        elsewhere: None,
    }];
    let g = with_machines(&build(&off, None, Span::H1), &off, None, &[], &[]);
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    assert!(
        s.contains(
            r#"<g class="node missing row" data-testid="map-node" data-node="strih-snv-intercom""#
        ),
        "{s}"
    );
    assert!(s.contains(r#"data-testid="map-row-words""#) && s.contains(">offline</text>"));
}

#[test]
fn a_part_left_out_by_its_setting_is_no_row_and_a_machine_with_none_left_is_not_drawn() {
    use dcontroller_api::{DeviceShow, MapShow};
    let set = |device: &str| DeviceShow {
        device: device.into(),
        show: MapShow::OnProblem,
    };
    let a = only(&machine_rig(), Layer::Audio);
    let names = |g: &Graph| -> Vec<String> { g.nodes.iter().map(|n| n.name.clone()).collect() };
    // The player shows only on a problem and has none: no row; its machine
    // keeps the bridge's (and the bridge's ASIO side under it).
    let d = show::apply(&a, &[set("player")], Reveal::default());
    assert_eq!(d.quiet, ["player"]);
    assert!(!names(&d.graph).contains(&"player".to_owned()));
    let daw = machine_node_of(&d.graph, "daw").unwrap();
    let rows: Vec<&str> = rows_of(&d.graph, daw)
        .into_iter()
        .map(|r| d.graph.nodes[r].name.as_str())
        .collect();
    assert_eq!(rows, ["bridge"]);
    let p = layout(&d.graph);
    assert_eq!(p.nodes[daw].h, 28.0 + ROW_H + 5.0);
    assert!(d.graph.nodes.iter().any(|n| n.kind == NodeKind::Asio));
    // Both left out: the machine is not drawn, nor what hung from a row.
    let d = show::apply(&a, &[set("player"), set("bridge")], Reveal::default());
    for gone in ["daw", "bridge", "player", "SoundGrid"] {
        assert!(!names(&d.graph).contains(&gone.to_owned()), "{gone}");
    }
    assert_eq!(d.quiet, ["bridge", "player"]);
    // The desk is the one part of `strih` this view has: left out, the
    // machine goes with its dimmed rows (a frame of other views' rows
    // would stand for nothing here).
    let d = show::apply(&a, &[set("desk")], Reveal::default());
    for gone in ["strih", "desk", "10.0.7.21:9000", "10.9.9.9:8790"] {
        assert!(!names(&d.graph).contains(&gone.to_owned()), "{gone}");
    }
    assert!(machine_node_of(&d.graph, "daw").is_some());
    // The chip draws them again: the view as it was.
    let all = show::apply(
        &a,
        &[set("desk"), set("player"), set("bridge")],
        Reveal {
            quiet: true,
            ..Reveal::default()
        },
    );
    assert_eq!(all.graph, a);
    assert_eq!(all.quiet, ["desk", "bridge", "player"]);
}

#[test]
fn in_no_place_set_a_machines_rows_stay_in_its_frame() {
    // One place on the rig: the rest stands in "no place set", in
    // sub-columns by its lines. A line between two rows of one frame (the
    // player into the bridge; the hub's legs to the desk and the vdisplay)
    // pulls no row out of its machine.
    let mut g = machine_rig();
    g.places = vec![("cam2".into(), "Hall".into())];
    for layer in Layer::ALL {
        let v = only(&g, layer);
        let p = layout(&v);
        for (m, n) in v.nodes.iter().enumerate() {
            if n.kind != NodeKind::Machine {
                continue;
            }
            for (k, r) in rows_of(&v, m).into_iter().enumerate() {
                assert_eq!(p.nodes[r].x, p.nodes[m].x, "{layer:?} {}", v.nodes[r].name);
                assert_eq!(
                    p.nodes[r].y,
                    p.nodes[m].y + 28.0 + k as f64 * ROW_H,
                    "{layer:?} {}",
                    v.nodes[r].name
                );
            }
        }
    }
    // A leg's own box is fed from its service's row: one sub-column right
    // of the machine, as under a service's box.
    let ic = only(&g, Layer::Intercom);
    let p = layout(&ic);
    let (f, _) = frame(&ic, &p, "strih");
    let phone = ic.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
    assert!(p.nodes[phone].x > f.x + f.w);
}
