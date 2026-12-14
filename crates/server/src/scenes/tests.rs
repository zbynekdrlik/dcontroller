//! Unit tests of the scenes' pure parts and their store.
use super::*;

fn src(c: &str, d: &str) -> Option<api::Source> {
    Some(api::Source {
        channel: c.into(),
        device: d.into(),
    })
}

fn rx(ch: u16, label: &str, s: Option<api::Source>, state: Option<&str>) -> api::RxChannel {
    api::RxChannel {
        channel: ch,
        label: label.into(),
        status: state.map(|s| format!("status {s}")),
        state: state.map(Into::into),
        source: s,
    }
}

fn dev(name: &str, address: &str, rx: Vec<api::RxChannel>) -> api::Device {
    api::Device {
        name: name.into(),
        address: address.into(),
        channels: Some(api::Channels { tx: vec![], rx }),
        ..api::Device::default()
    }
}

fn net(devices: Vec<api::Device>) -> api::Devices {
    api::Devices {
        enabled: true,
        devices,
        ..api::Devices::default()
    }
}

fn row(d: &str, ch: u16, label: &str, s: Option<api::Source>) -> api::SceneRow {
    api::SceneRow {
        rx_device: d.into(),
        rx_channel: ch,
        rx_label: label.into(),
        source: s,
    }
}

fn site() -> api::Devices {
    net(vec![
        dev(
            "rx-a",
            "10.0.0.2:4440",
            vec![
                rx(2, "R", None, None),
                rx(1, "L", src("Out 1", "tx-a"), Some("connected")),
            ],
        ),
        dev("tx-a", "10.0.0.3:4440", vec![]),
    ])
}

#[test]
fn names_are_trimmed_and_checked() {
    assert_eq!(valid_name("  snv "), Ok("snv".into()));
    assert!(valid_name("   ").is_err());
    assert!(valid_name("a\nb").is_err());
    assert!(valid_name(&"x".repeat(api::SCENE_NAME_MAX)).is_ok());
    assert!(valid_name(&"x".repeat(api::SCENE_NAME_MAX + 1)).is_err());
    assert_eq!(
        device_names(&["a".into(), " A ".into(), "".into(), "b".into()]),
        Ok(vec!["a".into(), "b".into()])
    );
    assert!(device_names(&[" ".into()]).is_err());
}

#[test]
fn a_draft_holds_every_rx_channel_by_number_and_the_addresses() {
    let s = draft(&site(), "snv", &["RX-A".into()]).unwrap();
    assert_eq!(
        s.rows,
        vec![
            row("rx-a", 1, "L", src("Out 1", "tx-a")),
            row("rx-a", 2, "R", None)
        ]
    );
    assert_eq!(
        s.addresses
            .iter()
            .map(|a| (a.device.as_str(), a.address.as_str()))
            .collect::<Vec<_>>(),
        vec![("rx-a", "10.0.0.2:4440"), ("tx-a", "10.0.0.3:4440")]
    );
    let err = draft(&site(), "snv", &["rx-a".into(), "gone".into()]).unwrap_err();
    assert!(err.contains("gone"), "{err}");
    // A listed device not read yet has no rows to save.
    let mut d = site();
    d.devices[0].channels = None;
    assert!(draft(&d, "snv", &["rx-a".into()]).is_err());
}

#[test]
fn rows_compare_case_aside_and_by_source() {
    let a = vec![row("rx-a", 1, "L", src("Out 1", "tx-a"))];
    let b = vec![row("RX-A", 1, "other label", src("out 1", "TX-A"))];
    assert!(same_rows(&a, &b));
    assert!(!same_rows(&a, &[row("rx-a", 1, "L", None)]));
    assert!(!same_rows(&a, &[]));
}

#[test]
fn the_preview_marks_rows_to_change_and_leaves_matching_rows() {
    let scene = api::Scene {
        name: "mixed".into(),
        devices: vec!["rx-a".into()],
        rows: vec![
            row("rx-a", 1, "L", src("OUT 1", "TX-A")),
            row("rx-a", 2, "R", src("Out 2", "tx-a")),
        ],
        addresses: vec![api::SceneAddress {
            device: "rx-a".into(),
            address: "10.0.0.2:4440".into(),
        }],
        ..api::Scene::default()
    };
    let p = preview(&scene, &site(), &[]);
    assert_eq!(p.changes, 1);
    assert!(!p.rows[0].change);
    assert!(p.rows[1].change);
    assert_eq!(p.rows[1].now, None);
    assert_eq!(p.rows[1].scene, src("Out 2", "tx-a"));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert!(p.rows.iter().all(|r| r.warnings.is_empty()));
    assert_eq!(p.note, NOTE);
}

