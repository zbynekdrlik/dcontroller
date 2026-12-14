//! The grouping of machines (#260), with SNV's shape as read 14.12.2026:
//! one PC is a video node and two rig services on the control network and
//! two Dante devices on the Dante network; another PC three Dante devices
//! at one address; the Yamaha card a Dante device alone.

use dcontroller_api::service::Service;
use dcontroller_api::{Absent, Devices, MachineJoin, VideoConn, VideoNode, VideoReport};

use super::super::testkit::{dev, machine_rig, rig_facts};
use super::super::{
    Graph, Layer, NodeKind, Sel, Span, State, build, edge_of, layout, only, rows_of, svg,
    with_video,
};
use super::*;

pub(super) fn at(name: &str, ip: &str, tx: usize, rx: &[Option<&str>]) -> dcontroller_api::Device {
    let mut d = dev(name, tx, rx);
    d.address = format!("{ip}:4440");
    d
}

pub(super) fn snv_devices() -> Devices {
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

pub(super) fn snv_video() -> VideoReport {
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

pub(super) fn snv_services() -> Vec<Service> {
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
pub(super) fn snv_boxes(d: &Devices) -> Graph {
    let mut g = build(d, None, Span::H1);
    with_video(&mut g, &snv_video(), Span::H1);
    crate::services::with_services(&mut g, &snv_services(), d);
    g
}

pub(super) fn join(part: &str, machine: &str) -> MachineJoin {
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
    // With no machine the graph is as it was, the parts' facts with it.
    assert_eq!(
        with_machines(&g, &d, None, &[], &[]),
        Graph { parts, ..g.clone() }
    );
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
        listed: true,
        macs: Vec::new(),
    }
}

#[test]
fn a_machine_is_named_by_its_join_else_its_video_node_else_its_address() {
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

    // No join and no video node: Dante devices at one address (with the
    // service that hangs from one of them): the address, no name yet.
    let mut hung = [
        part("desk", Kind::Dante, Some("10.0.7.21"), None),
        part("player", Kind::Dante, Some("10.0.7.21"), None),
        part("10.0.7.21:9000", Kind::Service, None, Some("10.0.7.21")),
    ];
    hung[2].under = Some(0);
    let m = group(&hung, &[]);
    assert_eq!((m[0].name.as_str(), m[0].named), ("10.0.7.21", false));
    assert_eq!(m[0].parts, [0, 1, 2]);
    // A device alone with its service: no machine, as today; joined with
    // it by the operator: named by the join.
    let one = [hung[0].clone(), {
        let mut s = hung[2].clone();
        s.under = Some(0);
        s
    }];
    assert!(group(&one, &[]).is_empty());
    let m = group(
        &one,
        &[join("desk", "foh-pc"), join("10.0.7.21:9000", "foh-pc")],
    );
    assert_eq!((m[0].name.as_str(), m[0].named), ("foh-pc", true));
    // The most shared address, the smallest of equals.
    let none = |_: usize| -> Option<&str> { None };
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
fn a_name_is_a_machines_identity_two_groups_under_one_name_are_one_machine() {
    // SNV: the Dante side joined to the name the control side carries (its
    // video node's). The join alone makes them one machine: nothing else
    // has to be joined with it.
    let m = snv(&[join("strih-snv-obs", "strih-snv")]);
    assert_eq!(names(&m), ["strih-snv", "10.77.7.30"]);
    assert_eq!(
        of(&m, "strih-snv").2,
        [
            "strih-snv",
            "strih-snv-intercom",
            "strih-snv-obs",
            "10.77.9.202:8790",
            "10.77.9.202:9240"
        ]
    );
    // A part joined to the name of a box that stands alone: with that box.
    let m = snv(&[join("foh-abl-yamaha-accelerator", "STREAM-SNV")]);
    assert_eq!(
        of(&m, "STREAM-SNV").2,
        ["stream-snv", "foh-abl-yamaha-accelerator"]
    );
    // A part joined to a machine that has only its address for a name is
    // of that machine (which then carries that name by the join).
    let m = snv(&[join("foh-abl-yamaha-accelerator", "10.77.7.30")]);
    let abl = of(&m, "10.77.7.30");
    assert!(abl.1, "named by the join now");
    assert_eq!(abl.2.len(), 4);
    assert_eq!(names(&m), ["10.77.7.115", "10.77.7.30", "strih-snv"]);
    // A join made while the machine's video node was not listed: the Dante
    // pair is a machine by that name; once the node is listed the two
    // groups carry one name and are one machine, never two of one name.
    let d = snv_devices();
    let before = build(&d, None, Span::H1);
    let (parts, _) = facts(&before, &d, None, &[]);
    let early = group(&parts, &[join("strih-snv-obs", "strih-snv")]);
    assert_eq!(
        early.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["strih-snv", "10.77.7.30"]
    );
    assert_eq!(early[0].parts.len(), 2);
    let m = snv(&[join("strih-snv-obs", "strih-snv")]);
    assert_eq!(names(&m).iter().filter(|n| **n == "strih-snv").count(), 1);
    // Two machines named alike by two joins are one, whatever the case
    // (the name as its first part in the machine's order spells it).
    let m = snv(&[
        join("strih-snv-obs", "regie"),
        join("band-asio-dante", "Regie"),
    ]);
    assert_eq!(names(&m), ["Regie", "strih-snv"]);
    assert_eq!(of(&m, "Regie").2.len(), 5);
}

#[test]
fn a_service_that_hangs_from_a_box_goes_where_that_box_goes() {
    // The test rig: the vdisplay at the desk's address hangs from the desk
    // (`services::host_box`). Alone the two are no machine: as today.
    let (g, d, v, services) = rig_facts();
    let plain = with_machines(&g, &d, Some(&v), &services, &[]);
    assert_eq!((&plain.nodes, &plain.edges), (&g.nodes, &g.edges));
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

/// `d` with the MAC of its one interface.
pub(super) fn with_mac(mut d: dcontroller_api::Device, mac: &str) -> dcontroller_api::Device {
    d.network = Some(vec![dcontroller_api::NetPort {
        mac: mac.into(),
        ..dcontroller_api::NetPort::default()
    }]);
    d
}

#[test]
fn an_absent_device_is_a_part_at_its_last_address_only_with_the_same_mac() {
    let gone = |device: dcontroller_api::Device| Absent {
        device,
        last_seen: 1000,
        ago_s: 3600,
        elsewhere: None,
    };
    let machines = |d: &Devices| -> Vec<Vec<String>> {
        let g = build(d, None, Span::H1);
        let (parts, _) = facts(&g, d, None, &[]);
        group(&parts, &[])
            .into_iter()
            .map(|m| m.parts.iter().map(|&p| parts[p].name.clone()).collect())
            .collect()
    };
    // A PC switched off: its devices are remembered at the address they
    // had, with one MAC, so the PC stays one box. One app closed on a PC
    // that runs: the same.
    let pc = "00:1d:c1:aa:00:01";
    let off = Devices {
        absent: vec![
            gone(with_mac(at("strih-obs", "10.77.7.115", 0, &[]), pc)),
            gone(with_mac(at("strih-intercom", "10.77.7.115", 0, &[]), pc)),
        ],
        ..Devices::default()
    };
    assert_eq!(machines(&off), [["strih-intercom", "strih-obs"]]);
    let closed = Devices {
        devices: vec![with_mac(at("strih-obs", "10.77.7.115", 0, &[]), pc)],
        absent: vec![gone(with_mac(
            at("strih-intercom", "10.77.7.115", 0, &[]),
            "00:1D:C1:AA:00:01",
        ))],
        ..Devices::default()
    };
    assert_eq!(machines(&closed), [["strih-intercom", "strih-obs"]]);
    // Another box took the address since (DHCP): another MAC, no machine.
    // With no MAC read of the absent one: none either, an old address
    // alone is no fact.
    let taken = Devices {
        devices: vec![with_mac(
            at("new-box", "10.77.7.115", 0, &[]),
            "00:1d:c1:bb:00:02",
        )],
        absent: vec![gone(with_mac(at("strih-obs", "10.77.7.115", 0, &[]), pc))],
        ..Devices::default()
    };
    assert!(machines(&taken).is_empty());
    let unread = Devices {
        devices: vec![at("new-box", "10.77.7.115", 0, &[])],
        absent: vec![gone(at("strih-obs", "10.77.7.115", 0, &[]))],
        ..Devices::default()
    };
    assert!(machines(&unread).is_empty());
    // A PC switched off and the PC that took its address: two machines,
    // never one. The address names the one listed there now; the other
    // goes by a part's name until it is named (two machines of one name
    // would be one choice, one place, one drag).
    let named = |d: &Devices, joins: &[MachineJoin]| -> Vec<(String, bool, Vec<String>)> {
        let g = build(d, None, Span::H1);
        let (parts, _) = facts(&g, d, None, &[]);
        group(&parts, joins)
            .into_iter()
            .map(|m| {
                let rows = m.parts.iter().map(|&p| parts[p].name.clone()).collect();
                (m.name, m.named, rows)
            })
            .collect()
    };
    let rows = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).to_owned()).collect() };
    let other = "00:1d:c1:bb:00:02";
    let both = Devices {
        devices: vec![
            with_mac(at("new-a", "10.77.7.115", 0, &[]), other),
            with_mac(at("new-b", "10.77.7.115", 0, &[]), other),
        ],
        absent: vec![
            gone(with_mac(at("old-a", "10.77.7.115", 0, &[]), pc)),
            gone(with_mac(at("old-b", "10.77.7.115", 0, &[]), pc)),
        ],
        ..Devices::default()
    };
    assert_eq!(
        named(&both, &[]),
        [
            ("10.77.7.115".to_owned(), false, rows(&["new-a", "new-b"])),
            ("old-a".to_owned(), false, rows(&["old-a", "old-b"])),
        ]
    );
    // Alone at its last address the PC that is off keeps that address for
    // its name: it is the same machine on and off (its place is kept by
    // that name).
    assert_eq!(
        named(&off, &[]),
        [(
            "10.77.7.115".to_owned(),
            false,
            rows(&["strih-intercom", "strih-obs"])
        )]
    );
    // A join that names a machine by that address means the one listed
    // there now: the part joins that one, the PC that is off stays apart.
    let mut three = both.clone();
    three.devices.push(with_mac(
        at("far", "10.77.7.9", 0, &[]),
        "00:1d:c1:cc:00:03",
    ));
    let joined = named(&three, &[join("far", "10.77.7.115")]);
    assert_eq!(
        joined,
        [
            (
                "10.77.7.115".to_owned(),
                true,
                rows(&["far", "new-a", "new-b"])
            ),
            ("old-a".to_owned(), false, rows(&["old-a", "old-b"])),
        ]
    );
    // While nobody else has its address, the PC that is off answers to it
    // like the PC that is on: a part joined to that address is of it either
    // way, or it would leave the machine whenever the PC is switched off.
    let mut alone = off.clone();
    alone.devices.push(with_mac(
        at("far", "10.77.7.9", 0, &[]),
        "00:1d:c1:cc:00:03",
    ));
    assert_eq!(
        named(&alone, &[join("far", "10.77.7.115")]),
        [(
            "10.77.7.115".to_owned(),
            true,
            rows(&["far", "strih-intercom", "strih-obs"])
        )]
    );
    // Two PCs that are off, last seen at one address: the first has the
    // address, and a part joined to it is of that one only.
    let mut two = alone.clone();
    two.absent
        .push(gone(with_mac(at("old-c", "10.77.7.115", 0, &[]), other)));
    two.absent
        .push(gone(with_mac(at("old-d", "10.77.7.115", 0, &[]), other)));
    assert_eq!(
        named(&two, &[join("far", "10.77.7.115")]),
        [
            (
                "10.77.7.115".to_owned(),
                true,
                rows(&["far", "strih-intercom", "strih-obs"])
            ),
            ("old-c".to_owned(), false, rows(&["old-c", "old-d"])),
        ]
    );
    // Two devices on the network at one address need no MAC: that is now.
    let live = Devices {
        devices: vec![
            at("a", "10.77.7.115", 0, &[]),
            at("b", "10.77.7.115", 0, &[]),
        ],
        ..Devices::default()
    };
    assert_eq!(machines(&live), [["a", "b"]]);
    // A source nobody has ever listed has no address: no part of anything.
    let unknown = Devices {
        devices: vec![at("desk", "10.0.7.21", 0, &[Some("never-seen")])],
        ..Devices::default()
    };
    let g = build(&unknown, None, Span::H1);
    let (parts, _) = facts(&g, &unknown, None, &[]);
    let never = parts.iter().find(|p| p.name == "never-seen").unwrap();
    assert_eq!((never.dante.as_deref(), never.listed), (None, false));
}

#[test]
fn what_a_join_or_a_take_out_does_to_a_machines_name_is_asked_of_the_grouping() {
    let d = snv_devices();
    let boxes = snv_boxes(&d);
    let rig = |joins: &[MachineJoin]| {
        with_machines(&boxes, &d, Some(&snv_video()), &snv_services(), joins)
    };
    let abl = [
        "ABLETON-FOH-dlisten",
        "ABLETON-FOH-dsend",
        "band-asio-dante",
    ];
    let lone = "foh-abl-yamaha-accelerator";
    let some = |name: &str| Some(name.to_owned());

    // No join yet. A join gives the Ableton PC (by its address so far) its
    // first name: the name it had goes with the join, its place follows.
    let g = rig(&[]);
    assert_eq!(named_anew_by(&g, &[], abl[1], "fohabl"), some("10.77.7.30"));
    // Joined to what is there (a machine, a box alone, another machine's
    // address): that one's place stands.
    for name in ["STRIH-SNV", "Stream-SNV", "10.77.7.115"] {
        assert_eq!(named_anew_by(&g, &[], abl[1], name), None, "{name}");
    }
    // A part of the machine its video node names: the node's place stays
    // the node's. A box alone names no machine anew.
    assert_eq!(named_anew_by(&g, &[], "10.77.9.202:8790", "regie"), None);
    assert_eq!(named_anew_by(&g, &[], lone, "regie"), None);
    assert_eq!(unnamed_by_out(&g, &[], abl[1]), None);

    // The PC named by one join. That join changed names it anew; the same
    // name spelled anew, or another part joined to another name (the PC
    // then carries two join names), does not.
    let one = [join(abl[1], "fohabl")];
    let g = rig(&one);
    assert_eq!(named_anew_by(&g, &one, abl[1], "abl2"), some("fohabl"));
    assert_eq!(named_anew_by(&g, &one, abl[1], "FohAbl"), None);
    assert_eq!(named_anew_by(&g, &one, abl[2], "abl2"), None);
    // The last join taken out: the name goes, the PC is by its address
    // again; asked with every row and the name it had.
    assert_eq!(
        unnamed_by_out(&g, &one, abl[1]),
        Some(Change {
            was: "fohabl".into(),
            rows: abl.iter().map(|n| (*n).to_owned()).collect(),
            now: some("10.77.7.30"),
        })
    );
    // A part with no join has none to take out.
    assert_eq!(unnamed_by_out(&g, &one, abl[2]), None);
    // Not the last join: another row has one, or a part off the Map does.
    let two = [join(abl[1], "fohabl"), join(abl[2], "fohabl")];
    assert_eq!(unnamed_by_out(&rig(&two), &two, abl[2]), None);
    let hidden = [join(abl[1], "fohabl"), join("not-listed", "fohabl")];
    assert_eq!(unnamed_by_out(&rig(&hidden), &hidden, abl[1]), None);

    // Two join names in one machine: the first joined row names it. That
    // join taken out clears that join only: the other rows keep theirs.
    let mixed = [
        join(abl[0], "abl2"),
        join(abl[1], "fohabl"),
        join(lone, "fohabl"),
    ];
    let g = rig(&mixed);
    assert_eq!(standing_in(&g, lone), Some("abl2"));
    assert_eq!(unnamed_by_out(&g, &mixed, abl[0]), None);
    assert_eq!(named_anew_by(&g, &mixed, abl[0], "abl3"), None);

    // A box joined to a machine by the machine's own address: the machine
    // goes by that address with or without it. Taken out, or joined
    // elsewhere, the machine keeps its name and its place.
    let by_address = [join(lone, "10.77.7.30")];
    let g = rig(&by_address);
    assert_eq!(standing_in(&g, lone), Some("10.77.7.30"));
    assert_eq!(unnamed_by_out(&g, &by_address, lone), None);
    assert_eq!(named_anew_by(&g, &by_address, lone, "truck"), None);

    // The Dante side joined to the name the control side's video node
    // carries: taken out, the machine keeps that name.
    let side = [join("strih-snv-obs", "strih-snv")];
    assert_eq!(unnamed_by_out(&rig(&side), &side, "strih-snv-obs"), None);
    // A join that names the video node's machine: taken out, the machine
    // goes by its node again, so its name is taken off.
    let named = [join("10.77.9.202:8790", "regie")];
    let off = unnamed_by_out(&rig(&named), &named, "10.77.9.202:8790").unwrap();
    assert_eq!(
        (off.was.as_str(), off.now.as_deref()),
        ("regie", Some("strih-snv"))
    );
    assert_eq!(
        off.rows,
        ["strih-snv", "10.77.9.202:8790", "10.77.9.202:9240"]
    );

    // The facts ride on every view's graph, and on a rig with no machine.
    assert_eq!(only(&g, Layer::Audio).parts, g.parts);
    let bare = Devices {
        devices: vec![at("desk", "10.0.7.21", 0, &[])],
        ..Devices::default()
    };
    let none = with_machines(&build(&bare, None, Span::H1), &bare, None, &[], &[]);
    assert_eq!(none.parts.len(), 1);
    assert!(none.nodes.iter().all(|n| n.kind != NodeKind::Machine));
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
        hidden: 0,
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
            hidden: 1,
            ..calm("desk", "1 source offline")
        }
    );
    // Trouble first, in its colour: a clock, a capture, a service's health.
    // Its sources left out stay said (their lines are not drawn).
    g.nodes[desk].badge = Some(("clock unlocked".into(), false));
    assert_eq!(
        row(&g, desk),
        Row {
            state: State::Bad,
            hidden: 1,
            ..calm("desk", "clock unlocked +1 off")
        }
    );
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    assert!(
        s.contains(r#"<text class="badge bad" data-testid="map-node-hidden" data-count="1""#),
        "{s}"
    );
    // Drawn in the words' room: the trouble is cut, its mark stays whole
    // (the row's hover says it all).
    assert!(s.contains(
        "<title>gone: not on the network · not drawn</title>clock unlock… +1 off</text>"
    ));
    assert!(s.contains("clock unlocked +1 off</title>"), "{s}");
    let long = Row {
        label: "desk".into(),
        words: "same name: 2 devices +12 off".into(),
        state: State::Bad,
        hidden: 12,
    };
    assert_eq!(said(&long), "same name: … +12 off");
    assert_eq!(said(&long).chars().count(), 20);
    assert_eq!(
        said(&calm("desk", "12 sources offline")),
        "12 sources offline"
    );
    assert_eq!(
        said(&calm("desk", "a trouble said in far too many words")),
        "a trouble said in f…"
    );
    g.nodes[desk].hidden_sources.clear();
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
fn a_part_says_the_machine_it_stands_in() {
    // For its panel; none for a box alone and for what only hangs from a
    // row.
    let g = machine_rig();
    assert_eq!(standing_in(&g, "Player"), Some("daw"));
    assert_eq!(standing_in(&g, "10.9.9.9:8790"), Some("strih"));
    assert_eq!(standing_in(&g, "cam1"), None);
    assert_eq!(standing_in(&g, "SoundGrid"), None);
}
