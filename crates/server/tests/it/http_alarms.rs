//! `GET /api/alarms` over HTTP (#259 step 5): what the box's own judge
//! found wrong during a production, the open ones and those of the last
//! days; and `[alarms]` as the config takes it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mcontrol::alarms::{Alarms, Judge};
use mcontrol::history::unix_now;
use mcontrol::{Config, Shared, app};
use mcontrol_api as api;
use tower::ServiceExt;

use crate::common::{off, post_as_op, web};

/// A rig service on loopback (an external network service: a test double is
/// allowed) that says a production runs.
fn restreamer() -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let body = r#"{"app": "restreamer", "health": "ok", "event_live": true}"#;
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let _ = write!(
                c,
                "HTTP/1.1 200 X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    addr
}

async fn get(shared: Shared) -> (serde_json::Value, api::Alarms) {
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/alarms").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let a = serde_json::from_value(v.clone()).unwrap();
    (v, a)
}

/// Whether `GET /api/readiness` says the event set is due (#345).
async fn due(shared: Shared) -> bool {
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/readiness").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice::<api::Readiness>(&body).unwrap().due
}

fn row(key: &str, start: i64, end: i64) -> api::Alarm {
    api::Alarm {
        key: key.into(),
        words: format!("{key} wrong"),
        last: format!("{key} wrong"),
        project: "obs".into(),
        start,
        end: Some(end),
        reason: Some("over".into()),
        production: api::Production::On,
        read: None,
    }
}

