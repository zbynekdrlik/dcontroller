use serde_json::json;

use super::*;

const DISPLAY: &str = "10.77.8.50:8792";

fn entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        ..Entry::default()
    }
}

fn on_service(id: &str, name: &str) -> Entry {
    Entry {
        service: Some(id.into()),
        ..entry(name)
    }
}

/// A rig service as the reader keeps it after an answer.
fn answering(id: &str, health: Option<&str>, problems: &[&str], status: Value) -> svc::Service {
    svc::Service {
        id: id.into(),
        host: crate::services::host_of(id).into(),
        health: health.map(Into::into),
        problems: problems.iter().map(|p| (*p).to_owned()).collect(),
        status,
        age_s: Some(1),
        ..svc::Service::default()
    }
}

fn listed(names: &[&str]) -> api::Devices {
    api::Devices {
        enabled: true,
        devices: names
            .iter()
            .map(|n| api::Device {
                name: (*n).into(),
                ..api::Device::default()
            })
            .collect(),
        ..api::Devices::default()
    }
}

fn one(e: Entry, services: &[svc::Service]) -> api::ReadyItem {
    judge(
        &[e],
        services,
        &listed(&[]),
        &api::VideoReport::default(),
        &Default::default(),
    )
    .pop()
    .unwrap()
}

fn said(i: &api::ReadyItem) -> (ReadyState, &str) {
    (i.state, i.why.as_str())
}

