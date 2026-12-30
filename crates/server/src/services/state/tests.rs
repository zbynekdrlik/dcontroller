//! A switch on or off (#260 step 3) against a stand-in of a contract v2
//! service: `GET /api/status`, `PUT /api/state` with a bearer token
//! (refused 401 without it), a 409 while told another change runs.

use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Mutex as StdMutex;

/// Low-entropy test value; a token-shaped literal would read as a secret.
fn token() -> String {
    "rig-".repeat(6)
}

#[derive(Default)]
struct Fake {
    state: String,
    switchable: Option<bool>,
    /// The next `PUT` answers 409 with these words.
    busy: Option<String>,
    /// After its next refusal its status answers 500 (it is read again).
    fail_after: bool,
    broken: bool,
    /// The next `PUT` gets no answer: its connection is closed, with the
    /// state changed (`true`) or not.
    lost: Option<bool>,
    /// The next `PUT` is answered after so long, its state changed then; the
    /// status answers meanwhile.
    slow: Option<Duration>,
    /// Each `PUT /api/state`: its Authorization header and body.
    puts: Vec<(String, String)>,
}

fn status(f: &Fake) -> String {
    let mut v = serde_json::json!({"app": "capture", "version": "1.8.21", "health": "ok",
        "contract": 2, "machine": {"name": "cam7", "addresses": ["127.0.0.1"]},
        "state": f.state});
    if let Some(s) = f.switchable {
        v["switchable"] = s.into();
    }
    v.to_string()
}

fn serve(state: &str) -> (String, Arc<StdMutex<Fake>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let fake = Arc::new(StdMutex::new(Fake {
        state: state.to_owned(),
        ..Fake::default()
    }));
    let shared = Arc::clone(&fake);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let mut it = line.split_whitespace();
            let (method, path) = (
                it.next().unwrap_or("").to_owned(),
                it.next().unwrap_or("").to_owned(),
            );
            let (mut len, mut auth) = (0usize, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap(),
                    "authorization" => auth = v.trim().to_owned(),
                    _ => {}
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            let mut f = shared.lock().unwrap();
            let (code, text) = match (method.as_str(), path.as_str()) {
                ("GET", "/api/status") if f.broken => (500, r#"{"error":"down"}"#.to_owned()),
                ("GET", "/api/status") => (200, status(&f)),
                ("PUT", "/api/state") => {
                    f.puts.push((auth.clone(), body.clone()));
                    let asked: Value = serde_json::from_str(&body).unwrap();
                    if let Some(changed) = f.lost.take() {
                        if changed {
                            f.state = asked["state"].as_str().unwrap().to_owned();
                        }
                        f.broken = f.fail_after;
                        continue;
                    }
                    if let Some(late) = f.slow.take() {
                        let (shared, state) = (Arc::clone(&shared), asked["state"].clone());
                        std::thread::spawn(move || {
                            std::thread::sleep(late);
                            let mut f = shared.lock().unwrap();
                            f.state = state.as_str().unwrap().to_owned();
                            let text = status(&f);
                            let _ = write!(
                                c,
                                "HTTP/1.1 202 X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                                text.len()
                            );
                        });
                        continue;
                    }
                    if auth != format!("Bearer {}", token()) {
                        (401, r#"{"error":"no valid token"}"#.to_owned())
                    } else if let Some(why) = f.busy.take() {
                        f.broken = f.fail_after;
                        (409, serde_json::json!({ "error": why }).to_string())
                    } else {
                        f.state = asked["state"].as_str().unwrap().to_owned();
                        (202, status(&f))
                    }
                }
                _ => (404, r#"{"error":"not found"}"#.to_owned()),
            };
            drop(f);
            let head = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                text.len()
            );
            let _ = c.write_all(head.as_bytes());
            let _ = c.write_all(text.as_bytes());
        }
    });
    (addr, fake)
}

/// A token file in `dir` with `mode`.
fn token_file(dir: &tempfile::TempDir, mode: u32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.path().join("rig.token");
    std::fs::write(&p, format!("{}\n", token())).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p
}

fn ask(state: &str) -> svc::StateSet {
    svc::StateSet {
        state: state.into(),
    }
}

fn logged(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join("c.jsonl")).unwrap_or_default()
}

