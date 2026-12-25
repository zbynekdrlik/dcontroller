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
    // The style sheet's smallest letter on the Map is 13 px.
    let css = include_str!("../../public/style.css");
    for rule in css.split('}').filter(|r| r.contains("svg.map")) {
        for size in rule.split("font-size:").skip(1) {
            let px: String = size
                .trim()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            assert!(px.parse::<f64>().unwrap() >= 13.0, "{rule}");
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
    // Level across the column of the desks, at a height off both.
    let points: Vec<(f64, f64)> = p.edges[k]
        .d
        .split([' ', 'M', 'C', 'L'])
        .filter_map(|t| t.split_once(','))
        .map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))
        .collect();
    let (left, right) = (desks[0].x, desks[0].x + BOX_W);
    let across: Vec<f64> = points
        .windows(2)
        .filter(|w| w[0].0 <= left && w[1].0 >= right && w[0].1 == w[1].1)
        .map(|w| w[0].1)
        .collect();
    assert_eq!(across.len(), 1, "{}", p.edges[k].d);
    assert!(points.iter().all(|q| q.0 <= left || q.0 >= right));
    for r in desks {
        assert!(across[0] < r.y || across[0] > r.y + r.h, "{across:?} {r:?}");
    }
}

#[test]
fn a_line_nearly_level_with_its_box_has_no_little_step() {
    // SNV's Video, 25.12.2026: `cam3` → `strih-snv` passed the column
    // between them 7 px beside its own box's height.
    let boxes = [
        ("aux", "Stage"),
        ("cam", "Stage"),
        ("top", "FOH"),
        ("low", "FOH"),
        ("obs", "Rack"),
    ];
    let d = Devices {
        devices: vec![
            dev("aux", 2, &[]),
            dev("cam", 2, &[]),
            dev("top", 2, &[]),
            dev("low", 2, &[]),
            dev("obs", 0, &[Some("cam")]),
        ],
        ..Devices::default()
    };
    let l = Links {
        links: vec![sum("cam", "obs", 1000, 100, 0, 0)],
        ..Links::default()
    };
    let mut g = build(&d, Some(&l), Span::H1);
    g.places = boxes.map(|(n, p)| (n.into(), p.into())).to_vec();
    let top = at(&g, "top");
    g.nodes[top].badge = Some(("clock lost".into(), false));
    let p = layout(&g);
    let (a, b) = pieces(&p.edges[0].d)[0];
    let r = p.nodes[at(&g, "cam")];
    assert!(a.1 == b.1 && b.0 > p.nodes[top].x + BOX_W, "{a:?} {b:?}");
    assert!(a.1 > r.y + 4.0 && a.1 < r.y + r.h - 4.0, "{a:?} {r:?}");
    assert!(a.1 != ((r.mid_y()) / 12.0).round() * 12.0, "{a:?}");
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
        labels::of(g, &p, None, None).iter().flatten().count()
    };
    // Three fine lines at one latency: one arrow, one label (and the one
    // of the line into the desk).
    let fine = graph(0);
    let at_amp = ends(&fine);
    assert_eq!(at_amp.len(), 3);
    assert!(at_amp.iter().all(|e| *e == at_amp[0]), "{at_amp:?}");
    assert_eq!(labels_at(&fine), 2);
    // The rack's line loses packets: its own arrow, its own label, the two
    // fine ones still together; room for a label between the arrows.
    let bad = graph(5000);
    let mut at_amp = ends(&bad);
    at_amp.sort_by(|a, b| a.1.total_cmp(&b.1));
    at_amp.dedup();
    assert_eq!(at_amp.len(), 2, "{at_amp:?}");
    assert!(at_amp[1].1 - at_amp[0].1 >= labels::HEIGHT, "{at_amp:?}");
    assert_eq!(labels_at(&bad), 3);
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
    // On the line itself short, so its label has room.
    let s = svg(&g, &layout(&g), None);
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

