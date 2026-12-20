use super::*;

#[test]
fn status_flips_do_not_push_the_changes_people_made_out_of_the_list() {
    // A night of a flapping connection: far more status entries than
    // the list holds (dcontroller #123, seen live: 198 of 200).
    let dir = tempfile::tempdir().unwrap();
    let changes = Changes::new(dir.path().join("changes.jsonl"));
    let made = api::ChangeEntry {
        at: 1,
        user: "owner".into(),
        kind: "rename".into(),
        ok: true,
        ..api::ChangeEntry::default()
    };
    changes.append(&made).unwrap();
    for i in 0..(LIST as u64 + 50) {
        changes
            .append(&api::ChangeEntry {
                at: 10 + i,
                user: "device status".into(),
                kind: "status".into(),
                ..api::ChangeEntry::default()
            })
            .unwrap();
    }
    let list = changes.list().unwrap();
    assert!(
        list.contains(&made),
        "the rename is still listed after {} status entries",
        LIST + 50
    );
    // Newest first, and no more status entries than the list holds.
    assert!(list.windows(2).all(|w| w[0].at >= w[1].at));
    assert_eq!(list.iter().filter(|e| e.kind == "status").count(), LIST);
}

#[test]
fn settings_are_checked_against_what_the_device_reports() {
    let set = api::Settings {
        latency_min_us: Some(150),
        latency_max_us: Some(5000),
        ..api::Settings::default()
    };
    let info = api::Info {
        sample_rates: vec![44100, 48000, 96000],
        ..api::Info::default()
    };
    let v = |s| validate_setting(s, Some(&set), Some(&info));
    assert!(v(api::Setting::LatencyUs(150)).is_ok());
    assert!(v(api::Setting::LatencyUs(5000)).is_ok());
    assert!(
        v(api::Setting::LatencyUs(100))
            .unwrap_err()
            .contains("outside the device's latency range 0.15 ms to 5.00 ms")
    );
    assert!(v(api::Setting::LatencyUs(6000)).is_err());
    assert!(
        validate_setting(api::Setting::LatencyUs(1000), None, None)
            .unwrap_err()
            .contains("no latency range")
    );
    assert!(v(api::Setting::SampleRateHz(48000)).is_ok());
    assert!(
        v(api::Setting::SampleRateHz(88200))
            .unwrap_err()
            .contains("not one of")
    );
    assert!(
        validate_setting(api::Setting::SampleRateHz(48000), None, None)
            .unwrap_err()
            .contains("no sample rates")
    );
    assert!(v(api::Setting::EncodingBits(24)).is_ok());
    assert!(
        v(api::Setting::EncodingBits(20))
            .unwrap_err()
            .contains("not a Dante encoding")
    );
    assert_eq!(setting_text(api::Setting::LatencyUs(250)), "0.25 ms");
    assert_eq!(setting_text(api::Setting::SampleRateHz(96000)), "96000 Hz");
    assert_eq!(setting_text(api::Setting::EncodingBits(32)), "32 bit");
}

#[test]
fn flows_still_at_another_latency_are_named() {
    assert_eq!(
        flows_note(5000, &[40000, 40000, 5000]).as_deref(),
        Some("but 2 of its 3 receive flows still run at 40.00 ms")
    );
    assert_eq!(
        flows_note(5000, &[40000, 20000]).as_deref(),
        Some("but 2 of its 2 receive flows still run at 20.00 ms, 40.00 ms")
    );
    assert_eq!(flows_note(5000, &[5000, 5000]), None);
    assert_eq!(flows_note(5000, &[]), None);
}

#[test]
fn write_outcomes_read_plainly_and_others_changed_warns() {
    let after = control::Settings {
        latency_configured_ns: Some(500_000),
        ..control::Settings::default()
    };
    assert_eq!(
        latency_outcome(500, &Ok(after)),
        (
            true,
            "done, read back from the device: latency 0.50 ms".to_owned()
        )
    );
    let (ok, m) = latency_outcome(
        500,
        &Err(WriteError::OthersChanged(vec![(0x2808, Some(0), Some(1))])),
    );
    assert!(!ok);
    assert!(m.starts_with("WARNING: other settings changed"));
    assert!(m.contains("key 0x2808 Some(0) -> Some(1)"));
    assert_eq!(
        latency_outcome(
            500,
            &Err(WriteError::NotConfirmed {
                asked: 500_000,
                read: Some(1_000_000)
            })
        ),
        (
            false,
            "the device answered but reports latency 1.00 ms (asked 0.50 ms)".to_owned()
        )
    );
    let rate = |current, pending| info_client::SampleRate {
        current,
        pending,
        supported: vec![48000, 96000],
    };
    assert_eq!(
        rate_outcome(96000, &Ok(rate(96000, None))),
        (true, "done, the device runs at 96000 Hz".to_owned())
    );
    assert_eq!(
        rate_outcome(96000, &Ok(rate(48000, Some(96000)))),
        (
            true,
            "set to 96000 Hz, applies at the device's next start (runs at 48000 Hz now)".to_owned()
        )
    );
    assert!(!rate_outcome(96000, &Ok(rate(48000, None))).0);
    let (ok, m) = rate_outcome(
        96000,
        &Err(info_client::InfoError::NotConfirmed {
            ask: info_client::Ask::SetSampleRate(96000),
        }),
    );
    assert!(!ok);
    assert!(m.starts_with("not confirmed"));
}