#[tokio::test]
async fn the_open_alarms_and_those_of_the_last_days_newest_first() {
    let service = restreamer();
    let cfg = Config::parse(&format!(
        "web_dir = \"d\"\n[[services]]\naddress = \"{service}\"\n\
         [[event]]\nname = \"stage display\"\ndevice = \"stage-tv\"\n\
         [alarms]\nproduction = {{ service = \"{service}\", pointer = \"/event_live\", equals = true }}\n"
    ))
    .unwrap();
    let ids = mcontrol::services::check(&cfg.services).unwrap();
    let services = Arc::new(mcontrol::services::Services::new(&ids));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    mcontrol::services::start(Arc::clone(&services), Arc::clone(&stop));
    for _ in 0..100 {
        if services.snapshot(Instant::now())[0].health.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let alarms = cfg.alarms.clone().unwrap();
    let shared = Shared {
        services,
        readiness: Arc::new(mcontrol::readiness::Event::new(cfg.event.clone())),
        alarms: Arc::new(Alarms::new(cfg.alarms, None)),
        ..off()
    };
    // Before the judge's first look.
    let (v, a) = get(shared.clone()).await;
    assert_eq!((a.production, a.judged_s), (None, None));
    assert!(v["production"].is_null());
    assert!(!due(shared.clone()).await);

    let now = unix_now();
    let day = 86_400;
    for a in [
        row("old", now - 9 * day, now - 8 * day),
        row("first", now - 9 * day, now - 2 * day),
        row("second", now - day, now - 60),
    ] {
        let opened = api::Alarm {
            end: None,
            reason: None,
            ..a.clone()
        };
        shared.history.open_alarm(&opened).unwrap();
        shared.history.end_alarm(&a).unwrap();
    }
    // The looks of 65 s, their times given in.
    let begun = Instant::now();
    let mut judge = Judge::new(alarms, begun);
    for up in (0..=65).step_by(5) {
        let at = begun + Duration::from_secs(up);
        judge.look(&shared, at, now + i64::try_from(up).unwrap());
    }
    let (v, a) = get(shared.clone()).await;
    assert_eq!(a.production, Some(api::Production::On));
    assert!(due(shared.clone()).await);
    assert!(a.judged_s.is_some());
    assert_eq!(a.open.len(), 1, "{v}");
    assert_eq!(v["open"][0]["key"], "event:stage display");
    assert_eq!(
        v["open"][0]["words"],
        "stage display off: Dante discovery does not run: no Dante interface"
    );
    assert_eq!(v["open"][0]["project"], "dcontroller");
    assert_eq!(v["open"][0]["start"], now);
    assert!(v["open"][0]["end"].is_null());
    assert_eq!(v["open"][0]["read"]["target"], "stage-tv");
    let ended: Vec<&str> = a.ended.iter().map(|a| a.key.as_str()).collect();
    assert_eq!(ended, ["second", "first"], "the last 7 days");
    assert_eq!(a.ended[0], row("second", now - day, now - 60));
    assert_eq!(a.error, None);
}

#[tokio::test]
async fn a_box_with_no_alarms_in_its_config_judges_nothing_and_says_so() {
    let (_, a) = get(off()).await;
    assert_eq!(a, api::Alarms::default());
    // The list is read, never written from outside.
    let (status, _) = post_as_op(off(), "/api/alarms", "{}").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[test]
fn the_configs_production_is_checked_as_an_event_entry_is() {
    let cfg = |alarms: &str| {
        Config::parse(&format!(
            "web_dir = \"d\"\n[[services]]\naddress = \"10.0.0.24:8910\"\n{alarms}\n"
        ))
        .map(|c| c.alarms)
        .map_err(|e| e.to_string())
    };
    assert_eq!(cfg("").unwrap(), None);
    let a =
        cfg("[alarms]\nproduction = { service = \"10.0.0.24:8910\", pointer = \"/event_live\" }")
            .unwrap()
            .unwrap();
    assert_eq!(a.production.pointer, "/event_live");
    for (alarms, why) in [
        ("[alarms]", "missing field `production`"),
        (
            "[alarms]\nproduction = { service = \"10.0.0.24:8910\" }",
            "missing field `pointer`",
        ),
        (
            "[alarms]\nproduction = { service = \"10.0.0.25:8910\", pointer = \"/event_live\" }",
            "service 10.0.0.25:8910 is not in [[services]]",
        ),
        (
            "[alarms]\nproduction = { service = \"10.0.0.24:8910\", pointer = \"event_live\" }",
            "names no field",
        ),
        (
            "[alarms]\nproduction = { service = \"10.0.0.24:8910\", pointer = \"/x\", min = 3 }",
            "unknown field `min`",
        ),
    ] {
        let e = cfg(alarms).unwrap_err();
        assert!(e.contains(why), "{alarms}: {e}");
    }
}

// #406: a program that works under a lock stops when the locks give no
// answer for 10 s, and a deploy restarts the server. They answer as soon as
// the production's service has, not with the judge's next look 5 s later.
#[tokio::test]
async fn the_locks_answer_a_moment_after_a_start() {
    let service = restreamer();
    let cfg = Config::parse(&format!(
        "web_dir = \"d\"\n[[services]]\naddress = \"{service}\"\n\
         [[lock]]\nid = \"band-live\"\nname = \"Band Ableton\"\n\
         [alarms]\nproduction = {{ service = \"{service}\", pointer = \"/event_live\", equals = false }}\n"
    ))
    .unwrap();
    let ids = mcontrol::services::check(&cfg.services).unwrap();
    let shared = Shared {
        services: Arc::new(mcontrol::services::Services::new(&ids)),
        alarms: Arc::new(Alarms::new(cfg.alarms, None)),
        locks: Arc::new(cfg.lock.clone()),
        ..off()
    };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let begun = Instant::now();
    mcontrol::services::start(Arc::clone(&shared.services), Arc::clone(&stop));
    mcontrol::alarms::start(shared.clone(), Arc::clone(&stop));
    let answered = loop {
        let dir = tempfile::tempdir().unwrap();
        let res = app(dir.path(), shared.clone())
            .oneshot(Request::get("/api/locks").body(Body::empty()).unwrap())
            .await
            .unwrap();
        if res.status() == StatusCode::OK || begun.elapsed() > Duration::from_secs(8) {
            break begun.elapsed();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(answered < Duration::from_secs(3), "{answered:?}");
}
