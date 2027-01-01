use super::*;

fn cfg(url: &str, venue: &str, file: &str) -> Config {
    Config {
        url: url.into(),
        venue: venue.into(),
        token_file: PathBuf::from(file),
        computers: BTreeMap::new(),
    }
}

fn answer(code: u16, body: &str) -> Result<Answer, String> {
    Ok(Answer {
        code,
        etag: None,
        content_type: None,
        body: body.into(),
    })
}

#[test]
fn the_config_takes_a_bare_http_host_a_short_venue_and_an_absolute_token_file() {
    let file = "/etc/mcontrol/rig-test.token";
    assert_eq!(check(&cfg("http://100.104.8.125:8890", "pp", file)), Ok(()));
    assert_eq!(check(&cfg("http://dev1:8890/", "snv", file)), Ok(()));
    // A path, a query or a user would send the token elsewhere; no TLS
    // client here.
    for url in [
        "http://100.104.8.125:8890/x",
        "http://h:1?a",
        "http://user@h:1",
        "https://h:1",
        "h:1",
        "http://",
    ] {
        assert!(check(&cfg(url, "pp", file)).is_err(), "{url}");
    }
    for venue in ["", "PP", "p p", "pp/x", &"p".repeat(17)] {
        assert!(check(&cfg("http://h:1", venue, file)).is_err(), "{venue:?}");
    }
    let e = check(&cfg("http://h:1", "pp", "rig-test.token")).unwrap_err();
    assert!(e.contains("absolute"), "{e}");
    assert_eq!(cfg("http://h:1/", "pp", file).base(), "http://h:1");
}

/// #478: the computers that update themselves, each with its part of the
/// lease; who asks says the name, so it is a plain word.
#[test]
fn the_computers_of_the_config_are_short_names() {
    let with = |computer: &str, part: &str| Config {
        computers: BTreeMap::from([(computer.to_owned(), part.to_owned())]),
        ..cfg("http://h:1", "snv", "/t")
    };
    assert_eq!(check(&with("cam2", "snv-cams")), Ok(()));
    for (computer, part) in [("", "x"), ("Cam2", "x"), ("cam2", ""), ("cam2", "a,b")] {
        let e = check(&with(computer, part)).unwrap_err();
        assert!(e.contains("[rig_test.computers]"), "{e}");
    }
    let rig = RigTest::new(Some(with("cam2", "snv-cams")));
    assert_eq!(rig.part_of("cam2"), Some("snv-cams"));
    assert_eq!(rig.part_of("cam3"), None);
    assert_eq!(RigTest::new(None).part_of("cam2"), None);
}

#[test]
fn a_start_asks_one_to_120_minutes_and_sends_the_venue_and_the_minutes() {
    assert_eq!(minutes_refusal(1), None);
    assert_eq!(minutes_refusal(120), None);
    assert_eq!(
        minutes_refusal(0).as_deref(),
        Some("not started: a rig test runs 1 to 120 minutes, not 0")
    );
    assert!(minutes_refusal(121).is_some());
    let ten = rt::Start {
        minutes: 10,
        ..rt::Start::default()
    };
    let body: serde_json::Value = serde_json::from_str(&start_body("pp", &ten)).unwrap();
    assert_eq!(body, serde_json::json!({"venue": "pp", "minutes": 10}));
}

#[test]
fn a_check_never_carries_minutes_and_an_older_rig_servers_refusal_is_known() {
    // Whatever the page sent: with minutes an older rig server would run a
    // test, load and lease and all.
    let check = rt::Start {
        kind: rt::Kind::Check,
        minutes: 10,
        ..rt::Start::default()
    };
    let body: serde_json::Value = serde_json::from_str(&start_body("pp", &check)).unwrap();
    assert_eq!(body, serde_json::json!({"venue": "pp", "kind": "check"}));
    let old = r#"{"error": "minutes must be a whole number from 1 to 30"}"#;
    let there = |a: Result<Answer, String>| not_there(rt::Kind::Check, &a.unwrap());
    assert_eq!(there(answer(400, old)), Some(NO_CHECK));
    let venue = r#"{"error": "venue must be one of: pp, snv"}"#;
    assert_eq!(there(answer(400, venue)), None);
    assert_eq!(there(answer(409, old)), None);
}

/// An entry of a report's `wrong_inputs`.
const WRONG: &str = r#"{"input": "JXS cam4 src", "was": {"camera": 7, "port": 7007, "sender": null}, "from": "cam7, port 7007, sender not read", "to": "cam4, port 7004, cam4's sender"}"#;

