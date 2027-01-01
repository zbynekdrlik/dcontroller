//! The on-demand rig test over HTTP (#259 step 3): the box forwards a
//! start to dev1's rig server with its venue and token, logs it in
//! Changes, and reads its venue's runs back; every answer is a 200.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mcontrol::{Config, app};
use mcontrol_api::rigtest as rt;
use tower::ServiceExt;

use crate::common::{off, post_as_op, web};

pub const TOKEN: &str = "rig-test-token-of-the-box";

/// What the stand-in heard: method and path, `Authorization`, body.
pub type Heard = Arc<Mutex<Vec<(String, Option<String>, String)>>>;

/// dev1's rig server on loopback (an external network service: a test
/// double is allowed), speaking its contract: a start with the token is
/// 202 `{id}`, a second one of that venue 409, without the token 401; the
/// list holds both venues' runs.
fn rig_server() -> (String, Heard) {
    rig_server_with(
        r#", "leases": {
            "snv": {"holders": [{"repo": "o/other", "overdue": false, "resources": ["strih-snv"]}]},
            "pp": {"holders": [{"repo": "o/restream", "run_id": "41", "job": "e2e", "reason": "a soak",
                "acquired_at": "2026-12-18T16:00:00Z", "expected_release_at": "2026-12-18T16:10:30Z",
                "declared_hold_s": 630, "overdue": true, "stale": true, "resources": ["strih-pp"]}]}}"#,
    )
}

