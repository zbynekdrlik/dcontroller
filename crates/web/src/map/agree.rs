//! One judgement of what is wrong (#345): whatever a view draws in a
//! trouble's colour its list says, whatever the list says is coloured, and
//! each view says its own network's troubles only. The independent review
//! of 24.12.2026 found the drawing, the list and the panel each judging by
//! rules of their own.

use super::machines::rows;
use super::testkit::{dev, machine_rig, machine_rig_with, need, rig, says, sum, texts, wrong};
use super::*;
use dcontroller_api::service::Service;
use dcontroller_api::{Absent, Devices, Links};

fn draw(g: &Graph) -> String {
    svg(g, &layout(g), None)
}

fn said(name: &str, words: &str, state: State) -> (String, String, State) {
    (name.to_owned(), words.to_owned(), state)
}

/// A rig service on the PC `pc1`.
fn svc(id: &str, app: &str, health: &str, links: serde_json::Value) -> Service {
    Service {
        id: id.into(),
        host: id.rsplit_once(':').unwrap().0.into(),
        app: Some(app.into()),
        health: Some(health.into()),
        status: serde_json::json!({"app": app, "health": health, "links": links}),
        age_s: Some(1),
        machine: Some(dcontroller_api::service::ServiceMachine {
            name: "pc1".into(),
            addresses: vec!["10.0.0.5".into()],
        }),
        ..Service::default()
    }
}

/// `services` with `d`'s devices in their PCs, as the page groups them.
fn grouped(services: &[Service], d: &Devices) -> Graph {
    let mut g = build(d, None, Span::M5);
    crate::services::with_services(&mut g, services, d, None);
    machines::with_machines(&g, d, None, services, &[])
}

/// The PC is off: what the reader says after a minute.
fn off(mut s: Service) -> Service {
    s.error = Some("Connection Failed: Connect error: No route to host (os error 113)".into());
    s.unwell_ms = Some(60_000);
    s
}

type Put = fn(&mut Node);

#[test]
fn whatever_is_coloured_is_listed_and_whatever_is_listed_is_coloured() {
    let puts: [(&str, Put); 16] = [
        ("same name", |n| n.same_name = Some(2)),
        ("silent", |n| n.silent = true),
        ("firewall", |n| n.leg_open = true),
        ("clock", |n| {
            n.badge = Some(("clock unlocked".into(), false))
        }),
        ("capture", |n| {
            n.capture = Some(("capture 9 lost".into(), State::Warn));
        }),
        ("dsync", |n| {
            n.dsync = Some(("dsync not locked".into(), State::Bad));
        }),
        ("encoder", |n| {
            n.out = Some(("out 25 fps".into(), State::Warn))
        }),
        ("lamp", |n| n.lamp = Some(crate::lamps::Trouble::Wifi)),
        ("past the hub", |n| n.past_hub = true),
        ("unreachable", |n| n.unreachable = true),
        ("warns and says why", |n| {
            n.health = Some(State::Warn);
            n.lines[1] = "the disk is 98 % full".into();
        }),
        ("bad and says nothing", |n| {
            n.health = Some(State::Bad);
            n.lines[1] = "bad".into();
        }),
        ("its program is bad and says nothing", |n| {
            n.program = Some(Program {
                id: "10.9.9.9:4455".into(),
                app: "obs".into(),
                version: None,
                health: State::Bad,
                words: "bad".into(),
            });
        }),
        ("its PC is off, a light was on WiFi", |n| {
            n.gone = true;
            n.lamp = Some(crate::lamps::Trouble::Wifi);
        }),
        ("switched off with a warning", |n| {
            n.off = true;
            n.health = Some(State::Warn);
            n.lines[1] = "the disk is 98 % full".into();
        }),
        ("fine", |_| {}),
    ];
    let mut seen = 0;
    for (what, put) in puts {
        for base in [rig(), machine_rig()] {
            for i in 0..base.nodes.len() {
                let kind = base.nodes[i].kind;
                let service = kind == NodeKind::Service || kind == NodeKind::Leg;
                let own = match what {
                    "its program is bad and says nothing" => kind == NodeKind::Video,
                    "unreachable" => kind == NodeKind::Service,
                    "warns and says why"
                    | "bad and says nothing"
                    | "switched off with a warning" => service,
                    "its PC is off, a light was on WiFi" => service || kind == NodeKind::Video,
                    "fine" => true,
                    _ => matches!(kind, NodeKind::Device | NodeKind::Video),
                };
                if !own || kind == NodeKind::Machine {
                    continue;
                }
                let mut g = base.clone();
                for e in &mut g.edges {
                    (e.state, e.trouble, e.lost, e.words) = (State::Ok, None, None, None);
                }
                put(&mut g.nodes[i]);
                rows::settle(&mut g);
                let mut anywhere = false;
                for l in Layer::ALL {
                    let v = only(&g, l);
                    let coloured: Vec<&str> = (0..v.nodes.len())
                        .filter(|&k| rows::shown_state(&v, k) >= State::Warn)
                        .map(|k| v.nodes[k].name.as_str())
                        .collect();
                    let said = wrong(&v);
                    assert_eq!(
                        coloured.is_empty(),
                        said.is_empty(),
                        "{what} on {} in {l:?}: coloured {coloured:?}, listed {said:?}",
                        base.nodes[i].name
                    );
                    seen += usize::from(!said.is_empty());
                    anywhere |= !said.is_empty();
                }
                let quiet = [
                    "fine",
                    "its PC is off, a light was on WiFi",
                    "switched off with a warning",
                ];
                assert!(
                    anywhere || quiet.contains(&what),
                    "{what} on {} is said in no view",
                    base.nodes[i].name
                );
            }
        }
    }
    assert!(seen > 40, "{seen}");
}