#[test]
fn the_preview_warns_about_missing_offline_moved_and_absent_sources() {
    let scene = api::Scene {
        name: "mixed".into(),
        devices: vec!["rx-a".into(), "rx-off".into(), "rx-new".into()],
        rows: vec![
            row("rx-a", 1, "Left", src("Out 1", "tx-gone")),
            row("rx-a", 9, "Nine", None),
            row("rx-off", 1, "In", None),
        ],
        addresses: vec![api::SceneAddress {
            device: "rx-a".into(),
            address: "10.0.0.9:4440".into(),
        }],
        ..api::Scene::default()
    };
    let absent = vec![api::Absent {
        device: api::Device {
            name: "rx-off".into(),
            ..api::Device::default()
        },
        last_seen: 1,
        ago_s: 600,
        elsewhere: None,
    }];
    let p = preview(&scene, &site(), &absent);
    let all = p.warnings.join(" | ");
    assert!(
        all.contains("rx-off is offline (last listed 10 min ago)"),
        "{all}"
    );
    assert!(all.contains("rx-new is not on the network"), "{all}");
    assert!(
        all.contains("rx-a answers at 10.0.0.2:4440 now, at 10.0.0.9:4440"),
        "{all}"
    );
    assert!(
        all.contains("source tx-gone is not on the network"),
        "{all}"
    );
    // #251: a row whose source is not on the network is never sent, so it
    // is no change either; its reason comes first.
    assert!(!p.rows[0].change && p.rows[0].held);
    assert_eq!(
        p.rows[0].warnings[0],
        "source tx-gone is not on the network: not sent"
    );
    assert!(
        p.rows[0]
            .warnings
            .iter()
            .any(|w| w.contains("labelled \"L\" now"))
    );
    assert!(
        p.rows[1]
            .warnings
            .iter()
            .any(|w| w.contains("no RX channel 9"))
    );
    assert!(
        p.rows[2]
            .warnings
            .iter()
            .any(|w| w == "the receiver is not on the network: this row cannot be set")
    );
    // Rows a switch cannot set are marked, not counted as changes.
    assert!(!p.rows[0].missing && p.rows[1].missing && p.rows[2].missing);
    assert_eq!(p.changes, 0);
}

#[test]
fn the_way_back_gets_a_free_name() {
    assert_eq!(
        before_name("snv", " 1. 12. 2026 20:15:03 ", &[]),
        "before snv 1. 12. 2026 20:15:03"
    );
    let taken = vec![
        "BEFORE snv 20:15".to_owned(),
        "before snv 20:15 (2)".to_owned(),
    ];
    assert_eq!(before_name("snv", "20:15", &taken), "before snv 20:15 (3)");
    assert!(before_name("snv", "", &[]).starts_with("before snv "));
    let long = "9".repeat(AT_MAX + 10);
    assert_eq!(
        before_name("s", &long, &[]).len(),
        "before s ".len() + AT_MAX
    );
}

#[test]
fn a_row_is_ok_only_as_the_scene_asks_and_connected() {
    let r = row("rx-a", 1, "L", src("Out 1", "tx-a"));
    let back = |s, st| Ok(vec![rx(1, "L", s, st)]);
    let ok = outcome(
        &r,
        "changed",
        "done",
        Some(&back(src("out 1", "tx-a"), Some("connected"))),
    );
    assert!(ok.ok);
    assert_eq!(ok.state.as_deref(), Some("connected"));
    assert_eq!(ok.status.as_deref(), Some("status connected"));
    let pending = outcome(
        &r,
        "changed",
        "done",
        Some(&back(src("Out 1", "tx-a"), Some("pending"))),
    );
    assert!(!pending.ok);
    let wrong = outcome(
        &r,
        "kept",
        "already",
        Some(&back(src("Out 2", "tx-a"), Some("connected"))),
    );
    assert!(!wrong.ok);
    assert_eq!(wrong.after, src("Out 2", "tx-a"));
    // A row asking for no subscription is ok when none is read back.
    let none = outcome(
        &row("rx-a", 1, "L", None),
        "changed",
        "done",
        Some(&back(None, None)),
    );
    assert!(none.ok);
    let unread = outcome(&r, "failed", "refused", Some(&Err("timeout".into())));
    assert!(!unread.ok);
    assert_eq!(unread.message, "refused; not read back: timeout");
    let gone = outcome(
        &row("rx-a", 7, "x", None),
        "kept",
        "already",
        Some(&back(None, None)),
    );
    assert!(!gone.ok);
    assert!(gone.message.contains("not there"));
}

#[test]
fn totals_count_actions_and_results() {
    let mk = |action: &str, ok: bool| api::ApplyRow {
        action: action.into(),
        ok,
        ..api::ApplyRow::default()
    };
    let t = totals(&[
        mk("changed", true),
        mk("changed", false),
        mk("kept", true),
        mk("failed", false),
    ]);
    assert_eq!(
        t,
        api::ApplyTotals {
            rows: 4,
            changed: 2,
            kept: 1,
            failed: 1,
            held: 0,
            ok: 2,
            not_ok: 2
        }
    );
}

#[test]
fn a_row_waits_only_while_sent_to_a_listed_source_and_pending() {
    let d = site();
    let sent = vec![(
        row("rx-a", 2, "R", src("Out 2", "tx-a")),
        "changed".to_owned(),
    )];
    let read = |st: &str| {
        BTreeMap::from([(
            "rx-a".to_owned(),
            Ok(vec![rx(2, "R", src("Out 2", "tx-a"), Some(st))]),
        )])
    };
    assert!(settling(&sent, &d, &read("pending")));
    assert!(!settling(&sent, &d, &read("connected")));
    let kept = vec![(sent[0].0.clone(), "kept".to_owned())];
    assert!(!settling(&kept, &d, &read("pending")));
    let gone = vec![(
        row("rx-a", 2, "R", src("Out 2", "tx-gone")),
        "changed".to_owned(),
    )];
    assert!(!settling(&gone, &d, &read("pending")));
}

