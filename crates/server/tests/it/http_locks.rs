//! `/api/locks` over HTTP (#406): a person's lock, a program's, the plan of
//! events, and what the log of changes says of each.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dcontroller::history::{Store, unix_now};
use dcontroller::{Config, Shared, app};
use dcontroller_api as api;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::{off, post_as_op, web};

/// A box with the two sets of the hall's sound computer.
fn hall() -> Shared {
    let cfg = Config::parse(
        "web_dir = \"d\"\n\
         [[lock]]\nid = \"band-live\"\nname = \"Band Ableton\"\nmachine = \"foh-snv\"\n\
         [[lock]]\nid = \"master-live\"\nname = \"Master Ableton\"\n",
    )
    .unwrap();
    Shared {
        locks: Arc::new(cfg.lock),
        ..off()
    }
}

async fn read(s: &Shared) -> (StatusCode, Value) {
    let dir = web();
    let res = app(dir.path(), s.clone())
        .oneshot(Request::get("/api/locks").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

async fn post(s: &Shared, what: &str, body: Value) -> (StatusCode, Value) {
    let uri = format!("/api/locks/{what}");
    let (status, text) = post_as_op(s.clone(), &uri, &body.to_string()).await;
    let v = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, v)
}

fn dasio(locks: &[&str]) -> Value {
    json!({"locks": locks, "who": "zbynekdrlik/dasio", "reason": "driver 1.0.23", "minutes": 30})
}

fn engineer(held: bool) -> Value {
    json!({"lock": "band-live", "held": held, "who": "sound engineer", "by": "fohmixer tablet"})
}

fn states(v: &Value) -> Vec<&str> {
    (v["locks"].as_array().unwrap().iter())
        .map(|l| l["state"].as_str().unwrap())
        .collect()
}

/// The log of changes, oldest first: user, what, lock, words.
fn log(s: &Shared) -> Vec<(String, String, String, String)> {
    let mut all: Vec<_> = (s.changes.list().unwrap())
        .into_iter()
        .map(|e| {
            assert_eq!((e.kind.as_str(), e.ok), ("lock", true));
            (e.user, e.what, e.rx_label, e.message)
        })
        .collect();
    all.reverse();
    all
}

#[tokio::test]
async fn a_program_takes_both_sets_and_gives_them_back() {
    let s = hall();
    let (status, v) = read(&s).await;
    assert_eq!((status, states(&v)), (StatusCode::OK, vec!["free", "free"]));
    assert_eq!(v["locks"][0]["machine"], "foh-snv");

    let (status, got) = post(&s, "take", dasio(&["band-live", "master-live"])).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let left = got["until"].as_i64().unwrap() - unix_now();
    assert!((1790..=1800).contains(&left), "{left}");
    let (_, v) = read(&s).await;
    assert_eq!(states(&v), ["program", "program"]);
    assert_eq!(v["locks"][1]["holder"]["who"], "zbynekdrlik/dasio");
    assert_eq!(v["locks"][1]["holder"]["until"], got["until"]);
    // The lease is its taker's alone.
    assert!(!v.to_string().contains(got["lease"].as_str().unwrap()));

    // Nobody else, not even for one of them.
    let songs = json!({"locks": ["master-live"], "who": "zbynekdrlik/wall-songs", "reason": "a song", "minutes": 5});
    let (status, no) = post(&s, "take", songs.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        no["why"],
        "Master Ableton is held by zbynekdrlik/dasio: driver 1.0.23"
    );
    assert_eq!(no["lock"]["id"], "master-live");

    let give = json!({"lease": got["lease"]});
    assert_eq!(
        post(&s, "give", give.clone()).await.1,
        json!({"given": true})
    );
    assert_eq!(
        post(&s, "give", give).await.1,
        json!({"given": false}),
        "once"
    );
    assert_eq!(states(&read(&s).await.1), ["free", "free"]);
    assert_eq!(post(&s, "take", songs).await.0, StatusCode::OK);
    let words: Vec<String> = log(&s)
        .into_iter()
        .map(|e| format!("{} {}: {}", e.1, e.2, e.3))
        .collect();
    assert_eq!(
        words,
        [
            "take Band Ableton: zbynekdrlik/dasio for 30 min: driver 1.0.23",
            "take Master Ableton: zbynekdrlik/dasio for 30 min: driver 1.0.23",
            "give Band Ableton: zbynekdrlik/dasio gave it back",
            "give Master Ableton: zbynekdrlik/dasio gave it back",
            "take Master Ableton: zbynekdrlik/wall-songs for 5 min: a song",
        ],
        "a refusal is in the server's log only"
    );
}

#[tokio::test]
async fn the_engineer_takes_the_band_from_a_program_and_no_program_gets_it() {
    let s = hall();
    let (_, got) = post(&s, "take", dasio(&["band-live"])).await;
    let (status, v) = post(&s, "person", engineer(true)).await;
    assert_eq!(
        (status, states(&v)),
        (StatusCode::OK, vec!["person", "free"])
    );
    let band = &v["locks"][0];
    assert_eq!(
        (&band["holder"]["who"], &band["holder"]["reason"]),
        (&json!("sound engineer"), &json!("fohmixer tablet"))
    );
    assert!(band["holder"]["until"].is_null(), "no end: {band}");
    assert_eq!(band["leaving"]["who"], "zbynekdrlik/dasio");

    // The program goes; its going gives the engineer's lock to nobody.
    post(&s, "give", json!({"lease": got["lease"]})).await;
    let (_, v) = read(&s).await;
    assert_eq!(states(&v), ["person", "free"]);
    assert!(v["locks"][0]["leaving"].is_null());
    let (status, no) = post(&s, "take", dasio(&["master-live", "band-live"])).await;
    assert_eq!(status, StatusCode::CONFLICT, "{no}");
    assert_eq!(states(&read(&s).await.1), ["person", "free"], "all or none");

    // A second press changes nothing, giving back frees it.
    post(&s, "person", engineer(true)).await;
    let (_, v) = post(&s, "person", engineer(false)).await;
    assert_eq!(states(&v), ["free", "free"]);
    let all = log(&s);
    assert!(all.iter().all(|e| e.0 == "op@example.com"));
    let words: Vec<&str> = all[2..].iter().map(|e| e.3.as_str()).collect();
    assert_eq!(
        words,
        [
            "zbynekdrlik/dasio gave it back",
            "sound engineer works here (fohmixer tablet), unchanged",
            "sound engineer gave it back (fohmixer tablet)",
        ][..],
        "{all:?}"
    );
}

#[tokio::test]
async fn an_event_of_the_plan_holds_both_sets_by_itself() {
    let s = hall();
    for day in api::weekday_words() {
        let every = api::EventSet {
            slot: day.into(),
            events: Some(vec![api::EventTimes {
                from: "00:00".into(),
                to: "00:00".into(),
                name: "Service".into(),
            }]),
        };
        s.history.set_events(&every, 0, "op").unwrap();
    }
    let (_, v) = read(&s).await;
    assert_eq!(states(&v), ["event", "event"]);
    assert_eq!(v["locks"][0]["holder"]["who"], "event");
    let (status, no) = post(&s, "take", dasio(&["band-live"])).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(no["why"].as_str().unwrap().contains("Service"), "{no}");
}

#[tokio::test]
async fn a_request_that_cannot_be_read_takes_nothing() {
    let s = hall();
    for (what, body, says) in [
        (
            "take",
            dasio(&["band"]),
            "no lock \"band\" here, there is: band-live, master-live",
        ),
        ("take", dasio(&[]), "no locks"),
        (
            "person",
            json!({"lock": "band-live", "held": true, "who": "", "by": "x"}),
            "no who",
        ),
    ] {
        let (status, v) = post(&s, what, body).await;
        assert_eq!((status, v.as_str()), (StatusCode::BAD_REQUEST, Some(says)));
    }
    // A press that forgot to say which way it goes.
    let (status, _) = post(
        &s,
        "person",
        json!({"lock": "band-live", "who": "a", "by": "b"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(states(&read(&s).await.1), ["free", "free"]);
    assert!(log(&s).is_empty());
}

#[tokio::test]
async fn a_restart_forgets_nobody_and_a_store_that_does_not_read_is_never_free() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let on = |path: &std::path::Path| Shared {
        history: Arc::new(Store::open(path).unwrap()),
        ..hall()
    };
    let s = on(&path);
    post(&s, "person", engineer(true)).await;
    let (_, got) = post(&s, "take", dasio(&["master-live"])).await;
    drop(s);
    let s = on(&path);
    assert_eq!(states(&read(&s).await.1), ["person", "program"]);
    assert_eq!(
        post(&s, "give", json!({"lease": got["lease"]})).await.1,
        json!({"given": true})
    );

    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute_batch("DROP TABLE lock_person").unwrap();
    let (status, _) = read(&s).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let (status, _) = post(&s, "take", dasio(&["master-live"])).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn a_box_with_no_lock_says_so() {
    let (status, v) = read(&off()).await;
    assert_eq!((status, &v["locks"]), (StatusCode::OK, &json!([])));
}

#[test]
fn a_config_with_two_locks_of_one_id_is_refused() {
    let one = "[[lock]]\nid = \"band-live\"\nname = \"Band\"\n";
    let e = Config::parse(&format!("web_dir = \"d\"\n{one}{one}")).unwrap_err();
    assert!(e.to_string().contains("twice"), "{e}");
}
