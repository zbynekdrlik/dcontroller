//! `GET /api/lipsync` and `POST /api/lipsync/fix` over HTTP (#457): the
//! readings of a broadcast judged, the change offered for the program that
//! makes it, and the confirmed change sent, read back and kept in Changes.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mcontrol::alarms::Alarms;
use mcontrol::lipsync::Lipsync;
use mcontrol::services::Services;
use mcontrol::{Config, Shared, app};
use mcontrol_api as api;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::{off, post_as_op, web};

/// What a rig service on loopback answers by path (an external network
/// service: a test double is allowed). A `PUT` with the right `If-Match`
/// is what the path answers from then on, unless it changes more than
/// [`LIVE`]: both OBS's service and streamer refuse that while they
/// broadcast.
#[derive(Clone, Default)]
struct Double {
    answers: Arc<Mutex<HashMap<String, Value>>>,
    /// Who sent each `PUT` (`x-client`).
    clients: Arc<Mutex<Vec<String>>>,
}

const LIVE: &str = "program_audio_offset_ms";

impl Double {
    fn set(&self, path: &str, v: Value) {
        self.answers.lock().unwrap().insert(path.to_owned(), v);
    }

    fn at(&self, path: &str) -> Value {
        self.answers.lock().unwrap()[path].clone()
    }

    fn start(status: Value) -> (String, Self) {
        let double = Self::default();
        double.set("/api/status", status);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let answers = double.clone();
        std::thread::spawn(move || {
            for c in listener.incoming() {
                let Ok(mut c) = c else { return };
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut tag, mut len) = (String::new(), String::new(), 0);
                let mut client = String::new();
                r.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    if !r.read_line(&mut line).is_ok_and(|n| n > 2) {
                        break;
                    }
                    let (k, v) = line.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "if-match" => tag = v.trim().to_owned(),
                        "x-client" => client = v.trim().to_owned(),
                        "content-length" => len = v.trim().parse().unwrap(),
                        _ => {}
                    }
                }
                let mut words = first.split(' ');
                let (method, path) = (words.next().unwrap(), words.next().unwrap());
                let etag = |v: &Value| format!("\"{}\"", v.to_string().len() + 7 * sum(v));
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                if method == "PUT" {
                    answers.clients.lock().unwrap().push(client);
                }
                let mut all = answers.answers.lock().unwrap();
                let (code, v) = match all.get(path).cloned() {
                    None => (404, Value::Null),
                    Some(now) if method == "PUT" && tag != etag(&now) => {
                        (412, json!({"error": "changed meanwhile"}))
                    }
                    Some(now) if method == "PUT" => {
                        let v: Value = serde_json::from_slice(&body).unwrap();
                        let mut rest = v.clone();
                        rest[LIVE] = now[LIVE].clone();
                        if rest == now {
                            all.insert(path.to_owned(), v.clone());
                            (200, v)
                        } else {
                            (
                                400,
                                json!({"error": "OBS streams: its inputs do not change now"}),
                            )
                        }
                    }
                    Some(now) => (200, now),
                };
                let text = v.to_string();
                let _ = write!(
                    c,
                    "HTTP/1.1 {code} X\r\nETag: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    etag(&v),
                    text.len()
                );
            }
        });
        (addr, double)
    }
}

/// So that two configs of one length have two ETags.
fn sum(v: &Value) -> usize {
    v.to_string().bytes().map(usize::from).sum()
}

/// OBS's schema; `live`: its service takes the offset while it streams (from
/// 1.3.0 on).
fn schema(live: bool) -> Value {
    let mut offset = json!({"title": "Program audio offset", "type": "integer", "unit": "ms",
        "minimum": -950, "maximum": 20_000});
    if live {
        offset["x-live"] = true.into();
    }
    json!({"type": "object", "properties": {"program_audio_offset_ms": offset}})
}

struct Rig {
    shared: Shared,
    lipsync: Double,
    obs: Double,
    obs_id: String,
}