#[test]
fn the_store_keeps_scenes_newest_first_and_refuses_a_name_in_use() {
    let st = Store::memory().unwrap();
    let mk = |name: &str, at: u64| api::Scene {
        name: name.into(),
        saved_at: at,
        saved_by: "local".into(),
        devices: vec!["rx-a".into()],
        rows: vec![row("rx-a", 1, "L", src("Out 1", "tx-a"))],
        addresses: vec![],
    };
    st.add_scene(&mk("snv", 10)).unwrap();
    st.add_scene(&mk("mixed", 20)).unwrap();
    assert!(matches!(
        st.add_scene(&mk("SNV", 30)),
        Err(SceneError::Refused(_))
    ));
    let names: Vec<String> = st.scenes().unwrap().into_iter().map(|s| s.name).collect();
    assert_eq!(names, vec!["mixed", "snv"]);
    assert_eq!(st.scene("Snv").unwrap(), Some(mk("snv", 10)));
    assert!(st.delete_scene("SNV").unwrap());
    assert!(!st.delete_scene("snv").unwrap());
    assert_eq!(st.scene("snv").unwrap(), None);
}

#[test]
fn the_way_back_name_fits_and_holds_no_control_characters() {
    let long = "s".repeat(api::SCENE_NAME_MAX);
    let n = before_name(&long, "30. 11. 2026 21:23:40", &[]);
    assert!(n.chars().count() <= api::SCENE_NAME_MAX - 5, "{n}");
    assert!(
        n.starts_with("before sss") && n.ends_with(" 30. 11. 2026 21:23:40"),
        "{n}"
    );
    let taken = vec![n.clone()];
    assert!(
        before_name(&long, "30. 11. 2026 21:23:40", &taken)
            .chars()
            .count()
            <= api::SCENE_NAME_MAX
    );
    assert_eq!(before_name("snv", "20:15\n\u{7}", &[]), "before snv 20:15");
}

fn scene_of(rows: Vec<api::SceneRow>) -> api::Scene {
    api::Scene {
        name: "mixed".into(),
        devices: vec!["rx-a".into(), "rx-b".into()],
        rows,
        ..api::Scene::default()
    }
}

#[test]
fn the_plan_sends_only_differing_rows_of_receivers_that_answered() {
    let scene = scene_of(vec![
        row("rx-a", 1, "L", src("Out 1", "tx-a")),
        row("rx-a", 2, "R", src("Out 2", "tx-a")),
        row("rx-b", 1, "In", None),
    ]);
    let p = preview(&scene, &site(), &[]);
    let steps = plan(&scene, &p);
    assert_eq!(steps[0], Step::Keep);
    assert_eq!(steps[1], Step::Send);
    assert!(
        matches!(&steps[2], Step::Fail(m) if m == "rx-b: the receiver is not on the network: this row cannot be set; not sent"),
        "{:?}",
        steps[2]
    );
    // A missing row is no change to count, and is not "kept" either.
    assert!(p.rows[2].missing && !p.rows[2].change);
    assert_eq!(p.changes, 1);
    assert_eq!(steps.len(), 3);
    assert!(needs_way_back(&steps));
    assert!(!needs_way_back(&[Step::Keep, Step::Fail("y".into())]));
}

#[test]
fn a_failed_row_does_not_stop_the_rest() {
    let scene = scene_of(vec![
        row("rx-a", 1, "L", src("Out 1", "tx-a")),
        row("rx-a", 2, "R", None),
        row("rx-b", 1, "In", src("Out 3", "tx-a")),
        row("rx-b", 2, "In 2", None),
    ]);
    let steps = vec![
        Step::Send,
        Step::Send,
        Step::Keep,
        Step::Fail("not read".into()),
    ];
    let mut sent = Vec::new();
    // The network write: the first row is refused by its device.
    let done = run_steps(&scene, &steps, |c| {
        sent.push((c.rx_device.clone(), c.rx_channel, c.source.clone()));
        api::ChangeResult {
            ok: sent.len() > 1,
            message: if sent.len() > 1 {
                "done".into()
            } else {
                "device refused".into()
            },
            channel: None,
        }
    });
    assert_eq!(
        sent,
        vec![
            ("rx-a".into(), 1, src("Out 1", "tx-a")),
            ("rx-a".into(), 2, None)
        ]
    );
    let actions: Vec<(&str, &str)> = done
        .iter()
        .map(|(_, a, m)| (a.as_str(), m.as_str()))
        .collect();
    assert_eq!(
        actions,
        vec![
            ("failed", "device refused"),
            ("changed", "done"),
            ("kept", "already as the scene"),
            ("failed", "not read")
        ]
    );
}

#[test]
fn the_difference_from_the_last_switch_is_every_row_that_moved() {
    let scene = api::Scene {
        name: "snv".into(),
        devices: vec!["rx-a".into()],
        rows: vec![
            row("rx-a", 1, "L", src("Out 1", "tx-a")),
            row("rx-a", 2, "R", None),
        ],
        ..api::Scene::default()
    };
    // Just as the scene: nothing differs.
    assert!(drift(&preview(&scene, &site(), &[])).is_empty());
    // An app restart brought back an old subscription on RX 2.
    let mut moved = site();
    moved.devices[0].channels.as_mut().unwrap().rx[0].source = src("Old", "tx-a");
    let d = drift(&preview(&scene, &moved, &[]));
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].rx_channel, d[0].now.clone(), d[0].scene.clone()),
        (2, src("Old", "tx-a"), None)
    );
    // A receiver gone: nothing to switch again, a warning instead.
    let gone = net(vec![]);
    let pg = preview(&scene, &gone, &[]);
    assert!(drift(&pg).is_empty());
    assert!(
        pg.warnings
            .iter()
            .any(|w| w.contains("rx-a is not on the network"))
    );
}