fn req(ch: u16, src: Option<(&str, &str)>) -> api::SubscriptionChange {
    api::SubscriptionChange {
        rx_device: "stage".into(),
        rx_channel: ch,
        source: src.map(|(c, d)| api::Source {
            channel: c.into(),
            device: d.into(),
        }),
    }
}

#[test]
fn validate_refuses_channel_zero_and_names_dante_refuses() {
    assert!(validate(&req(1, Some(("Mix L", "desk")))).is_ok());
    assert!(validate(&req(1, None)).is_ok());
    assert!(validate(&req(0, None)).unwrap_err().contains("start at 1"));
    assert!(
        validate(&req(1, Some(("Mix@L", "desk"))))
            .unwrap_err()
            .contains("channel name")
    );
    assert!(
        validate(&req(1, Some(("Mix L", "-desk"))))
            .unwrap_err()
            .contains("device name")
    );
    assert!(validate(&req(1, Some(("", "desk")))).is_err());
}

#[test]
fn validate_rename_checks_targets_and_names() {
    let r = |target, name: Option<&str>| api::Rename {
        device: "desk".into(),
        target,
        name: name.map(Into::into),
    };
    use api::RenameTarget::{Device, Rx, Tx};
    assert!(validate_rename(&r(Tx(1), Some("Vox 1"))).is_ok());
    assert!(validate_rename(&r(Rx(2), None)).is_ok());
    assert!(validate_rename(&r(Device, Some("stage-box"))).is_ok());
    assert!(
        validate_rename(&r(Tx(0), Some("x")))
            .unwrap_err()
            .contains("start at 1")
    );
    assert!(
        validate_rename(&r(Rx(1), Some("a.b")))
            .unwrap_err()
            .contains("channel name")
    );
    assert!(
        validate_rename(&r(Device, Some("stage box")))
            .unwrap_err()
            .contains("device name")
    );
    assert!(validate_rename(&r(Device, None)).is_err());
    // A device name is not held to the channel rule, nor a channel to the device rule.
    assert!(validate_rename(&r(Tx(1), Some("Vox (L)"))).is_ok());
}

#[test]
fn same_compares_names_case_aside() {
    let s = |c: &str, d: &str| {
        Some(api::Source {
            channel: c.into(),
            device: d.into(),
        })
    };
    assert!(same(&s("Mix L", "desk"), &s("mix l", "DESK")));
    assert!(!same(&s("Mix L", "desk"), &s("Mix R", "desk")));
    assert!(same(&None, &None));
    assert!(!same(&None, &s("a", "b")));
}

#[test]
fn a_change_to_an_unlisted_device_is_refused_and_logs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let changes = Changes::new(dir.path().join("changes.jsonl"));
    let off: Shared = std::sync::Arc::new(std::sync::RwLock::new(dante::State::off(None, None)));
    let r = changes.apply(&off, "a@b", &req(1, None));
    assert!(!r.ok);
    assert!(r.message.contains("not listed"), "{}", r.message);
    assert!(changes.list().unwrap().is_empty());
}

#[test]
fn the_log_lists_newest_first_and_skips_a_bad_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("changes.jsonl");
    let changes = Changes::new(path.clone());
    assert!(changes.list().unwrap().is_empty());
    for n in 1..=3 {
        changes
            .append(&api::ChangeEntry {
                at: n,
                ..api::ChangeEntry::default()
            })
            .unwrap();
    }
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"not json\n")
        .unwrap();
    let at: Vec<u64> = changes.list().unwrap().iter().map(|e| e.at).collect();
    assert_eq!(at, [3, 2, 1]);
}

#[test]
fn a_checked_change_is_sent_only_on_the_expected_source_and_in_time() {
    let src = |c: &str, d: &str| api::Source {
        channel: c.into(),
        device: d.into(),
    };
    let want = src("L", "nb-bridge");
    let t0 = Instant::now();
    let later = t0 + Duration::from_secs(12);
    // Still on it, case aside, in time.
    assert_eq!(may_send(3, Some(&want), &want, None, t0), Ok(()));
    assert_eq!(
        may_send(3, Some(&src("l", "NB-Bridge")), &want, Some(later), t0),
        Ok(())
    );
    // Re-patched since: another device, another channel, or none.
    assert_eq!(
        may_send(3, Some(&src("L", "desk")), &want, None, t0).unwrap_err(),
        "not sent: RX 3 is on L@desk now, not L@nb-bridge"
    );
    assert_eq!(
        may_send(3, Some(&src("R", "nb-bridge")), &want, None, t0).unwrap_err(),
        "not sent: RX 3 is on R@nb-bridge now, not L@nb-bridge"
    );
    assert_eq!(
        may_send(3, None, &want, None, t0).unwrap_err(),
        "not sent: RX 3 is on nothing now, not L@nb-bridge"
    );
    // The bridge's wait ran out (after the lock and the read before).
    assert_eq!(
        may_send(3, Some(&want), &want, Some(t0), later).unwrap_err(),
        NOT_IN_TIME
    );
    assert_eq!(
        may_send(3, Some(&want), &want, Some(later), later).unwrap_err(),
        NOT_IN_TIME
    );
}

#[test]
fn a_lost_reply_is_no_answer_and_a_refusal_is_one() {
    let op = 0x3010;
    assert!(answered(None));
    assert!(answered(Some(&ReadError::Refused { op, status: 0x22 })));
    assert!(answered(Some(&ReadError::Malformed { op })));
    assert!(!answered(Some(&ReadError::Timeout { op })));
    let kind = std::io::ErrorKind::ConnectionRefused;
    assert!(!answered(Some(&ReadError::Io { op, kind })));
}