#[test]
fn a_switch_sends_the_token_reads_the_state_back_and_is_logged_without_it() {
    let (id, fake) = serve("on");
    let dir = tempfile::tempdir().unwrap();
    let file = token_file(&dir, 0o640);
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    let services = Services::new(std::slice::from_ref(&id)).with_tokens(&[(id.clone(), file)]);
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert_eq!(
        out,
        svc::StateReply {
            ok: true,
            sent: true,
            message: "switched off, read back off".into(),
            state: Some("off".into()),
        }
    );
    // The token went in the header, the state asked in the body.
    let puts = fake.lock().unwrap().puts.clone();
    assert_eq!(
        puts,
        [(
            format!("Bearer {}", token()),
            r#"{"state":"off"}"#.to_owned()
        )]
    );
    // The read-back is the service's newest read.
    let s = services.snapshot(Instant::now());
    assert_eq!(s[0].state.as_deref(), Some("off"));
    // Logged: who, the service and its machine, before, asked, read back;
    // the token nowhere.
    let log = logged(&dir);
    let e: api::ChangeEntry = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(
        (
            e.kind.as_str(),
            e.what.as_str(),
            e.user.as_str(),
            e.rx_device.as_str()
        ),
        ("service", "state", "op@example.com", id.as_str())
    );
    assert_eq!(e.rx_label, "capture · cam7");
    assert_eq!(
        (
            e.name_before.as_deref(),
            e.name_asked.as_deref(),
            e.name_after.as_deref()
        ),
        (Some("on"), Some("off"), Some("off"))
    );
    assert!(e.ok);
    assert!(!log.contains(&token()), "{log}");
    assert!(!format!("{out:?}").contains(&token()));
}

#[test]
fn a_refusal_is_the_services_own_words_and_is_logged() {
    let (id, fake) = serve("on");
    let dir = tempfile::tempdir().unwrap();
    let file = token_file(&dir, 0o600);
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    let services = Services::new(std::slice::from_ref(&id)).with_tokens(&[(id.clone(), file)]);
    fake.lock().unwrap().busy = Some("another change runs".into());
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert!(!out.ok && !out.sent);
    assert_eq!(
        out.message,
        "refused by the service: HTTP 409: another change runs"
    );
    assert_eq!(out.state.as_deref(), Some("on"));
    let e: api::ChangeEntry = serde_json::from_str(logged(&dir).lines().last().unwrap()).unwrap();
    assert!(!e.ok);
    // What it holds after the refusal, read again.
    assert_eq!(e.name_after.as_deref(), Some("on"));
    assert_eq!(e.message, out.message);
    // Without a token file the service refuses it (401), in its words.
    let services = Services::new(std::slice::from_ref(&id));
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert_eq!(
        out.message,
        "refused by the service: HTTP 401: no valid token"
    );
    assert_eq!(fake.lock().unwrap().puts.last().unwrap().0, "");
    // A refusal whose read again fails has no read-back: the state before
    // is not said as read after.
    let services = Services::new(std::slice::from_ref(&id))
        .with_tokens(&[(id.clone(), token_file(&dir, 0o600))]);
    {
        let mut f = fake.lock().unwrap();
        f.busy = Some("another change runs".into());
        f.fail_after = true;
    }
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert!(!out.ok && !out.sent);
    assert_eq!(out.state, None);
    let e: api::ChangeEntry = serde_json::from_str(logged(&dir).lines().last().unwrap()).unwrap();
    assert_eq!(
        (e.name_before.as_deref(), e.name_after.as_deref()),
        (Some("on"), None)
    );
}

