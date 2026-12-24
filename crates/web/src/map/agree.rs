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
    let all = |ago_s: u64| {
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
            // The recorder keeps a connection for an hour after its last
            // packet, clean; `mixer`'s lost some in that hour.
            links: vec![
                sum("player", "desk", 1000, 100, 0, 0),
                sum("mixer", "desk", 1000, 100, 3, 0),
            ],
            ..Links::default()
        };
        let mut g = build(&d, Some(&l), Span::H1);
        g.places = vec![
            ("desk".into(), "FOH".into()),
            ("player".into(), "FOH".into()),
        ];
        g
    };
    let view = |ago_s: u64| only(&all(ago_s), Layer::Audio);
    // Its application starts anew: nothing yet.
    assert!(wrong(&view(20)).is_empty());
    // Gone for minutes: said, and its box is drawn though no place is its.
    let lost = view(180);
    assert_eq!(
        wrong(&lost),
        [said(
            "mixer → desk",
            "3 late in the last hour · source off the network",
            State::Warn
        )]
    );
    // One shown only while it is on is off as a matter of course, whatever
    // else its line says.
    let mut course = all(180);
    show::expected_off(
        &mut course,
        &[dcontroller_api::DeviceShow {
            device: "mixer".into(),
            show: dcontroller_api::MapShow::WhenOn,
        }],
    );
    assert!(wrong(&only(&course, Layer::Audio)).is_empty());
    let drawn = show::apply(&lost, &[], show::Reveal::default());
    assert!(node_of(&drawn.graph, "mixer").is_some());
    // Switched off long ago: no trouble, and nothing arrives, so its line is
    // no good one either, whatever the last hour's figures say.
    for ago_s in [700, 3000, 7200] {
        let old = view(ago_s);
        assert!(wrong(&old).is_empty(), "{ago_s}");
        let line = Sel::Link {
            from: "mixer".into(),
            to: "desk".into(),
        };
        assert_eq!(
            edge_of(&old, &line).map(|e| e.state),
            Some(State::Unknown),
            "{ago_s}"
        );
        assert_eq!(
            crate::mapstrip::calm(&old),
            Some(("1 connection good · 1 source off".to_owned(), "ok"))
        );
    }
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
    quiet_lines(&mut g);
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

#[test]
fn late_packets_that_are_accepted_are_no_trouble_and_still_counted() {
    // #351: foh-send-snv, a fallback whose late packets the owner accepted.
    let d = Devices {
        devices: vec![dev("a", 2, &[]), dev("b", 0, &[Some("a")])],
        ..Devices::default()
    };
    let line = |accepted: bool, d: &Devices| {
        let mut s = sum("a", "b", 1000, 100, 0, 0);
        (s.late_5m, s.latency_5m_us, s.late_accepted) = (71, 1000, accepted);
        let l = Links {
            links: vec![s],
            ..Links::default()
        };
        build(d, Some(&l), Span::M5).edges.remove(0)
    };
    assert_eq!(line(false, &d).state, State::Bad);
    let e = line(true, &d);
    assert_eq!((e.state, e.lost.as_deref()), (State::Ok, None));
    let says = "late packets 71 in the last 5 minutes, accepted";
    assert!(e.title.contains(says), "{}", e.title);
    let words = Some("71 late in the last 5 minutes, accepted");
    assert_eq!((e.words.as_deref(), e.weight), (words, (0, 0)));
    // A trouble of another kind keeps its colour.
    let mut deaf = d.clone();
    let ch = deaf.devices[1].channels.as_mut().unwrap();
    ch.rx[0].state = Some("error".into());
    assert!(line(true, &deaf).state >= State::Warn);
}

/// `strih` receives `cam1`'s picture over JPEG XS and does not answer since
/// `age_s`, `error` being what its last ask said.
fn cut(error: &str, age_s: i64) -> dcontroller_api::VideoReport {
    let node = |name: &str, kind: &str| dcontroller_api::VideoNode {
        name: name.into(),
        kind: kind.into(),
        ..Default::default()
    };
    dcontroller_api::VideoReport {
        nodes: vec![
            node("cam1", "cambox"),
            dcontroller_api::VideoNode {
                error: Some(error.into()),
                age_s: Some(age_s),
                ..node("strih", "obs")
            },
        ],
        connections: vec![dcontroller_api::VideoConn {
            id: "v1".into(),
            node: "strih".into(),
            source: "cam1".into(),
            sink: "strih".into(),
            kind: "jxs".into(),
            direction: "in".into(),
            quality_health: Some("bad".into()),
            quality_problems: vec![format!("not read for {age_s} s")],
            ..Default::default()
        }],
        ..Default::default()
    }
}

