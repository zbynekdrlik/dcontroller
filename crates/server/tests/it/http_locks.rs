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

fn engineer() -> Value {
    json!({"lock": "band-live", "held": true, "who": "sound engineer", "by": "fohmixer tablet"})
}

/// The press that gives back the band's hold that `seen` shows.
fn back(who: &str, seen: &Value) -> Value {
    let since = &seen["locks"][0]["holder"]["since"];
    json!({"lock": "band-live", "held": false, "who": who, "by": "fohmixer tablet", "since": since})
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
    let (status, v) = post(&s, "person", engineer()).await;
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
    let (_, seen) = post(&s, "person", engineer()).await;
    let (_, v) = post(&s, "person", back("sound engineer", &seen)).await;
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
    let who = |n: usize| {
        let e = s.changes.list().unwrap().remove(n);
        [e.name_before, e.name_asked, e.name_after].map(|n| n.unwrap_or("-".into()))
    };
    assert_eq!(who(0), ["sound engineer", "free", "free"]);
    // The program went while the engineer had it: it is theirs still.
    assert_eq!(who(2), ["sound engineer", "-", "sound engineer"]);
    assert_eq!(
        who(3),
        ["zbynekdrlik/dasio", "sound engineer", "sound engineer"]
    );
    assert_eq!(who(4), ["free", "zbynekdrlik/dasio", "zbynekdrlik/dasio"]);
}

/// A tablet that still shows the engineer's hold never ends the owner's.
#[tokio::test]
async fn a_press_that_is_behind_ends_nobody_elses_hold() {
    let s = hall();
    let owner = api::LockPerson {
        lock: "band-live".into(),
        held: true,
        who: "owner".into(),
        by: "page".into(),
        since: None,
    };
    s.history.person_lock(&owner, 1000).unwrap();
    // The owner has it: the engineer's press changes nothing and says so.
    let (status, v) = post(&s, "person", engineer()).await;
    assert_eq!(
        (status, &v["locks"][0]["holder"]["who"]),
        (StatusCode::OK, &json!("owner"))
    );
    let old = json!({"lock": "band-live", "held": false, "who": "sound engineer", "by": "tablet", "since": 999});
    let (status, no) = post(&s, "person", old).await;
    let says = Some("not given back: owner has it by now");
    assert_eq!((status, no.as_str()), (StatusCode::CONFLICT, says));
    assert_eq!(states(&read(&s).await.1), ["person", "free"]);
    let last = s.changes.list().unwrap().remove(0);
    assert_eq!(
        (last.ok, last.name_after.as_deref()),
        (false, Some("owner"))
    );
    // Seen, it may be given back by another: the log says whose it was.
    let (_, seen) = read(&s).await;
    let (_, v) = post(&s, "person", back("sound engineer", &seen)).await;
    assert_eq!(states(&v), ["free", "free"]);
    let last = s.changes.list().unwrap().remove(0);
    assert_eq!(
        last.message,
        "sound engineer gave back the hold of owner (fohmixer tablet)"
    );
}

/// The engineer had a look and gives it back: the program that never left
/// has it again, and the log says so.
#[tokio::test]
async fn a_program_that_never_left_has_it_again() {
    let s = hall();
    post(&s, "take", dasio(&["band-live"])).await;
    let (_, seen) = post(&s, "person", engineer()).await;
    let (_, v) = post(&s, "person", back("sound engineer", &seen)).await;
    assert_eq!(states(&v), ["program", "free"]);
    let e = s.changes.list().unwrap().remove(0);
    let values = [e.name_before, e.name_asked, e.name_after].map(Option::unwrap);
    assert_eq!(values, ["sound engineer", "free", "zbynekdrlik/dasio"]);
}

/// Its minutes over, the next program has it: the first one's give takes
/// nothing from it.
#[test]
fn a_hold_whose_minutes_are_over_is_the_next_ones() {
    let s = hall();
    let at = |now| api::events_at(vec![], now, false);
    let take = |who: &str, now| {
        let ask = api::LockTake {
            locks: vec!["band-live".into()],
            who: who.into(),
            reason: "work".into(),
            minutes: 1,
        };
        let got = s.history.take_locks(&s.locks, &at(now), &ask).unwrap();
        got.map(|t| t.lease)
    };
    let first = take("a/one", 1000).unwrap();
    let no = take("b/two", 1059).unwrap_err();
    assert_eq!(no.lock.holder.unwrap().who, "a/one");
    let over = s.history.give_locks(&first, 1060).unwrap();
    assert_eq!(over, None);
    let first = take("a/one", 2000).unwrap();
    let second = take("b/two", 2060).unwrap();
    assert_eq!(s.history.give_locks(&first, 2061).unwrap(), None);
    let mut held = s.history.locks(&s.locks, &at(2061)).unwrap();
    assert_eq!(held.locks.remove(0).holder.unwrap().who, "b/two");
    let given = s.history.give_locks(&second, 2062).unwrap();
    assert_eq!(given, Some(("b/two".into(), vec!["band-live".into()])));
}

/// The plan's next event reaches the answer and the decision.
#[tokio::test]
async fn no_program_gets_a_set_into_the_next_event() {
    let s = hall();
    let hm = |t: time::OffsetDateTime| format!("{:02}:{:02}", t.hour(), t.minute());
    let start = api::clock::local(unix_now() + 20 * 60).unwrap();
    let end = api::clock::local(unix_now() + 80 * 60).unwrap();
    let d = start.date();
    let soon = api::EventSet {
        slot: format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day()),
        events: Some(vec![api::EventTimes {
            from: hm(start),
            to: hm(end),
            name: "Service".into(),
        }]),
    };
    s.history.set_events(&soon, unix_now(), "op").unwrap();
    let (_, v) = read(&s).await;
    assert_eq!(states(&v), ["free", "free"]);
    let left = v["next_event"].as_i64().unwrap() - unix_now();
    assert!((19 * 60 - 5..=20 * 60).contains(&left), "{left}");
    let (status, no) = post(&s, "take", dasio(&["band-live"])).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let why = no["why"].as_str().unwrap();
    let says = ["an event begins in 19 min", "an event begins in 20 min"];
    assert!(says.contains(&why), "{why}");
}

/// Right after a start the box has not asked yet whether a production runs
/// past its event: that is no "free". A person's press waits for nothing.
#[tokio::test]
async fn before_the_first_look_at_the_production_no_lock_is_free() {
    let cfg = Config::parse(
        "web_dir = \"d\"\n[[services]]\naddress = \"r:1\"\n\
         [alarms]\nproduction = { service = \"r:1\", pointer = \"/event_live\", equals = true }\n",
    )
    .unwrap();
    let s = Shared {
        alarms: Arc::new(dcontroller::alarms::Alarms::new(cfg.alarms, None)),
        ..hall()
    };
    assert_eq!(read(&s).await.0, StatusCode::INTERNAL_SERVER_ERROR);
    let (status, _) = post(&s, "take", dasio(&["band-live"])).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let (status, v) = post(&s, "person", engineer()).await;
    assert_eq!(
        (status, states(&v)),
        (StatusCode::OK, vec!["person", "free"])
    );
    // A venue with nothing to lock waits for nothing.
    let none = Shared {
        locks: Arc::default(),
        ..s
    };
    assert_eq!(read(&none).await.0, StatusCode::OK);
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
        (
            "person",
            json!({"lock": "band-live", "held": false, "who": "a", "by": "b"}),
            "since: which hold it gives back",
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
    post(&s, "person", engineer()).await;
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
