//! `/api/may-change` over HTTP (#478): a computer asks whether it may change
//! now, takes itself for some minutes through the rig server's lease, and
//! gives itself back.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mcontrol::history::unix_now;
use mcontrol::{Config, Shared, app};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tower::ServiceExt;

use crate::common::{off, post_as_op, web};
use crate::http_rigtest::{Heard, TOKEN, nobody, rig_server_with, token_file};

fn rfc(unix: i64) -> String {
    let t = OffsetDateTime::from_unix_timestamp(unix).unwrap();
    t.format(&Rfc3339).unwrap()
}

/// Poprad's box with two of its computers, its rig server at `url`.
fn hall(url: &str, dir: &tempfile::TempDir) -> Shared {
    let cfg = Config::parse(&format!(
        "web_dir = \"d\"\n[rig_test]\nurl = \"http://{url}\"\nvenue = \"pp\"\ntoken_file = \"{}\"\n\
         [rig_test.computers]\nstream-pp = \"stream-pp\"\nstrih-pp = \"strih-pp\"\ncam4 = \"pp-cams\"\n",
        token_file(dir).display()
    ))
    .unwrap();
    Shared {
        rigtest: Arc::new(mcontrol::rigtest::RigTest::new(cfg.rig_test)),
        ..off()
    }
}

/// A rig server whose venue has the cameras held for ten minutes more and
/// the stream computer booked in three hours.
fn busy() -> (String, Heard, i64) {
    let now = unix_now();
    let (url, heard) = rig_server_with(&format!(
        r#", "leases": {{"pp": {{
            "holders": [{{"repo": "o/soak", "reason": "a soak", "acquired_at": "{}", "expected_release_at": "{}",
                "declared_hold_s": 660, "overdue": false, "stale": false, "resources": ["pp-cams"]}}],
            "next": [{{"repo": "o/night", "reason": "its release", "from": "{}", "until": "{}",
                "resources": ["stream-pp"]}}]}}}}"#,
        rfc(now - 60),
        rfc(now + 600),
        rfc(now + 3 * 3600),
        rfc(now + 4 * 3600)
    ));
    (url, heard, now)
}

