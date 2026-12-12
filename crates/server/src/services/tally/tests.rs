use super::*;
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

/// strih-tally's status (#246, as read live on 11.12.2026): B a WiFi
/// light on cam5, C a light a cambox drives, A wanted with no light, an
/// old light with no letter.
fn status(b: &str, wanted_b: u32) -> Value {
    json!({"app": "strih-tally", "version": "sha256:6725b900f581", "run_id": "r1", "health": "ok",
        "problems": [], "pgm": 3, "pvw": 6,
        "links": [
            {"id": "ESP-1", "to": b, "kind": "tally", "direction": "down", "health": "ok", "letter": "B",
                "board": "esp32s3", "fw": 10, "driven_by": "wifi"},
            {"id": "ESP-2", "to": "cam2", "kind": "tally", "direction": "down", "health": "ok", "letter": "C",
                "board": "esp8266", "fw": 9, "driven_by": "cambox"},
            {"id": "ESP-3", "to": "cam8", "kind": "tally", "letter": null}
        ],
        "wanted": {"A": 7, "B": wanted_b, "C": 2},
        "set_number": "send the text `SET-ID-OF <A-Z> <1-99>` over this service's WebSocket"})
}

fn none_seen() -> BTreeMap<String, String> {
    BTreeMap::new()
}

#[test]
fn a_set_is_refused_unless_the_service_takes_it_for_that_light_and_number() {
    let st = status("cam5", 5);
    let seen = none_seen();
    let (l, n) = check(&st, &seen, " b ", 3).unwrap();
    assert_eq!(
        (l.letter.as_str(), l.camera.as_deref(), n),
        ("B", Some("cam5"), 3)
    );
    // A light that is not connected takes it when it joins.
    let (l, n) = check(&st, &seen, "A", 99).unwrap();
    assert_eq!((l.letter.as_str(), l.connected, n), ("A", false, 99));
    let refused = |letter: &str, n: i64| check(&st, &seen, letter, n).unwrap_err();
    assert_eq!(
        refused("C", 3),
        "light C is driven by a cambox: it shows its cambox's camera"
    );
    assert_eq!(refused("D", 3), "it lists no light D (its lights: A, B, C)");
    assert_eq!(refused("BB", 3), "letter \"BB\" is not one of A-Z");
    assert_eq!(refused("", 3), "letter \"\" is not one of A-Z");
    for n in [0, 100, -1, i64::MAX] {
        assert_eq!(refused("B", n), format!("number {n} is outside 1-99"));
    }
    let mut none = st.clone();
    none.as_object_mut().unwrap().remove("set_number");
    assert_eq!(
        check(&none, &seen, "B", 3).unwrap_err(),
        "it takes no tally numbers (its status names no set_number)"
    );
    let empty = json!({"set_number": "x", "links": []});
    assert_eq!(
        check(&empty, &seen, "B", 3).unwrap_err(),
        "it lists no light B (its lights: none)"
    );
}

#[test]
fn a_cambox_light_switched_off_is_still_refused_by_the_driver_last_seen() {
    // C goes off: its link is gone, its wanted letter stays.
    let mut off = status("cam5", 5);
    off["links"].as_array_mut().unwrap().remove(1);
    // Never seen: a letter of unknown driver, taken.
    assert!(check(&off, &none_seen(), "C", 3).is_ok());
    // Seen as a cambox's on an earlier read: refused, said so.
    let mut seen = none_seen();
    super::super::remember(&mut seen, &status("cam5", 5));
    assert_eq!(
        seen,
        BTreeMap::from([
            ("B".to_owned(), "wifi".to_owned()),
            ("C".to_owned(), "cambox".to_owned())
        ])
    );
    assert_eq!(
        check(&off, &seen, "C", 3).unwrap_err(),
        "light C was last seen driven by a cambox: it shows its cambox's camera"
    );
    // A light naming no driver keeps the memory; one naming another
    // replaces it.
    let mut quiet = status("cam5", 5);
    quiet["links"][1]["driven_by"] = Value::Null;
    super::super::remember(&mut seen, &quiet);
    assert_eq!(seen["C"], "cambox");
    let mut moved = status("cam5", 5);
    moved["links"][1]["driven_by"] = "wifi".into();
    super::super::remember(&mut seen, &moved);
    assert_eq!(seen["C"], "wifi");
    assert!(check(&off, &seen, "C", 3).is_ok());
}

