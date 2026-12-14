//! Unit tests of the scenes' pure parts and their store.
use std::cell::Cell;

use super::*;

mod renamed;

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
fn a_changed_or_kept_row_waits_only_while_pending_from_a_listed_source() {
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
    assert!(!settling(&sent, &d, &read("pending")).is_empty());
    assert!(settling(&sent, &d, &read("connected")).is_empty());
    // A receiver that just came online holds the scene's subscription in
    // its own memory, so its rows are kept, and it still resolves them
    // (#258): a kept row waits like a sent one.
    let kept = vec![(sent[0].0.clone(), "kept".to_owned())];
    let pending = read("pending");
    let waits = settling(&kept, &d, &pending);
    assert_eq!(waits.len(), 1);
    assert_eq!((waits[0].0.rx_channel, waits[0].1), (2, "kept"));
    assert_eq!(waits[0].2.status.as_deref(), Some("status pending"));
    assert!(settling(&kept, &d, &read("connected")).is_empty());
    // A failed row's send did not take and a held one is never sent:
    // neither holds the read-back.
    for action in ["failed", "held"] {
        let never = vec![(sent[0].0.clone(), action.to_owned())];
        assert!(
            settling(&never, &d, &read("pending")).is_empty(),
            "{action}"
        );
    }
    // A source that is not on the network never resolves: no wait for it.
    for action in ["changed", "kept"] {
        let gone = vec![(
            row("rx-a", 2, "R", src("Out 2", "tx-gone")),
            action.to_owned(),
        )];
        assert!(settling(&gone, &d, &read("pending")).is_empty(), "{action}");
    }
}

/// A reader of the receiver `rx-a` whose channel 2 reads `states` in turn
/// (the last one again after them) and counts its reads in `reads`.
fn reader<'a>(
    states: &'a [&'a str],
    reads: &'a Cell<usize>,
) -> impl FnMut(&str) -> Result<Vec<api::RxChannel>, String> + 'a {
    move |_| {
        let st = states[reads.get().min(states.len() - 1)];
        reads.set(reads.get() + 1);
        Ok(vec![rx(2, "R", src("Out 2", "tx-a"), Some(st))])
    }
}

/// The real read-back (`read_rows`: the loop and each row's result) over
/// one row of `rx-a` channel 2 with `action` from `source`, read as
/// `states`: the reads made, the waits between them and the row's result.
fn settled(action: &str, source: &str, states: &[&str]) -> (usize, usize, api::ApplyRow) {
    let d = site();
    let done = vec![(
        row("rx-a", 2, "R", src("Out 2", source)),
        action.to_owned(),
        "already as the scene".to_owned(),
    )];
    let (reads, waits) = (Cell::new(0), Cell::new(0));
    let mut rows = read_rows(
        "snv",
        &["rx-a".to_owned()],
        &done,
        SETTLE_READS,
        reader(states, &reads),
        || d.clone(),
        || waits.set(waits.get() + 1),
    );
    assert_eq!(rows.len(), 1);
    (reads.get(), waits.get(), rows.remove(0))
}

#[test]
fn the_read_back_waits_for_a_kept_row_until_it_connects() {
    // strih-snv-obs on 14.12.2026 (#258): just booted, both rows kept,
    // still `Unresolved` at the first read, subscribed a second later.
    let (reads, waits, out) = settled("kept", "tx-a", &["pending", "pending", "connected"]);
    assert_eq!((reads, waits), (3, 2));
    assert!(out.ok, "{out:?}");
    assert_eq!(out.state.as_deref(), Some("connected"));
}

#[test]
fn a_kept_row_that_stays_pending_is_read_to_the_bound_and_is_not_as_the_scene() {
    let (reads, waits, out) = settled("kept", "tx-a", &["pending"]);
    assert_eq!((reads, waits), (SETTLE_READS, SETTLE_READS - 1));
    assert!(!out.ok, "{out:?}");
    assert_eq!(out.state.as_deref(), Some("pending"));
}

