use super::*;
use std::io::{BufRead, BufReader, Write as _};
use std::sync::Mutex as StdMutex;

/// The contract's test double, shared with the integration tests.
#[path = "../../tests/it/common/service.rs"]
pub(crate) mod fake;
use fake::{STATUS, reply, serve};

fn log() -> (tempfile::TempDir, crate::change::Changes) {
    let dir = tempfile::tempdir().unwrap();
    let changes = crate::change::Changes::new(dir.path().join("changes.jsonl"));
    (dir, changes)
}

#[test]
fn an_address_is_host_and_port_with_port_80_when_it_names_none() {
    assert_eq!(address(" cam2 ").unwrap(), "cam2:80");
    assert_eq!(address("cam2:8790").unwrap(), "cam2:8790");
    for bad in [
        "",
        "http://cam2",
        "cam2/api",
        "cam 2",
        ":8790",
        "cam2:0",
        "cam2:x",
        "a:b:1",
        // Nothing that makes the URL another request (#260).
        "10.0.0.5?x:80",
        "10.0.0.5#x",
        "user@10.0.0.5:80",
        "cam2%2f:80",
    ] {
        assert!(address(bad).is_err(), "{bad:?} taken");
    }
    assert_eq!(
        address("mediabox-besiedka_snv.lan").unwrap(),
        "mediabox-besiedka_snv.lan:80"
    );
    assert_eq!(host_of("cam2:8790"), "cam2");
    let e = |a: &str| Entry {
        address: a.into(),
        token_file: None,
    };
    assert_eq!(check(&[e("a:1"), e("b")]).unwrap(), vec!["a:1", "b:80"]);
    assert!(check(&[e("a:80"), e("A")]).unwrap_err().contains("twice"));
    // A token file (#260) is an absolute path, kept by the entry's id.
    let with = |a: &str, f: &str| Entry {
        address: a.into(),
        token_file: Some(f.into()),
    };
    assert!(
        check(&[with("a:1", "rig.token")])
            .unwrap_err()
            .contains("token_file")
    );
    let entries = [with("a", "/etc/mcontrol/rig.token"), e("b:2")];
    assert!(check(&entries).is_ok());
    assert_eq!(
        token_files(&entries),
        [(
            "a:80".to_owned(),
            std::path::PathBuf::from("/etc/mcontrol/rig.token")
        )]
    );
}

#[test]
fn a_status_reads_the_contracts_fields_and_keeps_the_rest() {
    let s = parse("cam:8790", STATUS).unwrap();
    assert_eq!(
        (s.app.as_deref(), s.version.as_deref(), s.run_id.as_deref()),
        (Some("vdisplay"), Some("0.1.33"), Some("r1"))
    );
    assert_eq!(
        (s.health.as_deref(), s.problems.clone()),
        (Some("warn"), vec!["NDI source not found".to_owned()])
    );
    assert_eq!(s.host, "cam");
    assert_eq!(s.status["fps"], 0);
    assert_eq!(s.state().0, "warn");
    assert!(parse("cam:8790", "<html>").is_err());
    assert!(parse("cam:8790", "[1]").is_err());
    // A bare answer is an answer, with no health of its own.
    assert_eq!(parse("cam:8790", "{}").unwrap().state().0, "unknown");
    // An older service says nothing of contract v2 (§7).
    let old = parse("cam:8790", STATUS).unwrap();
    assert_eq!(
        (old.contract, old.machine, old.state, old.switchable),
        (None, None, None, None)
    );
}