#[test]
fn a_fault_with_no_reason_is_listed_by_its_word() {
    let mut g = machine_rig();
    for e in &mut g.edges {
        (e.state, e.trouble) = (State::Ok, None);
    }
    let v = service_node_of(&g, "10.0.7.21:9000").unwrap();
    g.nodes[v].health = Some(State::Bad);
    g.nodes[v].lines[1] = "bad".into();
    rows::settle(&mut g);
    assert_eq!(
        wrong(&only(&g, Layer::Video)),
        [said("strih vdisplay", "fault", State::Bad)]
    );
}

#[test]
fn a_source_that_went_off_a_while_ago_is_counted_one_just_lost_is_amber() {
    let desk = || {
        let mut desk = dev("desk", 0, &[Some("mixer"), Some("mixer"), Some("player")]);
        let rx = &mut desk.channels.as_mut().unwrap().rx;
        rx[0].state = Some("unresolved".into());
        rx[1].state = Some("unresolved".into());
        rx[2].state = Some("connected".into());
        desk
    };
    let view = |ago_s: u64| {
        let d = Devices {
            devices: vec![desk(), dev("player", 2, &[])],
            absent: vec![Absent {
                device: dev("mixer", 8, &[]),
                last_seen: 1000,
                ago_s,
                elsewhere: None,
            }],
            ..Devices::default()
        };
        let l = Links {
            links: vec![sum("player", "desk", 1000, 100, 0, 0)],
            ..Links::default()
        };
        let mut g = build(&d, Some(&l), Span::M5);
        g.places = vec![
            ("desk".into(), "FOH".into()),
            ("player".into(), "FOH".into()),
        ];
        only(&g, Layer::Audio)
    };
    // Its application starts anew: nothing yet.
    assert!(wrong(&view(20)).is_empty());
    // Gone for minutes: said, and its box is drawn though no place is its.
    let lost = view(180);
    assert_eq!(
        wrong(&lost),
        [said("mixer → desk", "source off the network", State::Warn)]
    );
    let drawn = show::apply(&lost, &[], show::Reveal::default());
    assert!(node_of(&drawn.graph, "mixer").is_some());
    // Switched off long ago: no trouble, and the calm word is no "all good".
    let old = view(3600);
    assert!(wrong(&old).is_empty());
    assert_eq!(
        crate::mapstrip::calm(&old),
        Some(("1 connection good · 1 source off".to_owned(), "ok"))
    );
}