/// Rigs drawn at random (a fixed seed): up to 20 boxes in up to four
/// places, joined at many latencies (each its own arrow), some in trouble.
fn rigs(count: usize) -> Vec<Graph> {
    let mut seed = 7u64;
    let mut pick = |m: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) as usize) % m
    };
    let mut rig = || {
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
        g
    };
    (0..count).map(|_| rig()).collect()
}

/// A path's level and upright pieces, its bends left out.
fn pieces(d: &str) -> Vec<((f64, f64), (f64, f64))> {
    let mut at = (0.0, 0.0);
    let mut out = Vec::new();
    for part in d
        .split_inclusive(' ')
        .collect::<String>()
        .split(['M', 'L', 'C'])
    {
        let points: Vec<(f64, f64)> = part
            .split_whitespace()
            .filter_map(|t| t.split_once(','))
            .map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))
            .collect();
        match points[..] {
            [to] => {
                out.push((at, to));
                at = to;
            }
            [.., to] => at = to,
            [] => {}
        }
    }
    out.remove(0);
    out
}

#[test]
fn lines_of_two_sources_never_lie_over_each_other() {
    // They cross, at a right angle, or end in one arrow: whose line it is
    // can be followed with a finger.
    for (rig, g) in rigs(60).iter().enumerate() {
        let p = layout(g);
        for (k, (e, geo)) in g.edges.iter().zip(&p.edges).enumerate() {
            for (o, other) in g.edges.iter().zip(&p.edges).skip(k + 1) {
                if e.from == o.from || e.from == e.to || o.from == o.to {
                    continue;
                }
                for (a, b) in pieces(&geo.d) {
                    assert!(a.0 == b.0 || a.1 == b.1, "rig {rig}: {}", geo.d);
                    for (c, d) in pieces(&other.d) {
                        let along = |a: f64, b: f64, c: f64, d: f64| {
                            a.max(b).min(c.max(d)) - a.min(b).max(c.min(d))
                        };
                        let level = a.1 == b.1
                            && c.1 == d.1
                            && (a.1 - c.1).abs() < 3.0
                            && along(a.0, b.0, c.0, d.0) > 1.0;
                        let upright = a.0 == b.0
                            && c.0 == d.0
                            && (a.0 - c.0).abs() < 9.0
                            && along(a.1, b.1, c.1, d.1) > 1.0;
                        let one_arrow = geo.bundle == other.bundle && a.1 == c.1;
                        assert!(
                            !upright && (!level || one_arrow),
                            "rig {rig}: {} → {} {} over {} → {} {}",
                            g.nodes[e.from].name,
                            g.nodes[e.to].name,
                            geo.d,
                            g.nodes[o.from].name,
                            g.nodes[o.to].name,
                            other.d
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_box_sends_by_one_place_a_side_and_a_bundle_ends_in_one_arrow() {
    // Also where one of the lines stays in its box's own column, which has
    // no height of its own next to it (review of 25.12.2026).
    for (rig, g) in rigs(400).iter().enumerate() {
        let p = layout(g);
        for (k, (e, geo)) in g.edges.iter().zip(&p.edges).enumerate() {
            for (o, other) in g.edges.iter().zip(&p.edges).skip(k + 1) {
                if e.from == e.to || o.from == o.to {
                    continue;
                }
                let (at, to) = (pieces(&geo.d), pieces(&other.d));
                let (a, b) = (at[0].0, to[0].0);
                if e.from == o.from && a.0 == b.0 {
                    assert_eq!(a.1, b.1, "rig {rig}: {} | {}", geo.d, other.d);
                }
                let (a, b) = (at.last().unwrap().1, to.last().unwrap().1);
                if geo.bundle == other.bundle && e.to == o.to && a.0 == b.0 {
                    assert_eq!(a.1, b.1, "rig {rig}: {} | {}", geo.d, other.d);
                }
            }
        }
    }
}

#[test]
fn every_line_ends_at_its_box_however_many_it_has() {
    // A box is as high as the side with the most lines needs.
    for (rig, g) in rigs(60).iter().enumerate() {
        let p = layout(g);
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