impl Rig {
    async fn start() -> Self {
        let machine = json!({"name": "stream-pp", "addresses": []});
        let (restreamer, _) = Double::start(json!({"app": "restreamer", "health": "ok",
            "event_live": true, "obs_streaming": true, "machine": machine}));
        let (obs_id, obs) = Double::start(
            json!({"app": "obs", "health": "ok", "state": "on", "contract": 2, "machine": machine}),
        );
        obs.set(
            "/api/config",
            json!({"version": 1, "inputs": {"JXS PGM src": {"pin_ms": 163}}, "program_audio_offset_ms": 364}),
        );
        obs.set("/api/schema", schema(true));
        let (measures, lipsync) = Double::start(json!({"app": "lipsync", "health": "ok"}));
        let cfg = Config::parse(&format!(
            "web_dir = \"d\"\n[[services]]\naddress = \"{restreamer}\"\n[[services]]\naddress = \"{obs_id}\"\n\
             [[services]]\naddress = \"{measures}\"\n\
             [alarms]\nproduction = {{ service = \"{restreamer}\", pointer = \"/event_live\", on_air = \"/obs_streaming\" }}\n\
             [lipsync]\nservice = \"{measures}\"\nvenue = \"pp\"\n"
        ))
        .unwrap();
        let ids = mcontrol::services::check(&cfg.services).unwrap();
        let shared = Shared {
            services: Arc::new(Services::new(&ids)),
            alarms: Arc::new(Alarms::new(cfg.alarms, None)),
            lipsync: Arc::new(Lipsync::new(cfg.lipsync)),
            ..off()
        };
        Self {
            shared,
            lipsync,
            obs,
            obs_id,
        }
    }