#[test]
fn a_set_is_read_back_from_the_wanted_number_and_the_lights_camera() {
    // Shown: wanted and the light agree.
    assert_eq!(
        judge(&status("cam3", 3), "B", 3, true),
        Judged::Shown("light B shows cam3".to_owned())
    );
    // Wanted is the number, the light still shows the old camera.
    assert_eq!(
        judge(&status("cam5", 3), "B", 3, true),
        Judged::Not("light B shows cam5, asked cam3".to_owned())
    );
    // Wanted is not the number yet.
    assert_eq!(
        judge(&status("cam5", 5), "B", 3, true),
        Judged::Not("B wanted reads cam5, asked cam3".to_owned())
    );
    // The light is joining again (gone from links): not yet.
    let mut gone = status("cam5", 3);
    gone["links"].as_array_mut().unwrap().remove(0);
    assert_eq!(
        judge(&gone, "B", 3, true),
        Judged::Not("light B has not joined again, wanted cam3".to_owned())
    );
    // A light that was not connected: the number is stored as wanted.
    assert_eq!(
        judge(&gone, "B", 3, false),
        Judged::Stored("light B takes cam3 when it joins".to_owned())
    );
    assert_eq!(
        judge(&status("cam3", 3), "A", 3, false),
        Judged::Not("A wanted reads cam7, asked cam3".to_owned())
    );
    // A status that lost the light and its wanted number.
    assert_eq!(
        judge(&json!({"set_number": "x"}), "B", 3, true),
        Judged::Not("B wanted reads none, asked cam3".to_owned())
    );
}

#[test]
fn a_number_only_stored_is_never_said_to_be_set() {
    let wait = Duration::from_secs(15);
    let shown = Judged::Shown("light B shows cam3".into());
    let stored = Judged::Stored("light A takes cam3 when it joins".into());
    let not = Judged::Not("A wanted reads cam7, asked cam3".into());
    assert_eq!(shown.message(wait), "set and read back: light B shows cam3");
    assert_eq!(
        stored.message(wait),
        "stored as wanted: light A takes cam3 when it joins"
    );
    assert!(!stored.message(wait).contains("set"));
    assert_eq!(
        not.message(wait),
        "sent, not read back within 15 s: A wanted reads cam7, asked cam3"
    );
    assert_eq!(
        (shown.taken(), stored.taken(), not.taken()),
        (true, true, false)
    );
}

/// A stand-in strih-tally (an external network service): its status over
/// HTTP and, on the same port, a WebSocket that takes `SET-ID-OF <L> <n>`:
/// `wanted` at once, B's `to` after `join` (it joins again). `deaf` takes
/// the message and changes nothing; `mute` answers no status (503) once it
/// heard one; `c_on` false switches the cambox's light C off; `drivers`
/// is the status's own `drivers` (camera-box issue 1587), none when empty.
struct Fake {
    b: String,
    wanted: BTreeMap<String, u32>,
    c_on: bool,
    /// Each WebSocket message and the User-Agent it came with.
    heard: Vec<(String, String)>,
    deaf: bool,
    mute: bool,
    drivers: BTreeMap<String, String>,
}

impl Fake {
    fn status(&self) -> Value {
        let mut st = status(&self.b, 0);
        st["wanted"] = json!(self.wanted);
        if !self.c_on {
            st["links"].as_array_mut().unwrap().remove(1);
        }
        if !self.drivers.is_empty() {
            st["drivers"] = json!(self.drivers);
        }
        st
    }
}

#[derive(Clone, Copy, Default)]
struct Mode {
    deaf: bool,
    mute: bool,
    join: Duration,
}

fn serve(mode: Mode) -> (String, Arc<Mutex<Fake>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let fake = Arc::new(Mutex::new(Fake {
        b: "cam5".into(),
        wanted: BTreeMap::from([("A".into(), 7), ("B".into(), 5), ("C".into(), 2)]),
        c_on: true,
        heard: Vec::new(),
        deaf: mode.deaf,
        mute: mode.mute,
        drivers: BTreeMap::new(),
    }));
    let state = Arc::clone(&fake);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(c) = c else { return };
            let state = Arc::clone(&state);
            std::thread::spawn(move || answer(c, &state, mode.join));
        }
    });
    (addr, fake)
}