#[test]
fn the_store_remembers_only_the_last_switch() {
    let st = Store::memory().unwrap();
    assert_eq!(st.last_switch().unwrap(), None);
    st.set_last_switch("snv", 10, "a@x").unwrap();
    st.set_last_switch("mixed", 20, "b@x").unwrap();
    assert_eq!(
        st.last_switch().unwrap(),
        Some(("mixed".into(), 20, "b@x".into()))
    );
    // Deleting another scene keeps it; deleting that one takes it away.
    st.delete_scene("snv").unwrap();
    assert!(st.last_switch().unwrap().is_some());
    st.delete_scene("MIXED").unwrap();
    assert_eq!(st.last_switch().unwrap(), None);
}

#[test]
fn a_switch_is_bound_to_the_rows_its_preview_showed() {
    let k = |d: &str, c: u16| api::RowKey {
        rx_device: d.into(),
        rx_channel: c,
    };
    assert!(same_keys(
        &[k("rx-a", 1), k("rx-b", 2)],
        &[k("RX-B", 2), k("rx-a", 1)]
    ));
    // The same count, other rows: refused.
    assert!(!same_keys(&[k("rx-a", 1)], &[k("rx-a", 2)]));
    assert!(!same_keys(&[k("rx-a", 1)], &[]));
    let scene = api::Scene {
        name: "x".into(),
        devices: vec!["rx-a".into()],
        rows: vec![row("rx-a", 1, "L", None), row("rx-a", 2, "R", None)],
        ..api::Scene::default()
    };
    assert_eq!(
        changed_keys(&preview(&scene, &site(), &[])),
        vec![k("rx-a", 1)]
    );
}

#[test]
fn a_switch_leaves_waiting_only_the_receivers_off_or_not_answering() {
    let mut devices = site();
    devices.devices.push(api::Device {
        name: "rx-unread".into(),
        address: "10.0.0.5:4440".into(),
        channels: None,
        ..api::Device::default()
    });
    let scene = api::Scene {
        name: "s".into(),
        devices: vec![
            "RX-A".into(),
            "rx-off".into(),
            "tx-a".into(),
            "rx-unread".into(),
        ],
        rows: vec![
            row("rx-a", 1, "L", src("Out 1", "tx-a")),
            row("rx-off", 1, "L", src("Out 1", "tx-a")),
            // On and answering, a channel it does not have: it does not
            // wait (its other rows were set at the switch, and a change by
            // hand on it must hold).
            row("tx-a", 1, "In", None),
            row("rx-unread", 1, "L", None),
        ],
        ..api::Scene::default()
    };
    let fates = renames::resolve(&scene, &devices, &[], &[]);
    assert_eq!(not_set(&scene, &devices, &fates), ["rx-off", "rx-unread"]);
}

#[test]
fn the_waiting_receivers_are_kept_with_the_last_switch() {
    let st = Store::memory().unwrap();
    assert!(st.last_waiting().unwrap().is_empty());
    st.set_last_switch("snv", 10, "a@x").unwrap();
    assert!(st.last_waiting().unwrap().is_empty());
    st.set_last_waiting("snv", 10, &["yamaha".to_owned(), "mbc".to_owned()])
        .unwrap();
    assert_eq!(st.last_waiting().unwrap(), ["yamaha", "mbc"]);
    // Only for that switch: an older one's follow writes nothing.
    st.set_last_waiting("snv", 9, &[]).unwrap();
    st.set_last_waiting("mixed", 10, &[]).unwrap();
    assert_eq!(st.last_waiting().unwrap(), ["yamaha", "mbc"]);
    // A new switch starts with none.
    st.set_last_switch("snv", 20, "a@x").unwrap();
    assert!(st.last_waiting().unwrap().is_empty());
}

#[test]
fn an_arrival_takes_only_its_receivers_rows() {
    let scene = api::Scene {
        name: "snv".into(),
        devices: vec!["a".into(), "b".into()],
        rows: vec![
            row("a", 1, "L", src("Out 1", "tx")),
            row("B", 1, "L", src("Out 2", "tx")),
            row("b", 2, "R", None),
        ],
        addresses: vec![api::SceneAddress {
            device: "b".into(),
            address: "10.0.0.9:4440".into(),
        }],
        ..api::Scene::default()
    };
    let part = part_of(&scene, "b");
    assert_eq!(part.name, "snv");
    assert_eq!(part.devices, ["b"]);
    assert_eq!(part.rows, scene.rows[1..]);
    assert_eq!(part.addresses, scene.addresses);
    assert_eq!(arrival_user("snv", "local"), "scene snv (local)");
}

#[test]
fn the_waiting_set_survives_a_restart_through_the_store() {
    let st = Store::memory().unwrap();
    st.add_scene(&api::Scene {
        name: "s".into(),
        saved_by: "local".into(),
        devices: vec!["rx-a".into(), "rx-b".into()],
        rows: vec![row("rx-a", 1, "L", None), row("rx-b", 1, "L", None)],
        ..api::Scene::default()
    })
    .unwrap();
    st.set_last_switch("s", 10, "op@x").unwrap();
    // The switch could not set rx-b: it waits, stored with the switch.
    st.set_last_waiting("s", 10, &["rx-b".to_owned()]).unwrap();
    // The server restarts: a new follow, rx-b came online while it was down.
    let on = net(vec![
        dev("rx-a", "10.0.0.2:4440", vec![]),
        dev("rx-b", "10.0.0.3:4440", vec![]),
    ]);
    let mut f = follow::Follow::default();
    let s1 = follow_step(&st, &mut f, &on, false).unwrap();
    assert_eq!(s1.target.as_ref().map(|t| t.at), Some(10));
    assert_eq!(s1.by, "op@x");
    assert!(s1.due.is_empty());
    let s2 = follow_step(&st, &mut f, &on, false).unwrap();
    assert_eq!(s2.due, ["rx-b"]);
    assert_eq!(s2.scene.unwrap().name, "s");
    assert_eq!(st.last_waiting().unwrap(), ["rx-b"]);
    // rx-a, on all along, never waits; neither after the start grace.
    let s3 = follow_step(&st, &mut f, &on, true).unwrap();
    assert_eq!(s3.due, ["rx-b"]);
    // An off receiver seen in this run is stored as waiting at once.
    let off_a = net(vec![dev("rx-b", "10.0.0.3:4440", vec![])]);
    follow_step(&st, &mut f, &off_a, false).unwrap();
    assert_eq!(st.last_waiting().unwrap(), ["rx-a", "rx-b"]);
    // The scene deleted: no target, nothing due.
    st.delete_scene("s").unwrap();
    let s4 = follow_step(&st, &mut f, &on, true).unwrap();
    assert!(s4.target.is_none() && s4.due.is_empty());
}

