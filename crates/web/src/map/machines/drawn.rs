//! A machine as it is drawn (#260): its frame with a row per part, each
//! line at its row, its name on its head, the rows a device's show
//! setting leaves out, and "no place set".

use dcontroller_api::Absent;

use super::super::show;
use super::super::testkit::{self, machine_rig};
use super::super::{
    Graph, Layer, NodeKind, Placed, Rect, Sel, Span, build, layout, machine_node_of, machine_of,
    only, rows_of, svg,
};
use super::tests::{at, join, snv_boxes, snv_devices, snv_services, snv_video, with_mac};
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

/// How high machine `m`'s frame is with one row that has nothing to say.
fn one_row(g: &Graph, m: usize, p: &Placed) -> f64 {
    head_height(&g.nodes[m], p.nodes[m].w) + ROW_H + PAD_H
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
            // The head, then each row with its lines of words under it, a
            // part under its service standing in (#280), all in the frame.
            let entries = rows::entries(&v, m);
            let mut y = f.y + head_height(n, f.w);
            for e in &entries {
                let (dx, r) = (if e.sub { SUB_X } else { 0.0 }, p.nodes[e.node]);
                let name = &v.nodes[e.node].name;
                assert_eq!((r.x, r.w), (f.x + dx, f.w - dx), "{layer:?} {name}");
                assert!(r.h >= ROW_H && r.y >= y - 0.01, "{layer:?} {name}");
                y = r.y + r.h;
            }
            assert!(y < f.y + f.h, "{layer:?} {}", n.name);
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
    // With no place at all `daw` stands in the first column: its ways are
    // arcs on the drawing too, each at one side of it.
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
        assert_eq!(from.0, to.0, "{to_dante}");
        assert!([f.x, f.x + f.w].contains(&from.0), "{to_dante}");
        let xs = p.edges[k]
            .d
            .split([' ', 'M', 'C'])
            .filter_map(|xy| xy.split_once(',')?.0.parse::<f64>().ok());
        for x in xs {
            assert!(x >= 0.0 && x <= p.width, "{to_dante}: {x} off the drawing");
        }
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
    // Each view has its own rows (#345): Video what makes the picture, a
    // service named by its app, never by its address or its version (the
    // hover has them); its video node's row says what it is (its name is on
    // the head).
    let drawn = |s: &str, name: &str, class: &str| {
        s.contains(&format!(
            r#"<g class="{class}" data-testid="map-node" data-node="{name}""#
        ))
    };
    let (hub, tally) = ("10.77.9.202:8790", "10.77.9.202:9240");
    assert!(testkit::says(&s, "strih-tally"), "{s}");
    assert!(
        !testkit::texts(&s)
            .iter()
            .any(|t| t.contains("10.77.9.202:"))
    );
    assert!(testkit::says(&s, "obs"), "{s}");
    assert!(drawn(&s, tally, "node service row"), "{s}");
    for gone in [hub, "strih-snv-obs", "strih-snv-intercom"] {
        assert!(!s.contains(&format!(r#"data-node="{gone}""#)), "{gone}");
    }
    let i = only(&g, Layer::Intercom);
    let i = svg(&i, &layout(&i), None);
    assert!(testkit::says(&i, "intercom-hub"), "{i}");
    assert!(drawn(&i, hub, "node service row"), "{i}");
    assert!(!i.contains(&format!(r#"data-node="{tally}""#)), "{i}");
    // A service's row carries its id, as its box does.
    assert!(s.contains(r#"data-node="10.77.9.202:9240" data-service="10.77.9.202:9240""#));
    // A machine with no name yet: its address, marked, on the Audio view,
    // where the Dante devices are the rows.
    let a = only(&g, Layer::Audio);
    let s = svg(&a, &layout(&a), None);
    assert!(
        s.contains(r#"<text class="name unnamed" "#) && s.contains(">10.77.7.30</text>"),
        "{s}"
    );
    assert!(
        s.contains("<title>10.77.7.30 · ok · no name set</title>"),
        "{s}"
    );
    assert!(
        s.contains("<title>strih-snv · ok · 10.77.9.202 · Dante 10.77.7.115</title>"),
        "{s}"
    );
    for (name, on) in [("strih-snv-obs", true), ("strih-snv-intercom", true)] {
        assert_eq!(s.contains(&format!(r#"data-node="{name}""#)), on, "{name}");
    }
    for gone in [hub, tally] {
        assert!(!s.contains(&format!(r#"data-node="{gone}""#)), "{gone}");
    }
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
    let d = show::apply(&a, &[set("player")], false);
    assert_eq!(d.hidden, ["player"]);
    assert!(!names(&d.graph).contains(&"player".to_owned()));
    let daw = machine_node_of(&d.graph, "daw").unwrap();
    let rows: Vec<&str> = rows_of(&d.graph, daw)
        .into_iter()
        .map(|r| d.graph.nodes[r].name.as_str())
        .collect();
    assert_eq!(rows, ["bridge"]);
    let p = layout(&d.graph);
    assert_eq!(p.nodes[daw].h, one_row(&d.graph, daw, &p));
    assert!(d.graph.nodes.iter().any(|n| n.kind == NodeKind::Asio));
    // Both left out: the machine is not drawn, nor what hung from a row.
    let d = show::apply(&a, &[set("player"), set("bridge")], false);
    for gone in ["daw", "bridge", "player", "SoundGrid"] {
        assert!(!names(&d.graph).contains(&gone.to_owned()), "{gone}");
    }
    assert_eq!(d.hidden, ["bridge", "player"]);
    // The desk left out: the one row `strih` has in Audio, so no `strih`.
    let d = show::apply(&a, &[set("desk")], false);
    for gone in ["desk", "strih"] {
        assert!(!names(&d.graph).contains(&gone.to_owned()), "{gone}");
    }
    assert!(machine_node_of(&d.graph, "daw").is_some());
    // The button draws them again: the view as it was.
    let all = show::apply(&a, &[set("desk"), set("player"), set("bridge")], true);
    let mut same = all.graph.clone();
    same.nodes.iter_mut().for_each(|n| n.shown_hidden = false);
    assert_eq!(same, a);
    // Their rows stand out, and the frame that holds one keeps its name.
    let s = svg(&all.graph, &layout(&all.graph), None);
    for (class, name) in [
        ("row was-hidden", "player"),
        ("row was-hidden", "desk"),
        ("machine with-hidden", "daw"),
        ("machine with-hidden", "strih"),
    ] {
        let tag = format!(r#"<g class="node {class}" data-testid="map-node" data-node="{name}""#);
        assert!(s.contains(&tag), "{tag}\n{s}");
    }
    assert_eq!(all.hidden, ["desk", "bridge", "player"]);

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
    let d = show::apply(&a, &[set("bridge")], false);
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
            let mut y = p.nodes[m].y + head_height(n, p.nodes[m].w);
            for e in rows::entries(&v, m) {
                let dx = if e.sub { SUB_X } else { 0.0 };
                let r = p.nodes[e.node];
                let name = &v.nodes[e.node].name;
                assert_eq!(r.x, p.nodes[m].x + dx, "{layer:?} {name}");
                assert!(r.y >= y - 0.01, "{layer:?} {name}");
                y = r.y + r.h;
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

/// SNV 25.12.2026 (#345): songs-snv off since before dcontroller started.
/// Audio headed its box `10.77.7.26`, Video drew two boxes with a bare
/// address. The server knows its services by their last word (`seen.rs`).
#[test]
fn a_pc_off_since_before_the_server_started_is_one_box_with_its_name() {
    use dcontroller_api::service::{Service, ServiceMachine};
    let mut d = snv_devices();
    d.absent = ["songs-snv", "wall-songs-snv"]
        .map(|name| Absent {
            device: with_mac(at(name, "10.77.7.26", 2, &[]), "00:1d:c1:aa:00:26"),
            ago_s: 7200,
            ..Absent::default()
        })
        .into();
    // A receiver still asks for each, so the Audio view has them.
    let asks = [Some("songs-snv"), Some("wall-songs-snv")];
    d.devices.push(at("ears", "10.77.7.200", 0, &asks));
    let silent = |id: &str, app: Option<&str>| Service {
        id: id.into(),
        host: id.split(':').next().unwrap().into(),
        app: app.map(Into::into),
        machine: app.map(|_| ServiceMachine {
            name: "songs-snv".into(),
            addresses: vec!["10.77.9.26".into(), "10.77.7.26".into()],
        }),
        error: Some("Connect error: No route to host (os error 113)".into()),
        unwell_ms: Some(dcontroller_api::HELD_MS),
        ..Service::default()
    };
    let heads = |known: bool, layer: Layer| {
        let mut services = snv_services();
        services.push(silent("10.77.9.26:8940", known.then_some("songplayer")));
        services.push(silent("songs-snv.lan:8898", known.then_some("wall-songs")));
        let mut g = build(&d, None, Span::H1);
        super::super::with_video(&mut g, &snv_video(), Span::H1);
        crate::services::with_services(&mut g, &services, &d, Some(&snv_video()));
        let g = only(
            &with_machines(&g, &d, Some(&snv_video()), &services, &[]),
            layer,
        );
        let mut all: Vec<(String, usize)> = (0..g.nodes.len())
            .filter(|&i| machine_of(&g, i).is_none())
            .filter(|&i| {
                let of = |s: &str| s.contains("songs-snv") || s.contains(".26");
                of(&g.nodes[i].name) || rows_of(&g, i).iter().any(|&r| of(&g.nodes[r].name))
            })
            .map(|i| (g.nodes[i].name.clone(), rows_of(&g, i).len()))
            .collect();
        all.sort();
        all
    };
    for layer in [Layer::Audio, Layer::Video] {
        assert_eq!(
            heads(true, layer),
            [("songs-snv".to_owned(), 2)],
            "{layer:?}"
        );
        // What a server that never heard them has to show.
        assert_ne!(
            heads(false, layer),
            [("songs-snv".to_owned(), 2)],
            "{layer:?}"
        );
    }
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
    // The PC's own status service, fine: no row (#345).
    assert!(!drawing.contains(r#"data-node="10.77.9.67:8893""#));
    let lone = row_of("10.77.9.99:80");
    assert!(lone.contains(r#"class="node service off"#), "{lone}");
    assert!(testkit::says(&lone, "off"), "{lone}");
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
    let m = machine_node_of(&a, "iemmixer-snv").unwrap();
    assert_eq!(f.h, one_row(&a, m, &p));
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
        s.contains("<title>iemmixer-snv · ok · Dante 10.77.7.31</title>"),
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