#[test]
fn a_camera_put_back_carries_no_minutes_and_a_rig_server_without_it_is_known() {
    let wrong: serde_json::Value = serde_json::from_str(WRONG).unwrap();
    let cameras = rt::Start {
        kind: rt::Kind::Cameras,
        minutes: 10,
        inputs: vec![serde_json::from_str(WRONG).unwrap()],
    };
    let body: serde_json::Value = serde_json::from_str(&start_body("pp", &cameras)).unwrap();
    // The entry goes back as the check said it, a null too.
    assert_eq!(
        body,
        serde_json::json!({"venue": "pp", "kind": "cameras", "inputs": [wrong]})
    );
    // One with the checks, one from before them; a venue it does not know
    // is its own refusal.
    for (old, answered) in [
        ("kind must be one of: test, check", true),
        ("minutes must be a whole number from 1 to 30", true),
        ("venue must be one of: pp, snv", false),
    ] {
        let body = serde_json::json!({ "error": old }).to_string();
        let refusal = answer(400, &body).unwrap();
        assert_eq!(not_there(rt::Kind::Cameras, &refusal).is_some(), answered);
        assert_eq!(not_there(rt::Kind::Test, &refusal), None);
    }
}

#[test]
fn the_inputs_a_run_found_wrong_are_its_own_and_not_said_is_not_none() {
    let body = r#"{"runs": [
        {"id": "a", "venue": "pp", "kind": "cameras", "verdict": "fail", "wrong_inputs": [WRONG]},
        {"id": "b", "venue": "pp", "kind": "check", "verdict": "pass", "wrong_inputs": []},
        {"id": "c", "venue": "pp", "kind": "check", "verdict": "fail"}]}"#
        .replace("WRONG", WRONG);
    let (_, runs) = of_venue(list_of(answer(200, &body)).unwrap(), "pp");
    assert_eq!(runs[0].kind, rt::Kind::Cameras);
    let wrong: Vec<_> = runs.into_iter().map(|r| r.wrong_inputs).collect();
    assert_eq!(
        wrong,
        [
            Some(vec![serde_json::from_str(WRONG).unwrap()]),
            Some(vec![]),
            None
        ]
    );
}

#[test]
fn a_run_says_its_kind_and_checks_never_push_a_test_out() {
    let mut runs: Vec<serde_json::Value> = (0..RUNS_SHOWN + 3)
        .map(|i| {
            serde_json::json!({"id": format!("c-{i}"), "venue": "pp", "kind": "check", "minutes": 0,
                "started": format!("2026-12-18T10:{i:02}:00Z"), "verdict": "pass"})
        })
        .collect();
    // Written before the checks: no kind. And a kind of a newer rig server.
    for (id, kind) in [("t-0", None), ("n-0", Some("soak"))] {
        runs.push(
            serde_json::json!({"id": id, "venue": "pp", "kind": kind, "minutes": 10,
            "started": "2026-12-17T10:00:00Z", "verdict": "pass"}),
        );
    }
    let running = serde_json::json!([{"id": "c-x", "venue": "pp", "kind": "check", "minutes": 0}]);
    let body = serde_json::json!({ "running": running, "runs": runs }).to_string();
    let (running, runs) = of_venue(list_of(answer(200, &body)).unwrap(), "pp");
    assert_eq!(running[0].kind, rt::Kind::Check);
    assert_eq!(runs.len(), RUNS_SHOWN + 2);
    assert_eq!(
        (runs[0].id.as_str(), runs[0].kind),
        ("c-12", rt::Kind::Check)
    );
    let tests: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == rt::Kind::Test)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(tests, ["t-0"]);
    let other = runs.iter().find(|r| r.id == "n-0").unwrap();
    assert_eq!(
        (other.kind, other.other_kind.as_deref()),
        (rt::Kind::Other, Some("soak"))
    );
    assert!(runs.iter().all(|r| r.id == "n-0" || r.other_kind.is_none()));
}