/// One connection: a WebSocket upgrade or a status ask.
fn answer(c: std::net::TcpStream, state: &Arc<Mutex<Fake>>, join: Duration) {
    // Peek at the request head: an upgrade goes to the WebSocket.
    let mut buf = [0u8; 4096];
    let head = loop {
        let n = c.peek(&mut buf).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
        if n == 0 || text.contains("\r\n\r\n") {
            break text;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if head.to_ascii_lowercase().contains("upgrade: websocket") {
        let agent = head
            .lines()
            .find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
            })
            .map(|(_, v)| v.trim().to_owned())
            .unwrap_or_default();
        let mut ws = tungstenite::accept(c).unwrap();
        let Ok(tungstenite::Message::Text(t)) = ws.read() else {
            return;
        };
        let text = t.to_string();
        let mut f = state.lock().unwrap();
        f.heard.push((text.clone(), agent));
        let words: Vec<&str> = text.split_whitespace().collect();
        if !f.deaf
            && let ["SET-ID-OF", letter, n] = words.as_slice()
        {
            let n: u32 = n.parse().unwrap();
            f.wanted.insert((*letter).to_owned(), n);
            if *letter == "B" {
                drop(f);
                let state = Arc::clone(state);
                std::thread::spawn(move || {
                    std::thread::sleep(join);
                    state.lock().unwrap().b = format!("cam{n}");
                });
            }
        }
        // Answers the close as a server does.
        let _ = ws.read();
        return;
    }
    let mut c = c;
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    while r.read_line(&mut line).is_ok_and(|n| n > 2) {
        line.clear();
    }
    let (code, body) = {
        let f = state.lock().unwrap();
        if f.mute && !f.heard.is_empty() {
            (503, r#"{"error": "busy"}"#.to_owned())
        } else {
            (200, f.status().to_string())
        }
    };
    let _ = write!(
        c,
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = c.read(&mut [0u8; 1]);
}

fn log() -> (tempfile::TempDir, crate::change::Changes) {
    let dir = tempfile::tempdir().unwrap();
    let changes = crate::change::Changes::new(dir.path().join("changes.jsonl"));
    (dir, changes)
}

fn ask(letter: &str, number: i64) -> svc::TallySet {
    svc::TallySet {
        letter: letter.into(),
        number,
    }
}

#[test]
fn a_lights_number_is_sent_over_the_websocket_read_back_and_logged() {
    let (addr, fake) = serve(Mode {
        join: Duration::from_millis(700),
        ..Mode::default()
    });
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask("b", 3), "op@site", &changes, READ_BACK);
    assert!(out.ok, "{}", out.message);
    assert!(out.sent);
    assert_eq!(out.message, "set and read back: light B shows cam3");
    let light = out.light.unwrap();
    assert_eq!(
        (light.camera.as_deref(), light.wanted),
        (Some("cam3"), Some(3))
    );
    // Only the one command, with dcontroller's User-Agent.
    assert_eq!(
        fake.lock().unwrap().heard,
        [("SET-ID-OF B 3".to_owned(), user_agent())]
    );
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (
            e.kind.as_str(),
            e.what.as_str(),
            e.user.as_str(),
            e.rx_device.as_str(),
            e.rx_label.as_str()
        ),
        ("tally", "B", "op@site", addr.as_str(), "strih-tally")
    );
    assert_eq!(
        (
            e.name_before.as_deref(),
            e.name_asked.as_deref(),
            e.name_after.as_deref(),
            e.ok
        ),
        (Some("cam5"), Some("cam3"), Some("cam3"), true)
    );
    // The read-back is the service's newest read for the page, with the
    // drivers seen.
    let now = s.snapshot(Instant::now());
    assert_eq!(now[0].tally_lights()[1].camera.as_deref(), Some("cam3"));
    assert_eq!(now[0].tally_drivers["C"], "cambox");
}

#[test]
fn a_letter_with_no_light_is_stored_as_wanted_never_said_set() {
    let (addr, fake) = serve(Mode::default());
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask("A", 3), "op@site", &changes, READ_BACK);
    assert!(out.ok && out.sent, "{}", out.message);
    assert_eq!(
        out.message,
        "stored as wanted: light A takes cam3 when it joins"
    );
    assert_eq!(fake.lock().unwrap().wanted["A"], 3);
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (
            e.what.as_str(),
            e.name_before.as_deref(),
            e.name_asked.as_deref(),
            e.name_after.as_deref(),
            e.message.as_str()
        ),
        (
            "A",
            Some("not connected"),
            Some("cam3"),
            Some("not connected"),
            "stored as wanted: light A takes cam3 when it joins"
        )
    );
}