#[test]
fn the_last_switch_and_its_waiting_set_are_read_together() {
    let st = Store::memory().unwrap();
    assert_eq!(st.last_switch_waiting().unwrap(), None);
    st.set_last_switch("snv", 10, "a@x").unwrap();
    st.set_last_waiting("snv", 10, &["yamaha".to_owned()])
        .unwrap();
    assert_eq!(
        st.last_switch_waiting().unwrap(),
        Some((
            "snv".to_owned(),
            10,
            "a@x".to_owned(),
            vec!["yamaha".to_owned()]
        ))
    );
}

#[test]
fn a_switch_made_since_stops_an_arrival_of_the_old_one() {
    let st = Store::memory().unwrap();
    let target = follow::Target {
        name: "s".into(),
        at: 10,
    };
    assert!(!still_target(&st, &target).unwrap());
    st.set_last_switch("s", 10, "op@x").unwrap();
    assert!(still_target(&st, &target).unwrap());
    // The same scene again, later: another switch.
    st.set_last_switch("s", 11, "op@x").unwrap();
    assert!(!still_target(&st, &target).unwrap());
    // Its follow's write for the old switch is not stored, and says so.
    assert!(!st.set_last_waiting("s", 10, &["rx-a".to_owned()]).unwrap());
    assert!(st.last_waiting().unwrap().is_empty());
    assert!(st.set_last_waiting("s", 11, &[]).unwrap());
    st.set_last_switch("s", 10, "op@x").unwrap();
    st.delete_scene("s").unwrap();
    assert!(!still_target(&st, &target).unwrap());
}

// #251: a device a scene names was renamed outside dcontroller (Dante
// Controller), as at SNV on 12.12.2026: `mixed` still names `songplayer`,
// `strih-obs`, while the box lists `songplayer-snv`, `strih-snv-obs`.

/// A listed device with its clock id (its box) and its RX and TX labels.
fn boxed(name: &str, address: &str, clock: &str, rx: &[&str], tx: &[&str]) -> api::Device {
    let n = |i: usize| u16::try_from(i + 1).unwrap();
    api::Device {
        name: name.into(),
        address: address.into(),
        clock: Some(api::Clock {
            id: clock.into(),
            ..api::Clock::default()
        }),
        channels: Some(api::Channels {
            rx: rx
                .iter()
                .enumerate()
                .map(|(i, l)| api::RxChannel {
                    channel: n(i),
                    label: (*l).into(),
                    ..api::RxChannel::default()
                })
                .collect(),
            tx: tx
                .iter()
                .enumerate()
                .map(|(i, l)| api::TxChannel {
                    channel: n(i),
                    label: (*l).into(),
                })
                .collect(),
        }),
        ..api::Device::default()
    }
}

/// The SNV rig after the renames: dsg's "TO SG 1/2" re-routed by hand to
/// songplayer-snv, RX 3 "Spare" on songplayer-snv too (a real difference
/// from the scene), the strih PC's two apps on ports 4440 and 4441, the
/// OBS's "Program L" on dsg's STREAM master L (as set at 17:15).
fn renamed_rig() -> api::Devices {
    let mut dsg = boxed(
        "dsg",
        "10.0.0.50:4440",
        "dsg-box",
        &["TO SG 1", "TO SG 2", "Spare"],
        &["STREAM master L"],
    );
    let rx = &mut dsg.channels.as_mut().unwrap().rx;
    rx[0].source = src("01", "songplayer-snv");
    rx[1].source = src("02", "songplayer-snv");
    rx[2].source = src("01", "songplayer-snv");
    let mut obs = boxed(
        "strih-snv-obs",
        "10.0.0.115:4440",
        "strih-pc",
        &["Program L", "Program R"],
        &[],
    );
    obs.channels.as_mut().unwrap().rx[0].source = src("STREAM master L", "dsg");
    net(vec![
        dsg,
        boxed(
            "songplayer-snv",
            "10.0.0.107:4440",
            "sp-box",
            &[],
            &["01", "02"],
        ),
        obs,
        boxed(
            "strih-snv-intercom",
            "10.0.0.115:4441",
            "strih-pc",
            &["REPRO L", "REPRO R"],
            &[],
        ),
    ])
}

