//! `GET /api/readiness` over HTTP (#294): the box's event set judged by
//! the reads the server makes, each entry ok / off / idle with why, in the
//! config's order.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dcontroller::{Config, app};
use http_body_util::BodyExt;
use tower::ServiceExt;

use crate::common::{off, post_as_op, web};

/// A rig service under contract v2 on loopback (an external network
/// service: a test double is allowed), healthy and on.
fn display() -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let body = r#"{"app": "presenter", "health": "ok", "problems": [], "contract": 2,
        "state": "on", "layout": "api-ambient"}"#;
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
                "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    addr
}

/// An address nothing listens on: a port bound, then let go.
fn nobody() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().to_string()
}

#[tokio::test]
async fn the_event_set_is_judged_by_name_in_the_configs_order_with_why() {
    let (shown, down) = (display(), nobody());
    let cfg = Config::parse(&format!(
        "web_dir = \"d\"\n\
         [[services]]\naddress = \"{shown}\"\n[[services]]\naddress = \"{down}\"\n\
         [[event]]\nname = \"stage display\"\nservice = \"{shown}\"\npointer = \"/layout\"\nequals = \"api-ambient\"\n\
         [[event]]\nname = \"shading notebook\"\nservice = \"{shown}\"\npointer = \"/panels/grading-pp/live\"\n\
         [[event]]\nname = \"vestibule TV\"\nservice = \"{down}\"\n\
         [[event]]\nname = \"resolume-pp\"\ndevice = \"songplayer-pp\"\n\
         [[event]]\nname = \"strih\"\nvideo = \"strih-pp\"\n\
         [[event]]\nname = \"resolume-pp graphics\"\nvideo_line = \"ndi:strih-pp:CG-obs\"\n"
    ))
    .unwrap();
    let ids = dcontroller::services::check(&cfg.services).unwrap();
    let services = Arc::new(dcontroller::services::Services::new(&ids));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    dcontroller::services::start(Arc::clone(&services), Arc::clone(&stop));
    let read = || {
        let all = services.snapshot(Instant::now());
        all.iter().any(|s| s.health.is_some())
            && all.iter().all(|s| {
                s.age_s.is_some() || s.error.as_deref() != Some(dcontroller_api::service::NOT_ASKED)
            })
    };
    for _ in 0..100 {
        if read() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(read(), "the stand-ins were not read");
    // The strih answers; its NDI input from resolume-pp is reported with
    // no frames in its newest read (the source switched off).
    let video = dcontroller::video::Latest::default();
    {
        let mut st = video.write().unwrap();
        st.nodes.push((
            dcontroller_api::VideoNode {
                name: "strih-pp".into(),
                kind: "obs".into(),
                ..dcontroller_api::VideoNode::default()
            },
            Some(Instant::now()),
        ));
        st.conns.insert(
            "ndi:strih-pp:CG-obs".into(),
            dcontroller::video::Seen {
                node: "strih-pp".into(),
                conn: dcontroller::video::ConnRead {
                    id: "ndi:strih-pp:CG-obs".into(),
                    kind: "ndi".into(),
                    direction: "in".into(),
                    sink_input: "CG-obs".into(),
                    ..dcontroller::video::ConnRead::default()
                },
                at: Instant::now(),
                received: Some(0),
            },
        );
    }
    let shared = dcontroller::Shared {
        services: Arc::clone(&services),
        video,
        readiness: Arc::new(dcontroller::readiness::Event::new(cfg.event.clone())),
        ..off()
    };
    let d = web();
    let res = app(d.path(), shared)
        .oneshot(Request::get("/api/readiness").body(Body::empty()).unwrap())
        .await
        .unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let items = v["items"].as_array().unwrap();
    let row = |i: usize| {
        (
            items[i]["name"].as_str().unwrap(),
            items[i]["state"].as_str().unwrap(),
            items[i]["why"].as_str().unwrap(),
        )
    };
    assert_eq!(items.len(), 6);
    assert_eq!(row(0), ("stage display", "ok", "answers, health ok"));
    assert_eq!(items[0]["read"]["kind"], "service");
    assert_eq!(items[0]["read"]["target"], shown.as_str());
    assert_eq!(items[0]["read"]["pointer"], "/layout");
    assert_eq!(
        row(1),
        (
            "shading notebook",
            "idle",
            "/panels/grading-pp/live is not in its status"
        )
    );
    let (name, state, why) = row(2);
    assert_eq!((name, state), ("vestibule TV", "off"));
    assert!(why.starts_with("no answer: "), "{why}");
    assert_eq!(items[3]["read"]["kind"], "device");
    assert!(
        row(3).2.starts_with("Dante discovery does not run"),
        "{:?}",
        row(3)
    );
    assert_eq!(row(3).1, "off");
    assert_eq!(row(4), ("strih", "ok", "answers"));
    assert_eq!(items[4]["read"]["kind"], "video");
    assert_eq!(
        row(5),
        (
            "resolume-pp graphics",
            "idle",
            "no frames received in the newest read"
        )
    );
    assert_eq!(items[5]["read"]["kind"], "video_line");
    assert!(items[5]["read"].get("pointer").is_none());
    // The typed answer reads back whole.
    let r: dcontroller_api::Readiness = serde_json::from_slice(&body).unwrap();
    let not_ok: Vec<&str> = r.not_ok().map(|i| i.name.as_str()).collect();
    assert_eq!(
        not_ok,
        [
            "shading notebook",
            "vestibule TV",
            "resolume-pp",
            "resolume-pp graphics"
        ]
    );
}

/// #345, #386: a set not ready is red on the page only when the venue is to
/// be ready: here while the plan has an event today, midnight to midnight on
/// every day of the week, whatever day the test runs on.
#[tokio::test]
async fn the_set_is_due_on_the_day_of_an_event_of_the_plan_with_no_production() {
    let cfg =
        Config::parse("web_dir = \"d\"\n[[event]]\nname = \"amp\"\ndevice = \"amp\"\n").unwrap();
    for planned in [true, false] {
        let shared = dcontroller::Shared {
            readiness: Arc::new(dcontroller::readiness::Event::new(cfg.event.clone())),
            ..off()
        };
        let all_day = dcontroller_api::EventTimes {
            from: "00:00".into(),
            to: "00:00".into(),
            name: String::new(),
        };
        for day in dcontroller_api::weekday_words().iter().filter(|_| planned) {
            let every = dcontroller_api::EventSet {
                slot: (*day).into(),
                events: Some(vec![all_day.clone()]),
            };
            shared.history.set_events(&every, 0, "op").unwrap();
        }
        let d = web();
        let res = app(d.path(), shared)
            .oneshot(Request::get("/api/readiness").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let r: dcontroller_api::Readiness = serde_json::from_slice(&body).unwrap();
        assert_eq!(r.due, planned);
        // Judged the same either way.
        assert_eq!(r.items[0].state, dcontroller_api::ReadyState::Off);
    }
}

/// The days are the plan's alone (#386): the key that named them is none of
/// the config's any more.
#[test]
fn a_config_that_names_days_of_events_is_refused() {
    let e = Config::parse("web_dir = \"d\"\nevent_days = [\"sunday\"]\n").unwrap_err();
    assert!(e.to_string().contains("event_days"), "{e}");
}

#[tokio::test]
async fn a_box_with_no_event_set_answers_an_empty_one_and_nothing_writes_it() {
    let d = web();
    let res = app(d.path(), off())
        .oneshot(Request::get("/api/readiness").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        std::str::from_utf8(&body).unwrap(),
        r#"{"items":[],"due":false}"#
    );
    // A read only: the set lives in the box's config.
    let (status, _) = post_as_op(off(), "/api/readiness", "{}").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}