#[test]
fn a_cambox_light_last_seen_and_now_off_is_refused_unsent() {
    let (addr, fake) = serve(Mode::default());
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    // The reader sees C on its cambox; then C is switched off.
    s.read_all();
    fake.lock().unwrap().c_on = false;
    let out = s.set_tally_within(&addr, &ask("C", 3), "op@site", &changes, READ_BACK);
    assert!(!out.ok && !out.sent);
    assert_eq!(
        out.message,
        "refused: light C was last seen driven by a cambox: it shows its cambox's camera"
    );
    let light = out.light.unwrap();
    assert_eq!(
        (
            light.connected,
            light.driven_by.as_deref(),
            light.remembered
        ),
        (false, Some("cambox"), true)
    );
    assert!(fake.lock().unwrap().heard.is_empty(), "nothing sent");
    // The page reads the same: C a cambox's, last seen.
    let page = &s.snapshot(Instant::now())[0];
    let c = page
        .tally_lights()
        .into_iter()
        .find(|l| l.letter == "C")
        .unwrap();
    assert!(!c.settable() && c.remembered);
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (e.name_before.as_deref(), e.name_after.as_deref(), e.ok),
        (Some("not connected"), None, false)
    );
}

#[test]
fn a_refused_set_is_not_sent_and_is_logged_in_words() {
    let (addr, fake) = serve(Mode::default());
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask("C", 3), "op@site", &changes, READ_BACK);
    assert!(!out.ok && !out.sent);
    assert_eq!(
        out.message,
        "refused: light C is driven by a cambox: it shows its cambox's camera"
    );
    assert_eq!(out.light.unwrap().camera.as_deref(), Some("cam2"));
    let out = s.set_tally_within(&addr, &ask("B", 100), "op@site", &changes, READ_BACK);
    assert_eq!(out.message, "refused: number 100 is outside 1-99");
    assert!(fake.lock().unwrap().heard.is_empty(), "nothing sent");
    let list = changes.list().unwrap();
    assert_eq!(list.len(), 2);
    // Newest first.
    assert_eq!(
        (
            list[0].what.as_str(),
            list[0].name_before.as_deref(),
            list[0].name_asked.as_deref(),
            list[0].name_after.as_deref(),
            list[0].ok
        ),
        ("B", Some("cam5"), Some("100"), None, false)
    );
    assert_eq!(
        (list[1].what.as_str(), list[1].name_asked.as_deref()),
        ("C", Some("cam3"))
    );
    // A service that is not configured: refused, nothing logged.
    let out = s.set_tally_within("nowhere:1", &ask("B", 3), "op@site", &changes, READ_BACK);
    assert_eq!(out.message, "nowhere:1 is not a configured service");
    assert_eq!(changes.list().unwrap().len(), 2);
}

#[test]
fn a_set_the_service_does_not_take_is_sent_but_not_read_back() {
    let (addr, fake) = serve(Mode {
        deaf: true,
        ..Mode::default()
    });
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let wait = Duration::from_millis(1200);
    let at = Instant::now();
    let out = s.set_tally_within(&addr, &ask("B", 3), "op@site", &changes, wait);
    assert!(at.elapsed() < wait + Duration::from_secs(3), "bounded");
    assert!(!out.ok);
    assert!(out.sent);
    assert_eq!(
        out.message,
        "sent, not read back within 1.2 s: B wanted reads cam5, asked cam3"
    );
    assert_eq!(fake.lock().unwrap().heard.len(), 1);
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (e.name_before.as_deref(), e.name_after.as_deref(), e.ok),
        (Some("cam5"), Some("cam5"), false)
    );
}

#[test]
fn a_set_with_no_status_read_back_at_all_logs_no_after() {
    let (addr, _fake) = serve(Mode {
        mute: true,
        ..Mode::default()
    });
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(
        &addr,
        &ask("B", 3),
        "op@site",
        &changes,
        Duration::from_millis(1100),
    );
    assert!(!out.ok && out.sent);
    assert_eq!(
        out.message,
        "sent, not read back within 1.1 s: status not read: HTTP 503: busy"
    );
    assert_eq!(out.light, None);
    let e = &changes.list().unwrap()[0];
    assert_eq!(
        (e.name_before.as_deref(), e.name_after.as_deref(), e.ok),
        (Some("cam5"), None, false),
        "nothing read back: no after"
    );
}

