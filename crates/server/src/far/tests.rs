use super::*;

fn bridge(sender: &str) -> BridgeConfig {
    BridgeConfig {
        sender: sender.into(),
        sender_ip: "10.77.9.50".parse().unwrap(),
        stream: "100.64.0.1:4790".parse().unwrap(),
        ports: None,
        process_id: None,
        clock: None,
        dante_rate: None,
    }
}

fn file(at_ms: u64, playing: bool, fill: f64, c: api::FarCounts) -> StatusFile {
    StatusFile {
        sender: "nb".into(),
        device: "nb-bridge".into(),
        at_ms,
        status: BridgeJson {
            far: FarJson {
                playing,
                buffer_ms: 300.0,
                fill_ms: fill,
                received: c.received,
                lost: c.lost,
                recovered: c.recovered,
                too_late: c.too_late,
                concealed: c.concealed,
                ..FarJson::default()
            },
            underruns: c.underruns,
        },
        ..StatusFile::default()
    }
}

#[test]
fn the_config_refuses_bad_senders_ports_clocks_and_rates() {
    let ctl = default_control();
    assert!(check(&[bridge("marek-nb")], &ctl).is_ok());
    assert!(check(&[bridge("")], &ctl).is_err());
    assert!(check(&[bridge("a b")], &ctl).is_err());
    assert!(check(&[bridge("-x")], &ctl).is_err());
    assert!(check(&[bridge(&"x".repeat(SENDER_LEN))], &ctl).is_ok());
    assert!(check(&[bridge(&"x".repeat(SENDER_LEN + 1))], &ctl).is_err());
    assert!(check(&[bridge("nb"), bridge("NB")], &ctl).is_err());
    let mut zero = bridge("nb");
    zero.stream.set_port(0);
    assert!(check(&[zero], &ctl).is_err());
    let mut clock = bridge("nb");
    clock.clock = Some("wall".into());
    assert!(check(&[clock], &ctl).is_err());
    assert!(check(&[bridge("nb")], &[]).is_err());
    let mut rate = bridge("nb");
    rate.dante_rate = Some(96_000);
    assert!(check(std::slice::from_ref(&rate), &ctl).is_ok());
    rate.dante_rate = Some(32_000);
    assert!(check(&[rate], &ctl).is_err());
    assert_eq!(bridge("marek-nb").device(), "marek-nb-bridge");
}

#[test]
fn a_stream_on_the_leg_is_found() {
    let leg: Ipv4Addr = "10.77.7.113".parse().unwrap();
    let mask: Ipv4Addr = "255.255.255.0".parse().unwrap();
    assert!(on_leg("10.77.7.20".parse().unwrap(), leg, mask));
    assert!(!on_leg("10.77.9.205".parse().unwrap(), leg, mask));
    assert!(!on_leg("::1".parse().unwrap(), leg, mask));
}

#[test]
fn the_judge_says_what_the_bridge_does() {
    let none = api::FarCounts::default();
    assert_eq!(judge(None, 10_000, none), ("bad", "not running".into()));
    let old = file(1_000, true, 290.0, none);
    assert_eq!(judge(Some(&old), 1_000 + STALE_MS + 1, none).0, "bad");
    assert_eq!(judge(Some(&old), 1_000 + STALE_MS, none).0, "ok");
    let mut ended = file(1_000, true, 290.0, none);
    ended.ended = Some("the thread dstack-far-rx ended".into());
    assert_eq!(
        judge(Some(&ended), 1_000, none),
        ("bad", "ended: the thread dstack-far-rx ended".into())
    );
    assert_eq!(
        judge(Some(&file(1_000, false, 0.0, none)), 1_000, none),
        ("idle", "no stream".into())
    );
    let bad = api::FarCounts {
        too_late: 2,
        concealed: 1,
        underruns: 3,
        ..none
    };
    assert_eq!(
        judge(Some(&file(1_000, true, 290.0, none)), 1_000, bad),
        ("warn", "2 too late, 1 concealed, 3 underruns".into())
    );
    // Recovered in time is the design working: no warning.
    let fine = api::FarCounts {
        lost: 9,
        recovered: 9,
        ..none
    };
    assert_eq!(
        judge(Some(&file(1_000, true, 290.0, none)), 1_000, fine).0,
        "ok"
    );
    assert_eq!(
        judge(Some(&file(1_000, true, 149.0, none)), 1_000, none),
        ("warn", "buffer 149 of 300 ms".into())
    );
    assert_eq!(
        judge(Some(&file(1_000, true, 150.0, none)), 1_000, none).0,
        "ok"
    );
}