const NO_HOST: &str = "Connection Failed: Connect error: No route to host (os error 113)";

#[test]
fn a_video_pc_switched_off_is_no_trouble_from_its_first_second() {
    // Its receiver's record, whichever box the receiver is: a video node, a
    // Dante device, or a source nobody hears any more.
    let rigs: [(&str, Devices); 3] = [
        ("a video node", Devices::default()),
        (
            "a Dante device",
            Devices {
                devices: vec![dev("strih", 2, &[])],
                ..Devices::default()
            },
        ),
        (
            "an absent device",
            Devices {
                devices: vec![dev("desk", 0, &[Some("strih")])],
                ..Devices::default()
            },
        ),
    ];
    for (what, d) in &rigs {
        for age in [31, 45, 59, 60, 120, 7200] {
            // Nothing is there: its PC is off.
            let v = cut(NO_HOST, age);
            assert_eq!(video_trouble(&v), None, "{what} {age}");
            // With the services read, and before their first answer.
            for read in [false, true] {
                let mut g = build(d, None, Span::M5);
                with_video(&mut g, &v, Span::M5);
                if read {
                    crate::services::with_services(&mut g, &[], d, Some(&v));
                }
                let said = wrong(&only(&g, Layer::Video));
                assert!(said.is_empty(), "{what} {age} {read}: {said:?}");
            }
        }
        // It answers no more though its PC is there: said once it lasts.
        for (age, counts) in [(45, false), (60, true), (120, true)] {
            let v = cut("timed out", age);
            assert_eq!(video_trouble(&v).is_some(), counts, "{what} {age}");
        }
    }
}

#[test]
fn a_line_from_a_camera_whose_pc_is_off_is_not_measured_whichever_box_it_is() {
    // The strih answers and says no picture comes: the camera is off, so
    // nothing is wrong with the line.
    let mut v = cut("", 1);
    v.nodes[1].error = None;
    v.nodes[1].age_s = Some(1);
    v.nodes[0].error = Some(NO_HOST.into());
    for age in [1, 40, 120, 7200] {
        v.nodes[0].age_s = Some(age);
        for (what, d) in [
            ("a video node", Devices::default()),
            (
                "a Dante device",
                Devices {
                    devices: vec![dev("cam1", 2, &[])],
                    ..Devices::default()
                },
            ),
            (
                "an absent device",
                Devices {
                    devices: vec![dev("desk", 0, &[Some("cam1")])],
                    ..Devices::default()
                },
            ),
        ] {
            let mut g = build(&d, None, Span::M5);
            with_video(&mut g, &v, Span::M5);
            crate::services::with_services(&mut g, &[], &d, Some(&v));
            let video = only(&g, Layer::Video);
            assert!(
                wrong(&video).is_empty(),
                "{what} {age}: {:?}",
                wrong(&video)
            );
        }
    }
}

#[test]
fn a_line_whose_source_left_is_not_measured_whatever_its_receivers_status_says() {
    // A subscription status the stack has no word for (`state` none).
    let mut desk = dev("desk", 0, &[Some("gone")]);
    desk.channels.as_mut().unwrap().rx[0].state = None;
    let d = Devices {
        devices: vec![desk],
        absent: vec![Absent {
            device: dev("gone", 2, &[]),
            last_seen: 1000,
            ago_s: 900,
            elsewhere: None,
        }],
        ..Devices::default()
    };
    let l = Links {
        links: vec![sum("gone", "desk", 1000, 400, 0, 0)],
        ..Links::default()
    };
    let g = build(&d, Some(&l), Span::M5);
    assert_eq!(g.edges.len(), 1);
    assert_eq!(g.edges[0].state, State::Unknown);
}

