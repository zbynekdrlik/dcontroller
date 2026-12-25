//! The Map readable at first sight (#345, owner 24.12.2026: "texty su
//! urezane", "cele to je hroze malicke"): nothing said is cut or lies over
//! something else, a unit is never less than a pixel, and what is wrong is
//! said. The rules the drawing keeps for every rig, tested on the host.

use super::testkit::{self, dev, sum};
use super::text::{SMALL_PX, width};
use super::*;
use dcontroller_api::{Devices, Links, Source};

/// A rig in places: a rack feeding the desk beside it and the amplifier
/// two columns on, with names as long as the venue's.
fn hall() -> (Devices, Vec<(String, String)>) {
    let d = Devices {
        devices: vec![
            dev("stage-rack-tascam-accelerator-one", 8, &[]),
            dev(
                "desk-with-a-rather-long-name",
                8,
                &[Some("stage-rack-tascam-accelerator-one")],
            ),
            dev("desk-b", 2, &[]),
            dev(
                "amp",
                0,
                &[
                    Some("stage-rack-tascam-accelerator-one"),
                    Some("desk-with-a-rather-long-name"),
                    Some("desk-b"),
                ],
            ),
        ],
        ..Devices::default()
    };
    let places = [
        ("stage-rack-tascam-accelerator-one", "Stage"),
        ("desk-with-a-rather-long-name", "FOH"),
        ("desk-b", "FOH"),
        ("amp", "Hall"),
    ]
    .map(|(n, p)| (n.to_owned(), p.to_owned()));
    (d, places.to_vec())
}

fn links(late: u64) -> Links {
    let rack = "stage-rack-tascam-accelerator-one";
    Links {
        links: vec![
            sum(rack, "desk-with-a-rather-long-name", 1000, 100, 0, 0),
            sum(rack, "amp", 1000, 100, late, late),
            sum("desk-with-a-rather-long-name", "amp", 1000, 100, 0, 0),
            sum("desk-b", "amp", 1000, 100, 0, 0),
        ],
        ..Links::default()
    }
}

fn graph(late: u64) -> Graph {
    let (d, places) = hall();
    let mut g = build(&d, Some(&links(late)), Span::H1);
    g.places = places;
    g
}

fn at(g: &Graph, name: &str) -> usize {
    g.nodes.iter().position(|n| n.name == name).unwrap()
}