#[test]
fn each_problem_a_pc_says_stands_in_the_view_it_is_about() {
    let mut m = svc("10.0.0.5:8000", "machine", "bad", serde_json::json!([]));
    m.status["services"] = serde_json::json!([
        {"id": "vcapture", "app": "vcapture"},
        {"id": "mediabox-status", "app": "machine"},
    ]);
    m.problems = vec![
        "intercom-cambox: intercom-cambox.service is inactive".into(),
        "vcapture: vcapture.service is failed".into(),
        "the disk is 98 % full".into(),
    ];
    let hub = svc("10.0.0.5:8790", "intercom-hub", "ok", serde_json::json!([]));
    let cap = svc("10.0.0.5:8896", "vswitcher", "ok", serde_json::json!([]));
    let mut dante = dev("pc1-dante", 2, &[]);
    dante.address = "10.0.0.5:4440".into();
    let d = Devices {
        devices: vec![dante],
        ..Devices::default()
    };
    let words = |problems: &[&str]| {
        let mut m = m.clone();
        m.problems = problems.iter().map(|p| (*p).to_owned()).collect();
        let g = grouped(&[m, hub.clone(), cap.clone()], &d);
        Layer::ALL.map(|l| {
            wrong(&only(&g, l))
                .into_iter()
                .map(|w| w.1)
                .collect::<Vec<_>>()
                .join(" | ")
        })
    };
    let [intercom, capture, disk] = [
        "intercom-cambox: intercom-cambox.service is inactive",
        "vcapture: vcapture.service is failed",
        "the disk is 98 % full",
    ];
    // Audio, Video, Intercom.
    assert_eq!(
        words(&[intercom, capture, disk]),
        [
            disk.to_owned(),
            format!("{capture} · {disk}"),
            format!("{intercom} · {disk}"),
        ]
    );
    assert_eq!(words(&[capture]), ["", capture, ""]);
    // Of its status service itself: the PC's own, without that prefix.
    let own = "rig-awake.service is failed";
    assert_eq!(
        words(&["mediabox-status: rig-awake.service is failed"]),
        [own, own, own]
    );
    assert_eq!(words(&[intercom]), ["", "", intercom]);
}

#[test]
fn a_bad_leg_of_a_lone_service_is_listed_once() {
    let mut s = svc(
        "10.0.0.5:8790",
        "intercom-hub",
        "ok",
        serde_json::json!([{"id": "ana", "to": "phone-ana", "kind": "webrtc", "direction": "up",
            "health": "bad", "problems": ["no packets for 4 s"]}]),
    );
    s.machine = None;
    let g = grouped(&[s], &Devices::default());
    assert_eq!(
        wrong(&only(&g, Layer::Intercom)),
        [said(
            "intercom-hub → phone-ana",
            "no packets for 4 s",
            State::Bad
        )]
    );
}

#[test]
fn a_camera_that_is_a_dante_device_too_says_each_trouble_in_its_own_view() {
    let d = Devices {
        devices: vec![dev("cam1", 2, &[]), dev("desk", 0, &[Some("cam1")])],
        ..Devices::default()
    };
    let mut g = build(&d, None, Span::M5);
    let cam = node_of(&g, "cam1").unwrap();
    g.nodes[cam].capture = Some(("capture 500 lost".into(), State::Bad));
    g.nodes[cam].badge = Some(("clock unlocked".into(), false));
    let at = |l: Layer| wrong(&only(&g, l));
    assert_eq!(
        at(Layer::Audio),
        [said("cam1", "clock unlocked", State::Bad)]
    );
    assert_eq!(
        at(Layer::Video),
        [said("cam1", "capture 500 lost", State::Bad)]
    );
    assert!(at(Layer::Intercom).is_empty());
}