async fn ask(s: &Shared, computer: &str) -> (StatusCode, Value) {
    let dir = web();
    let uri = format!("/api/may-change/{computer}");
    let res = app(dir.path(), s.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

async fn post(s: &Shared, what: &str, body: Value) -> (StatusCode, Value) {
    let uri = format!("/api/may-change/{what}");
    let (status, text) = post_as_op(s.clone(), &uri, &body.to_string()).await;
    (status, serde_json::from_str(&text).unwrap())
}

fn vswitcher(minutes: i64) -> Value {
    json!({"minutes": minutes, "who": "o/boxes", "reason": "vswitcher 1.14.4"})
}

#[tokio::test]
async fn a_free_computer_takes_itself_and_gives_itself_back() {
    let (url, heard, now) = busy();
    let dir = tempfile::tempdir().unwrap();
    let s = hall(&url, &dir);
    let (status, a) = ask(&s, "stream-pp").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (
            &a["computer"],
            &a["may"],
            &a["why"],
            &a["until"],
            &a["hold"]
        ),
        (
            &json!("stream-pp"),
            &json!(true),
            &Value::Null,
            &json!(now + 3 * 3600),
            &Value::Null
        )
    );

    let (status, took) = post(&s, "stream-pp/take", vswitcher(5)).await;
    assert_eq!(status, StatusCode::OK, "{took}");
    assert_eq!(took, json!({"lease": "0123abcd", "until": 1_798_884_300}));
    let (at, auth, body) = heard.lock().unwrap().last().unwrap().clone();
    assert_eq!(at, "POST /rig-change/take");
    assert_eq!(auth.as_deref(), Some(format!("Bearer {TOKEN}").as_str()));
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({"venue": "pp", "part": "stream-pp", "computer": "stream-pp", "minutes": 5,
               "who": "o/boxes", "reason": "vswitcher 1.14.4"})
    );
    let (status, gave) = post(&s, "give", json!({"lease": "0123abcd"})).await;
    assert_eq!((status, gave), (StatusCode::OK, json!({"given": true})));
    let (at, _, body) = heard.lock().unwrap().last().unwrap().clone();
    assert_eq!(at, "POST /rig-change/give");
    assert_eq!(body, r#"{"lease":"0123abcd"}"#);

    let logged = s.changes.list().unwrap();
    assert_eq!(logged.len(), 1);
    let e = &logged[0];
    assert_eq!(
        (e.kind.as_str(), e.rx_label.as_str(), e.ok),
        ("computer", "stream-pp", true)
    );
    assert_eq!(e.name_asked.as_deref(), Some("vswitcher 1.14.4"));
    assert_eq!(e.message, "o/boxes for 5 min");
}

#[tokio::test]
async fn what_is_in_the_way_is_said_and_nothing_is_taken() {
    let (url, heard, now) = busy();
    let dir = tempfile::tempdir().unwrap();
    let s = hall(&url, &dir);
    let (status, a) = ask(&s, "cam4").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&a["may"], &a["why"]),
        (&json!(false), &json!("held by o/soak: a soak"))
    );
    assert_eq!(a["until"], json!(now + 600));
    assert_eq!(a["hold"]["who"], "o/soak");
    let why = json!({"why": "held by o/soak: a soak", "until": now + 600});
    assert_eq!(
        post(&s, "cam4/take", vswitcher(5)).await,
        (StatusCode::CONFLICT, why)
    );
    for minutes in [0, 16] {
        let (status, _) = post(&s, "stream-pp/take", vswitcher(minutes)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for (status, a) in [
        ask(&s, "cam5").await,
        post(&s, "cam5/take", vswitcher(5)).await,
    ] {
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(a["why"], "no computer \"cam5\" here");
    }
    let asked = |h: &Heard| {
        h.lock()
            .unwrap()
            .iter()
            .any(|(at, ..)| at.contains("change"))
    };
    assert!(!asked(&heard), "no hold was asked for");
    // Free as read, taken by another a moment later.
    let (status, a) = post(&s, "strih-pp/take", vswitcher(5)).await;
    assert_eq!(
        (status, &a["why"]),
        (StatusCode::CONFLICT, &json!("held by o/quick: a soak"))
    );
    assert_eq!(s.changes.list().unwrap().len(), 0);

    // An event on every day, so that one runs or is near whenever this test
    // runs.
    for day in mcontrol_api::weekday_words() {
        let event =
            json!({"slot": day, "events": [{"from": "00:00", "to": "23:59", "name": "a feast"}]});
        let (status, text) = post_as_op(s.clone(), "/api/events", &event.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{text}");
    }
    let (_, a) = ask(&s, "stream-pp").await;
    assert_eq!(a["may"], json!(false));
    assert!(a["why"].as_str().unwrap().contains("event"), "{a}");
    assert_eq!(
        post(&s, "stream-pp/take", vswitcher(1)).await.0,
        StatusCode::CONFLICT
    );
}

/// The booked computer of `busy`, its booking running now: only its owner's
/// updater gets it, until the booking ends (#484).
#[tokio::test]
async fn booked_hours_are_a_yes_for_the_updater_they_are_for() {
    let now = unix_now();
    let (url, heard) = rig_server_with(&format!(
        r#", "leases": {{"pp": {{"holders": [], "next": [{{"repo": "o/boxes", "reason": "its release",
            "from": "{}", "until": "{}", "resources": ["stream-pp"]}}]}}}}"#,
        rfc(now - 60),
        rfc(now + 3600)
    ));
    let dir = tempfile::tempdir().unwrap();
    let s = hall(&url, &dir);
    for (by, may) in [
        ("?who=o/boxes", true),
        ("?who=o%2Fboxes", true),
        ("?who=o/soak", false),
        ("?who=", false),
        ("", false),
    ] {
        let (status, a) = ask(&s, &format!("stream-pp{by}")).await;
        assert_eq!(
            (status, &a["may"]),
            (StatusCode::OK, &json!(may)),
            "{by} {a}"
        );
        assert_eq!(a["until"], json!(now + 3600), "{by}");
    }
    let soak = json!({"minutes": 5, "who": "o/soak", "reason": "a soak"});
    let (status, a) = post(&s, "stream-pp/take", soak).await;
    assert_eq!(
        (status, &a["why"]),
        (StatusCode::CONFLICT, &json!("booked by o/boxes"))
    );
    let (status, took) = post(&s, "stream-pp/take", vswitcher(5)).await;
    assert_eq!(status, StatusCode::OK, "{took}");
    let (at, ..) = heard.lock().unwrap().last().unwrap().clone();
    assert_eq!(at, "POST /rig-change/take");
}

#[tokio::test]
async fn what_does_not_read_is_never_a_free_computer() {
    let dir = tempfile::tempdir().unwrap();
    // Nobody there (Poprad's line to dev1 is down), a list without the
    // lease, and a lease the rig server itself cannot read.
    let old = rig_server_with("").0;
    let torn = rig_server_with(r#", "leases_error": "the rig server could not read the lease""#).0;
    for (url, says) in [
        (nobody(), "the rig server did not answer"),
        (old, "the rig server does not say it"),
        (torn, "could not read the lease"),
    ] {
        let s = hall(&url, &dir);
        for (status, a) in [
            ask(&s, "stream-pp").await,
            post(&s, "stream-pp/take", vswitcher(5)).await,
        ] {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert!(a["why"].as_str().unwrap().contains(says), "{a}");
        }
    }
    // A box with no rig test has no computers.
    assert_eq!(ask(&off(), "stream-pp").await.0, StatusCode::NOT_FOUND);
    let (status, _) = post(&off(), "give", json!({"lease": "x"})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}