/// A path's last point: where its line ends.
fn end(d: &str) -> (f64, f64) {
    let (x, y) = d
        .rsplit(' ')
        .next()
        .unwrap()
        .trim_start_matches('L')
        .split_once(',')
        .unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

#[test]
fn every_name_and_every_trouble_is_whole_inside_its_box() {
    let mut g = graph(0);
    let desk = at(&g, "desk-with-a-rather-long-name");
    let trouble = "clock unlocked since the switch at the stage was restarted";
    g.nodes[desk].badge = Some((trouble.into(), false));
    let s = svg(&g, &layout(&g), None);
    assert!(!s.contains('…'), "{s}");
    // A name takes the lines it needs; so does a trouble, as one text.
    for n in &g.nodes {
        let i = s.find(&format!(r#"data-node="{}""#, n.name)).unwrap();
        let of = &s[i..i + s[i..].find("</g>").unwrap()];
        let name: String = testkit::texts(of)
            .into_iter()
            .take_while(|t| t != trouble)
            .collect();
        assert_eq!(name, n.name);
    }
    assert!(testkit::says(&s, trouble), "{s}");
    let room = BOX_W - 24.0;
    for line in text::wrap(trouble, room, SMALL_PX) {
        assert!(width(&line, SMALL_PX) <= room, "{line}");
    }
    // Its box is as high as what it says.
    let p = layout(&g);
    assert!(p.nodes[desk].h > p.nodes[at(&g, "desk-b")].h);
}

#[test]
fn a_unit_is_a_pixel_or_more_on_every_page() {
    let g = graph(0);
    let least = layout(&g);
    // A narrow page scrolls: nothing shrinks.
    let phone = fit(&g, 360.0, 600.0);
    assert_eq!((phone.width, phone.least), (least.width, least.width));
    // A wide one gives its width to the gaps, the boxes keep theirs.
    let laptop = fit(&g, least.width + 200.0, least.height);
    assert_eq!(laptop.width, least.width + 200.0);
    assert!(laptop.nodes.iter().all(|r| r.w == BOX_W));
    // A big one with height to spare enlarges it, up to its limit.
    let wall = fit(&g, least.width * 3.0, least.height * 3.0);
    assert!((wall.width - least.width * 3.0 / SCALE_MAX).abs() < 0.01);
    // The style sheet's smallest letter on the Map is 12 px, and a PC's
    // name is clearly bigger than a service's in it (owner 25.12.2026).
    let css = include_str!("../../public/style.css");
    for rule in css.split('}').filter(|r| r.contains("svg.map")) {
        for size in rule.split("font-size:").skip(1) {
            let px: String = size
                .trim()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            assert!(px.parse::<f64>().unwrap() >= 12.0, "{rule}");
        }
    }
}

#[test]
fn a_line_past_a_column_runs_between_its_boxes_never_behind_one() {
    let g = graph(0);
    let p = layout(&g);
    let (rack, amp) = (at(&g, "stage-rack-tascam-accelerator-one"), at(&g, "amp"));
    let k = g
        .edges
        .iter()
        .position(|e| e.from == rack && e.to == amp)
        .unwrap();
    let desks = ["desk-with-a-rather-long-name", "desk-b"].map(|n| p.nodes[at(&g, n)]);
    // Straight across the column of the desks, at a height off both.
    let points: Vec<(f64, f64)> = p.edges[k]
        .d
        .split([' ', 'M', 'C', 'L'])
        .filter_map(|t| t.split_once(','))
        .map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))
        .collect();
    let across: Vec<f64> = points
        .iter()
        .filter(|(x, _)| (*x - desks[0].x).abs() < 0.1 || (*x - desks[0].x - BOX_W).abs() < 0.1)
        .map(|(_, y)| *y)
        .collect();
    assert_eq!(across.len(), 2, "{}", p.edges[k].d);
    assert_eq!(across[0], across[1]);
    for r in desks {
        assert!(across[0] < r.y || across[0] > r.y + r.h, "{across:?} {r:?}");
    }
}

#[test]
fn lines_that_say_one_thing_end_in_one_arrow_and_one_in_trouble_alone() {
    let ends = |g: &Graph| -> Vec<(f64, f64)> {
        let p = layout(g);
        let amp = at(g, "amp");
        g.edges
            .iter()
            .zip(&p.edges)
            .filter(|(e, _)| e.to == amp)
            .map(|(_, geo)| end(&geo.d))
            .collect()
    };
    let labels_at = |g: &Graph| {
        let p = layout(g);
        let shown = |hover| {
            let kept = labels::of(g, &p, None, hover, None);
            kept.iter().flatten().count()
        };
        // At rest, and with the receiver pointed at.
        (shown(None), shown(Some("amp")))
    };
    // Three fine lines at one latency: one arrow, one label.
    let fine = graph(0);
    let at_amp = ends(&fine);
    assert_eq!(at_amp.len(), 3);
    assert!(at_amp.iter().all(|e| *e == at_amp[0]), "{at_amp:?}");
    assert_eq!(labels_at(&fine), (0, 1));
    // The rack's line loses packets: its own arrow, its own label, the two
    // fine ones still together, the arrows apart.
    let bad = graph(5000);
    let mut at_amp = ends(&bad);
    at_amp.sort_by(|a, b| a.1.total_cmp(&b.1));
    at_amp.dedup();
    assert_eq!(at_amp.len(), 2, "{at_amp:?}");
    assert!(at_amp[1].1 - at_amp[0].1 >= PORT_LABEL, "{at_amp:?}");
    assert_eq!(labels_at(&bad), (1, 2));
}

#[test]
fn a_subscribed_channel_that_does_not_come_is_said_with_its_name() {
    // SNV 24.12.2026: `iem-snv` subscribed `HAND 2 mic 07`, which its
    // source no longer had, and nothing on the Map said which.
    let channel = |label: &str| Source {
        channel: label.into(),
        device: "rack".into(),
    };
    let mut rack = dev("rack", 2, &[]);
    rack.channels.as_mut().unwrap().tx[0].label = "MIC 1".into();
    let mut iem = dev("iem", 0, &[Some("rack"), Some("rack"), Some("rack")]);
    let rx = &mut iem.channels.as_mut().unwrap().rx;
    for (r, (label, state)) in rx.iter_mut().zip([
        ("MIC 1", "connected"),
        ("02", "connected"),
        ("HAND 2 mic 07", "unresolved"),
    ]) {
        r.source = Some(channel(label));
        r.state = Some(state.into());
    }
    let with = |iem: &dcontroller_api::Device| Devices {
        devices: vec![rack.clone(), iem.clone()],
        ..Devices::default()
    };
    let l = Links {
        links: vec![sum("rack", "iem", 1000, 100, 0, 0)],
        ..Links::default()
    };
    let g = build(&with(&iem), Some(&l), Span::M5);
    assert_eq!(
        testkit::wrong(&g),
        [(
            "rack → iem".to_owned(),
            "source has no channel: HAND 2 mic 07".to_owned(),
            State::Warn
        )]
    );
    // On the line itself short, so its label has room; its latency while
    // it is pointed at.
    let p = layout(&g);
    let s = svg(&g, &p, None);
    assert!(testkit::says(&s, "1 not received"), "{s}");
    let show = Show {
        hover: Some("iem".into()),
        ..Show::default()
    };
    let s = svg_with(&g, &p, None, &show);
    assert!(testkit::says(&s, "1 ms · 1 not received"), "{s}");
    // One the source does have, and one that lost packets too.
    iem.channels.as_mut().unwrap().rx[1].state = Some("unresolved".into());
    let mut lossy = l.clone();
    lossy.links[0].late_5m = 100;
    let g = build(&with(&iem), Some(&lossy), Span::M5);
    assert_eq!(
        testkit::wrong(&g)[0].1,
        "100 late · source has no channel: HAND 2 mic 07 · not received: 02"
    );
    // A state not read says nothing.
    for r in &mut iem.channels.as_mut().unwrap().rx {
        r.state = None;
    }
    assert!(testkit::wrong(&build(&with(&iem), Some(&l), Span::M5)).is_empty());
}

#[test]
fn a_device_that_does_not_answer_says_so_on_its_box() {
    let (mut d, places) = hall();
    d.devices[2].error = Some("timed out".into());
    let mut g = build(&d, Some(&links(0)), Span::H1);
    g.places = places;
    assert_eq!(
        testkit::wrong(&g),
        [("desk-b".to_owned(), "not answering".to_owned(), State::Warn)]
    );
    let s = svg(&g, &layout(&g), None);
    assert!(testkit::says(&s, "not answering"), "{s}");
}

/// Where a line's path begins.
fn start(d: &str) -> (f64, f64) {
    let (x, y) = d[1..].split_once([',', ' ']).unwrap();
    let y = y
        .split(|c: char| c.is_ascii_alphabetic() || c == ' ' || c == ',')
        .next()
        .unwrap();
    (x.trim().parse().unwrap(), y.trim().parse().unwrap())
}

#[test]
fn every_line_ends_at_its_box_however_many_it_has() {
    // Boxes of one column joined by arcs, others from the columns beside
    // it, at many latencies (each its own arrow): a box is as high as the
    // side with the most of them needs.
    let mut seed = 7u64;
    let mut pick = |m: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) as usize) % m
    };
    for rig in 0..60 {
        let n = 6 + pick(14);
        let names: Vec<String> = (0..n).map(|i| format!("dev{i}")).collect();
        let mut all = Vec::new();
        let devices = (0..n)
            .map(|i| {
                let rx: Vec<Option<&str>> = (0..pick(5))
                    .map(|_| Some(names[pick(n)].as_str()))
                    .collect();
                for s in rx.iter().flatten() {
                    let lat = [1000, 2000, 250, 5000][pick(4)];
                    let late = if pick(8) == 0 { 5000 } else { 0 };
                    all.push(sum(s, &names[i], lat, 1, late, 0));
                }
                dev(&names[i], 2, &rx)
            })
            .collect();
        let d = Devices {
            devices,
            ..Devices::default()
        };
        let l = Links {
            links: all,
            ..Links::default()
        };
        let mut g = build(&d, Some(&l), Span::H1);
        g.places = names
            .iter()
            .map(|x| (x.clone(), format!("P{}", pick(4))))
            .collect();
        let p = layout(&g);
        for (e, geo) in g.edges.iter().zip(&p.edges) {
            if e.from == e.to {
                continue;
            }
            for (y, b) in [
                (start(&geo.d).1, p.nodes[e.from]),
                (end(&geo.d).1, p.nodes[e.to]),
            ] {
                assert!(
                    y >= b.y - 0.5 && y <= b.y + b.h + 0.5,
                    "rig {rig}: {} → {} at {y} off {b:?}",
                    g.nodes[e.from].name,
                    g.nodes[e.to].name
                );
            }
        }
    }
}