#[test]
fn a_machine_no_join_could_carry_is_said_in_the_log_once_while_it_holds() {
    let id = "a:1".to_owned();
    let services = Services::new(std::slice::from_ref(&id));
    let odd = parse(
        &id,
        &serde_json::json!({"health": "ok", "machine": {"name": "x".repeat(41)}}).to_string(),
    )
    .unwrap();
    let fine = parse(&id, r#"{"health": "ok", "machine": {"name": "cam7"}}"#).unwrap();
    assert!(odd.machine.is_none());
    // Said the first time, not again while it holds, again after a read
    // that has its machine.
    assert!(services.says_odd_machine(&id, true));
    assert!(!services.says_odd_machine(&id, true));
    services.keep(&id, Instant::now(), fine);
    assert!(services.says_odd_machine(&id, true));
    services.keep(&id, Instant::now(), odd);
    assert!(!services.says_odd_machine(&id, true));
}

#[test]
fn a_v2_status_reads_its_machine_its_state_and_whether_it_takes_a_switch() {
    // A mediabox service under contract v2 (`docs/rig-service-contract.md`
    // §2-§3): its machine from `/etc/mediabox/machine.json`, switched off.
    let s = parse(
        "10.77.9.67:8794",
        r#"{"app": "capture", "version": "1.8.21", "run_id": "c7", "health": "ok",
            "problems": [], "contract": 2,
            "machine": {"name": "cam7", "addresses": ["10.77.9.67", "10.77.7.67",
                "127.0.0.1", "169.254.3.4", "fe80::1", "not an address", 7]},
            "state": "off", "switchable": true, "fps": 0}"#,
    )
    .unwrap();
    assert_eq!(s.contract, Some(2));
    // Loopback, link-local and anything not IPv4 left out.
    assert_eq!(
        s.machine,
        Some(svc::ServiceMachine {
            name: "cam7".into(),
            addresses: vec!["10.77.9.67".into(), "10.77.7.67".into()],
        })
    );
    assert_eq!(
        (s.state.as_deref(), s.switchable),
        (Some("off"), Some(true))
    );
    assert!(s.off() && s.switchable());
    // A field of the wrong shape reads as missing: no machine without a
    // name, a state that is no word of the contract, a switchable that is
    // no boolean.
    let odd = parse(
        "a:1",
        r#"{"health": "ok", "machine": {"name": " ", "addresses": ["10.0.0.1"]},
            "state": "standby", "switchable": "no", "contract": "2"}"#,
    )
    .unwrap();
    assert_eq!(
        (odd.machine, odd.state, odd.switchable, odd.contract),
        (None, None, None, None)
    );
    // A name no join could carry (too long, a control character) is none.
    for name in ["x".repeat(41), "cam\u{7}".to_owned()] {
        let body = serde_json::json!({"health": "ok", "machine": {"name": name, "addresses": []}});
        assert_eq!(
            parse("a:1", &body.to_string()).unwrap().machine,
            None,
            "{name:?}"
        );
    }
    let says_no = parse(
        "a:1",
        r#"{"health": "ok", "state": "on", "switchable": false}"#,
    )
    .unwrap();
    assert!(!says_no.switchable());
}