#[test]
fn a_service_that_does_not_answer_is_not_sent_to() {
    // A port nothing listens on.
    let addr = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    };
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask("B", 3), "op@site", &changes, READ_BACK);
    assert!(!out.ok && !out.sent);
    assert!(
        out.message.starts_with("not sent: status not read: "),
        "{}",
        out.message
    );
    assert!(!changes.list().unwrap()[0].ok);
    // The WebSocket alone: a refused connection is words, no panic.
    let a: SocketAddr = addr.parse().unwrap();
    let e = send_text(&[a], &addr, "SET-ID-OF B 3", Duration::from_secs(1)).unwrap_err();
    assert!(e.starts_with("connect "), "{e}");
}

#[test]
fn a_websocket_that_never_answers_its_handshake_says_it_timed_out() {
    // A listener that takes the connection and says nothing.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    let held = std::thread::spawn(move || {
        let (c, _) = l.accept().unwrap();
        std::thread::sleep(Duration::from_secs(2));
        drop(c);
    });
    let at = Instant::now();
    let e = send_text(
        &[a],
        &a.to_string(),
        "SET-ID-OF B 3",
        Duration::from_millis(300),
    )
    .unwrap_err();
    assert_eq!(e, "the WebSocket handshake timed out after 0.3 s");
    assert!(at.elapsed() < Duration::from_secs(2), "bounded by the wait");
    held.join().unwrap();
}

#[test]
fn a_letter_that_is_no_letter_is_said_cut_and_escaped_everywhere() {
    let long = "B\nSET-ID-OF Z 9 and a lot more text";
    assert_eq!(said(long), "B\\nSET-ID…");
    assert_eq!(said("BB"), "BB");
    assert_eq!(said("\"x\""), "\\\"x\\\"");
    let (addr, fake) = serve(Mode::default());
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask(long, 3), "op@site", &changes, READ_BACK);
    assert_eq!(
        out.message,
        "refused: letter \"B\\nSET-ID…\" is not one of A-Z"
    );
    assert!(!out.message.contains('\n'));
    let e = &changes.list().unwrap()[0];
    assert_eq!(e.what, "B\\nSET-ID…");
    assert!(!e.what.contains('\n') && e.what.chars().count() <= LETTER_TEXT + 2);
    assert!(fake.lock().unwrap().heard.is_empty(), "nothing sent");
}

#[test]
fn a_cambox_light_seen_before_a_restart_is_still_refused_after_it() {
    let (addr, fake) = serve(Mode::default());
    let dir = tempfile::tempdir().unwrap();
    let file = super::super::drivers::beside(&dir.path().join("history.db"));
    // Before the restart: the reader sees C on its cambox; it is written.
    let s = Services::new(std::slice::from_ref(&addr)).keep_drivers_in(file.clone());
    s.read_all();
    assert_eq!(
        super::super::drivers::load(&file).unwrap()[&addr]["C"],
        "cambox"
    );
    drop(s);
    // C is switched off; the server starts again and is asked at once,
    // before its reader read anything.
    fake.lock().unwrap().c_on = false;
    let s = Services::new(std::slice::from_ref(&addr)).keep_drivers_in(file);
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask("C", 3), "op@site", &changes, READ_BACK);
    assert_eq!(
        out.message,
        "refused: light C was last seen driven by a cambox: it shows its cambox's camera"
    );
    assert!(fake.lock().unwrap().heard.is_empty(), "nothing sent");
}