/// What the box remembers: the old names' last records (before the
/// renames), and every device listed now (written on each known pass).
fn remembered(now: &api::Devices) -> Vec<(api::Device, i64)> {
    let mut k = vec![
        (
            boxed(
                "songplayer",
                "10.0.0.107:4440",
                "sp-box",
                &[],
                &["01", "02"],
            ),
            100,
        ),
        (
            boxed(
                "strih-obs",
                "10.0.0.115:4440",
                "strih-pc",
                &["Program L", "Program R"],
                &[],
            ),
            100,
        ),
    ];
    k.extend(now.devices.iter().map(|d| (d.clone(), 200)));
    k
}

fn addr(device: &str, address: &str) -> api::SceneAddress {
    api::SceneAddress {
        device: device.into(),
        address: address.into(),
    }
}

/// `mixed` as saved on 1.12.: the old names, and dsg's RX 3 with nothing.
fn mixed() -> api::Scene {
    api::Scene {
        name: "mixed".into(),
        devices: vec!["dsg".into(), "strih-obs".into()],
        rows: vec![
            row("dsg", 1, "TO SG 1", src("01", "songplayer")),
            row("dsg", 2, "TO SG 2", src("02", "songplayer")),
            row("dsg", 3, "Spare", None),
            row("strih-obs", 1, "Program L", src("STREAM master L", "dsg")),
            row("strih-obs", 2, "Program R", None),
        ],
        addresses: vec![
            addr("dsg", "10.0.0.50:4440"),
            addr("songplayer", "10.0.0.107:4440"),
            addr("strih-obs", "10.0.0.115:4440"),
        ],
        ..api::Scene::default()
    }
}

const BY_BOX: &str = "the same box on ARC port 4440";

fn rename(old: &str, new: &str, by: &str) -> api::SceneRename {
    api::SceneRename {
        old: old.into(),
        new: new.into(),
        by: by.into(),
    }
}

#[test]
fn a_device_renamed_outside_is_matched_by_its_box_and_its_rows_are_never_sent() {
    let now = renamed_rig();
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &now.devices, 300);
    assert!(absent.is_empty(), "{absent:?}");
    let scene = mixed();
    let fates = renames::resolve(&scene, &now, &known, &absent);
    // strih-snv-intercom is the same PC (clock id) on another port: not it.
    assert_eq!(
        fates.renames(),
        vec![
            rename("songplayer", "songplayer-snv", BY_BOX),
            rename("strih-obs", "strih-snv-obs", BY_BOX)
        ]
    );
    let p = preview_with(&scene, &now, &absent, &fates);
    assert_eq!(p.renames, fates.renames());
    // Only the real difference is a change: dsg's Spare.
    assert_eq!(p.changes, 1);
    assert!(p.rows[2].change && !p.rows[2].held);
    for i in [0, 1] {
        let r = &p.rows[i];
        assert!(r.held && !r.change && !r.missing, "{r:?}");
        assert_eq!(
            r.warnings[0],
            "source songplayer is songplayer-snv now: not sent until the scene takes the new name"
        );
    }
    for i in [3, 4] {
        let r = &p.rows[i];
        assert!(r.held && r.missing && !r.change, "{r:?}");
        assert_eq!(
            r.warnings[0],
            "the receiver is strih-snv-obs now: this row cannot be set until the scene takes the new name"
        );
    }
    let all = p.warnings.join(" | ");
    assert!(
        all.contains(
            "songplayer is songplayer-snv now (renamed outside dcontroller, the same box on ARC \
             port 4440): its rows are not set until the scene takes the new name"
        ),
        "{all}"
    );
    assert!(all.contains("strih-obs is strih-snv-obs now"), "{all}");
    assert!(!all.contains("strih-obs is not on the network"), "{all}");
    // The switch holds those rows: nothing is sent to a name not on the
    // network, and the receiver renamed away does not wait for its old name.
    let steps = plan(&scene, &p);
    assert_eq!(steps[2], Step::Send);
    for i in [0, 1, 3, 4] {
        assert!(
            matches!(&steps[i], Step::Hold(m) if *m == p.rows[i].warnings[0]),
            "{:?}",
            steps[i]
        );
    }
    let mut sent = Vec::new();
    let done = run_steps(&scene, &steps, |c| {
        sent.push(c.clone());
        api::ChangeResult {
            ok: true,
            message: "done".into(),
            channel: None,
        }
    });
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].rx_device.as_str(), sent[0].rx_channel), ("dsg", 3));
    assert!(
        sent.iter()
            .all(|c| c.source.as_ref().is_none_or(|s| s.device != "songplayer"))
    );
    let actions: Vec<&str> = done.iter().map(|(_, a, _)| a.as_str()).collect();
    assert_eq!(actions, ["held", "held", "changed", "held", "held"]);
    assert!(not_set(&scene, &now, &fates).is_empty());
    let mk = |action: &str| api::ApplyRow {
        action: action.into(),
        ..api::ApplyRow::default()
    };
    let t = totals(&[mk("held"), mk("held"), mk("changed")]);
    assert_eq!((t.held, t.changed, t.failed, t.not_ok), (2, 1, 0, 3));
}