#[test]
fn a_starts_answer_is_its_id_or_the_refusal_in_the_rig_servers_words() {
    assert_eq!(
        reply_of(answer(202, r#"{"id": "pp-1797"}"#)),
        rt::Reply {
            ok: true,
            id: Some("pp-1797".into()),
            message: "started pp-1797".into(),
        }
    );
    let none = reply_of(answer(202, "{}"));
    assert!(none.ok && none.id.is_none());
    assert_eq!(none.message, "started; the rig server named no id");
    assert_eq!(
        reply_of(answer(409, r#"{"error": "a pp rig test runs already"}"#)),
        rt::Reply {
            ok: false,
            id: None,
            message: "refused by the rig server: HTTP 409: a pp rig test runs already".into(),
        }
    );
    assert_eq!(
        reply_of(answer(401, "")).message,
        "refused by the rig server: HTTP 401"
    );
    // Its words are cut: they go into Changes and the page.
    let long = serde_json::json!({ "error": "x".repeat(5000) }).to_string();
    let cut = reply_of(answer(400, &long)).message;
    assert_eq!(
        cut.len(),
        "refused by the rig server: HTTP 400: ".len() + 300
    );
    assert_eq!(
        reply_of(Err("Connection Failed: Connect error: refused".into())).message,
        "not started: the rig server did not answer: Connection Failed: Connect error: refused"
    );
}

#[test]
fn the_list_keeps_this_venues_runs_newest_first_with_unix_times() {
    let body = r#"{
        "running": [
            {"id": "snv-9", "venue": "snv", "minutes": 10, "started": "2026-12-18T18:00:00Z"},
            {"id": "pp-3", "venue": "pp", "minutes": 20, "started": "2026-12-18T19:30:00+01:00"}
        ],
        "runs": [
            {"id": "pp-1", "venue": "pp", "minutes": 10, "started": "2026-12-18T17:00:00Z",
             "ended": "2026-12-18T17:11:00Z", "verdict": "pass",
             "steps": [{"step": "lease", "ok": true, "lines": ["held"]}]},
            {"id": "snv-2", "venue": "snv", "minutes": 10, "started": "2026-12-18T17:30:00Z",
             "ended": null, "verdict": "error", "steps": []},
            {"id": "pp-2", "venue": "pp", "minutes": 10, "started": "2026-12-18T18:00:00Z",
             "ended": "not a time", "verdict": "fail",
             "steps": [{"step": "readiness", "ok": false, "lines": ["resolume-pp off"]}]}
        ]
    }"#;
    let list = list_of(answer(200, body)).unwrap();
    let (running, runs) = of_venue(list, "pp");
    assert_eq!(
        running,
        [rt::Running {
            id: "pp-3".into(),
            venue: "pp".into(),
            kind: rt::Kind::Test,
            other_kind: None,
            minutes: 20,
            started: Some(1_797_618_600),
        }]
    );
    let ids: Vec<&str> = runs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["pp-2", "pp-1"], "newest first, other venues out");
    assert_eq!(runs[0].ended, None, "a time that does not read");
    assert_eq!(runs[0].steps[0].lines, ["resolume-pp off"]);
    assert_eq!(
        (runs[1].started, runs[1].ended),
        (Some(1_797_613_200), Some(1_797_613_860))
    );
    assert_eq!(unix_of(None), None);
}

#[test]
fn a_running_tests_partial_report_neither_breaks_the_list_nor_shows_as_a_report() {
    // Review of PR #296: dev1's rig server lists a running test's partial
    // report with `"verdict": null` and no `ended`; the list must still read
    // (every venue's page went blank for the whole run) and the partial one
    // is the running entry, never a report.
    let body = r#"{"running": [{"id": "pp-2", "venue": "pp", "minutes": 10,
            "started": "2026-12-19T10:00:00+01:00"}],
        "runs": [
            {"id": "pp-2", "venue": "pp", "minutes": 10, "started": "2026-12-19T10:00:00+01:00",
             "ended": null, "verdict": null, "steps": [{"step": "lease", "ok": true, "lines": []}]},
            {"id": "pp-1", "venue": "pp", "minutes": 10, "started": "2026-12-19T09:00:00+01:00",
             "ended": "2026-12-19T09:11:00+01:00", "verdict": "pass", "steps": []}]}"#;
    let list = list_of(answer(200, body)).expect("a running report reads");
    let (running, runs) = of_venue(list, "pp");
    assert_eq!(
        running.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["pp-2"]
    );
    assert_eq!(
        runs.iter()
            .map(|r| (r.id.as_str(), r.verdict.as_str()))
            .collect::<Vec<_>>(),
        [("pp-1", "pass")]
    );
}