#[test]
fn a_read_started_before_the_one_in_the_slot_is_dropped_whoever_read_it() {
    // #246: the reader and a tally set's read-back both read a service;
    // whichever lands, a read that started before the one taken is older
    // news.
    let id = "tally:9240".to_owned();
    let read = |app: &str| parse(&id, &format!(r#"{{"app": "{app}", "health": "ok"}}"#)).unwrap();
    let t0 = Instant::now();
    let t1 = t0 + Duration::from_millis(10);
    let t2 = t1 + Duration::from_millis(10);

    // The set's read (t1) lands first, the reader's older one (t0) after.
    let s = Services::new(std::slice::from_ref(&id));
    let app = || s.snapshot(Instant::now())[0].app.clone();
    s.keep(&id, t1, read("set's"));
    assert!(!s.take_in(&id, t0, Ok(read("reader's older"))));
    assert!(
        !s.take_in(&id, t0, Err("refused".into())),
        "its failure too"
    );
    assert_eq!(app().as_deref(), Some("set's"));
    assert_eq!(s.snapshot(Instant::now())[0].error, None);
    // A newer read from either is taken.
    assert!(s.take_in(&id, t2, Ok(read("reader's newer"))));
    assert_eq!(app().as_deref(), Some("reader's newer"));

    // The reader's read (t1) lands first, the set's older one (t0) after.
    let s = Services::new(std::slice::from_ref(&id));
    let app = || s.snapshot(Instant::now())[0].app.clone();
    assert!(s.take_in(&id, t1, Ok(read("reader's"))));
    s.keep(&id, t0, read("set's older"));
    assert_eq!(app().as_deref(), Some("reader's"));
    s.keep(&id, t2, read("set's newer"));
    assert_eq!(app().as_deref(), Some("set's newer"));

    // Reads in their order are all taken.
    let s = Services::new(std::slice::from_ref(&id));
    for (t, a) in [(t0, "a"), (t1, "b"), (t2, "c")] {
        assert!(s.take_in(&id, t, Ok(read(a))), "{a}");
    }
    assert_eq!(s.snapshot(Instant::now())[0].app.as_deref(), Some("c"));
}

#[test]
fn how_long_a_service_is_in_trouble_goes_on_through_a_change_of_cause() {
    let id = "cam2:80";
    let services = Services::new(&[id.to_owned()]);
    let start = Instant::now();
    let read = |body: Result<&str, &str>, s: u64| {
        let read = body.map_err(str::to_owned).and_then(|b| parse(id, b));
        services.take_in(id, start + Duration::from_secs(s), read);
        let slots = services.slots.read().unwrap();
        slots[0].service.unwell_ms
    };
    let said = || services.snapshot(start)[0].unwell_ms;
    let (ok, warn, bad, off) = (
        r#"{"health": "ok"}"#,
        r#"{"health": "warn", "problems": ["warm"]}"#,
        r#"{"health": "bad", "problems": ["no picture"]}"#,
        r#"{"health": "bad", "state": "off"}"#,
    );
    // Not asked yet, then well.
    assert_eq!(said(), None);
    assert_eq!(read(Ok(ok), 0), None);
    assert_eq!(read(Ok(warn), 2), Some(0));
    assert_eq!(read(Ok(bad), 14), Some(12_000));
    // The answer says it in steps: the page compares two answers.
    assert_eq!(said(), Some(10_000));
    // Silent from here on, asked every `DOWN_EVERY` as one found is.
    for s in [16, 18, 20, 35, 50, 65] {
        assert_eq!(read(Err("timed out"), s), Some((s - 2) * 1000));
    }
    assert_eq!(said(), Some(api::HELD_MS));
    assert_eq!(read(Ok(bad), 200), Some(0), "the reader stood still");
    assert_eq!(read(Ok(off), 202), None, "switched off on purpose");
    assert_eq!(read(Ok(bad), 204), Some(0));
    assert_eq!(read(Ok(ok), 206), None);
}

#[test]
fn one_unanswered_ask_does_not_make_an_answering_service_silent() {
    let now = Instant::now();
    let mut slot = parse("cam:8790", STATUS).unwrap();
    let (mut at, mut misses) = (Some(now), 0);
    for _ in 1..MISSES {
        take(
            &mut slot,
            &mut at,
            &mut misses,
            Err("timed out".into()),
            now,
        );
        assert_eq!(slot.error, None);
    }
    take(
        &mut slot,
        &mut at,
        &mut misses,
        Err("timed out".into()),
        now,
    );
    assert_eq!(slot.state(), ("bad", "no answer: timed out".to_owned()));
    assert_eq!(
        slot.app.as_deref(),
        Some("vdisplay"),
        "its last answer stays under the error"
    );
    take(
        &mut slot,
        &mut at,
        &mut misses,
        parse("cam:8790", STATUS),
        now,
    );
    assert_eq!((slot.error.clone(), misses), (None, 0));
}

#[test]
fn the_reader_asks_each_service_and_a_silent_one_says_why() {
    let (addr, _) = serve();
    let s = Services::new(&[addr.clone(), "127.0.0.1:1".to_owned()]);
    let first = s.snapshot(Instant::now());
    assert_eq!(first[0].state().0, "unknown", "not asked yet");
    s.read_all();
    let now = s.snapshot(Instant::now());
    assert_eq!(
        (now[0].id.as_str(), now[0].state().0, now[0].age_s),
        (addr.as_str(), "warn", Some(0))
    );
    assert_eq!(now[1].state().0, "bad", "never answered: said at once");
}

#[test]
fn the_form_reads_config_etag_schema_and_picker_lists() {
    let (addr, _) = serve();
    let s = Services::new(std::slice::from_ref(&addr));
    let f = s.form(&addr);
    assert!(f.ok, "{}", f.message);
    assert_eq!(
        (f.config["fps"].as_u64(), f.etag.as_deref()),
        (Some(50), Some("\"rev1\""))
    );
    assert_eq!(f.schema["properties"]["fps"]["type"], "integer");
    assert_eq!(f.sources["ndi"][0]["name"], "CAM 1");
    assert_eq!(f.sources_errors, vec!["no ALSA".to_owned()]);
    let none = s.form("other:1");
    assert!(!none.ok && none.message.contains("not a configured service"));
    let gone = Services::new(&["127.0.0.1:1".to_owned()]).form("127.0.0.1:1");
    assert!(
        !gone.ok && gone.message.contains("config not read"),
        "{}",
        gone.message
    );
}

#[test]
fn a_save_sends_if_match_reads_back_and_logs_before_asked_after() {
    saves(None);
}

#[test]
fn a_save_goes_over_the_lan_as_every_other_request() {
    // #456: with its ETag both ways, and as JSON.
    saves(Some("lo"));
}

#[test]
fn a_page_is_asked_for_over_the_lan_as_every_other_request() {
    // #461: dsg's was asked for on the Dante interface every 24 s.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for (c, kind) in l.incoming().zip(["Text/HTML; charset=utf-8", "text/plain"]) {
            let mut c = c.unwrap();
            let _ = std::io::Read::read(&mut c, &mut [0; 1024]);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n");
            let _ = c.write_all(format!("{head}Content-Length: 2\r\n\r\nok").as_bytes());
        }
    });
    let url = format!("http://{at}/");
    let over = |iface: &'static str| {
        let mut s = Services::default();
        s.way = Box::new(move |to| (to == at).then(|| iface.to_owned()));
        s.page(&url, WAIT)
    };
    let nowhere = over("no-such-lan").unwrap_err();
    assert!(nowhere.contains("(os error 19)"), "{nowhere}");
    assert_eq!(over("lo"), Ok(true));
    assert_eq!(over("lo"), Ok(false), "no HTML");
}