#[test]
fn the_minute_counts_from_the_oldest_sample_within_it() {
    let w = Watch::default();
    let c = |too_late| api::FarCounts {
        received: 100,
        too_late,
        ..api::FarCounts::default()
    };
    w.sample("nb", &file(0, true, 290.0, c(1)));
    w.sample("nb", &file(30_000, true, 290.0, c(4)));
    let now = file(70_000, true, 290.0, c(10));
    w.sample("nb", &now);
    // 0 is past the minute; 30 s is the oldest within it.
    assert_eq!(w.minute("nb", &now).too_late, 6);
    // A restart's counts start again: the new count stands.
    let restarted = file(80_000, true, 290.0, c(2));
    assert_eq!(w.minute("nb", &restarted).too_late, 2);
    // The same write twice is one sample.
    w.sample("nb", &now);
    assert_eq!(w.minute("nb", &now).too_late, 6);
    assert_eq!(w.minute("other", &now), api::FarCounts::default());
}

#[test]
fn the_report_reads_the_status_files() {
    let dir = tempfile::tempdir().unwrap();
    let w = Watch::default();
    let b = [bridge("nb"), bridge("gone")];
    let f = file(
        5_000,
        true,
        280.0,
        api::FarCounts {
            received: 50,
            ..api::FarCounts::default()
        },
    );
    run::write_status(&status_path(dir.path(), "nb"), &f).unwrap();
    let r = w.report(&b, dir.path(), 6_000);
    assert_eq!(r.bridges.len(), 2);
    let nb = &r.bridges[0];
    assert!(nb.running && nb.playing);
    assert_eq!(
        (nb.device.as_str(), nb.stream.as_str()),
        ("nb-bridge", "100.64.0.1:4790")
    );
    assert_eq!(
        (nb.state.as_str(), nb.fill_ms, nb.total.received),
        ("ok", 280.0, 50)
    );
    let gone = &r.bridges[1];
    assert!(!gone.running && !gone.playing);
    assert_eq!(
        (gone.state.as_str(), gone.note.as_str()),
        ("bad", "not running")
    );
    // A file that does not parse is no file.
    std::fs::write(status_path(dir.path(), "nb"), "{").unwrap();
    assert!(read_status(dir.path(), "nb").is_none());
}

#[test]
fn a_start_is_refused_for_an_unknown_sender_or_a_taken_name() {
    let b = [bridge("nb")];
    let req = |sender: &str, action: &str| api::FarAction {
        sender: sender.into(),
        action: action.into(),
    };
    let dev = |name: &str, ip: &str| api::Device {
        name: name.into(),
        address: format!("{ip}:4440"),
        ..api::Device::default()
    };
    let leg = Some("10.77.7.113".parse().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let refusal = |b: &[BridgeConfig], r: &api::FarAction, listed: &[api::Device], leg| {
        refusal(b, dir.path(), r, listed, leg)
    };
    assert!(
        refusal(&b, &req("x", "start"), &[], leg)
            .unwrap()
            .contains("not a configured")
    );
    assert!(
        refusal(&b, &req("nb", "kill"), &[], leg)
            .unwrap()
            .contains("not start")
    );
    assert_eq!(refusal(&b, &req("nb", "start"), &[], leg), None);
    // Our own bridge on the leg's address is no clash.
    assert_eq!(
        refusal(
            &b,
            &req("nb", "restart"),
            &[dev("nb-bridge", "10.77.7.113")],
            leg
        ),
        None
    );
    let clash = [dev("NB-Bridge", "10.77.7.50")];
    assert_eq!(
        refusal(&b, &req("nb", "start"), &clash, leg).as_deref(),
        Some("nb-bridge is already the name of a device at 10.77.7.50")
    );
    // A stop is never refused for a clash.
    assert_eq!(refusal(&b, &req("nb", "stop"), &clash, leg), None);
}

#[test]
fn the_control_command_names_the_unit_and_says_how_it_went() {
    assert_eq!(
        command(&default_control(), "restart", "nb"),
        ["systemctl", "restart", "dcontroller-far@nb.service"]
    );
    let ok = ["true".to_owned()];
    let (reply, entry) = act(
        &ok,
        &api::FarAction {
            sender: "nb".into(),
            action: "start".into(),
        },
        "nb-bridge",
        "me",
    );
    assert!(reply.ok && entry.ok);
    assert_eq!(reply.message, "nb-bridge: started");
    assert_eq!(
        (
            entry.kind.as_str(),
            entry.what.as_str(),
            entry.user.as_str()
        ),
        ("far-bridge", "start", "me")
    );
    let fail = [
        "sh".to_owned(),
        "-c".to_owned(),
        "echo no such unit >&2; exit 5".to_owned(),
    ];
    let (reply, entry) = act(
        &fail,
        &api::FarAction {
            sender: "nb".into(),
            action: "stop".into(),
        },
        "nb-bridge",
        "me",
    );
    assert!(!reply.ok && !entry.ok);
    assert_eq!(reply.message, "nb-bridge not stopped: no such unit");
    let none = ["/nonexistent/ctl".to_owned()];
    let (reply, _) = act(
        &none,
        &api::FarAction {
            sender: "nb".into(),
            action: "restart".into(),
        },
        "nb-bridge",
        "me",
    );
    assert!(
        reply
            .message
            .starts_with("nb-bridge not restarted: /nonexistent/ctl:")
    );
}

#[test]
fn counts_since_a_restart_start_again() {
    let a = api::FarCounts {
        received: 10,
        lost: 5,
        ..api::FarCounts::default()
    };
    let b = api::FarCounts {
        received: 15,
        lost: 2,
        ..api::FarCounts::default()
    };
    assert_eq!(
        since(a, b),
        api::FarCounts {
            received: 5,
            lost: 2,
            ..api::FarCounts::default()
        }
    );
}

/// `b`'s state file in `dir` as dstack writes it, the device renamed
/// `name` (dtray's Rename… or Dante Controller, #217).
fn renamed_state(dir: &Path, b: &BridgeConfig, name: &str) {
    let cfg = dstack_far::bridge::Options::new(state_path(dir, b))
        .link_config(&b.device())
        .device()
        .unwrap();
    let mut st = dstack::device::DeviceState::from_config(&cfg);
    st.rename(name);
    st.save(&cfg.state_file).unwrap();
}

#[test]
fn the_bridge_keeps_a_rename_and_starts_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let b = bridge("nb");
    // Never renamed: no state file, the config's name.
    assert_eq!(kept_name(dir.path(), &b), "nb-bridge");
    assert_eq!(
        state_path(dir.path(), &b),
        dir.path().join("nb-bridge.state.toml")
    );
    renamed_state(dir.path(), &b, "nb-studio");
    assert_eq!(kept_name(dir.path(), &b), "nb-studio");
    // A state made under another config name: the config's name wins
    // (dstack's rule), as the bridge starts.
    let text = std::fs::read_to_string(state_path(dir.path(), &b)).unwrap();
    let other = text.replace(
        "config_name = \"nb-bridge\"",
        "config_name = \"someone-bridge\"",
    );
    assert_ne!(other, text);
    std::fs::write(state_path(dir.path(), &b), other).unwrap();
    assert_eq!(kept_name(dir.path(), &b), "nb-bridge");
    // A file that does not parse: the config's name.
    std::fs::write(state_path(dir.path(), &b), "name = ").unwrap();
    assert_eq!(kept_name(dir.path(), &b), "nb-bridge");
}