#[test]
fn a_pcs_name_is_bigger_than_its_services_and_a_line_is_thin() {
    // Owner 25.12.2026: "uz nie je ani rozdiel medzi nazvom pc a servicom
    // vo vnutri", "hrubych ciar ktore si tiez zbytocne zhrubil".
    let css = include_str!("../../public/style.css");
    let of = |rule: &str, what: &str| -> f64 {
        let at = css.find(rule).unwrap_or_else(|| panic!("no {rule}"));
        let body = &css[at + rule.len()..];
        let body = &body[..body.find('}').unwrap()];
        let value = body.split(what).nth(1).unwrap();
        let end = |c: char| !(c.is_ascii_digit() || c == '.');
        value
            .trim_start()
            .split(end)
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let pc = "svg.map .node text { ";
    let row = "svg.map .node.row text.name, svg.map .node.machine g text.name { ";
    let (big, small) = (of(pc, "font-size:"), of(row, "font-size:"));
    assert!(big >= small + 3.0, "{big} and {small}");
    assert!(of(pc, "font-weight:") >= of(row, "font-weight:") + 200.0);
    let line = of("svg.map .edge path.line { ", "stroke-width:");
    assert!(line <= 1.5, "{line}");
}

#[test]
fn a_good_lines_shade_says_which_way_its_arrow_points() {
    // Owner 25.12.2026: "teraz pracne musim hladat ci sipka ide dolava
    // alebo doprava".
    let g = graph(5000);
    let p = layout(&g);
    let s = svg(&g, &p, None);
    let mut ways = Vec::new();
    for (e, geo) in g.edges.iter().zip(&p.edges) {
        let tag = format!(r#"data-edge="{}""#, esc(&e.sel.hash()));
        let at = s.find(&tag).unwrap();
        let class = s[..at].rsplit(r#"class=""#).next().unwrap();
        let class = class.split('"').next().unwrap();
        let shade = class.split(' ').nth(2);
        if e.state != State::Ok {
            assert_eq!(class, format!("edge {}", e.state.class()));
            continue;
        }
        // Into its receiver's left side: to the right.
        let right = (end(&geo.d).0 - p.nodes[e.to].x).abs() < 0.2;
        assert_eq!(geo.right, right);
        let shade = shade.unwrap();
        assert_eq!(shade.starts_with('r'), right, "{class}");
        // Its arrow has the line's shade.
        let line = &s[at..at + s[at..].find("</g>").unwrap()];
        assert!(line.contains(&format!("url(#map-arrow-{shade})")), "{line}");
        ways.push((e.from, shade.to_owned()));
    }
    // Lines of one sender one way have one shade, two senders two.
    for (a, x) in &ways {
        for (b, y) in &ways {
            if x[..1] == y[..1] {
                assert_eq!(a == b, x == y, "{ways:?}");
            }
        }
    }
    assert!(ways.len() > 2);
}