#[test]
fn two_apps_of_one_pc_are_told_apart_by_their_channels() {
    // The strih PC's apps came up the other way round: the intercom on
    // 4440, where strih-obs was. Same box, same port, other channels.
    let mut now = renamed_rig();
    for d in &mut now.devices {
        d.address = match d.name.as_str() {
            "strih-snv-obs" => "10.0.0.115:4441".into(),
            "strih-snv-intercom" => "10.0.0.115:4440".into(),
            _ => d.address.clone(),
        };
    }
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &now.devices, 300);
    let scene = mixed();
    let fates = renames::resolve(&scene, &now, &known, &absent);
    assert_eq!(
        fates.renames(),
        vec![rename("songplayer", "songplayer-snv", BY_BOX)]
    );
    let p = preview_with(&scene, &now, &absent, &fates);
    let all = p.warnings.join(" | ");
    assert!(
        all.contains(
            "strih-obs is not on the network under that name (its box answers as \
             strih-snv-intercom, whose channels differ from the scene's): its rows are not set"
        ),
        "{all}"
    );
    assert!(p.rows[3].held && p.rows[4].held);
    assert!(not_set(&scene, &now, &fates).is_empty());
    // Two devices of that box on that port (a stand-in): not one device.
    let mut twice = renamed_rig();
    twice.devices.push(boxed(
        "strih-obs-2",
        "10.0.0.115:4440",
        "strih-pc",
        &["Program L", "Program R"],
        &[],
    ));
    let known = remembered(&twice);
    let absent = crate::known::absent_in(&known, &twice.devices, 300);
    let fates = renames::resolve(&scene, &twice, &known, &absent);
    assert_eq!(
        fates.renames(),
        vec![rename("songplayer", "songplayer-snv", BY_BOX)]
    );
    let all = preview_with(&scene, &twice, &absent, &fates)
        .warnings
        .join(" | ");
    assert!(
        all.contains(
            "strih-obs is not on the network under that name (its box answers on ARC port 4440 \
             as strih-obs-2 and strih-snv-obs)"
        ),
        "{all}"
    );
}

#[test]
fn with_no_record_the_scene_s_saved_address_matches_only_one_device_there() {
    // The box never read the old name (forgotten, or listed under 30 s):
    // the scene's saved address is the evidence.
    let now = renamed_rig();
    let scene = api::Scene {
        devices: vec!["dsg".into()],
        rows: mixed().rows[..3].to_vec(),
        ..mixed()
    };
    let p = preview(&scene, &now, &[]);
    assert_eq!(
        p.renames,
        vec![rename(
            "songplayer",
            "songplayer-snv",
            "the one device at the scene's saved address 10.0.0.107:4440"
        )]
    );
    assert!(p.rows[0].held && p.rows[1].held && p.changes == 1);
    let unsure = |now: &api::Devices, scene: &api::Scene| {
        let p = preview(scene, now, &[]);
        assert!(p.renames.is_empty(), "{:?}", p.renames);
        assert!(p.rows[0].held && !p.rows[0].change);
        p.warnings.join(" | ")
    };
    // Two devices answer there.
    let mut two = renamed_rig();
    two.devices.push(boxed(
        "songplayer-pp",
        "10.0.0.107:4440",
        "pp-box",
        &[],
        &["01", "02"],
    ));
    assert!(unsure(&two, &scene).contains(
        "songplayer is not on the network under that name (its saved address \
             10.0.0.107:4440 answers as songplayer-pp and songplayer-snv): its rows are not set"
    ));
    // The one there has no TX "02".
    let mut other = renamed_rig();
    other.devices[1].channels.as_mut().unwrap().tx.truncate(1);
    assert!(unsure(&other, &scene).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, whose channels differ \
         from the scene's)"
    ));
    // Its channels not read yet.
    let mut unread = renamed_rig();
    unread.devices[1].channels = None;
    assert!(unsure(&unread, &scene).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, whose channels are not \
         read yet)"
    ));
    // A name the scene holds already.
    let mut holds = scene.clone();
    holds
        .rows
        .push(row("dsg", 4, "Four", src("01", "songplayer-snv")));
    assert!(unsure(&now, &holds).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, which the scene names too)"
    ));
    // Two old names of the scene on that one device.
    let mut both = scene.clone();
    both.rows
        .push(row("dsg", 4, "Four", src("01", "songplayer-old")));
    both.addresses
        .push(addr("songplayer-old", "10.0.0.107:4440"));
    assert!(unsure(&now, &both).contains(
        "(its saved address 10.0.0.107:4440 answers as songplayer-snv, which songplayer-old \
         matches too)"
    ));
    // Nothing there and never listed here: not on the network, not sent.
    let mut gone = renamed_rig();
    gone.devices.remove(1);
    let p = preview(&scene, &gone, &[]);
    assert!(p.renames.is_empty() && p.rows[0].held && !p.rows[0].change);
    assert_eq!(
        p.rows[0].warnings[0],
        "source songplayer is not on the network: not sent"
    );
    assert!(matches!(&plan(&scene, &p)[0], Step::Hold(_)));
}