#[test]
fn the_report_names_the_device_as_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    let w = Watch::default();
    let b = [bridge("nb")];
    // Stopped, renamed before: the name it keeps.
    renamed_state(dir.path(), &b[0], "nb-studio");
    assert_eq!(
        w.report(&b, dir.path(), 6_000).bridges[0].device,
        "nb-studio"
    );
    assert_eq!(name_now(dir.path(), &b[0]), "nb-studio");
    // Running: the name its status file carries (renamed since, by Dante
    // Controller).
    let mut f = file(5_000, true, 280.0, api::FarCounts::default());
    f.device = "nb-other".into();
    run::write_status(&status_path(dir.path(), "nb"), &f).unwrap();
    assert_eq!(
        w.report(&b, dir.path(), 6_000).bridges[0].device,
        "nb-other"
    );
    assert_eq!(name_now(dir.path(), &b[0]), "nb-other");
}

#[test]
fn a_start_checks_the_name_the_bridge_keeps() {
    let dir = tempfile::tempdir().unwrap();
    let b = [bridge("nb")];
    renamed_state(dir.path(), &b[0], "nb-studio");
    let start = api::FarAction {
        sender: "nb".into(),
        action: "start".into(),
    };
    let leg = Some("192.0.2.13".parse().unwrap());
    let at = |name: &str| api::Device {
        name: name.into(),
        address: "192.0.2.50:4440".into(),
        ..api::Device::default()
    };
    // Its config name taken elsewhere is no clash now; its kept name is.
    assert_eq!(
        refusal(&b, dir.path(), &start, &[at("nb-bridge")], leg),
        None
    );
    assert_eq!(
        refusal(&b, dir.path(), &start, &[at("NB-studio")], leg).as_deref(),
        Some("nb-studio is already the name of a device at 192.0.2.50")
    );
}

#[test]
fn a_hold_in_the_last_minute_warns_as_held_and_counts_since() {
    // dstack-far v0.6.286 (#249): the buffer waited and grew: one gap.
    let none = api::FarCounts::default();
    let held = api::FarCounts { holds: 2, ..none };
    assert_eq!(
        judge(Some(&file(1_000, true, 290.0, none)), 1_000, held),
        ("warn", "2 held".into())
    );
    let a = api::FarCounts { holds: 3, ..none };
    let b = api::FarCounts { holds: 5, ..none };
    assert_eq!(since(a, b).holds, 2);
    // An older bridge's status has no holds: none.
    let older: BridgeJson =
        serde_json::from_str(r#"{"far":{"playing":true,"concealed":1}}"#).unwrap();
    let s = StatusFile {
        status: older,
        ..StatusFile::default()
    };
    assert_eq!(s.counts().holds, 0);
}
