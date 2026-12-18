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
        Ok(&api::VideoReport::default()),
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
        r#"event "nothing": names exactly one read: service, device, video or video_line"#
    );
    assert_eq!(
        refused(Entry {
            device: Some("a".into()),
            ..on_service(DISPLAY, "two")
        }),
        r#"event "two": names exactly one read: service, device, video or video_line"#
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
        r#"event "ptr": pointer "live" is no JSON pointer (it starts with /)"#
    );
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
        judge(&[e()], &[], d, Ok(&api::VideoReport::default()))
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
    let item = |v: Result<&api::VideoReport, &str>| {
        judge(std::slice::from_ref(&e), &[], &listed(&[]), v)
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
        said(&item(Ok(&report(node(None))))),
        (ReadyState::Ok, "answers")
    );
    assert_eq!(
        said(&item(Ok(&report(node(Some("timed out")))))),
        (ReadyState::Off, "not read: timed out")
    );
    assert_eq!(
        said(&item(Ok(&report(node(Some(svc::NOT_ASKED)))))),
        (ReadyState::Off, "not asked yet")
    );
    let unlisted = api::VideoReport {
        discovery_error: Some("connection refused".into()),
        ..api::VideoReport::default()
    };
    assert_eq!(
        said(&item(Ok(&unlisted))),
        (
            ReadyState::Off,
            "not in the video node list (the list did not read: connection refused)"
        )
    );
    assert_eq!(
        said(&item(Ok(&api::VideoReport::default()))),
        (ReadyState::Off, "not in the video node list")
    );
    assert_eq!(
        said(&item(Err("disk I/O error"))),
        (
            ReadyState::Off,
            "the video report did not read: disk I/O error"
        )
    );
}

#[test]
fn a_video_line_is_ok_while_frames_arrive_idle_when_frozen_off_when_not_reported() {
    const ID: &str = "ndi:strih-pp:CG-obs";
    let e = Entry {
        video_line: Some(ID.into()),
        ..entry("resolume-pp graphics")
    };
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
            fps,
            ..api::VideoConn::default()
        }],
        ..api::VideoReport::default()
    };
    let item = |v: &api::VideoReport| {
        judge(std::slice::from_ref(&e), &[], &listed(&[]), Ok(v))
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
    // A node that counts no frames received: its JPEG XS window, else
    // being reported.
    assert_eq!(
        said(&item(&line(3, None, Some(29.97)))),
        (ReadyState::Ok, "29.97 fps")
    );
    assert_eq!(
        said(&item(&line(3, None, Some(0.0)))),
        (ReadyState::Idle, "0 fps in its newest window")
    );
    assert_eq!(
        said(&item(&line(4, None, None))),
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
        Ok(&api::VideoReport::default()),
    );
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["desk", "stage display", "cam4"]);
    assert_eq!(items[1].read.target, DISPLAY);
    // The first answer says what is not ok; the same answer says nothing.
    assert_eq!(
        ev.changes(&items),
        [(
            true,
            "readiness: cam4 off (was ok): not in the video node list".to_owned()
        )]
    );
    assert!(ev.changes(&items).is_empty());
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
    let items = judge(&entries, &off, &listed(&["desk"]), Ok(&cam));
    assert_eq!(
        ev.changes(&items),
        [
            (
                true,
                "readiness: stage display off (was ok): switched off".to_owned()
            ),
            (false, "readiness: cam4 ok (was off): answers".to_owned()),
        ]
    );
    assert!(ev.changes(&items).is_empty());
    // A box with no event set reads nothing and says nothing.
    assert!(Event::default().changes(&[]).is_empty());
}