#[test]
fn the_services_own_drivers_refuse_a_cambox_light_off_with_no_memory() {
    // camera-box issue 1587: strih-tally names each letter's last driver.
    let (addr, fake) = serve(Mode::default());
    {
        let mut f = fake.lock().unwrap();
        f.c_on = false;
        f.drivers = BTreeMap::from([
            ("B".to_owned(), "cambox".to_owned()),
            ("C".to_owned(), "cambox".to_owned()),
        ]);
    }
    let s = Services::new(std::slice::from_ref(&addr));
    let (_dir, changes) = log();
    let out = s.set_tally_within(&addr, &ask("C", 3), "op@site", &changes, READ_BACK);
    assert_eq!(
        out.message,
        "refused: light C was last seen driven by a cambox: it shows its cambox's camera"
    );
    // B is connected and says wifi itself: its own word comes first.
    let out = s.set_tally_within(&addr, &ask("B", 3), "op@site", &changes, READ_BACK);
    assert!(out.ok, "{}", out.message);
    assert_eq!(fake.lock().unwrap().heard.len(), 1);
    // The server remembers what the status's drivers said.
    assert_eq!(s.drivers_of(&addr)["C"], "cambox");
}

/// A listener that, after reading the request, writes `head` one byte
/// every 50 ms (round again) until the peer goes.
fn trickle(head: &'static [u8]) -> SocketAddr {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    std::thread::spawn(move || {
        let Ok((mut c, _)) = l.accept() else { return };
        let _ = c.read(&mut [0u8; 2048]);
        for b in head.iter().cycle().take(400) {
            if c.write_all(&[*b]).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    a
}

#[test]
fn a_handshake_that_trickles_is_cut_at_one_deadline() {
    // Each byte comes well within any per-read timeout; only the whole
    // handshake's deadline ends it.
    let a = trickle(b"HTTP/1.1 101 Switching Protocols\r\nX-Slow: ");
    let at = Instant::now();
    let e = send_text(
        &[a],
        &a.to_string(),
        "SET-ID-OF B 3",
        Duration::from_millis(600),
    )
    .unwrap_err();
    assert_eq!(e, "the WebSocket handshake timed out after 0.6 s");
    assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
}

#[test]
fn a_peer_that_never_answers_the_close_holds_the_sender_only_to_its_deadline() {
    // A service that takes the message, then trickles pings and never
    // answers the close: the sender waits for its close only until the
    // deadline (strih-tally answers at once; one that does not cannot hold
    // a set longer than `wait`).
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    let got = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&got);
    std::thread::spawn(move || {
        let Ok((c, _)) = l.accept() else { return };
        let mut ws = tungstenite::accept(c).unwrap();
        if let Ok(tungstenite::Message::Text(t)) = ws.read() {
            seen.lock().unwrap().push(t.to_string());
        }
        // Its close frame comes; this side never answers it.
        if let Ok(m) = ws.read() {
            seen.lock().unwrap().push(format!("{m:?}"));
        }
        for _ in 0..40 {
            let _ = ws.get_mut().write_all(&[0x89, 0x00]);
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let at = Instant::now();
    send_text(
        &[a],
        &a.to_string(),
        "SET-ID-OF B 3",
        Duration::from_millis(800),
    )
    .unwrap();
    assert!(
        at.elapsed() < Duration::from_millis(1_500),
        "held past its deadline: {:?}",
        at.elapsed()
    );
    let got = got.lock().unwrap();
    assert_eq!(got[0], "SET-ID-OF B 3");
    assert!(
        got.get(1).is_some_and(|c| c.starts_with("Close")),
        "{got:?}"
    );
}

#[test]
fn a_service_that_sends_its_state_first_still_gets_the_command() {
    // strih-tally (camera-box scripts/strih_tally.py `handler`) sends its
    // state to a new client before it reads, and closes a client its send
    // fails on, without reading what it sent. A sender gone at once (its
    // unread state answered with a reset) lost its command live, 12.12.2026.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    let got = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&got);
    let served = std::thread::spawn(move || {
        let Ok((c, _)) = l.accept() else { return };
        let mut ws = tungstenite::accept(c).unwrap();
        for state in ["TALLY-PGM 3", "TALLY-PVW 6"] {
            std::thread::sleep(Duration::from_millis(60));
            if ws.send(tungstenite::Message::text(state)).is_err() {
                seen.lock().unwrap().push("dropped".into());
                return;
            }
        }
        while let Ok(m) = ws.read() {
            if let tungstenite::Message::Text(t) = m {
                seen.lock().unwrap().push(t.to_string());
            }
        }
    });
    send_text(
        &[a],
        &a.to_string(),
        "SET-ID-OF B 3",
        Duration::from_secs(3),
    )
    .unwrap();
    served.join().unwrap();
    assert_eq!(*got.lock().unwrap(), vec!["SET-ID-OF B 3".to_owned()]);
}