#[test]
fn an_event_set_is_checked_at_load_each_entry_one_read_a_service_of_the_config() {
    let ids = vec![
        DISPLAY.to_owned(),
        "strih-pp:8770".to_owned(),
        "tv.lan:80".to_owned(),
    ];
    let good = vec![
        Entry {
            pointer: Some("/panels/grading-pp/live".into()),
            ..on_service("strih-pp:8770", "shading notebook")
        },
        // A service named by its host alone is its port 80 entry; case aside.
        on_service("TV.lan", "vestibule TV"),
        on_service("STRIH-PP:8770", "shading panel open"),
        Entry {
            device: Some("songplayer-pp".into()),
            ..entry("resolume-pp")
        },
        Entry {
            video: Some("cam4".into()),
            ..entry("cam4")
        },
        Entry {
            video_line: Some("ndi:strih-pp:CG-obs".into()),
            ..entry("resolume-pp graphics")
        },
    ];
    assert_eq!(check(&good, &ids), Ok(()));
    let refused = |e: Entry| check(&[e], &ids).unwrap_err();
    assert_eq!(
        refused(entry("nothing")),
        r#"event "nothing": names exactly one read: service, device, video, video_line, screen or link"#
    );
    assert_eq!(
        refused(Entry {
            device: Some("a".into()),
            ..on_service(DISPLAY, "two")
        }),
        r#"event "two": names exactly one read: service, device, video, video_line, screen or link"#
    );
    assert_eq!(
        refused(on_service("10.77.8.51:8792", "stage")),
        r#"event "stage": service 10.77.8.51:8792 is not in [[services]]"#
    );
    assert!(
        refused(on_service("http://x/api", "url")).starts_with(r#"event "url": service address"#)
    );
    assert_eq!(
        refused(Entry {
            device: Some("  ".into()),
            ..entry("blank")
        }),
        r#"event "blank": its read names nothing"#
    );
    assert_eq!(
        refused(Entry {
            pointer: Some("/live".into()),
            device: Some("a".into()),
            ..entry("dev")
        }),
        r#"event "dev": pointer and equals read a service's status"#
    );
    assert_eq!(
        refused(Entry {
            equals: Some(json!(1)),
            ..on_service(DISPLAY, "eq")
        }),
        r#"event "eq": equals needs a pointer"#
    );
    assert_eq!(
        refused(Entry {
            pointer: Some("live".into()),
            ..on_service(DISPLAY, "ptr")
        }),
        r#"event "ptr": pointer "live" names no field (a JSON pointer, /…)"#
    );
    // The whole status is no field the event needs.
    for whole in ["", "/"] {
        assert_eq!(
            refused(Entry {
                pointer: Some(whole.into()),
                ..on_service(DISPLAY, "all")
            }),
            format!(r#"event "all": pointer {whole:?} names no field (a JSON pointer, /…)"#)
        );
    }
    for bad in ["", "  ", "a\tb", &"x".repeat(NAME_MAX + 1)] {
        assert!(
            refused(Entry {
                device: Some("a".into()),
                ..entry(bad)
            })
            .ends_with(&format!("a name is 1 to {NAME_MAX} plain characters")),
            "{bad:?}"
        );
    }
    let twice = [
        Entry {
            device: Some("a".into()),
            ..entry("Stage")
        },
        Entry {
            video: Some("b".into()),
            ..entry("stage")
        },
    ];
    assert_eq!(
        check(&twice, &ids).unwrap_err(),
        r#"event "stage" is named twice in [[event]]"#
    );
}

#[test]
fn the_box_config_reads_its_event_set_and_refuses_one_that_names_an_unknown_service() {
    let base = "web_dir = \"d\"\n[[services]]\naddress = \"10.77.8.50:8792\"\n";
    let c = crate::Config::parse(&format!(
        "{base}[[event]]\nname = \"stage display\"\nservice = \"10.77.8.50:8792\"\n\
         pointer = \"/layout\"\nequals = \"api-ambient\"\n\
         [[event]]\nname = \"cam4\"\nvideo = \"cam4\"\n\
         [[event]]\nname = \"fps\"\nservice = \"10.77.8.50:8792\"\npointer = \"/fps\"\nequals = 50\n"
    ))
    .unwrap();
    assert_eq!(c.event.len(), 3);
    assert_eq!(c.event[0].equals, Some(json!("api-ambient")));
    assert_eq!(c.event[1].video.as_deref(), Some("cam4"));
    assert_eq!(c.event[2].equals, Some(json!(50)));
    // None named: an empty set.
    assert!(crate::Config::parse(base).unwrap().event.is_empty());
    let e = crate::Config::parse(&format!(
        "{base}[[event]]\nname = \"tv\"\nservice = \"10.77.8.9:80\"\n"
    ))
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        r#"event "tv": service 10.77.8.9:80 is not in [[services]]"#
    );
    // A key the entry does not know is refused, not ignored.
    assert!(
        crate::Config::parse(&format!(
            "{base}[[event]]\nname = \"tv\"\ndevice = \"tv\"\nhost = \"x\"\n"
        ))
        .is_err()
    );
}

#[test]
fn a_service_is_ok_while_it_answers_healthy_and_on_off_when_silent_or_switched_off() {
    let e = || on_service(DISPLAY, "stage display");
    let ok = answering(DISPLAY, Some("ok"), &[], json!({}));
    assert_eq!(
        said(&one(e(), std::slice::from_ref(&ok))),
        (ReadyState::Ok, "answers, health ok")
    );
    // Warn counts: the service still does its job.
    let warn = answering(DISPLAY, Some("warn"), &["slow"], json!({}));
    assert_eq!(
        said(&one(e(), &[warn])),
        (ReadyState::Ok, "answers, warn: slow")
    );
    // Named by its host alone (port 80), case aside.
    let host = answering("tv.lan:80", Some("ok"), &[], json!({}));
    assert_eq!(
        one(on_service("TV.lan", "tv"), &[host]).state,
        ReadyState::Ok
    );
    // No answer, never asked, switched off: off.
    let silent = svc::Service {
        error: Some("connection refused".into()),
        ..ok.clone()
    };
    assert_eq!(
        said(&one(e(), &[silent])),
        (ReadyState::Off, "no answer: connection refused")
    );
    let fresh = svc::Service {
        error: Some(svc::NOT_ASKED.into()),
        age_s: None,
        ..ok.clone()
    };
    assert_eq!(
        said(&one(e(), &[fresh])),
        (ReadyState::Off, "not asked yet")
    );
    let off = svc::Service {
        state: Some("off".into()),
        ..ok.clone()
    };
    assert_eq!(said(&one(e(), &[off])), (ReadyState::Off, "switched off"));
    assert_eq!(
        said(&one(e(), &[])),
        (ReadyState::Off, "not among the rig services read")
    );
    // It answers but says it does not do its job: idle.
    let bad = answering(
        DISPLAY,
        Some("bad"),
        &["the TV page is not connected"],
        json!({}),
    );
    assert_eq!(
        said(&one(e(), &[bad])),
        (ReadyState::Idle, "health bad: the TV page is not connected")
    );
    let bare = answering(DISPLAY, Some("bad"), &[], json!({}));
    assert_eq!(said(&one(e(), &[bare])), (ReadyState::Idle, "health bad"));
    let none = answering(DISPLAY, None, &[], json!({}));
    assert_eq!(
        said(&one(e(), &[none])),
        (ReadyState::Idle, "its status names no health")
    );
}

/// The alarms of the late sound at SNV (27.12.2026) and Poprad (30.12.2026)
/// read `/venues/pp/health is "bad", wanted "ok"`: nobody knew what to do
/// with that, and the service had said it in words beside the field.
#[test]
fn a_part_whose_own_health_is_bad_says_its_own_problem() {
    const LIP: &str = "10.77.9.12:9898";
    let late = "PP: the sound is 80 ms behind the picture";
    let status = |problems: Value| {
        json!({"app": "lipsync", "venues": {
            "pp": {"health": "bad", "problems": problems, "offset_ms": -80},
            "snv": {"health": "ok", "problems": []},
        }})
    };
    let why = |problems: Value| {
        let s = [answering(
            LIP,
            Some("bad"),
            &["another venue"],
            status(problems),
        )];
        let item = one(
            Entry {
                pointer: Some("/venues/pp/health".into()),
                equals: Some(json!("ok")),
                ..on_service(LIP, "lip-sync")
            },
            &s,
        );
        assert_eq!(item.state, ReadyState::Idle);
        item.why
    };
    assert_eq!(why(json!([late, "a second one"])), late);
    // It says none: the field and its value, as of any other field.
    let bare = r#"/venues/pp/health is "bad", wanted "ok""#;
    assert_eq!(why(json!([])), bare);
    assert_eq!(why(Value::Null), bare);
}

/// SNV, 31.12.2026 (#454): "cam2 shading control not working", and nobody
/// could tell a camera that is off from a dead relay or its Wi-Fi module,
/// though shading said which. The state's own word goes beside the words,
/// for the page and for a program (the rig test excuses one relay by it).
#[test]
fn a_part_says_why_beside_any_field_and_its_state_goes_with_it() {
    const SHADING: &str = "10.77.9.22:8770";
    let read = |status: Value, pointer: &str, equals: &str| {
        let s = [answering(SHADING, Some("ok"), &["the service"], status)];
        let entry = Entry {
            pointer: Some(pointer.into()),
            equals: Some(json!(equals)),
            ..on_service(SHADING, "cam2 shading control")
        };
        let item = one(entry, &s);
        (item.why, item.value)
    };
    let cam = |part: Value| json!({"cameras": {"cam2": part}});
    let at = "/cameras/cam2/control";
    let words = "kamera je vypnutá alebo nemá kábel USB-C";
    let state = Some("no-camera-link".to_owned());
    let said = json!({"control": "no-camera-link", "problems": [words, "more"]});
    assert_eq!(read(cam(said), at, "ok"), (words.to_owned(), state.clone()));
    // It says none, or nothing in it: the field and its value.
    let bare = r#"/cameras/cam2/control is "no-camera-link", wanted "ok""#;
    for none in [json!([]), json!([" "]), Value::Null] {
        let part = json!({"control": "no-camera-link", "problems": none});
        assert_eq!(read(cam(part), at, "ok"), (bare.to_owned(), state.clone()));
    }
    let well = json!({"control": "ok", "problems": []});
    assert_eq!(read(cam(well), at, "ok").1, None);
    // A field of the whole status: the service's problems may be about
    // something else.
    let top = json!({"control": "rest-off", "problems": ["another part"]});
    let (why, value) = read(top, "/control", "ok");
    assert_eq!(why, r#"/control is "rest-off", wanted "ok""#);
    assert_eq!(value.as_deref(), Some("rest-off"));
    // What is wanted is a value of a setting: no state's word.
    let (_, value) = read(cam(json!({"layout": "a"})), "/cameras/cam2/layout", "b");
    assert_eq!(value, None);
}

#[test]
fn a_services_field_the_event_needs_must_hold_true_by_default_or_its_equals() {
    let status = json!({"panels": {"grading-pp": {"live": false}}, "layout": "api-ambient",
        "fps": 50.0, "screens": {"HDMI-A-1": {"connected": true}}});
    let s = [answering(DISPLAY, Some("ok"), &[], status)];
    let with = |pointer: &str, equals: Option<Value>| {
        said(&one(
            Entry {
                pointer: Some(pointer.into()),
                equals,
                ..on_service(DISPLAY, "x")
            },
            &s,
        ))
        .0
    };
    assert_eq!(with("/screens/HDMI-A-1/connected", None), ReadyState::Ok);
    // With a pointer, the field decides, never the service's own health: a
    // presenter whose health is bad for another TV still has this one's
    // page connected (review of PR #295).
    let sick = [answering(
        DISPLAY,
        Some("bad"),
        &["another TV off"],
        s[0].status.clone(),
    )];
    let item = one(
        Entry {
            pointer: Some("/screens/HDMI-A-1/connected".into()),
            ..on_service(DISPLAY, "stage display")
        },
        &sick,
    );
    assert_eq!(item.state, ReadyState::Ok, "{}", item.why);
    assert_eq!(with("/layout", Some(json!("api-ambient"))), ReadyState::Ok);
    // A number by its value: 50 is 50.0.
    assert_eq!(with("/fps", Some(json!(50))), ReadyState::Ok);
    assert_eq!(with("/fps", Some(json!(30))), ReadyState::Idle);
    let item = one(
        Entry {
            pointer: Some("/panels/grading-pp/live".into()),
            ..on_service(DISPLAY, "shading notebook")
        },
        &s,
    );
    assert_eq!(
        said(&item),
        (
            ReadyState::Idle,
            "/panels/grading-pp/live is false, wanted true"
        )
    );
    assert_eq!(
        item.read.pointer.as_deref(),
        Some("/panels/grading-pp/live")
    );
    let item = one(
        Entry {
            pointer: Some("/layout".into()),
            equals: Some(json!("ndi-fullscreen")),
            ..on_service(DISPLAY, "stage display")
        },
        &s,
    );
    assert_eq!(
        item.why,
        r#"/layout is "api-ambient", wanted "ndi-fullscreen""#
    );
    let item = one(
        Entry {
            pointer: Some("/panels/strih/live".into()),
            ..on_service(DISPLAY, "x")
        },
        &s,
    );
    assert_eq!(
        said(&item),
        (ReadyState::Idle, "/panels/strih/live is not in its status")
    );
    // Off before the field: a service switched off says so.
    let off = [svc::Service {
        state: Some("off".into()),
        ..s[0].clone()
    }];
    let item = one(
        Entry {
            pointer: Some("/panels/grading-pp/live".into()),
            ..on_service(DISPLAY, "x")
        },
        &off,
    );
    assert_eq!(said(&item), (ReadyState::Off, "switched off"));
}

#[test]
fn a_device_is_ok_while_listed_now() {
    let e = || Entry {
        device: Some("songplayer-pp".into()),
        ..entry("resolume-pp")
    };
    let item = |d: &api::Devices| {
        judge(
            &[e()],
            &[],
            d,
            &api::VideoReport::default(),
            &Default::default(),
        )
        .pop()
        .unwrap()
    };
    let on = item(&listed(&["desk", "SongPlayer-PP"]));
    assert_eq!(said(&on), (ReadyState::Ok, "on the Dante network"));
    assert_eq!(on.name, "resolume-pp");
    assert_eq!(
        on.read,
        api::ReadyRead {
            kind: ReadKind::Device,
            target: "songplayer-pp".into(),
            pointer: None,
        }
    );
    assert_eq!(
        said(&item(&listed(&["desk"]))),
        (ReadyState::Off, "not on the Dante network")
    );
    let no_discovery = api::Devices {
        error: Some("interface dante0 has no IPv4".into()),
        ..api::Devices::default()
    };
    assert_eq!(
        said(&item(&no_discovery)),
        (
            ReadyState::Off,
            "Dante discovery does not run: interface dante0 has no IPv4"
        )
    );
}

#[test]
fn a_video_node_is_ok_while_it_answers() {
    let e = Entry {
        video: Some("cam4".into()),
        ..entry("cam4")
    };
    let item = |v: &api::VideoReport| {
        judge(
            std::slice::from_ref(&e),
            &[],
            &listed(&[]),
            v,
            &Default::default(),
        )
        .pop()
        .unwrap()
    };
    let node = |error: Option<&str>| api::VideoNode {
        name: "CAM4".into(),
        kind: "cambox".into(),
        age_s: error.is_none().then_some(2),
        error: error.map(Into::into),
        ..api::VideoNode::default()
    };
    let report = |n: api::VideoNode| api::VideoReport {
        nodes: vec![n],
        ..api::VideoReport::default()
    };
    assert_eq!(
        said(&item(&report(node(None)))),
        (ReadyState::Ok, "answers")
    );
    assert_eq!(
        said(&item(&report(node(Some("timed out"))))),
        (ReadyState::Off, "not read: timed out")
    );
    assert_eq!(
        said(&item(&report(node(Some(svc::NOT_ASKED))))),
        (ReadyState::Off, "not asked yet")
    );
    let unlisted = api::VideoReport {
        discovery_error: Some("connection refused".into()),
        ..api::VideoReport::default()
    };
    assert_eq!(
        said(&item(&unlisted)),
        (
            ReadyState::Off,
            "not in the video node list (the list did not read: connection refused)"
        )
    );
    assert_eq!(
        said(&item(&api::VideoReport::default())),
        (ReadyState::Off, "not in the video node list")
    );
}

#[test]
fn a_cameramans_screen_is_ok_while_its_monitor_is_connected_and_drawing() {
    // vstack#106's `display`, as SNV's cameras gave it on 20.12.2026: cam5
    // with its monitor off after the event, cam2's display thread off.
    let node = |name: &str, display: Value| api::VideoNode {
        name: name.into(),
        kind: "cambox".into(),
        screen: crate::video::screen_of(&display),
        ..api::VideoNode::default()
    };
    let showing = |source: Value| json!({"connected": true, "drawing": true, "source": source});
    let v = api::VideoReport {
        nodes: vec![
            node("cam5", showing(json!("STRIH-SNV (interkom)"))),
            node("cam4", showing(json!("local"))),
            node("cam3", showing(Value::Null)),
            node(
                "cam6",
                json!({"connected": true, "drawing": false, "source": null}),
            ),
            node(
                "cam7",
                json!({"connected": false, "connectors": [], "drawing": false,
                "frames_presented": 22859, "source": null, "state": "no_monitor"}),
            ),
            node("cam1", Value::Null),
            // A connected that is no word: nothing is known of a screen.
            node("cam2", json!({"connected": null, "drawing": true})),
            api::VideoNode {
                error: Some("timed out".into()),
                ..node("cam8", showing(json!("x")))
            },
        ],
        ..api::VideoReport::default()
    };
    let at = |name: &str| {
        let e = Entry {
            screen: Some(name.into()),
            ..entry("cameraman's screen")
        };
        let i = judge(&[e], &[], &listed(&[]), &v, &Default::default())
            .pop()
            .unwrap();
        assert_eq!(
            (i.read.kind, i.read.target.as_str()),
            (ReadKind::Screen, name)
        );
        (i.state, i.why)
    };
    let want = |s: ReadyState, why: &str| (s, why.to_owned());
    assert_eq!(
        at("cam5"),
        want(ReadyState::Ok, "shows STRIH-SNV (interkom)")
    );
    assert_eq!(at("CAM5").0, ReadyState::Ok, "a node's name, case aside");
    assert_eq!(at("cam4"), want(ReadyState::Ok, "shows its own camera"));
    assert_eq!(at("cam3"), want(ReadyState::Ok, "shows a picture"));
    assert_eq!(
        at("cam6"),
        want(ReadyState::Idle, "a monitor is connected but shows nothing")
    );
    assert_eq!(at("cam7"), want(ReadyState::Off, "no monitor connected"));
    for none in ["cam1", "cam2"] {
        assert_eq!(
            at(none),
            want(ReadyState::Off, "the camera says nothing about a screen")
        );
    }
    assert_eq!(at("cam8"), want(ReadyState::Off, "not read: timed out"));
    assert_eq!(
        at("cam9"),
        want(ReadyState::Off, "not in the video node list")
    );
    // One read only, beside the other kinds.
    let two = Entry {
        screen: Some("cam5".into()),
        video: Some("cam5".into()),
        ..entry("cam5")
    };
    assert!(check(&[two], &[]).unwrap_err().contains("exactly one read"));
}

#[test]
fn a_video_line_is_ok_while_frames_arrive_idle_when_frozen_off_when_not_reported() {
    const ID: &str = "ndi:strih-pp:CG-obs";
    let e = Entry {
        video_line: Some(ID.into()),
        ..entry("resolume-pp graphics")
    };
    // A line its node counts frames of (camera-box's OBS inputs).
    let line = |age: i64, received: Option<u64>, fps: Option<f64>| api::VideoReport {
        connections: vec![api::VideoConn {
            id: ID.into(),
            node: "strih-pp".into(),
            kind: "ndi".into(),
            direction: "in".into(),
            age_s: Some(age),
            // The last audit's latency stays while the source is off.
            latency_ms: Some(41.0),
            received,
            counts_received: true,
            fps,
            ..api::VideoConn::default()
        }],
        ..api::VideoReport::default()
    };
    // One whose node counts none.
    let uncounted = |age: i64, fps: Option<f64>| {
        let mut v = line(age, None, fps);
        v.connections[0].counts_received = false;
        v
    };
    let item = |v: &api::VideoReport| {
        judge(
            std::slice::from_ref(&e),
            &[],
            &listed(&[]),
            v,
            &Default::default(),
        )
        .pop()
        .unwrap()
    };
    assert_eq!(
        said(&item(&line(3, Some(300), None))),
        (ReadyState::Ok, "300 frames received in the newest read")
    );
    // resolume-pp off: still reported, its count unmoved.
    assert_eq!(
        said(&item(&line(3, Some(0), None))),
        (ReadyState::Idle, "no frames received in the newest read")
    );
    // A node silent for more than its last three reads.
    assert_eq!(LINE_FRESH_S, 30);
    assert_eq!(item(&line(30, Some(300), None)).state, ReadyState::Ok);
    assert_eq!(
        said(&item(&line(31, Some(300), None))),
        (ReadyState::Off, "not reported for 31 s")
    );
    assert_eq!(
        said(&item(&api::VideoReport::default())),
        (ReadyState::Off, "no video node reports it")
    );
    // Its first read (after a start, or a line just come): a frozen input
    // reads the same, so never ok before a second read, whatever its fps.
    for fps in [None, Some(30.0)] {
        assert_eq!(
            said(&item(&line(3, None, fps))),
            (ReadyState::Idle, "frames not compared yet: no earlier read")
        );
    }
    // A node that counts no frames received: its JPEG XS window, else
    // being reported.
    assert_eq!(
        said(&item(&uncounted(3, Some(29.97)))),
        (ReadyState::Ok, "29.97 fps")
    );
    assert_eq!(
        said(&item(&uncounted(3, Some(0.0)))),
        (ReadyState::Idle, "0 fps in its newest window")
    );
    // Its node judges its newest window bad (no picture for 20 s; camera-box
    // keeps the last fps): not working, whatever the fps says (review of
    // PR #295).
    let mut dead = uncounted(3, Some(29.97));
    dead.connections[0].quality_health = Some("bad".into());
    dead.connections[0].quality_problems = vec!["no frames for 20 s".into()];
    assert_eq!(
        said(&item(&dead)),
        (
            ReadyState::Idle,
            "its node judges it bad: no frames for 20 s"
        )
    );
    assert_eq!(
        said(&item(&uncounted(4, None))),
        (
            ReadyState::Ok,
            "reported 4 s ago; its node counts no frames received"
        )
    );
    // The id is exact: another line of the same node is not it.
    assert_eq!(
        item(&line(3, Some(0), None)).read,
        api::ReadyRead {
            kind: ReadKind::VideoLine,
            target: ID.into(),
            pointer: None,
        }
    );
}

#[test]
fn the_answer_keeps_the_config_order_and_a_change_of_state_is_said_once() {
    let entries = vec![
        Entry {
            device: Some("desk".into()),
            ..entry(" desk ")
        },
        on_service(DISPLAY, "stage display"),
        Entry {
            video: Some("cam4".into()),
            ..entry("cam4")
        },
    ];
    let ev = Event::new(entries.clone());
    let s = [answering(DISPLAY, Some("ok"), &[], json!({}))];
    let items = judge(
        &entries,
        &s,
        &listed(&["desk"]),
        &api::VideoReport::default(),
        &Default::default(),
    );
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["desk", "stage display", "cam4"]);
    assert_eq!(items[1].read.target, DISPLAY);
    let lines = |items: &[api::ReadyItem]| ev.judged(|| items.to_vec()).1;
    // The first answer says what is not ok; the same answer says nothing.
    assert_eq!(
        lines(&items),
        [(
            true,
            "readiness: cam4 off: not in the video node list".to_owned()
        )]
    );
    assert!(lines(&items).is_empty());
    // The display switched off, the camera back: both said once.
    let off = [svc::Service {
        state: Some("off".into()),
        ..s[0].clone()
    }];
    let cam = api::VideoReport {
        nodes: vec![api::VideoNode {
            name: "cam4".into(),
            age_s: Some(1),
            ..api::VideoNode::default()
        }],
        ..api::VideoReport::default()
    };
    let items = judge(
        &entries,
        &off,
        &listed(&["desk"]),
        &cam,
        &Default::default(),
    );
    assert_eq!(
        lines(&items),
        [
            (
                true,
                "readiness: stage display off (was ok): switched off".to_owned()
            ),
            (false, "readiness: cam4 ok (was off): answers".to_owned()),
        ]
    );
    assert!(lines(&items).is_empty());
    // A box with no event set reads nothing and says nothing.
    let (none, said) = Event::default().judged(Vec::new);
    assert!(none.is_empty() && said.is_empty());
}

#[test]
fn the_video_network_is_read_from_the_readers_live_state_without_the_history_db() {
    use std::time::{Duration, Instant};
    let latest = crate::video::Latest::default();
    {
        let mut st = latest.write().unwrap();
        st.nodes.push((
            api::VideoNode {
                name: "strih-pp".into(),
                kind: "obs".into(),
                ..api::VideoNode::default()
            },
            Some(Instant::now()),
        ));
        let conn = |id: &str, body: Value| crate::video::ConnRead {
            id: id.into(),
            kind: "jxs".into(),
            direction: "in".into(),
            ..serde_json::from_value(body).unwrap()
        };
        let mut put = |id: &str, body: Value, ago: u64, received: Option<u64>| {
            st.conns.insert(
                id.into(),
                crate::video::Seen {
                    node: "strih-pp".into(),
                    conn: conn(id, body),
                    at: Instant::now()
                        .checked_sub(Duration::from_secs(ago))
                        .unwrap(),
                    received,
                },
            );
        };
        put(
            "ndi:strih-pp:CG-obs",
            json!({"id": "x", "frames_received": 98765}),
            2,
            Some(300),
        );
        put(
            "jxs:strih-pp:JXS cam1 src",
            json!({"id": "x", "fps": 29.97, "quality_health": "ok"}),
            45,
            None,
        );
        // A dead output its node still reports with its last fps.
        put(
            "jxs:strih-pp:JXS cam4 src",
            json!({"id": "x", "fps": 29.97, "quality_health": "bad",
                "quality_problems": ["no frames for 20 s"]}),
            3,
            None,
        );
    }
    let v = video_now(&latest);
    assert_eq!(v.nodes.len(), 1);
    assert_eq!(v.nodes[0].age_s, Some(0));
    let by = |id: &str| v.connections.iter().find(|c| c.id == id).unwrap();
    let cg = by("ndi:strih-pp:CG-obs");
    assert_eq!(
        (cg.node.as_str(), cg.received, cg.counts_received, cg.age_s),
        ("strih-pp", Some(300), true, Some(2))
    );
    let cam = by("jxs:strih-pp:JXS cam1 src");
    assert_eq!(
        (cam.received, cam.counts_received, cam.fps, cam.age_s),
        (None, false, Some(29.97), Some(45))
    );
    // Its node's quality passes along (review of PR #295).
    assert_eq!(cam.quality_health.as_deref(), Some("ok"));
    let dead = by("jxs:strih-pp:JXS cam4 src");
    assert_eq!(
        (
            dead.quality_health.as_deref(),
            dead.quality_problems.clone()
        ),
        (Some("bad"), vec!["no frames for 20 s".to_owned()])
    );
    // Judged from it: the counted line by its frames, the silent one off.
    let lines = [
        Entry {
            video_line: Some("ndi:strih-pp:CG-obs".into()),
            ..entry("resolume-pp graphics")
        },
        Entry {
            video_line: Some("jxs:strih-pp:JXS cam1 src".into()),
            ..entry("cam1")
        },
    ];
    let items = judge(&lines, &[], &listed(&[]), &v, &Default::default());
    assert_eq!(
        items.iter().map(said).collect::<Vec<_>>(),
        [
            (ReadyState::Ok, "300 frames received in the newest read"),
            (ReadyState::Off, "not reported for 45 s"),
        ]
    );
}

#[test]
fn a_link_and_its_speed_go_together_and_need_the_switches() {
    let link = |link: Option<&str>, mbit: Option<u32>| Entry {
        link: link.map(Into::into),
        mbit,
        ..entry("cam3 link")
    };
    let wrong = r#"event "cam3 link": a link and its mbit (over 0) go together"#;
    assert_eq!(check(&[link(Some("10.0.0.63"), Some(1000))], &[]), Ok(()));
    for mbit in [None, Some(0)] {
        assert_eq!(
            check(&[link(Some("10.0.0.63"), mbit)], &[]),
            Err(wrong.to_owned())
        );
    }
    for mbit in [0, 1000] {
        let e = Entry {
            device: Some("dsg".into()),
            ..link(None, Some(mbit))
        };
        assert_eq!(check(&[e], &[]), Err(wrong.to_owned()));
    }
    let text =
        "web_dir = \"d\"\n[[event]]\nname = \"cam3 link\"\nlink = \"10.0.0.63\"\nmbit = 1000\n";
    assert_eq!(
        crate::Config::parse(text).unwrap_err().to_string(),
        r#"event "cam3 link": a link is read from the switches, and there is no [switches]"#
    );
    let cfg = crate::Config::parse(&format!("{text}[switches]\ncommunity = \"x\"\n")).unwrap();
    // The entry carries its declared speed into the judge.
    let at = |speed_mbit| links::Links {
        switches: vec![links::Switch {
            heard: true,
            name: "foh2".into(),
            answers: true,
            learned: true,
            stuck: false,
            ports: vec![crate::switches::PortNow {
                name: "ether1".into(),
                up: true,
                speed_mbit,
                macs: vec![api::switch::PortMac {
                    ip: Some("10.0.0.63".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        }],
        ..Default::default()
    };
    let judged = |speed| {
        let v = api::VideoReport::default();
        judge(&cfg.event, &[], &listed(&[]), &v, &at(speed)).remove(0)
    };
    let slow = judged(10);
    assert_eq!(
        said(&slow),
        (ReadyState::Idle, "10 Mbit/s on foh2 ether1, wanted 1000")
    );
    assert_eq!(slow.read.kind, ReadKind::Link);
    assert_eq!(judged(1000).state, ReadyState::Ok);
}

#[test]
fn an_entry_not_working_is_a_part_of_the_camera_it_hangs_on_while_that_is_off() {
    let (cam, strih) = ("10.0.0.4:8896", "10.0.0.2:8770");
    let control = |of: &str| Entry {
        pointer: Some("/cameras/cam4/control".into()),
        equals: Some("ok".into()),
        part_of: Some(of.into()),
        ..on_service(strih, "cam4 shading control")
    };
    let set = [on_service(cam, "cam4"), control(" CAM4 ")];
    let parts = |services: &[svc::Service], black: Option<bool>| -> Option<String> {
        let node = |name: &str, host: &str, black| api::VideoNode {
            name: name.into(),
            host: Some(host.into()),
            port: Some(8896),
            black,
            ..api::VideoNode::default()
        };
        let v = api::VideoReport {
            nodes: vec![
                node("cam6", "10.0.0.6", Some(true)),
                node("cam4", "10.0.0.4", black),
            ],
            ..api::VideoReport::default()
        };
        let all = judge(&set, services, &listed(&[]), &v, &Default::default());
        assert_eq!((all.len(), &all[0].part_of), (2, &None));
        all[1].part_of.clone()
    };
    let bad = |why: &str| answering(cam, Some("bad"), &[why], json!({}));
    let well = || answering(cam, Some("ok"), &[], json!({}));
    let shading = |says: &str| {
        let cameras = json!({"cameras": {"cam4": {"control": says}}});
        answering(strih, Some("ok"), &[], cameras)
    };
    let gone = || shading("no-camera-link");
    // PP, 30.12.2026 (#454): the camera is off, so is its control.
    let its = Some("cam4".to_owned());
    let black = "the picture is black";
    assert_eq!(parts(&[bad(black), gone()], Some(true)), its);
    // Its box is off: nothing answers.
    assert_eq!(parts(&[gone()], None), its);
    // A camera with a picture: its control gone is a trouble of its own,
    // whatever else is wrong with the camera.
    assert_eq!(parts(&[well(), gone()], Some(false)), None);
    assert_eq!(
        parts(&[bad("encoder overloaded"), gone()], Some(false)),
        None
    );
    assert_eq!(parts(&[bad("encoder overloaded"), gone()], None), None);
    assert_eq!(parts(&[bad(black), shading("ok")], Some(true)), None);
    // The shading service itself is gone: no camera's trouble.
    assert_eq!(parts(&[bad(black)], Some(true)), None);
}

#[test]
fn an_entry_hangs_on_another_one_of_the_set_that_hangs_on_none() {
    let ids = vec!["10.0.0.4:8896".to_owned()];
    let e = |name: &str, of: Option<&str>| Entry {
        part_of: of.map(Into::into),
        ..on_service(&ids[0], name)
    };
    let why = |set: &[Entry]| check(set, &ids).err().unwrap_or_default();
    assert_eq!(why(&[e("b", Some("A")), e("a", None)]), "");
    for wrong in ["b", "c", " "] {
        let said = why(&[e("a", None), e("b", Some(wrong))]);
        assert!(said.contains("names no other entry"), "{wrong:?}: {said}");
    }
    let chain = why(&[e("a", None), e("b", Some("a")), e("c", Some("b"))]);
    assert!(chain.contains("hangs on one itself"), "{chain}");
}