#[test]
fn a_cameras_row_says_nothing_of_a_receiver_that_is_off() {
    let legs = serde_json::json!([{"id": "jxs", "to": "strih", "kind": "jpeg-xs",
        "direction": "up", "health": "bad", "problems": ["no receiver answers"]}]);
    let mut cap = svc("10.0.0.5:8896", "vcapture", "ok", legs);
    cap.machine.as_mut().unwrap().name = "cam1".into();
    let v = cut(NO_HOST, 120);
    let d = Devices::default();
    let mut g = build(&d, None, Span::M5);
    with_video(&mut g, &v, Span::M5);
    crate::services::with_services(&mut g, std::slice::from_ref(&cap), &d, Some(&v));
    let g = machines::with_machines(&g, &d, Some(&v), &[cap], &[]);
    let view = only(&g, Layer::Video);
    assert!(wrong(&view).is_empty(), "{:?}", wrong(&view));
    let s = draw(&view);
    assert!(says(&s, "vcapture"), "{:?}", texts(&s));
    let of_it: Vec<String> = texts(&s)
        .into_iter()
        .filter(|t| t.contains("no receiver answers"))
        .collect();
    assert!(of_it.is_empty(), "{of_it:?}");
}

#[test]
fn a_failed_program_nobody_knows_is_said_beside_what_its_pc_shows() {
    let failed = "dante-input: dante-input.service is failed";
    let mut m = svc("10.0.0.5:8000", "machine", "bad", serde_json::json!([]));
    m.problems = vec![failed.into()];
    let mut dante = dev("pc1-dante", 2, &[]);
    dante.address = "10.0.0.5:4440".into();
    let d = Devices {
        devices: vec![dante],
        ..Devices::default()
    };
    // A PC with only a Dante device: in Audio, and no box in Video for it.
    let g = grouped(&[m], &d);
    assert_eq!(
        Layer::ALL.map(|l| wrong(&only(&g, l)).len()),
        [1, 0, 0],
        "{:?}",
        Layer::ALL.map(|l| wrong(&only(&g, l)))
    );
}

#[test]
fn the_panel_says_of_a_service_what_its_box_says() {
    use crate::services::{leg_now, now};
    let legs = serde_json::json!([{"id": "a", "to": "b", "kind": "dante", "health": "bad",
        "problems": ["no audio"]}]);
    let s = |health: &str| svc("10.0.0.5:9000", "vdisplay", health, legs.clone());
    let leg = |s: &Service| leg_now(None, &[], s, &[], &s.links()[0]);
    let bad = s("bad");
    assert_eq!((now(&bad).0, now(&bad).1), (State::Bad, "bad"));
    assert_eq!(leg(&bad), (State::Bad, Some("no audio".into())));
    // Its trouble has not lasted yet.
    let brief = Service {
        unwell_ms: Some(1000),
        ..s("bad")
    };
    assert_eq!((now(&brief).0, now(&brief).1), (State::Ok, "ok"));
    assert_eq!(leg(&brief), (State::Ok, None));
    // Its PC is off: its last status is no reading of now.
    let gone = off(s("bad"));
    assert_eq!((now(&gone).0, now(&gone).1), (State::Unknown, "offline"));
    assert_eq!(leg(&gone), (State::Unknown, None));
    // Switched off, whatever it says else.
    let out = Service {
        state: Some("off".into()),
        ..s("warn")
    };
    assert_eq!((now(&out).0, now(&out).1), (State::Unknown, "off"));
    // Switched off, and then silent on a PC that is there: trouble, once
    // it lasts; still off till then, as its row says.
    let silent = Service {
        error: Some("connection refused".into()),
        ..out
    };
    assert_eq!((now(&silent).0, now(&silent).1), (State::Bad, "bad"));
    let brief = Service {
        unwell_ms: Some(1000),
        ..silent
    };
    assert_eq!((now(&brief).0, now(&brief).1), (State::Unknown, "off"));
}