#[test]
fn a_service_on_the_dante_network_is_read_and_switched_over_the_lan() {
    // #456: the way is taken for every request, the token goes with it.
    let (id, fake) = serve("on");
    let dir = tempfile::tempdir().unwrap();
    let file = token_file(&dir, 0o600);
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    let mut services = Services::new(std::slice::from_ref(&id)).with_tokens(&[(id.clone(), file)]);
    let asked = Arc::new(StdMutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    services.way = Box::new(move |at| {
        seen.lock().unwrap().push(at.to_string());
        Some("lo".into())
    });
    assert_eq!(
        services.status_now(&id).unwrap().state.as_deref(),
        Some("on")
    );
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert!(out.ok, "{out:?}");
    assert_eq!(
        fake.lock().unwrap().puts[0].0,
        format!("Bearer {}", token())
    );
    assert!(asked.lock().unwrap().iter().all(|at| *at == id));
    // The interface it names is the one used.
    services.way = Box::new(|_| Some("no-such-lan".into()));
    let e = services.status_now(&id).unwrap_err();
    assert!(e.contains("(os error 19)"), "{e}");
    let out = services.set_state(&id, &ask("on"), "op@example.com", &changes);
    assert!(!out.sent, "{out:?}");
    assert_eq!(fake.lock().unwrap().puts.len(), 1);
}

#[test]
fn a_switch_whose_answer_does_not_come_says_what_the_service_holds_then() {
    // OBS's start with its broadcast (#449): the answer comes after it.
    let (id, fake) = serve("off");
    let dir = tempfile::tempdir().unwrap();
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    let services = Services::new(std::slice::from_ref(&id));
    let switch = |lost: bool, fail_after: bool| {
        {
            let mut f = fake.lock().unwrap();
            (f.lost, f.fail_after, f.broken) = (Some(lost), fail_after, false);
        }
        services.set_state(&id, &ask("on"), "op", &changes)
    };
    let out = switch(false, false);
    assert!(!out.ok && !out.sent, "{out:?}");
    assert!(out.message.starts_with("no answer: "), "{}", out.message);
    assert!(
        out.message.ends_with("; read back off, not on"),
        "{}",
        out.message
    );
    assert_eq!(out.state.as_deref(), Some("off"));
    let out = switch(false, true);
    assert!(!out.ok && out.state.is_none(), "{out:?}");
    assert!(
        out.message.ends_with("; its state not read back"),
        "{}",
        out.message
    );
    let out = switch(true, false);
    assert_eq!(
        out,
        svc::StateReply {
            ok: true,
            sent: true,
            message: "switched on, read back on; no answer: Network Error: Unexpected EOF".into(),
            state: Some("on".into()),
        }
    );
    let e: api::ChangeEntry = serde_json::from_str(logged(&dir).lines().last().unwrap()).unwrap();
    assert!(e.ok && e.name_after.as_deref() == Some("on"));
}

#[test]
fn nothing_went_out_when_nobody_took_the_connection() {
    for e in [
        "Connection Failed: Connect error: Connection refused (os error 111)",
        "Dns Failed: resolve dns name 'x.lan:1'",
    ] {
        assert!(never_went(e), "{e}");
    }
    for e in [
        "Network Error: timed out reading response",
        "Network Error: Unexpected EOF",
        "answer not read: x",
    ] {
        assert!(!never_went(e), "{e}");
    }
    // The words are ureq's own for a port nobody listens on.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/state", l.local_addr().unwrap());
    drop(l);
    let agent = crate::noanswer::agent().build();
    let e = send(&agent, "PUT", &url, WAIT, &[], Some("{}")).unwrap_err();
    assert!(never_went(&e), "{e}");
}

#[test]
fn a_second_switch_is_refused_at_once_while_one_runs_and_the_first_one_shows_right_after_it() {
    // Pressed again from another phone, or after a reload (#449): it is
    // never sent later than its page thinks. The reader reads on meanwhile.
    let (id, fake) = serve("off");
    let dir = tempfile::tempdir().unwrap();
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    let services = Services::new(std::slice::from_ref(&id))
        .with_tokens(&[(id.clone(), token_file(&dir, 0o640))]);
    {
        let mut f = fake.lock().unwrap();
        f.slow = Some(Duration::from_secs(2));
    }
    services.read_all();
    std::thread::scope(|t| {
        let first = t.spawn(|| services.set_state(&id, &ask("on"), "op", &changes));
        let by = Instant::now() + Duration::from_secs(5);
        while !services.switches() {
            assert!(Instant::now() < by, "the first switch never began");
            std::thread::yield_now();
        }
        let (asked, second) = (
            Instant::now(),
            services.set_state(&id, &ask("off"), "op", &changes),
        );
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert!(!second.ok && !second.sent);
        assert_eq!(
            second.message,
            "not sent: capture on cam7 is being switched on, for 0 s"
        );
        // What the reader does every 2 s: once more after the PUT went out,
        // before its answer.
        while fake.lock().unwrap().puts.is_empty() {
            assert!(Instant::now() < by, "nothing was sent");
            std::thread::yield_now();
        }
        services.read_all();
        assert_eq!(
            services.snapshot(Instant::now())[0].state.as_deref(),
            Some("off")
        );
        let first = first.join().unwrap();
        assert!(first.ok, "{first:?}");
        assert_eq!(first.message, "switched on, read back on");
    });
    let shown = services.snapshot(Instant::now());
    assert_eq!(shown[0].state.as_deref(), Some("on"));
    assert_eq!(fake.lock().unwrap().puts.len(), 1);
    // The refused press is told of the service it was for.
    let log = logged(&dir);
    let refused: api::ChangeEntry = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(refused.rx_label, "capture · cam7");
    // The next one may go.
    let off = services.set_state(&id, &ask("off"), "op", &changes);
    assert_eq!(off.message, "switched off, read back off");
    assert!(!services.switches());
    assert_eq!(logged(&dir).lines().count(), 3);
}

#[test]
fn a_switch_waits_for_a_program_that_starts_and_answers_before_the_tunnel_gives_up() {
    // mediabox's OBS answers when it broadcasts, up to a minute (#449); the
    // tunnel in front of the page ends a request after 100 s.
    let read = WAIT.max(crate::noanswer::CONNECT_WAIT);
    let whole = read + STATE_WAIT + read;
    assert!(STATE_WAIT >= Duration::from_secs(75), "{STATE_WAIT:?}");
    assert!(whole <= Duration::from_secs(95), "{whole:?}");
}

#[test]
fn nothing_is_sent_to_a_service_that_takes_no_switch_or_with_a_token_others_may_read() {
    let (id, fake) = serve("on");
    let dir = tempfile::tempdir().unwrap();
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    // A token file others may read: refused unsent, the file named, never
    // its content.
    let open = token_file(&dir, 0o644);
    let services = Services::new(std::slice::from_ref(&id)).with_tokens(&[(id.clone(), open)]);
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert!(!out.ok && !out.sent);
    assert!(
        out.message.contains("may be read by others"),
        "{}",
        out.message
    );
    assert!(!out.message.contains(&token()));
    // It says switchable: false.
    fake.lock().unwrap().switchable = Some(false);
    let services = Services::new(std::slice::from_ref(&id));
    let out = services.set_state(&id, &ask("off"), "op@example.com", &changes);
    assert_eq!(out.message, "not sent: its status says switchable: false");
    assert!(fake.lock().unwrap().puts.is_empty());
    // Not a state; not a service read here.
    assert!(!services.set_state(&id, &ask("standby"), "op", &changes).ok);
    assert_eq!(
        services
            .set_state("10.9.9.9:1", &ask("off"), "op", &changes)
            .message,
        "10.9.9.9:1 is not a service read here"
    );
    assert!(fake.lock().unwrap().puts.is_empty());
    // Every try is logged, refused ones too (the last two never reach a
    // service: a bad word or an unknown id is no change).
    let log = logged(&dir);
    assert_eq!(log.lines().count(), 2, "{log}");
}

#[test]
fn an_older_service_with_no_state_takes_no_switch() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let id = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let text = r#"{"app": "intercom-hub", "health": "ok"}"#;
            let _ = write!(
                c,
                "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let changes = crate::change::Changes::new(dir.path().join("c.jsonl"));
    let services = Services::new(std::slice::from_ref(&id));
    let out = services.set_state(&id, &ask("off"), "op", &changes);
    assert_eq!(
        out.message,
        "not sent: its status says no state (an older service: always on)"
    );
    assert!(!out.sent);
}

#[test]
fn a_token_is_one_line_of_printable_characters_and_its_debug_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = token_file(&dir, 0o640);
    let t = load_token(&p).unwrap();
    assert_eq!(format!("{t:?}"), "Token(..)");
    use std::os::unix::fs::PermissionsExt;
    for bad in ["", "two words", &"x".repeat(MAX_TOKEN_LEN + 1)] {
        std::fs::write(&p, bad).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        let e = load_token(&p).unwrap_err();
        assert!(e.contains("holds no token"), "{e}");
    }
    assert!(load_token(&dir.path().join("none")).is_err());
}
