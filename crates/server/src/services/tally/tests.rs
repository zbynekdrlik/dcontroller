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

#[test]
fn a_set_is_refused_unless_the_service_takes_it_for_that_light_and_number() {
    let st = status("cam5", 5);
    let (l, n) = check(&st, " b ", 3).unwrap();
    assert_eq!(
        (l.letter.as_str(), l.camera.as_deref(), n),
        ("B", Some("cam5"), 3)
    );
    // A light that is not connected takes it when it joins.
    let (l, n) = check(&st, "A", 99).unwrap();
    assert_eq!((l.letter.as_str(), l.connected, n), ("A", false, 99));
    let refused = |letter: &str, n: i64| check(&st, letter, n).unwrap_err();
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
        check(&none, "B", 3).unwrap_err(),
        "it takes no tally numbers (its status names no set_number)"
    );
    let empty = json!({"set_number": "x", "links": []});
    assert_eq!(
        check(&empty, "B", 3).unwrap_err(),
        "it lists no light B (its lights: none)"
    );
}

#[test]
fn a_set_is_read_back_from_the_wanted_number_and_the_lights_camera() {
    // Taken: wanted and the light agree.
    assert_eq!(
        judge(&status("cam3", 3), "B", 3, true),
        (true, "light B shows cam3".to_owned())
    );
    // Wanted is the number, the light still shows the old camera.
    assert_eq!(
        judge(&status("cam5", 3), "B", 3, true),
        (false, "light B shows cam5, asked cam3".to_owned())
    );
    // Wanted is not the number yet.
    assert_eq!(
        judge(&status("cam5", 5), "B", 3, true),
        (false, "B wanted reads cam5, asked cam3".to_owned())
    );
    // The light is joining again (gone from links): not yet.
    let mut gone = status("cam5", 3);
    gone["links"].as_array_mut().unwrap().remove(0);
    assert_eq!(
        judge(&gone, "B", 3, true),
        (
            false,
            "light B has not joined again, wanted cam3".to_owned()
        )
    );
    // A light that was not connected: the wanted number is enough.
    assert_eq!(
        judge(&gone, "B", 3, false),
        (
            true,
            "light B is not connected: it takes cam3 when it joins".to_owned()
        )
    );
    assert_eq!(
        judge(&status("cam3", 3), "A", 3, false),
        (false, "A wanted reads cam7, asked cam3".to_owned())
    );
    // A status that lost the light and its wanted number.
    assert_eq!(
        judge(&json!({"set_number": "x"}), "B", 3, true),
        (false, "B wanted reads none, asked cam3".to_owned())
    );
}

/// A stand-in strih-tally (an external network service): its status over
/// HTTP and, on the same port, a WebSocket that takes `SET-ID-OF <L> <n>`:
/// `wanted` at once, the light's `to` after `join` (it joins again).
/// `deaf` takes the message and changes nothing.
struct Fake {
    b: String,
    wanted_b: u32,
    /// Each WebSocket message and the User-Agent it came with.
    heard: Vec<(String, String)>,
    deaf: bool,
}

fn serve(deaf: bool, join: Duration) -> (String, Arc<Mutex<Fake>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let fake = Arc::new(Mutex::new(Fake {
        b: "cam5".into(),
        wanted_b: 5,
        heard: Vec::new(),
        deaf,
    }));
    let state = Arc::clone(&fake);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(c) = c else { return };
            let state = Arc::clone(&state);
            std::thread::spawn(move || answer(c, &state, join));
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
            && let ["SET-ID-OF", "B", n] = words.as_slice()
        {
            let n: u32 = n.parse().unwrap();
            f.wanted_b = n;
            drop(f);
            let state = Arc::clone(state);
            std::thread::spawn(move || {
                std::thread::sleep(join);
                state.lock().unwrap().b = format!("cam{n}");
            });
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
    let body = {
        let f = state.lock().unwrap();
        status(&f.b, f.wanted_b).to_string()
    };
    let _ = write!(
        c,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
    let (addr, fake) = serve(false, Duration::from_millis(700));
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
    // The read-back is the service's newest read for the page.
    let now = s.snapshot(Instant::now());
    assert_eq!(now[0].tally_lights()[1].camera.as_deref(), Some("cam3"));
}

#[test]
fn a_refused_set_is_not_sent_and_is_logged_in_words() {
    let (addr, fake) = serve(false, Duration::ZERO);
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
    let (addr, fake) = serve(true, Duration::ZERO);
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