/// The same, its list's end after the runs as `leases` says it (nothing: a
/// rig server installed before it said them).
/// A computer's hold (#478) with the token is given, but of `strih-pp`.
pub fn rig_server_with(leases: &str) -> (String, Heard) {
    let leases = leases.to_owned();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let heard: Heard = Arc::default();
    let kept = Arc::clone(&heard);
    std::thread::spawn(move || {
        let mut started: Vec<String> = Vec::new();
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let (mut len, mut auth) = (0usize, None);
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                let (k, v) = line.split_once(':').unwrap();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap(),
                    "authorization" => auth = Some(v.trim().to_owned()),
                    _ => {}
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            let at: Vec<&str> = first.split(' ').take(2).collect();
            let at = at.join(" ");
            kept.lock()
                .unwrap()
                .push((at.clone(), auth.clone(), body.clone()));
            let (code, answer) = match at.as_str() {
                "POST /rig-test/start" if auth.as_deref() != Some(&format!("Bearer {TOKEN}")) => {
                    (401, r#"{"error": "no valid token"}"#.to_owned())
                }
                "POST /rig-test/start" => {
                    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                    let venue = v["venue"].as_str().unwrap().to_owned();
                    if started.contains(&venue) {
                        (409, format!(r#"{{"error": "a {venue} rig test runs already"}}"#))
                    } else {
                        started.push(venue.clone());
                        (202, format!(r#"{{"id": "{venue}-1"}}"#))
                    }
                }
                "GET /rig-test.json" => (
                    200,
                    [r#"{"running": [
                        {"id": "pp-1", "venue": "pp", "minutes": 10, "started": "2026-12-18T18:30:00Z"},
                        {"id": "snv-4", "venue": "snv", "minutes": 10, "started": "2026-12-18T18:31:00Z"}],
                       "runs": [
                        {"id": "snv-3", "venue": "snv", "minutes": 10, "started": "2026-12-18T17:00:00Z",
                         "ended": "2026-12-18T17:10:30Z", "verdict": "pass", "steps": []},
                        {"id": "pp-0", "venue": "pp", "minutes": 10, "started": "2026-12-18T16:00:00Z",
                         "ended": "2026-12-18T16:10:30Z", "verdict": "fail",
                         "steps": [{"step": "readiness", "ok": false, "lines": ["resolume-pp off: not answering"]}]}]"#,
                     &leases, "}"].concat(),
                ),
                p if p.starts_with("POST /rig-change/")
                    && auth.as_deref() != Some(&format!("Bearer {TOKEN}")) =>
                {
                    (401, r#"{"error": "unauthorized"}"#.to_owned())
                }
                "POST /rig-change/take" if body.contains("strih-pp") => (
                    409,
                    r#"{"error": "held by o/quick: a soak"}"#.to_owned(),
                ),
                "POST /rig-change/take" => (
                    200,
                    r#"{"lease": "0123abcd", "until": "2027-01-02T10:05:00Z"}"#.to_owned(),
                ),
                "POST /rig-change/give" => (200, r#"{"given": true}"#.to_owned()),
                _ => (404, r#"{"error": "not found"}"#.to_owned()),
            };
            let _ = write!(
                c,
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (addr, heard)
}

/// A rig server that gives every start one answer; what the starts sent.
fn rig_server_saying(code: u16, answer: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = Arc::clone(&heard);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            kept.lock().unwrap().push(String::from_utf8(body).unwrap());
            let _ = write!(
                c,
                "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (addr, heard)
}

/// An address nothing listens on: a port bound, then let go.
pub fn nobody() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().to_string()
}

/// The box's token file, as provisioned: `0640`.
pub fn token_file(dir: &tempfile::TempDir) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let f = dir.path().join("rig-test.token");
    std::fs::write(&f, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
    f
}

fn shared_for(url: &str, token: &std::path::Path) -> mcontrol::Shared {
    let cfg = Config::parse(&format!(
        "web_dir = \"d\"\n[rig_test]\nurl = \"http://{url}\"\nvenue = \"pp\"\ntoken_file = \"{}\"\n",
        token.display()
    ))
    .unwrap();
    mcontrol::Shared {
        rigtest: Arc::new(mcontrol::rigtest::RigTest::new(cfg.rig_test)),
        ..off()
    }
}

async fn tests_now(shared: mcontrol::Shared) -> rt::Tests {
    let d = web();
    let res = app(d.path(), shared)
        .oneshot(Request::get("/api/rigtest").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

async fn start(shared: mcontrol::Shared, minutes: u32) -> rt::Reply {
    let (status, body) = post_as_op(
        shared,
        "/api/rigtest/start",
        &format!(r#"{{"minutes": {minutes}}}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

async fn check(shared: mcontrol::Shared) -> rt::Reply {
    let (status, body) = post_as_op(shared, "/api/rigtest/start", r#"{"kind": "check"}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

fn rig_entries(shared: &mcontrol::Shared) -> Vec<mcontrol_api::ChangeEntry> {
    let mut e = shared.changes.list().unwrap();
    e.retain(|e| e.kind == "rig-test");
    e
}

#[tokio::test]
async fn a_box_without_a_rig_test_says_so_in_a_200_and_logs_the_start_refused() {
    let shared = off();
    let now = tests_now(shared.clone()).await;
    assert_eq!(now.venue, None);
    assert_eq!(now.error.as_deref(), Some("no rig test on this box"));
    let r = start(shared.clone(), 10).await;
    assert_eq!(
        (r.ok, r.message.as_str()),
        (false, "no rig test on this box")
    );
    let logged = rig_entries(&shared);
    assert_eq!(logged.len(), 1);
    assert!(!logged[0].ok);
    assert_eq!(logged[0].user, "op@example.com");
    assert_eq!(logged[0].rx_device, "this box");
    assert_eq!(logged[0].name_asked.as_deref(), Some("10 min"));
}

#[test]
fn rig_test_in_the_config_is_checked_at_load() {
    let ok = Config::parse(
        "web_dir = \"d\"\n[rig_test]\nurl = \"http://100.104.8.125:8890\"\nvenue = \"pp\"\ntoken_file = \"/etc/mcontrol/rig-test.token\"\n",
    )
    .unwrap();
    let r = ok.rig_test.unwrap();
    assert_eq!(
        (r.url.as_str(), r.venue.as_str()),
        ("http://100.104.8.125:8890", "pp")
    );
    assert_eq!(Config::parse("web_dir = \"d\"").unwrap().rig_test, None);
    for bad in [
        // A path after the host would send the token elsewhere.
        "url = \"http://h:1/rig\"\nvenue = \"pp\"\ntoken_file = \"/t\"",
        "url = \"http://h:1\"\nvenue = \"PP\"\ntoken_file = \"/t\"",
        "url = \"http://h:1\"\nvenue = \"pp\"\ntoken_file = \"t\"",
        "url = \"http://h:1\"\nvenue = \"pp\"",
        "url = \"http://h:1\"\nvenue = \"pp\"\ntoken_file = \"/t\"\ntoken = \"x\"",
    ] {
        assert!(
            Config::parse(&format!("web_dir = \"d\"\n[rig_test]\n{bad}\n")).is_err(),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn a_start_goes_to_the_rig_server_with_the_venue_and_the_token_and_is_logged() {
    let (url, heard) = rig_server();
    let dir = tempfile::tempdir().unwrap();
    let token = token_file(&dir);
    let shared = shared_for(&url, &token);

    let r = start(shared.clone(), 10).await;
    assert_eq!(
        r,
        rt::Reply {
            ok: true,
            id: Some("pp-1".into()),
            message: "started pp-1".into(),
        }
    );
    {
        let h = heard.lock().unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].0, "POST /rig-test/start");
        assert_eq!(h[0].1.as_deref(), Some(format!("Bearer {TOKEN}").as_str()));
        let body: serde_json::Value = serde_json::from_str(&h[0].2).unwrap();
        assert_eq!(body, serde_json::json!({"venue": "pp", "minutes": 10}));
    }
    // One of the venue runs: the rig server's refusal, in its words.
    let again = start(shared.clone(), 20).await;
    assert!(!again.ok);
    assert_eq!(
        again.message,
        "refused by the rig server: HTTP 409: a pp rig test runs already"
    );

    // Others may read the token file: nothing is sent.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o644)).unwrap();
    let open = start(shared.clone(), 10).await;
    assert!(!open.ok);
    assert!(
        open.message.contains("may be read by others"),
        "{}",
        open.message
    );
    // No token file: nothing is sent either.
    std::fs::remove_file(&token).unwrap();
    let gone = start(shared.clone(), 10).await;
    assert!(!gone.ok);
    assert!(
        gone.message.starts_with("not started: token file "),
        "{}",
        gone.message
    );
    // Minutes out of range: refused unsent.
    let zero = start(shared.clone(), 0).await;
    assert_eq!(
        zero.message,
        "not started: a rig test runs 1 to 120 minutes, not 0"
    );
    assert_eq!(
        heard.lock().unwrap().len(),
        2,
        "only the two starts with a token went out"
    );

    // Every start is in Changes, who asked, the minutes, the id; never the
    // token.
    let logged = rig_entries(&shared);
    assert_eq!(logged.len(), 5);
    let ok: Vec<_> = logged.iter().filter(|e| e.ok).collect();
    assert_eq!(ok.len(), 1);
    assert_eq!(
        (
            ok[0].what.as_str(),
            ok[0].rx_device.as_str(),
            ok[0].name_asked.as_deref(),
            ok[0].name_after.as_deref(),
            ok[0].user.as_str()
        ),
        (
            "start",
            "pp",
            Some("10 min"),
            Some("pp-1"),
            "op@example.com"
        )
    );
    let text = serde_json::to_string(&logged).unwrap();
    assert!(!text.contains(TOKEN));
    assert!(text.contains("HTTP 409: a pp rig test runs already"));

    // The runs read back: this venue's only.
    let now = tests_now(shared).await;
    assert_eq!(now.venue.as_deref(), Some("pp"));
    assert_eq!(now.error, None);
    let running: Vec<&str> = now.running.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(running, ["pp-1"]);
    let runs: Vec<&str> = now.runs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(runs, ["pp-0"]);
    assert_eq!(now.runs[0].verdict, "fail");
    assert_eq!(
        now.runs[0].steps[0].lines,
        ["resolume-pp off: not answering"]
    );
    assert_eq!(now.runs[0].ended, Some(1_797_610_230));
    // And who holds this venue, never another's holder.
    assert_eq!(
        (now.lease, now.lease_error),
        (
            Some(vec![rt::Holder {
                repo: Some("o/restream".into()),
                run_id: Some("41".into()),
                job: Some("e2e".into()),
                reason: Some("a soak".into()),
                since: Some(1_797_609_600),
                until: Some(1_797_610_230),
                declared_hold_s: Some(630),
                overdue: true,
                stale: true,
                resources: vec!["strih-pp".into()],
            }]),
            None
        )
    );
}

#[tokio::test]
async fn a_rig_server_that_does_not_say_the_lease_keeps_the_runs_and_is_never_free() {
    let dir = tempfile::tempdir().unwrap();
    for (leases, why) in [
        ("", "the rig server does not say it"),
        (
            r#", "leases_error": "the rig server could not read the lease""#,
            "the rig server could not read the lease",
        ),
    ] {
        let (url, _) = rig_server_with(leases);
        let now = tests_now(shared_for(&url, &token_file(&dir))).await;
        assert_eq!((now.error, now.runs.len()), (None, 1));
        assert_eq!((now.lease, now.lease_error.as_deref()), (None, Some(why)));
    }
}

#[tokio::test]
async fn a_check_is_sent_without_minutes_and_logged_as_one() {
    let (url, heard) = rig_server_saying(202, r#"{"id": "pp-c1"}"#);
    let dir = tempfile::tempdir().unwrap();
    let shared = shared_for(&url, &token_file(&dir));
    let r = check(shared.clone()).await;
    assert_eq!((r.ok, r.message.as_str()), (true, "started pp-c1"));
    let sent: serde_json::Value = serde_json::from_str(&heard.lock().unwrap()[0]).unwrap();
    assert_eq!(sent, serde_json::json!({"venue": "pp", "kind": "check"}));
    let logged = rig_entries(&shared);
    assert_eq!(logged.len(), 1);
    let e = &logged[0];
    assert_eq!((e.what.as_str(), e.rx_device.as_str()), ("check", "pp"));
    assert_eq!((e.ok, e.user.as_str()), (true, "op@example.com"));
    assert_eq!(e.name_asked, None);
    assert_eq!(e.name_after.as_deref(), Some("pp-c1"));
}

#[tokio::test]
async fn the_cameras_put_back_is_sent_and_logged_as_that_and_an_older_rig_server_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let wrong = r#"{"input": "JXS cam4 src", "was": {"camera": 7, "port": 7007, "sender": null}, "from": "cam7, port 7007, sender not read", "to": "cam4, port 7004, cam4's sender"}"#;
    let back = &format!(r#"{{"kind": "cameras", "inputs": [{wrong}]}}"#);
    let wrong: serde_json::Value = serde_json::from_str(wrong).unwrap();
    let (url, heard) = rig_server_saying(202, r#"{"id": "pp-b1"}"#);
    let shared = shared_for(&url, &token_file(&dir));
    let (_, body) = post_as_op(shared.clone(), "/api/rigtest/start", back).await;
    let r: rt::Reply = serde_json::from_str(&body).unwrap();
    assert_eq!((r.ok, r.message.as_str()), (true, "started pp-b1"));
    let sent: serde_json::Value = serde_json::from_str(&heard.lock().unwrap()[0]).unwrap();
    assert_eq!(
        sent,
        serde_json::json!({"venue": "pp", "kind": "cameras", "inputs": [wrong]})
    );
    // Without a list nothing is sent.
    let (_, body) = post_as_op(
        shared.clone(),
        "/api/rigtest/start",
        r#"{"kind": "cameras"}"#,
    )
    .await;
    assert!(body.contains("not started: no input to put back"), "{body}");
    assert_eq!(heard.lock().unwrap().len(), 1);
    let mut logged = rig_entries(&shared);
    logged.retain(|e| e.ok);
    assert_eq!(logged.len(), 1);
    assert_eq!(
        (logged[0].what.as_str(), logged[0].name_asked.as_deref()),
        (
            "cameras",
            Some(
                "JXS cam4 src: cam7, port 7007, sender not read \u{2192} cam4, port 7004, cam4's sender"
            )
        )
    );
    assert_eq!(logged[0].user, "op@example.com");

    let (url, _) = rig_server_saying(400, r#"{"error": "kind must be one of: test, check"}"#);
    let shared = shared_for(&url, &token_file(&dir));
    let (_, body) = post_as_op(shared.clone(), "/api/rigtest/start", back).await;
    let r: rt::Reply = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (r.ok, r.message.as_str()),
        (
            false,
            "not started: the rig server cannot put cameras back yet"
        )
    );
    assert!(!rig_entries(&shared)[0].ok);
}

#[tokio::test]
async fn a_rig_server_from_before_the_checks_starts_nothing_and_that_is_said() {
    let (url, _) = rig_server_saying(
        400,
        r#"{"error": "minutes must be a whole number from 1 to 30"}"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let shared = shared_for(&url, &token_file(&dir));
    let r = check(shared.clone()).await;
    assert!(!r.ok);
    assert_eq!(r.message, "not started: the rig server has no check yet");
    // A test it refuses keeps the rig server's own words.
    let t = start(shared.clone(), 40).await;
    assert!(t.message.contains("HTTP 400: minutes must be"), "{t:?}");
    assert_eq!(rig_entries(&shared).len(), 2);
}

#[tokio::test]
async fn a_rig_server_that_does_not_answer_is_said_in_a_200() {
    let dir = tempfile::tempdir().unwrap();
    let shared = shared_for(&nobody(), &token_file(&dir));
    let now = tests_now(shared.clone()).await;
    assert_eq!(now.venue.as_deref(), Some("pp"));
    assert!(now.running.is_empty() && now.runs.is_empty());
    assert_eq!(now.lease, None, "not read, never free");
    let e = now.error.unwrap();
    assert!(e.starts_with("the rig server did not answer: "), "{e}");
    let r = start(shared, 10).await;
    assert!(!r.ok);
    assert!(
        r.message
            .starts_with("not started: the rig server did not answer: "),
        "{}",
        r.message
    );
}
