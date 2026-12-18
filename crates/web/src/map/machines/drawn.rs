//! A machine as it is drawn (#260): its frame with a row per part, each
//! line at its row, its name on its head, the rows a device's show
//! setting leaves out, and "no place set".

use dcontroller_api::Absent;

use super::super::show::{self, Reveal};
use super::super::testkit::machine_rig;
use super::super::{
    Graph, Layer, NodeKind, Placed, Rect, Sel, Span, build, layout, machine_node_of, machine_of,
    only, rows_of, svg,
};
use super::tests::{join, snv_boxes, snv_devices, snv_services, snv_video, with_mac};
use super::*;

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
            // The head, then each row with its lines of words, a part under
            // its service standing in (#280), then the notes.
            let entries = rows::entries(&v, m);
            let notes: f64 = rows::notes(&v, m).iter().map(rows::Note::height).sum();
            let body: f64 = entries.iter().map(rows::Entry::height).sum();
            assert_eq!(f.h, 40.0 + body + notes + 5.0, "{layer:?} {}", n.name);
            let mut y = f.y + 40.0;
            for e in &entries {
                let dx = if e.sub { SUB_X } else { 0.0 };
                assert_eq!(
                    p.nodes[e.node],
                    Rect {
                        x: f.x + dx,
                        y,
                        w: f.w - dx,
                        h: if e.sub { rows::SUB_H } else { ROW_H }
                    },
                    "{layer:?} {}",
                    v.nodes[e.node].name
                );
                y += e.height();
            }
            // Every row is an entry once.
            for &r in &rows {
                assert_eq!(entries.iter().filter(|e| e.node == r).count(), 1);
            }
            // Its frame is as wide as every box.
            assert_eq!(f.w, p.nodes.iter().map(|r| r.w).fold(0.0, f64::max));
            // What hangs from a row and is no part of it (an ASIO side)
            // stands under the frame, in its column.
            for (i, x) in v.nodes.iter().enumerate() {
                if x.of.is_some_and(|o| rows.contains(&o)) && rows::framed(&v, i).is_none() {
                    assert!(p.nodes[i].y >= f.y + f.h, "{layer:?} {}", x.name);
                    assert_eq!(p.nodes[i].x, f.x, "{layer:?} {}", x.name);
                }
            }
        }
        // No box lies over another (a row lies in its frame only).
        for a in 0..v.nodes.len() {
            for b in a + 1..v.nodes.len() {
                let holds = |m: usize, x: usize| {
                    machine_of(&v, x) == Some(m) || rows::framed(&v, x) == Some(m)
                };
                let inside = holds(a, b) || holds(b, a);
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
            // A leg to its own box in its frame is drawn as no line.
            if e.from == e.to || rows::hidden_leg(&v, e) {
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
    // No service is named by its address: its row says its app, then its
    // version muted (#280).
    assert!(
        s.contains(r#">intercom-hub<tspan class="ver"> 1.9.58</tspan></text>"#),
        "{s}"
    );
    assert!(
        s.contains(r#">strih-tally<tspan class="ver"> 1.0</tspan></text>"#),
        "{s}"
    );
    assert!(!s.contains(">10.77.9.202:8790</text>"), "{s}");
    // Its video node's row says what it is (its name is on the head).
    assert!(s.contains(">obs</text>"), "{s}");
    // In every view every row stands, none dimmed (#280); each Dante
    // device under the service it belongs to by the rig's naming.
    for (name, class) in [
        ("strih-snv-obs", "node row sub"),
        ("strih-snv-intercom", "node row sub"),
        ("10.77.9.202:8790", "node service row"),
        ("10.77.9.202:9240", "node service row"),
    ] {
        assert!(
            s.contains(&format!(
                r#"<g class="{class}" data-testid="map-node" data-node="{name}""#
            )),
            "{name}: {s}"
        );
    }
    assert!(s.contains(">Dante strih-snv-obs</text>"), "{s}");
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
    // A row's words: an absent part is "offline", dimmed as an absent box
    // (one app closed on a PC that runs: the same MAC at the same address).
    let mut off = snv_devices();
    let gone = with_mac(off.devices.remove(1), "00:1d:c1:aa:00:01");
    off.devices[0] = with_mac(off.devices[0].clone(), "00:1d:c1:aa:00:01");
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
    assert_eq!(p.nodes[daw].h, 40.0 + ROW_H + 5.0);
    assert!(d.graph.nodes.iter().any(|n| n.kind == NodeKind::Asio));
    // Both left out: the machine is not drawn, nor what hung from a row.
    let d = show::apply(&a, &[set("player"), set("bridge")], Reveal::default());
    for gone in ["daw", "bridge", "player", "SoundGrid"] {
        assert!(!names(&d.graph).contains(&gone.to_owned()), "{gone}");
    }
    assert_eq!(d.quiet, ["bridge", "player"]);
    // The desk left out: no row; `strih` stays with its other rows (#280:
    // every machine stands whole in every view).
    let d = show::apply(&a, &[set("desk")], Reveal::default());
    assert!(!names(&d.graph).contains(&"desk".to_owned()));
    for kept in ["strih", "10.0.7.21:9000", "10.9.9.9:8790"] {
        assert!(names(&d.graph).contains(&kept.to_owned()), "{kept}");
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

    // A machine that stands by a part's place stands there whichever of
    // its rows are drawn: `daw` takes the bridge's place (its first part
    // with one); the bridge left out, it does not move to the player's.
    let mut placed = machine_rig();
    placed.places = vec![
        ("player".into(), "Stage".into()),
        ("bridge".into(), "FOH".into()),
    ];
    let a = only(&placed, Layer::Audio);
    let where_is = |g: &Graph| {
        let p = layout(g);
        let daw = machine_node_of(g, "daw").unwrap();
        p.titles[p.cols[daw]].1.clone()
    };
    assert_eq!(where_is(&a), "FOH");
    let d = show::apply(&a, &[set("bridge")], Reveal::default());
    assert!(!names(&d.graph).contains(&"bridge".to_owned()));
    assert_eq!(where_is(&d.graph), "FOH");
    // Its rows say the same place, and the whole view's places are as they
    // were for every other box.
    assert_eq!(
        super::super::place_of(&d.graph, machine_node_of(&d.graph, "daw").unwrap()),
        Some("FOH")
    );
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
            let mut y = p.nodes[m].y + 40.0;
            for e in rows::entries(&v, m) {
                let dx = if e.sub { SUB_X } else { 0.0 };
                let r = e.node;
                assert_eq!(
                    p.nodes[r].x,
                    p.nodes[m].x + dx,
                    "{layer:?} {}",
                    v.nodes[r].name
                );
                assert_eq!(p.nodes[r].y, y, "{layer:?} {}", v.nodes[r].name);
                y += e.height();
            }
        }
    }
    // A leg's own box stands in its service's frame, under it (#280).
    let ic = only(&g, Layer::Intercom);
    let p = layout(&ic);
    let (f, _) = frame(&ic, &p, "strih");
    let phone = ic.nodes.iter().position(|n| n.name == "phone-ana").unwrap();
    assert_eq!(p.nodes[phone].x, f.x + SUB_X);
    assert!(p.nodes[phone].y > f.y && p.nodes[phone].y + p.nodes[phone].h < f.y + f.h);
}

#[test]
fn a_service_that_names_its_machine_is_its_row_and_an_off_or_unreachable_one_stays_a_row() {
    use dcontroller_api::service::{Service, ServiceMachine};
    // SNV with contract v2: strih-snv's tally says its machine and the
    // Dante side's address (the Dante devices join it by that word); a
    // mediabox cam7 (borrowed from PP) by its machine service, its capture
    // switched off and its vdisplay not answering (listed, says nothing).
    let d = snv_devices();
    let v2 = |s: &mut Service, name: &str, addresses: &[&str]| {
        s.machine = Some(ServiceMachine {
            name: name.into(),
            addresses: addresses.iter().map(|a| (*a).to_owned()).collect(),
        });
        s.contract = Some(2);
        s.state = Some("on".into());
    };
    let mut services = snv_services();
    v2(
        &mut services[1],
        "strih-snv",
        &["10.77.9.202", "10.77.7.115"],
    );
    let cam7 = |id: &str, app: &str| Service {
        id: id.into(),
        host: "10.77.9.67".into(),
        app: Some(app.into()),
        health: Some("ok".into()),
        age_s: Some(1),
        ..Service::default()
    };
    let mut machine = cam7("10.77.9.67:8893", "machine");
    v2(&mut machine, "cam7", &["10.77.9.67"]);
    let mut capture = cam7("10.77.9.67:8794", "capture");
    v2(&mut capture, "cam7", &["10.77.9.67"]);
    capture.state = Some("off".into());
    capture.listed_by = Some(machine.id.clone());
    let mut vdisplay = cam7("10.77.9.67:8795", "vdisplay");
    vdisplay.error = Some("connection refused".into());
    vdisplay.age_s = None;
    vdisplay.listed_by = Some(machine.id.clone());
    // A service off that names no machine stands alone: dimmed as a row.
    let mut lone = cam7("10.77.9.99:80", "player");
    lone.host = "10.77.9.99".into();
    lone.state = Some("off".into());
    services.extend([machine, capture, vdisplay, lone]);
    let mut g = build(&d, None, Span::H1);
    let video = snv_video();
    super::super::with_video(&mut g, &video, Span::H1);
    crate::services::with_services(&mut g, &services, &d, Some(&video));
    let g = with_machines(&g, &d, Some(&snv_video()), &services, &[]);
    let names = |m: &str| -> Vec<String> {
        let i = machine_node_of(&g, m).unwrap();
        rows_of(&g, i)
            .into_iter()
            .map(|r| g.nodes[r].name.clone())
            .collect()
    };
    // The word names strih-snv and brings its Dante side, with no join.
    assert_eq!(
        names("strih-snv"),
        [
            "strih-snv",
            "strih-snv-intercom",
            "strih-snv-obs",
            "10.77.9.202:8790",
            "10.77.9.202:9240"
        ]
    );
    assert_eq!(
        names("cam7"),
        ["10.77.9.67:8794", "10.77.9.67:8795", "10.77.9.67:8893"]
    );
    // Drawn: the capture's row is off (hollow dot, its word "off"), the
    // vdisplay's says it does not answer, in red.
    let v = only(&g, Layer::Video);
    let drawing = svg(&v, &layout(&v), None);
    let row_of = |id: &str| {
        let at = drawing
            .find(&format!(r#"data-node="{id}""#))
            .unwrap_or_else(|| panic!("{id} not drawn"));
        let start = drawing[..at].rfind("<g ").unwrap();
        let end = start + drawing[start..].find("</g>").unwrap();
        drawing[start..end].to_owned()
    };
    let capture = row_of("10.77.9.67:8794");
    assert!(capture.contains(" off\""), "{capture}");
    assert!(capture.contains(">off</text>"), "{capture}");
    let down = row_of("10.77.9.67:8795");
    assert!(down.contains(" bad"), "{down}");
    // Not answering: said so, a hollow dot (#280: grey only with its
    // word), the head's colour red.
    assert!(down.contains(">not answering</text>"), "{down}");
    assert!(down.contains(r#"class="dot off""#), "{down}");
    let class = |row: &str| -> Vec<String> {
        row.split('"')
            .nth(1)
            .unwrap()
            .split(' ')
            .map(str::to_owned)
            .collect()
    };
    assert!(!class(&down).contains(&"off".to_owned()), "{down}");
    let on = row_of("10.77.9.67:8893");
    assert!(
        !class(&on).contains(&"off".to_owned()) && !on.contains(">off<"),
        "{on}"
    );
    let lone = row_of("10.77.9.99:80");
    assert!(lone.contains(r#"class="node service off"#), "{lone}");
    assert!(lone.contains(">off</text>"), "{lone}");
    let lone = super::super::service_node_of(&g, "10.77.9.99:80").unwrap();
    assert!(machine_of(&g, lone).is_none());
}

#[test]
fn a_lone_device_joined_to_a_pcs_name_draws_as_that_machine_with_its_one_row_in_its_place() {
    use dcontroller_api::MachineJoin;
    // Every PC reads as a PC (#260, SNV 15.12.2026): iem-mixer, the one
    // Dante device dcontroller knows of PC iemmixer-snv, placed on STAGE.
    let mut d = snv_devices();
    d.devices
        .push(super::tests::at("iem-mixer", "10.77.7.31", 2, &[]));
    let rig = |joins: &[MachineJoin], places: &[(&str, &str)]| {
        let mut g = snv_boxes(&d);
        g.places = places
            .iter()
            .map(|(n, p)| ((*n).to_owned(), (*p).to_owned()))
            .collect();
        with_machines(&g, &d, Some(&snv_video()), &snv_services(), joins)
    };
    let stage = [("iem-mixer", "STAGE")];
    let box_of =
        r#"<g class="node" data-testid="map-node" data-node="iem-mixer" data-place="STAGE""#;
    // No join: its own box, in its place; no machine.
    let g = rig(&[], &stage);
    assert!(machine_node_of(&g, "iemmixer-snv").is_none());
    let a = only(&g, Layer::Audio);
    assert!(svg(&a, &layout(&a), None).contains(box_of));
    // Joined to the PC's name: a frame headed by that name with the device
    // as its one row, in the device's place (the machine has none of its
    // own); a drag of the row moves the machine.
    let joined = [join("iem-mixer", "iemmixer-snv")];
    let g = rig(&joined, &stage);
    let a = only(&g, Layer::Audio);
    let p = layout(&a);
    let (f, rows) = frame(&a, &p, "iemmixer-snv");
    assert_eq!(rows.len(), 1);
    assert_eq!(f.h, 40.0 + ROW_H + 5.0);
    let m = machine_node_of(&a, "iemmixer-snv").unwrap();
    assert_eq!(super::super::place_of(&a, m), Some("STAGE"));
    let s = svg(&a, &p, None);
    assert!(
        s.contains(r#"<g class="node machine" data-testid="map-node" data-node="iemmixer-snv" data-machine="iemmixer-snv" data-place="STAGE" data-drag="iemmixer-snv""#),
        "{s}"
    );
    assert!(
        s.contains(r#"<g class="node row" data-testid="map-node" data-node="iem-mixer" data-place="STAGE" data-drag="iemmixer-snv""#),
        "{s}"
    );
    assert!(!s.contains(box_of), "{s}");
    assert!(
        s.contains("<title>iemmixer-snv · Dante 10.77.7.31</title>"),
        "{s}"
    );
    // Placed under the machine's name (a drag while it stood there): that
    // place is its own.
    let g = rig(&joined, &[("iem-mixer", "STAGE"), ("iemmixer-snv", "FOH")]);
    let m = machine_node_of(&g, "iemmixer-snv").unwrap();
    assert_eq!(super::super::place_of(&g, m), Some("FOH"));
    // Joined to its own name (case aside): its box as ever.
    let g = rig(&[join("iem-mixer", "IEM-MIXER")], &stage);
    assert!(
        g.nodes
            .iter()
            .all(|n| n.kind != NodeKind::Machine || !n.name.eq_ignore_ascii_case("iem-mixer"))
    );
    let a = only(&g, Layer::Audio);
    assert!(svg(&a, &layout(&a), None).contains(box_of));
}