#[test]
fn a_row_never_sent_or_from_a_source_not_listed_is_read_back_once() {
    for (action, source) in [("failed", "tx-a"), ("held", "tx-a"), ("kept", "tx-gone")] {
        let (reads, waits, out) = settled(action, source, &["pending"]);
        assert_eq!((reads, waits), (1, 0), "{action} from {source}");
        assert!(!out.ok, "{action} from {source}");
    }
}

/// The real read-back of one row, channel 2 of `rx_device` asking `Out 2`
/// of `tx-a`, its receiver named `listed` in the scene and its n-th read
/// (from 0) answered by `answer`, at most `reads` times: the reads made,
/// the waits between them and the row's result.
fn read_back_of(
    listed: &str,
    rx_device: &str,
    action: &str,
    reads: usize,
    answer: impl Fn(usize) -> Result<Vec<api::RxChannel>, String>,
) -> (usize, usize, api::ApplyRow) {
    let d = site();
    let done = vec![(
        row(rx_device, 2, "R", src("Out 2", "tx-a")),
        action.to_owned(),
        "done".to_owned(),
    )];
    let (n, waits) = (Cell::new(0), Cell::new(0));
    let mut rows = read_rows(
        "snv",
        &[listed.to_owned()],
        &done,
        reads,
        |name| {
            assert_eq!(name, listed);
            let r = answer(n.get());
            n.set(n.get() + 1);
            r
        },
        || d.clone(),
        || waits.set(waits.get() + 1),
    );
    assert_eq!(rows.len(), 1);
    (n.get(), waits.get(), rows.remove(0))
}

/// Channel 2 read as `state` from `channel` of `device`.
fn read_as(channel: &str, device: &str, state: &str) -> Result<Vec<api::RxChannel>, String> {
    Ok(vec![rx(2, "R", src(channel, device), Some(state))])
}

#[test]
fn a_row_pending_from_another_source_than_asked_is_not_waited_for() {
    // Re-patched by hand, or restored by an app that just started: it
    // cannot end as the scene, so no read waits for it (review of #258).
    for action in ["changed", "kept"] {
        let (reads, waits, out) = read_back_of("rx-a", "rx-a", action, SETTLE_READS, |_| {
            read_as("Out 1", "tx-a", "pending")
        });
        assert_eq!((reads, waits), (1, 0), "{action}");
        assert!(!out.ok, "{action}");
        assert_eq!(out.after, src("Out 1", "tx-a"), "{action}");
    }
    // The asked source in another case is the asked source: waited for.
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", SETTLE_READS, |n| {
        read_as(
            "out 2",
            "TX-A",
            if n == 0 { "pending" } else { "connected" },
        )
    });
    assert_eq!((reads, waits), (2, 1));
    assert!(out.ok, "{out:?}");
}

#[test]
fn a_receiver_is_read_back_by_its_name_case_aside() {
    let (reads, waits, out) = read_back_of("RX-A", "Rx-a", "kept", SETTLE_READS, |n| {
        read_as(
            "Out 2",
            "tx-a",
            if n == 0 { "pending" } else { "connected" },
        )
    });
    assert_eq!((reads, waits), (2, 1));
    assert!(out.ok, "{out:?}");
}

#[test]
fn a_read_back_that_fails_is_not_waited_for_and_the_row_says_so() {
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", SETTLE_READS, |_| {
        Err("timeout".to_owned())
    });
    assert_eq!((reads, waits), (1, 0));
    assert!(!out.ok);
    assert_eq!(out.message, "done; not read back: timeout");
}

#[test]
fn a_read_back_reads_at_least_once() {
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", 0, |_| {
        read_as("Out 2", "tx-a", "pending")
    });
    assert_eq!((reads, waits), (1, 0));
    assert!(!out.ok);
    assert_eq!(out.state.as_deref(), Some("pending"));
}

/// An answer that fails, as a lost ARC reply.
fn lost() -> Result<Vec<api::RxChannel>, String> {
    Err("timeout".to_owned())
}