#[test]
fn an_offline_device_is_still_sent_and_waited_for_as_before() {
    // Off, remembered, its box under no other name: it comes back as it is
    // (dsg and the tascam at SNV in the `snv` scene).
    let mut now = renamed_rig();
    let dsg = now.devices.remove(0);
    let known = vec![(dsg, 100), (now.devices[0].clone(), 200)];
    let absent = crate::known::absent_in(&known, &now.devices, 300);
    assert_eq!(absent.len(), 1);
    let scene = api::Scene {
        name: "snv".into(),
        devices: vec!["dsg".into(), "strih-snv-obs".into()],
        rows: vec![
            row("dsg", 1, "TO SG 1", src("01", "songplayer-snv")),
            row(
                "strih-snv-obs",
                2,
                "Program R",
                src("STREAM master R", "dsg"),
            ),
        ],
        addresses: vec![addr("dsg", "10.0.0.50:4440")],
        ..api::Scene::default()
    };
    let fates = renames::resolve(&scene, &now, &known, &absent);
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.renames.is_empty());
    assert!(p.rows[0].missing && !p.rows[0].held);
    assert!(p.rows[1].change && !p.rows[1].held, "{:?}", p.rows[1]);
    assert!(
        p.rows[1]
            .warnings
            .iter()
            .any(|w| w.starts_with("source dsg is offline (last listed"))
    );
    assert_eq!(plan(&scene, &p)[1], Step::Send);
    assert_eq!(not_set(&scene, &now, &fates), ["dsg"]);
    // Renamed later to a name that is off now: not the old name's to wait
    // for or send to.
    let now = net(vec![boxed(
        "dsg",
        "10.0.0.50:4440",
        "dsg-box",
        &["TO SG 1"],
        &[],
    )]);
    let known = vec![
        (
            boxed("songplayer", "10.0.0.107:4440", "sp-box", &[], &["01"]),
            100,
        ),
        (
            boxed("songplayer-snv", "10.0.0.107:4440", "sp-box", &[], &["01"]),
            200,
        ),
    ];
    let absent = crate::known::absent_in(&known, &now.devices, 300);
    let scene = api::Scene {
        name: "mixed".into(),
        devices: vec!["dsg".into()],
        rows: vec![row("dsg", 1, "TO SG 1", src("01", "songplayer"))],
        ..api::Scene::default()
    };
    let fates = renames::resolve(&scene, &now, &known, &absent);
    let p = preview_with(&scene, &now, &absent, &fates);
    assert!(p.rows[0].held && !p.rows[0].change);
    assert!(
        p.warnings.join(" | ").contains(
            "songplayer is not on the network under that name (its box was listed later as \
             songplayer-snv, which is offline): its rows are not set"
        ),
        "{:?}",
        p.warnings
    );
}

#[test]
fn the_scene_takes_the_new_names_only_as_confirmed() {
    let now = renamed_rig();
    let known = remembered(&now);
    let absent = crate::known::absent_in(&known, &now.devices, 300);
    let scene = mixed();
    let found = renames::resolve(&scene, &now, &known, &absent).renames();
    // The operator's confirm names the same renames, in any order, case
    // aside; another set is refused (preview again).
    let asked = vec![
        rename("STRIH-OBS", "strih-snv-obs", ""),
        rename("songplayer", "songplayer-snv", ""),
    ];
    assert!(renames::same_renames(&found, &asked));
    assert!(!renames::same_renames(&found, &asked[..1]));
    assert!(!renames::same_renames(
        &found,
        &[
            rename("strih-obs", "strih-snv-intercom", ""),
            rename("songplayer", "songplayer-snv", "")
        ]
    ));
    assert!(!renames::same_renames(&[], &[]));
    let taken = renames::take_names(&scene, &found, &now);
    assert_eq!(taken.name, "mixed");
    assert_eq!(taken.devices, ["dsg", "strih-snv-obs"]);
    assert_eq!(
        taken.rows,
        vec![
            row("dsg", 1, "TO SG 1", src("01", "songplayer-snv")),
            row("dsg", 2, "TO SG 2", src("02", "songplayer-snv")),
            row("dsg", 3, "Spare", None),
            row(
                "strih-snv-obs",
                1,
                "Program L",
                src("STREAM master L", "dsg")
            ),
            row("strih-snv-obs", 2, "Program R", None),
        ]
    );
    assert_eq!(
        taken.addresses,
        vec![
            addr("dsg", "10.0.0.50:4440"),
            addr("songplayer-snv", "10.0.0.107:4440"),
            addr("strih-snv-obs", "10.0.0.115:4440"),
        ]
    );
    // Now only the real difference is left.
    let fates = renames::resolve(&taken, &now, &known, &absent);
    let p = preview_with(&taken, &now, &absent, &fates);
    assert!(
        p.renames.is_empty() && p.warnings.is_empty(),
        "{:?}",
        p.warnings
    );
    assert!(p.rows.iter().all(|r| !r.held));
    assert_eq!(
        changed_keys(&p),
        vec![api::RowKey {
            rx_device: "dsg".into(),
            rx_channel: 3
        }]
    );
    // Stored over the old one, by name; a scene gone is not stored.
    let st = Store::memory().unwrap();
    st.add_scene(&scene).unwrap();
    assert!(st.replace_scene(&taken).unwrap());
    assert_eq!(st.scene("mixed").unwrap(), Some(taken.clone()));
    st.delete_scene("mixed").unwrap();
    assert!(!st.replace_scene(&taken).unwrap());
    assert_eq!(st.scene("mixed").unwrap(), None);
}

#[test]
fn a_receiver_renamed_away_is_not_waited_for_under_its_old_name() {
    let st = Store::memory().unwrap();
    st.add_scene(&mixed()).unwrap();
    st.set_last_switch("mixed", 10, "op@x").unwrap();
    // Stored before the rename was known: strih-obs waits.
    st.set_last_waiting("mixed", 10, &["strih-obs".to_owned()])
        .unwrap();
    let now = renamed_rig();
    let old = remembered(&now);
    st.remember(100, &[old[1].0.clone()]).unwrap();
    st.remember(200, &now.devices).unwrap();
    let mut f = follow::Follow::default();
    for _ in 0..3 {
        let s = follow_step(&st, &mut f, &now, true).unwrap();
        assert!(s.due.is_empty(), "{:?}", s.due);
        assert!(st.last_waiting().unwrap().is_empty());
    }
    // An offline receiver (its box under no other name) still waits.
    let off = net(now.devices[1..].to_vec());
    follow_step(&st, &mut f, &off, true).unwrap();
    assert_eq!(st.last_waiting().unwrap(), ["dsg"]);
}