#[test]
fn a_pc_that_is_off_says_nothing_is_ok_or_wrong_on_its_lines() {
    let legs = serde_json::json!([
        {"id": "desk", "to": "desk", "kind": "dante", "direction": "both", "health": "bad",
            "problems": ["no audio"]},
        {"id": "amp", "to": "amp", "kind": "dante", "direction": "both", "health": "ok"}]);
    let hub = off(svc("10.0.0.5:8790", "intercom-hub", "ok", legs));
    let d = Devices {
        devices: vec![dev("desk", 2, &[]), dev("amp", 2, &[])],
        ..Devices::default()
    };
    let g = grouped(&[hub], &d);
    let v = only(&g, Layer::Intercom);
    assert!(wrong(&v).is_empty(), "{:?}", wrong(&v));
    let s = draw(&v);
    assert!(!s.contains("links ok") && !s.contains("link ok"), "{s}");

    // A picture from it: its node is off, so the line's age is no fault.
    let mut g = machine_rig();
    let strih = video_node_of(&g, "strih").unwrap();
    let vdisplay = service_node_of(&g, "10.0.7.21:9000").unwrap();
    g.nodes[strih].gone = true;
    g.nodes[vdisplay].gone = true;
    for e in g
        .edges
        .iter_mut()
        .filter(|e| matches!(e.sel, Sel::Video { .. }) && (e.from == strih || e.to == strih))
    {
        (e.state, e.trouble) = (State::Bad, Some("not read for 45 s".into()));
    }
    crate::services::quiet_lines(&mut g);
    rows::settle(&mut g);
    let v = only(&g, Layer::Video);
    assert!(wrong(&v).is_empty(), "{:?}", wrong(&v));
}

#[test]
fn a_service_that_names_no_health_says_unknown() {
    let odd = svc(
        "10.0.0.5:9000",
        "vdisplay",
        "degraded",
        serde_json::json!([]),
    );
    let v = only(&grouped(&[odd], &Devices::default()), Layer::Video);
    let s = draw(&v);
    assert!(says(&s, "unknown"), "{:?}", texts(&s));
    assert!(wrong(&v).is_empty());
}

#[test]
fn two_things_the_event_needs_of_one_row_are_not_said_again() {
    let g = machine_rig_with(|g| {
        let v = service_node_of(g, "10.0.7.21:9000").unwrap();
        g.nodes[v].ready = vec![
            need("not working", "stage TV: off"),
            need("not working", "hall TV: off"),
        ];
    });
    let v = only(&g, Layer::Video);
    assert!(wrong(&v).is_empty(), "{:?}", wrong(&v));
    let s = draw(&v);
    assert!(says(&s, "stage TV: off") && says(&s, "hall TV: off"));
}

#[test]
fn late_packets_too_few_for_a_colour_are_still_counted() {
    let d = Devices {
        devices: vec![dev("a", 2, &[]), dev("b", 0, &[Some("a")])],
        ..Devices::default()
    };
    let line = |late: u64| {
        let mut s = sum("a", "b", 1000, 100, 0, 0);
        s.late_5m = late;
        s.latency_5m_us = 1000;
        let l = Links {
            links: vec![s],
            resend: vec![dcontroller_api::resend::ResendLine {
                from: "a".into(),
                to: "b".into(),
                on: true,
                state: "granted".into(),
                ..Default::default()
            }],
            ..Links::default()
        };
        build(&d, Some(&l), Span::M5).edges.remove(0)
    };
    let few = line(5);
    assert_eq!(few.state, State::Ok);
    assert_eq!(few.lost, None);
    let words = few.words.unwrap();
    assert!(words.starts_with("5 late in the last"), "{words}");
    assert!(line(0).words.unwrap().starts_with("no late packets"));
    let many = line(9);
    assert_eq!(
        (many.state, many.lost.as_deref()),
        (State::Warn, Some("9 late"))
    );
}