    /// The service measured `offset_ms` at `at`; read, and looked at then.
    async fn measured(&self, at: i64, offset_ms: Option<i64>) -> api::Lipsync {
        self.lipsync.set(
            "/api/status",
            json!({"app": "lipsync", "health": "ok",
                "venues": {"pp": {"epoch": at, "offset_ms": offset_ms, "confidence": 5.7}}}),
        );
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        mcontrol::services::start(Arc::clone(&self.shared.services), Arc::clone(&stop));
        let there = |s: &api::service::Service| {
            s.app.as_deref() != Some("lipsync") || s.status["venues"]["pp"]["epoch"] == at
        };
        for _ in 0..200 {
            let all = self.shared.services.snapshot(Instant::now());
            if all.iter().all(|s| s.app.is_some() && there(s)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.shared.lipsync.look(&self.shared, at);
        self.get().await
    }

    async fn get(&self) -> api::Lipsync {
        let dir = web();
        let res = app(dir.path(), self.shared.clone())
            .oneshot(Request::get("/api/lipsync").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    async fn fix(&self, fix: &api::LipFix) -> api::LipFixed {
        let body = serde_json::to_string(fix).unwrap();
        let (status, answer) = post_as_op(self.shared.clone(), "/api/lipsync/fix", &body).await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_str(&answer).unwrap()
    }
}

#[tokio::test]
async fn a_late_sound_is_offered_its_change_and_the_confirmed_change_is_made_once() {
    let rig = Rig::start().await;
    assert_eq!(rig.get().await, api::Lipsync::default(), "no look yet");
    // On the air; what counts is read four minutes later.
    let none = rig.measured(700, None).await;
    assert_eq!(none.state, api::LipState::Measuring);
    let one = rig.measured(1_000, Some(-80)).await;
    assert_eq!((one.state, one.late_ms), (api::LipState::Maybe, Some(80)));
    assert_eq!(one.fix, None);
    let two = rig.measured(1_180, Some(-80)).await;
    assert_eq!(
        (two.state, two.readings, two.at),
        (api::LipState::Off, 2, Some(1_180))
    );
    let fix = two.fix.unwrap();
    assert_eq!(
        fix,
        api::LipFix {
            service: rig.obs_id.clone(),
            program: "obs · stream-pp".into(),
            before_ms: 364,
            after_ms: 284,
            back: false,
        }
    );

    // Another value than the one offered is no fix.
    let other = api::LipFix {
        after_ms: 9_000,
        ..fix.clone()
    };
    let refused = rig.fix(&other).await;
    assert!(!refused.ok && refused.message.contains("no longer the one offered"));
    // Somebody moved it since the last look.
    let config = rig.obs.at("/api/config");
    let mut moved = config.clone();
    moved["program_audio_offset_ms"] = 300.into();
    rig.obs.set("/api/config", moved.clone());
    let refused = rig.fix(&fix).await;
    assert!(
        !refused.ok && refused.message.contains("moved meanwhile"),
        "{refused:?}"
    );
    assert_eq!(rig.obs.at("/api/config"), moved, "nothing was sent");
    rig.obs.set("/api/config", config.clone());

    let done = rig.fix(&fix).await;
    assert!(done.ok, "{done:?}");
    let mut now = config;
    now["program_audio_offset_ms"] = 284.into();
    assert_eq!(rig.obs.at("/api/config"), now, "only this one field");
    // streamer takes everything of this name while it broadcasts, so only
    // the button's save has it.
    assert_eq!(*rig.obs.clients.lock().unwrap(), ["dcontroller-page"]);
    let after = rig.get().await;
    assert_eq!((after.state, after.fix), (api::LipState::Measuring, None));
    let again = rig.fix(&fix).await;
    assert!(!again.ok, "a second press sends nothing");

    let dir = web();
    let res = app(dir.path(), rig.shared.clone())
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let changes: Value = serde_json::from_slice(&body).unwrap();
    let made = &changes[0];
    assert_eq!(made["kind"], "service", "{changes}");
    assert_eq!(made["name_before"], "program_audio_offset_ms: 364");
    assert_eq!(made["name_after"], "program_audio_offset_ms: 284");
    assert_eq!(made["ok"], true);
}

#[tokio::test]
async fn a_program_that_would_refuse_it_gets_no_button_but_its_reason() {
    let rig = Rig::start().await;
    rig.obs.set("/api/schema", schema(false));
    rig.measured(700, None).await;
    rig.measured(1_000, Some(-80)).await;
    let late = rig.measured(1_180, Some(-80)).await;
    assert_eq!((late.state, late.fix), (api::LipState::Off, None));
    let why = "obs · stream-pp takes no change while it broadcasts";
    assert_eq!(late.why_not.as_deref(), Some(why));
    // Pressed all the same, by a page of before.
    let fix = api::LipFix {
        service: rig.obs_id.clone(),
        program: "obs · stream-pp".into(),
        before_ms: 364,
        after_ms: 284,
        back: false,
    };
    assert!(!rig.fix(&fix).await.ok);
    assert!(
        rig.obs.clients.lock().unwrap().is_empty(),
        "nothing was sent"
    );
}

#[tokio::test]
async fn every_other_save_of_a_service_goes_under_the_programs_own_name() {
    let rig = Rig::start().await;
    rig.measured(700, None).await;
    let uri = format!("/api/services/{}/config", rig.obs_id);
    let dir = web();
    let res = app(dir.path(), rig.shared.clone())
        .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let form: api::service::ServiceForm = serde_json::from_slice(&body).unwrap();
    let mut config = form.config;
    config["program_audio_offset_ms"] = 300.into();
    let save = api::service::ServiceSave {
        config,
        etag: form.etag.unwrap(),
    };
    let res = app(dir.path(), rig.shared.clone())
        .oneshot(
            Request::put(&uri)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_string(&save).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(rig.obs.at("/api/config")["program_audio_offset_ms"], 300);
    assert_eq!(*rig.obs.clients.lock().unwrap(), ["dcontroller"]);
}

#[tokio::test]
async fn a_box_with_no_lipsync_in_its_config_says_nothing() {
    let dir = web();
    let res = app(dir.path(), off())
        .oneshot(Request::get("/api/lipsync").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        serde_json::from_slice::<api::Lipsync>(&body).unwrap(),
        api::Lipsync::default()
    );
}