fn saves(over: Option<&'static str>) {
    let (addr, fake) = serve();
    let mut s = Services::new(std::slice::from_ref(&addr));
    let ways = Arc::new(StdMutex::new(0));
    let asked = Arc::clone(&ways);
    s.way = Box::new(move |_| {
        *asked.lock().unwrap() += 1;
        over.map(str::to_owned)
    });
    s.read_all();
    let (_dir, changes) = log();
    let f = s.form(&addr);
    let mut config = f.config.clone();
    config["fps"] = 25.into();
    let out = s.save(
        &addr,
        &svc::ServiceSave {
            config,
            etag: f.etag.clone().unwrap(),
        },
        "op@site",
        &changes,
    );
    assert!(out.ok, "{}", out.message);
    assert_eq!(out.config["fps"], 25);
    assert_eq!(out.etag.as_deref(), Some("\"rev2\""));
    assert_eq!(out.changed.len(), 1);
    assert_eq!(fake.lock().unwrap().config["fps"], 25);
    let sent = fake.lock().unwrap().asked.len();
    assert_eq!(*ways.lock().unwrap(), sent, "each request on its way");
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (
            e.kind.as_str(),
            e.what.as_str(),
            e.user.as_str(),
            e.rx_device.as_str(),
            e.rx_label.as_str()
        ),
        ("service", "config", "op@site", addr.as_str(), "vdisplay")
    );
    assert_eq!(
        (
            e.name_before.as_deref(),
            e.name_asked.as_deref(),
            e.name_after.as_deref(),
            e.ok
        ),
        (Some("fps: 50"), Some("fps: 25"), Some("fps: 25"), true)
    );
}

#[test]
fn a_stale_or_refused_save_is_the_services_own_words_and_is_logged() {
    let (addr, fake) = serve();
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let f = s.form(&addr);
    // Someone else saved meanwhile: the ETag read is stale.
    fake.lock().unwrap().rev = 7;
    let mut config = f.config.clone();
    config["fps"] = 30.into();
    let out = s.save(
        &addr,
        &svc::ServiceSave {
            config: config.clone(),
            etag: f.etag.clone().unwrap(),
        },
        "op",
        &changes,
    );
    assert!(!out.ok);
    assert_eq!(
        out.message,
        "refused by the service: HTTP 412: config changed since it was read"
    );
    assert_eq!(
        out.etag.as_deref(),
        Some("\"rev7\""),
        "what is there now comes back"
    );
    assert_eq!(fake.lock().unwrap().config["fps"], 50, "nothing changed");
    // A field refused: the 400's error names it.
    config["fps"] = 99.into();
    let out = s.save(
        &addr,
        &svc::ServiceSave {
            config,
            etag: "\"rev7\"".into(),
        },
        "op",
        &changes,
    );
    assert_eq!(
        out.message,
        "refused by the service: HTTP 400: fps must be at most 60"
    );
    let log = changes.list().unwrap();
    assert_eq!(log.len(), 2);
    assert!(
        log.iter()
            .all(|e| e.kind == "service" && !e.ok && e.name_after.is_none())
    );
    assert_eq!(log[0].name_asked.as_deref(), Some("fps: 99"));
    // No ETag at all: nothing is sent.
    let out = s.save(
        &addr,
        &svc::ServiceSave {
            config: Value::Null,
            etag: String::new(),
        },
        "op",
        &changes,
    );
    assert!(!out.ok && out.message.contains("no ETag"));
}