#[test]
fn a_failed_re_read_keeps_the_earlier_read_and_ends_the_wait() {
    // One lost reply during the wait (#258): the row is judged on the
    // receiver's earlier read, not "not read back", and the receiver is
    // read no more, so one that died costs one failed read, not the bound.
    let (reads, waits, out) = read_back_of("rx-a", "rx-a", "kept", SETTLE_READS, |n| {
        if n == 0 {
            read_as("Out 2", "tx-a", "pending")
        } else {
            lost()
        }
    });
    assert_eq!((reads, waits), (2, 1));
    assert_eq!(out.message, "done");
    assert_eq!(out.after, src("Out 2", "tx-a"));
    assert_eq!(out.state.as_deref(), Some("pending"));
    assert!(!out.ok, "{out:?}");
}

/// The real read-back of channel 2 of `rx-a` and of `rx-b`, both kept and
/// asking `Out 2` of `tx-a`, each receiver's n-th read (from 0) answered
/// by `a` and `b`: the reads of each, the waits and the two rows' results.
fn read_back_two(
    a: impl Fn(usize) -> Result<Vec<api::RxChannel>, String>,
    b: impl Fn(usize) -> Result<Vec<api::RxChannel>, String>,
) -> (usize, usize, usize, Vec<api::ApplyRow>) {
    let d = site();
    let done: Vec<_> = ["rx-a", "rx-b"]
        .into_iter()
        .map(|rx| {
            let r = row(rx, 2, "R", src("Out 2", "tx-a"));
            (r, "kept".to_owned(), "done".to_owned())
        })
        .collect();
    let (na, nb, waits) = (Cell::new(0), Cell::new(0), Cell::new(0));
    let rows = read_rows(
        "snv",
        &["rx-a".to_owned(), "rx-b".to_owned()],
        &done,
        SETTLE_READS,
        |name| {
            let n = if name == "rx-a" { &na } else { &nb };
            let i = n.get();
            n.set(i + 1);
            match name {
                "rx-a" => a(i),
                "rx-b" => b(i),
                other => panic!("read of {other}"),
            }
        },
        || d.clone(),
        || waits.set(waits.get() + 1),
    );
    assert_eq!(rows.len(), 2);
    (na.get(), nb.get(), waits.get(), rows)
}

/// `rx-b`'s answers: pending at its first `pending` reads, then connected.
fn connects_after(pending: usize) -> impl Fn(usize) -> Result<Vec<api::RxChannel>, String> {
    move |n| {
        read_as(
            "Out 2",
            "tx-a",
            if n < pending { "pending" } else { "connected" },
        )
    }
}

#[test]
fn a_receiver_whose_re_read_fails_is_read_no_more_while_another_waits() {
    // rx-b resolves at its third read; rx-a answers once, then fails.
    for (first, ok) in [("connected", true), ("pending", false)] {
        let (a, b, waits, rows) = read_back_two(
            |n| {
                if n == 0 {
                    read_as("Out 2", "tx-a", first)
                } else {
                    lost()
                }
            },
            connects_after(2),
        );
        assert_eq!((a, b, waits), (2, 3, 2), "{first}");
        assert_eq!(rows[0].message, "done", "{first}");
        assert_eq!(rows[0].state.as_deref(), Some(first));
        assert_eq!(rows[0].ok, ok, "{rows:?}");
        assert!(rows[1].ok, "{rows:?}");
    }
}

#[test]
fn a_receiver_whose_first_read_fails_is_read_again_while_another_waits() {
    // No good read to keep: a later answer is its read back, and with
    // none it stays "not read back", as before #258's re-read rule.
    let (a, b, waits, rows) = read_back_two(
        |n| {
            if n == 0 {
                lost()
            } else {
                read_as("Out 2", "tx-a", "connected")
            }
        },
        connects_after(1),
    );
    assert_eq!((a, b, waits), (2, 2, 1));
    assert!(rows[0].ok && rows[1].ok, "{rows:?}");
    let (a, b, waits, rows) = read_back_two(|_| lost(), connects_after(2));
    assert_eq!((a, b, waits), (3, 3, 2));
    assert_eq!(rows[0].message, "done; not read back: timeout");
    assert!(!rows[0].ok && rows[1].ok, "{rows:?}");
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