#[test]
fn the_lease_is_this_venues_holders_and_what_is_not_said_is_never_free() {
    let body = r#"{"running": [], "runs": [], "leases": {
        "snv": {"holders": [{"repo": "o/other", "overdue": true, "resources": ["strih-snv"]}]},
        "pp": {"holders": [
            {"repo": "o/restream", "run_id": "41", "job": "e2e", "reason": "a soak",
             "acquired_at": "2026-12-18T17:00:00Z", "expected_release_at": "2026-12-18T17:11:00Z",
             "declared_hold_s": 660, "overdue": true, "stale": true,
             "resources": ["strih-pp", "stream-pp"]},
            {"repo": null, "run_id": null, "job": null, "reason": null, "acquired_at": null,
             "expected_release_at": null, "declared_hold_s": null, "overdue": false,
             "stale": false, "resources": ["resolume-pp"]}]},
        "free": {"holders": []}, "later": {}}}"#;
    let mut list = list_of(answer(200, body)).unwrap();
    assert_eq!(
        lease_of(&mut list, "pp").unwrap(),
        [
            rt::Holder {
                repo: Some("o/restream".into()),
                run_id: Some("41".into()),
                job: Some("e2e".into()),
                reason: Some("a soak".into()),
                since: Some(1_797_613_200),
                until: Some(1_797_613_860),
                declared_hold_s: Some(660),
                overdue: true,
                stale: true,
                resources: vec!["strih-pp".into(), "stream-pp".into()],
            },
            rt::Holder {
                resources: vec!["resolume-pp".into()],
                ..rt::Holder::default()
            },
        ]
    );
    assert_eq!(lease_of(&mut list, "free").unwrap(), []);
    for not_said in ["later", "nowhere"] {
        assert_eq!(lease_of(&mut list, not_said).unwrap_err(), NO_LEASE);
    }
    // One that says no plan (before #445) has none.
    assert_eq!(next_of(&mut list, "free"), []);
    // The rig server installed before it said the leases, and one that could
    // not read them.
    let mut old = list_of(answer(200, r#"{"running": [], "runs": []}"#)).unwrap();
    assert_eq!(lease_of(&mut old, "pp").unwrap_err(), NO_LEASE);
    let said = r#"{"running": [], "runs": [], "leases_error": "could not read the lease"}"#;
    let mut unread = list_of(answer(200, said)).unwrap();
    assert_eq!(
        lease_of(&mut unread, "pp").unwrap_err(),
        "could not read the lease"
    );
}

#[test]
fn who_comes_next_is_this_venues_and_a_time_that_does_not_read_is_said_as_none() {
    let body = r#"{"leases": {
        "snv": {"holders": [], "next": [{"repo": "o/other", "resources": ["strih-snv"]}]},
        "pp": {"holders": [], "next": [
            {"repo": "o/restream", "reason": "its release", "from": "2026-12-18T17:00:00Z",
             "until": "2026-12-18T17:11:00Z", "resources": ["strih-pp", "stream-pp"]},
            {"repo": null, "reason": null, "from": "later", "until": null, "resources": []}]}}}"#;
    let mut list = list_of(answer(200, body)).unwrap();
    assert_eq!(
        next_of(&mut list, "pp"),
        [
            rt::Planned {
                repo: Some("o/restream".into()),
                reason: Some("its release".into()),
                from: Some(1_797_613_200),
                until: Some(1_797_613_860),
                resources: vec!["strih-pp".into(), "stream-pp".into()],
            },
            rt::Planned::default(),
        ]
    );
    assert_eq!(next_of(&mut list, "nowhere"), []);
    assert_eq!(lease_of(&mut list, "pp").unwrap(), [], "the holders stay");
}

#[test]
fn the_list_keeps_at_most_ten_reports_and_says_why_it_did_not_read() {
    let runs: Vec<serde_json::Value> = (0..14)
        .map(|i| {
            serde_json::json!({"id": format!("pp-{i}"), "venue": "pp",
                "started": format!("2026-12-18T10:{i:02}:00Z"), "verdict": "pass"})
        })
        .collect();
    let body = serde_json::json!({ "running": [], "runs": runs }).to_string();
    let (_, kept) = of_venue(list_of(answer(200, &body)).unwrap(), "pp");
    assert_eq!(kept.len(), RUNS_SHOWN);
    assert_eq!(kept[0].id, "pp-13");
    assert_eq!(
        list_of(answer(500, r#"{"error": "runs dir unreadable"}"#)).unwrap_err(),
        "the rig server answered HTTP 500: runs dir unreadable"
    );
    assert!(
        list_of(answer(200, "<html>"))
            .unwrap_err()
            .starts_with("the rig server's list did not read: ")
    );
    assert_eq!(
        list_of(Err("timed out".into())).unwrap_err(),
        "the rig server did not answer: timed out"
    );
}

#[test]
fn an_unread_list_is_logged_once_per_change_of_its_error() {
    let r = RigTest::default();
    let (a, b) = ("timed out".to_owned(), "HTTP 500".to_owned());
    assert!(!r.note_read("pp", None), "nothing to say before any error");
    assert!(r.note_read("pp", Some(&a)));
    assert!(
        !r.note_read("pp", Some(&a)),
        "the same error again: no line"
    );
    assert!(r.note_read("pp", Some(&b)));
    assert!(r.note_read("pp", None), "read again: one line");
    assert!(!r.note_read("pp", None));
}