#[test]
fn a_save_the_service_took_but_reads_back_otherwise_is_logged_with_what_it_holds() {
    let (addr, _) = serve();
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let f = s.form(&addr);
    let mut config = f.config.clone();
    config["fps"] = 59.into();
    let out = s.save(
        &addr,
        &svc::ServiceSave {
            config,
            etag: f.etag.clone().unwrap(),
        },
        "op",
        &changes,
    );
    assert!(!out.ok && out.sent, "{}", out.message);
    assert_eq!(
        out.message,
        "saved; read back differs from what was asked at fps"
    );
    assert_eq!(
        (out.config["fps"].as_u64(), out.etag.as_deref()),
        (Some(60), Some("\"rev2\""))
    );
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (e.name_asked.as_deref(), e.name_after.as_deref(), e.ok),
        (Some("fps: 59"), Some("fps: 60"), false)
    );
}

#[test]
fn every_request_to_a_service_names_mcontrol_and_its_version() {
    let (addr, fake) = serve();
    let s = Services::new(std::slice::from_ref(&addr));
    s.read_all();
    let form = s.form(&addr);
    let (_dir, changes) = log();
    let mut config = form.config.clone();
    config["fps"] = 30.into();
    let req = svc::ServiceSave {
        config,
        etag: form.etag.clone().unwrap_or_default(),
    };
    let saved = s.save(&addr, &req, "e2e", &changes);
    assert!(saved.ok, "{}", saved.message);
    let want = format!("mcontrol/{}", env!("CARGO_PKG_VERSION"));
    let asked = fake.lock().unwrap().asked.clone();
    let paths: Vec<String> = asked.iter().map(|(m, p, _)| format!("{m} {p}")).collect();
    for p in [
        "GET /api/status",
        "GET /api/config",
        "GET /api/schema",
        "GET /api/sources",
        "PUT /api/config",
    ] {
        assert!(paths.iter().any(|x| x == p), "{p} not asked: {paths:?}");
    }
    for (m, p, agent) in asked {
        assert_eq!(agent, want, "{m} {p}");
    }
}

/// A service that answers each path with a fixed status and text body
/// (an external network service: a test double is allowed).
fn serve_fixed(answers: &'static [(&'static str, u16, &'static str)]) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim_end().is_empty() {
                    break;
                }
            }
            match answers.iter().find(|(p, _, _)| *p == path) {
                Some((_, code, body)) => reply(&mut c, *code, None, body),
                None => reply(&mut c, 404, None, r#"{"error": "no such path"}"#),
            }
        }
    });
    addr
}

/// strih-tally's lamps' WebSocket port (#202, SNV 9.12.2026): `/api/config`
/// and `/api/schema` answer 426 with a text body.
const WS: &str = "Failed to open a WebSocket connection: missing Connection header.\n\nYou cannot access a WebSocket server directly with a browser. You need a WebSocket client.\n";