#[test]
fn a_cameras_leg_to_a_strih_that_is_off_is_no_trouble_in_its_panel_either() {
    let legs = serde_json::json!([{"id": "jxs", "to": "strih", "kind": "jpeg-xs",
        "direction": "up", "health": "bad", "problems": ["no receiver answers"]}]);
    let mut cap = svc("10.0.0.5:8896", "vcapture", "ok", legs);
    cap.machine.as_mut().unwrap().name = "cam1".into();
    let all = [cap];
    let leg = |v: &dcontroller_api::VideoReport| {
        crate::services::leg_now(Some(v), &all, &all[0], &[], &all[0].links()[0])
    };
    assert_eq!(leg(&cut(NO_HOST, 120)), (State::Unknown, None));
    // Nor before the server ever read the strih's lines (it started while
    // the strih was off): no line to lie on, a leg box of its own.
    let mut never = cut(NO_HOST, 7200);
    never.connections.clear();
    for age in [None, Some(120), Some(7200)] {
        never.nodes[1].age_s = age;
        assert_eq!(leg(&never), (State::Unknown, None), "{age:?}");
        let mut g = build(&Devices::default(), None, Span::M5);
        with_video(&mut g, &never, Span::M5);
        crate::services::with_services(&mut g, &all, &Devices::default(), Some(&never));
        let said = wrong(&only(&g, Layer::Video));
        assert!(said.is_empty(), "{age:?}: {said:?}");
    }
    // The strih is there: the camera's words count.
    let mut v = cut("", 1);
    v.nodes[1].error = None;
    assert_eq!(leg(&v), (State::Bad, Some("no receiver answers".into())));
    // Only a picture runs to the PC the video reader asks: sound to a
    // Dante device of that name, or a light of its own on the camera, is
    // measured by who says it.
    let legs = serde_json::json!([{"id": "pgm", "to": "strih", "kind": "dante",
        "direction": "up", "health": "bad", "problems": ["no audio"]}]);
    let hub = [svc("10.0.0.6:8790", "intercom-hub", "ok", legs)];
    let sound = crate::services::leg_now(
        Some(&cut(NO_HOST, 120)),
        &hub,
        &hub[0],
        &[],
        &hub[0].links()[0],
    );
    assert_eq!(sound, (State::Bad, Some("no audio".into())));
}

#[test]
fn a_camera_whose_pc_is_off_keeps_no_figure_of_its_capture() {
    let mut v = cut("HTTP 500", 5);
    v.nodes[0].capture = Some(dcontroller_api::VideoCapture {
        lost_5m: 500,
        ..Default::default()
    });
    let badge = |v: &dcontroller_api::VideoReport| {
        let mut g = Graph::default();
        with_video(&mut g, v, Span::M5);
        g.nodes[video_node_of(&g, "cam1").unwrap()].capture.clone()
    };
    assert!(badge(&v).is_some());
    v.nodes[0].error = Some(NO_HOST.into());
    v.nodes[0].age_s = Some(40);
    assert_eq!(badge(&v), None);
}

/// The boxes of `v` drawn in a trouble's colour that no entry of its list
/// names: each by its own name, or its PC's.
fn unlisted(v: &Graph) -> Vec<String> {
    let said = wrong(v);
    (0..v.nodes.len())
        .filter(|&k| v.nodes[k].kind != NodeKind::Machine && rows::shown_state(v, k) >= State::Warn)
        .filter(|&k| {
            let pc = machine_of(v, k).map(|m| v.nodes[m].name.as_str());
            let app = v.nodes[k].app.as_deref();
            !said.iter().any(|(name, _, _)| {
                let of_pc = pc.is_some_and(|pc| name.starts_with(pc));
                name.contains(&v.nodes[k].name)
                    || (of_pc && app.is_none_or(|a| name.ends_with(a)))
                    || (pc.is_none() && app.is_some_and(|a| name.contains(a)))
            })
        })
        .map(|k| v.nodes[k].name.clone())
        .collect()
}

#[test]
fn one_fault_listed_hides_no_other() {
    let ill: Put = |n| match n.kind {
        NodeKind::Service => {
            n.health = Some(State::Bad);
            n.lines[1] = "the disk is 98 % full".into();
        }
        _ => n.badge = Some(("clock unlocked".into(), false)),
    };
    let mut seen = 0;
    for base in [rig(), machine_rig()] {
        let boxes: Vec<usize> = (0..base.nodes.len())
            .filter(|&i| {
                matches!(
                    base.nodes[i].kind,
                    NodeKind::Service | NodeKind::Device | NodeKind::Video
                )
            })
            .collect();
        for &a in &boxes {
            for &b in boxes.iter().filter(|&&b| b > a) {
                let mut g = base.clone();
                for e in &mut g.edges {
                    (e.state, e.trouble, e.lost, e.words) = (State::Ok, None, None, None);
                }
                ill(&mut g.nodes[a]);
                ill(&mut g.nodes[b]);
                rows::settle(&mut g);
                for l in Layer::ALL {
                    let v = only(&g, l);
                    let left = unlisted(&v);
                    assert!(
                        left.is_empty(),
                        "{} and {} in {l:?}: {left:?} not in {:?}",
                        base.nodes[a].name,
                        base.nodes[b].name,
                        wrong(&v)
                    );
                    seen += wrong(&v).len();
                }
            }
        }
    }
    assert!(seen > 100, "{seen}");
}