#[test]
fn a_service_that_serves_no_settings_is_said_so_and_is_no_error() {
    static TALLY: &[(&str, u16, &str)] = &[
        ("/api/status", 200, STATUS),
        ("/api/config", 426, WS),
        ("/api/schema", 426, WS),
    ];
    let addr = serve_fixed(TALLY);
    let s = Services::new(std::slice::from_ref(&addr));
    let f = s.form(&addr);
    assert!(!f.ok && f.none, "{f:?}");
    assert!(
        f.message.contains("HTTP 426") && f.message.contains("WebSocket"),
        "{}",
        f.message
    );
    // Said in the log once while it holds: a panel opened again says
    // nothing new; settings found (or an error) forget it.
    assert!(!s.says_no_settings(&addr, true));
    assert!(!s.form(&addr).ok);
    assert!(!s.says_no_settings(&addr, true));
    assert!(!s.says_no_settings(&addr, false));
    assert!(s.says_no_settings(&addr, true));
    // A 404 or a 2xx that is no JSON is no settings too.
    static OTHERS: &[(&str, u16, &str)] = &[
        ("/api/status", 200, STATUS),
        ("/api/config", 200, "<html>a web page</html>"),
    ];
    let addr = serve_fixed(OTHERS);
    let f = Services::new(std::slice::from_ref(&addr)).form(&addr);
    assert!(f.none, "{f:?}");
    // Only one of them missing: a broken service, its error stays.
    static HALF: &[(&str, u16, &str)] = &[
        ("/api/status", 200, STATUS),
        ("/api/config", 200, r#"{"fps": 50}"#),
        ("/api/schema", 426, WS),
    ];
    let addr = serve_fixed(HALF);
    let f = Services::new(std::slice::from_ref(&addr)).form(&addr);
    assert!(
        !f.ok && !f.none && f.message.contains("schema not read"),
        "{f:?}"
    );
    // A service that does not answer, or answers 5xx: trouble, not "none".
    static DOWN: &[(&str, u16, &str)] =
        &[("/api/config", 503, "busy"), ("/api/schema", 503, "busy")];
    let addr = serve_fixed(DOWN);
    let f = Services::new(std::slice::from_ref(&addr)).form(&addr);
    assert!(!f.none && f.message.contains("config not read"), "{f:?}");
    let gone = Services::new(&["127.0.0.1:1".to_owned()]).form("127.0.0.1:1");
    assert!(!gone.none, "{gone:?}");
}

#[test]
fn an_answer_is_no_settings_for_a_4xx_or_a_2xx_that_is_no_json() {
    let a = |code: u16, body: &str| {
        Ok(Answer {
            code,
            etag: None,
            content_type: None,
            body: body.to_owned(),
        })
    };
    assert_eq!(
        absent(&a(426, "Failed to open a WebSocket connection")),
        Some("HTTP 426: Failed to open a WebSocket connection".to_owned())
    );
    assert_eq!(
        absent(&a(404, r#"{"error": "no such path"}"#)),
        Some("HTTP 404: no such path".to_owned())
    );
    assert_eq!(
        absent(&a(200, "<html>")),
        Some("HTTP 200: no JSON".to_owned())
    );
    assert_eq!(absent(&a(200, r#"{"fps": 50}"#)), None);
    assert_eq!(absent(&a(503, "busy")), None);
    // Settings there but not served now: an error, never "none".
    for code in [401, 403, 408, 429] {
        assert_eq!(absent(&a(code, "later")), None, "{code}");
    }
    assert_eq!(absent(&Err("connection refused".to_owned())), None);
}

/// How many asks are open at once: now, and the most; and how many came.
#[derive(Default)]
struct Open {
    now: std::sync::atomic::AtomicUsize,
    most: std::sync::atomic::AtomicUsize,
    came: std::sync::atomic::AtomicUsize,
}

impl Open {
    fn ask(&self) {
        self.came.fetch_add(1, Ordering::SeqCst);
        let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
    }

    fn done(&self) {
        self.now.fetch_sub(1, Ordering::SeqCst);
    }

    fn most(&self) -> usize {
        self.most.load(Ordering::SeqCst)
    }
}

/// A service that takes each ask and never answers it, as a PC switched
/// off holds an ask until its wait is over; only its `GET /api/status`
/// answers `status` when one is given. Its own asks open at once are
/// counted in its `Open`, everybody's in `all`.
fn holds(all: &Arc<Open>, status: Option<&'static str>) -> (String, Arc<Open>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let own = Arc::new(Open::default());
    let (all, mine) = (Arc::clone(all), Arc::clone(&own));
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let (all, mine) = (Arc::clone(&all), Arc::clone(&mine));
            std::thread::spawn(move || {
                all.ask();
                mine.ask();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                let _ = r.read_line(&mut line);
                let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim_end().is_empty() {
                        break;
                    }
                }
                match status {
                    Some(body) if path == "/api/status" => reply(&mut c, 200, None, body),
                    // Held until the asker gives up and closes.
                    _ => while r.read_line(&mut String::new()).unwrap_or(0) > 0 {},
                }
                mine.done();
                all.done();
            });
        }
    });
    (addr, own)
}

#[test]
fn a_round_takes_one_wait_however_many_do_not_answer() {
    // A switched-off PC's 15 services, a service that answers, and a
    // machine service of the config whose venue list holds its ask.
    let all = Arc::new(Open::default());
    let silent: Vec<(String, Arc<Open>)> = (0..15).map(|_| holds(&all, None)).collect();
    let machine = r#"{"app": "machine", "health": "ok", "contract": 2,
        "machine": {"name": "cam7", "addresses": []}}"#;
    let (lister, _) = holds(&all, Some(machine));
    let (addr, _) = serve();
    let mut ids = vec![addr.clone(), lister.clone()];
    ids.extend(silent.iter().map(|(id, _)| id.clone()));
    let s = Services::new(&ids);
    for round in 0..2 {
        let started = Instant::now();
        s.read_all();
        let took = started.elapsed();
        assert!(took < WAIT + WAIT / 2, "round {round}: {took:?}");
    }
    // In the config's order, each read.
    let now = s.snapshot(Instant::now());
    assert_eq!(now.iter().map(|x| x.id.clone()).collect::<Vec<_>>(), ids);
    assert_eq!(now[0].state().0, "warn");
    assert_eq!(now[1].app.as_deref(), Some("machine"));
    // Never two asks at once at one address.
    for (id, open) in &silent {
        assert_eq!(open.most(), 1, "{id}");
    }
}

#[test]
fn the_asks_run_at_most_asks_at_once_each_once_in_their_order() {
    // Asks that each wait 4 HURRY: the askers double up to ASKS_AT_ONCE.
    let ids: Vec<String> = (0..40).map(|k| format!("10.0.0.{k}:80")).collect();
    let open = Open::default();
    let asked = StdMutex::new(Vec::new());
    let out = at_once(&ids, |id| {
        open.ask();
        asked.lock().unwrap().push(id.to_owned());
        std::thread::sleep(4 * HURRY);
        open.done();
        id.len()
    });
    assert_eq!(open.most(), ASKS_AT_ONCE);
    let order: Vec<&str> = out.iter().map(|(id, _)| *id).collect();
    assert_eq!(order, ids.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(out.iter().all(|(id, n)| id.len() == *n));
    let mut asked = asked.into_inner().unwrap();
    asked.sort();
    let mut all = ids.clone();
    all.sort();
    assert_eq!(asked, all);
    // One alone is asked on the caller's own thread; none, nothing.
    let me = std::thread::current().id();
    assert_eq!(at_once(&ids[..1], |_| std::thread::current().id())[0].1, me);
    assert!(at_once(&[], |_| ()).is_empty());
    // Asks that each wait long: all asked within a few HURRY.
    let started = Instant::now();
    at_once(&ids[..ASKS_AT_ONCE], |_| std::thread::sleep(10 * HURRY));
    assert!(started.elapsed() < 18 * HURRY, "{:?}", started.elapsed());
    // Asks that answer at once: one asker, as one after another.
    let threads = StdMutex::new(std::collections::HashSet::new());
    let started = Instant::now();
    at_once(&ids, |_| {
        threads.lock().unwrap().insert(std::thread::current().id())
    });
    assert!(started.elapsed() < HURRY, "{:?}", started.elapsed());
    assert_eq!(threads.into_inner().unwrap().len(), 1);
}

#[test]
fn a_silent_machine_service_is_not_asked_for_the_venue_as_well() {
    // A machine service of the config that answered once, then holds every
    // ask: its status waits WAIT, its venue list is not asked after it.
    let all = Arc::new(Open::default());
    let (machine, open) = holds(&all, None);
    let s = Services::new(std::slice::from_ref(&machine));
    let said = r#"{"app": "machine", "health": "ok", "contract": 2}"#;
    s.keep(&machine, Instant::now(), parse(&machine, said).unwrap());
    let started = Instant::now();
    s.read_all();
    assert!(
        started.elapsed() < WAIT + WAIT / 2,
        "{:?}",
        started.elapsed()
    );
    assert_eq!(open.came.load(Ordering::SeqCst), 1);
}

#[test]
fn a_service_that_answers_no_connection_holds_its_ask_for_seconds_only() {
    // 25.12.2026: a box whose packets were dropped was said silent after
    // 118 s, each ask stood 30 s (the HTTP client's own wait).
    let (at, _held) = crate::noanswer::black_hole();
    let s = Services::new(&[]);
    let t = Instant::now();
    let said = send(&s.agent, "GET", &format!("http://{at}/"), WAIT, &[], None).unwrap_err();
    let took = t.elapsed();
    assert!(took >= Duration::from_millis(3500), "{took:?}: {said}");
    assert!(took < Duration::from_secs(6), "{took:?}: {said}");
}
