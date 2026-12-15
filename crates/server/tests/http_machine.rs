//! `POST /api/machine` over HTTP (#260): the joins, a machine named anew
//! and its name taken off, with the places and the change log.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dcontroller::app;
use http_body_util::BodyExt;
use tower::ServiceExt;

mod common;
use common::{off, post_as_op, web};

#[tokio::test]
async fn a_machine_join_is_stored_answered_with_the_places_and_logged_per_part() {
    let shared = off();
    // SNV: the Dante side of a PC joined to its control side's name.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["strih-snv-obs","strih-snv-intercom"],"machine":"strih-snv"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert_eq!(p.machine_of("strih-snv-obs"), Some("strih-snv"));
    assert_eq!(p.machine_of("strih-snv-intercom"), Some("strih-snv"));
    // The places' read carries the joins: the page gets them with the places.
    let dir = web();
    let res = app(dir.path(), shared.clone())
        .oneshot(Request::get("/api/places").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let p: dcontroller_api::Places = serde_json::from_slice(&text).unwrap();
    assert_eq!(p.machines.len(), 2);
    assert_eq!(p.machine_of("STRIH-SNV-OBS"), Some("strih-snv"));
    // One part taken out.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["strih-snv-intercom"],"machine":""}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert_eq!(p.machine_of("strih-snv-intercom"), None);
    assert_eq!(p.machine_of("strih-snv-obs"), Some("strih-snv"));
    // No part, a name no box can have, a name with a space at its end, no
    // machine named: refused in words, nothing stored.
    for body in [
        r#"{"parts":[],"machine":"pc"}"#,
        r#"{"parts":[""],"machine":"pc"}"#,
        r#"{"parts":["dsg"],"machine":"pc "}"#,
        r#"{"parts":["dsg"]}"#,
    ] {
        let (status, why) = post_as_op(shared.clone(), "/api/machine", body).await;
        assert!(status.is_client_error(), "{body}: {status}");
        assert!(!why.is_empty(), "{body}");
    }
    let res = app(dir.path(), shared.clone())
        .oneshot(Request::get("/api/places").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let p: dcontroller_api::Places = serde_json::from_slice(&text).unwrap();
    assert_eq!(p.machines.len(), 1, "{p:?}");
    // Every part's change is in the log, by the operator, with the machine
    // before and after.
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let joins: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "machine")
        .map(|e| {
            (
                e.user.as_str(),
                e.rx_device.as_str(),
                e.name_before.as_deref(),
                e.name_after.as_deref(),
                e.ok,
            )
        })
        .collect();
    assert_eq!(joins.len(), 3, "{log:?}");
    for part in ["strih-snv-obs", "strih-snv-intercom"] {
        assert!(joins.contains(&("op@example.com", part, None, Some("strih-snv"), true)));
    }
    assert!(joins.contains(&(
        "op@example.com",
        "strih-snv-intercom",
        Some("strih-snv"),
        None,
        true
    )));
}

#[tokio::test]
async fn a_machine_named_anew_keeps_its_place_and_the_move_is_logged() {
    let shared = off();
    // The machine stands in a place under the name it has (its address).
    let (status, _) = post_as_op(
        shared.clone(),
        "/api/place",
        r#"{"device":"10.77.7.30","place":"FOH1"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["ableton-dlisten","ableton-dsend"],"machine":"fohabl","was":"10.77.7.30"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    let placed: Vec<(&str, &str)> = p
        .places
        .iter()
        .map(|x| (x.device.as_str(), x.place.as_str()))
        .collect();
    assert_eq!(placed, [("fohabl", "FOH1")]);
    assert_eq!(p.machine_of("ableton-dsend"), Some("fohabl"));
    // A name before that no box could have is refused.
    let (status, why) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["dsg"],"machine":"pc","was":"a\nb"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    // Its name taken off, with the name it had: the joins are cleared and
    // its place goes to its first part, so it stands where it stood.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["ableton-dlisten","ableton-dsend"],"machine":"","was":"fohabl"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let p: dcontroller_api::Places = serde_json::from_str(&text).unwrap();
    assert!(p.machines.is_empty());
    let placed: Vec<(&str, &str)> = p
        .places
        .iter()
        .map(|x| (x.device.as_str(), x.place.as_str()))
        .collect();
    assert_eq!(placed, [("ableton-dlisten", "FOH1")]);
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let kept: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "place" && e.rx_device == "ableton-dlisten")
        .collect();
    assert_eq!(kept.len(), 1, "{log:?}");
    assert_eq!(
        kept[0].message,
        "place kept with the part (the machine's name fohabl taken off)"
    );
    let moved: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "place" && e.rx_device == "fohabl")
        .collect();
    assert_eq!(moved.len(), 1, "{log:?}");
    assert_eq!(moved[0].user, "op@example.com");
    assert_eq!(moved[0].name_after.as_deref(), Some("FOH1"));
}

/// A rig service under contract v2 on loopback (an external network
/// service: a test double is allowed): its status says its machine.
fn v2_service(machine: &str) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let body = format!(
        r#"{{"app": "capture", "health": "ok", "contract": 2,
            "machine": {{"name": "{machine}", "addresses": []}}, "state": "on"}}"#
    );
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
async fn a_join_that_would_rename_a_named_machine_through_one_of_its_parts_is_refused() {
    // A service that says its machine (contract v2) is held by it: another
    // name on it would only give that machine a second name, so it is
    // refused (#260, the join-name line). The server asks the grouping
    // over what it reads itself: the services as its reader last read them.
    let capture = v2_service("cam7");
    let (carrier, joined) = (nobody(), nobody());
    let mut shared = off();
    let services = std::sync::Arc::new(dcontroller::services::Services::new(&[
        capture.clone(),
        carrier.clone(),
        joined.clone(),
    ]));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    dcontroller::services::start(
        std::sync::Arc::clone(&services),
        std::sync::Arc::clone(&stop),
    );
    shared.services = std::sync::Arc::clone(&services);
    let said = || {
        services
            .snapshot(std::time::Instant::now())
            .iter()
            .any(|s| s.machine.is_some())
    };
    for _ in 0..100 {
        if said() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(said(), "the stand-in was not read");
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        &format!(r#"{{"parts":["{capture}"],"machine":"pc"}}"#),
    )
    .await;
    // A 200 with the reason (never an HTTP error the browser would log);
    // nothing stored; the refusal logged for the part, by the operator.
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::MachineReply = serde_json::from_str(&text).unwrap();
    assert!(!r.ok, "{text}");
    assert_eq!(
        r.message,
        format!("{capture} is in the machine cam7, which its services name")
    );
    assert_eq!(r.places.machine_of(&capture), None);
    // A part that only carries the name another is joined to is not held:
    // joined elsewhere it leaves (the machine of the two goes), so it is
    // stored.
    for body in [
        format!(r#"{{"parts":["{joined}"],"machine":"{carrier}"}}"#),
        format!(r#"{{"parts":["{carrier}"],"machine":"pc"}}"#),
    ] {
        let (status, text) = post_as_op(shared.clone(), "/api/machine", &body).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let r: dcontroller_api::MachineReply = serde_json::from_str(&text).unwrap();
        assert!(r.ok, "{body}: {text}");
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let refused: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "machine" && e.rx_device == capture)
        .collect();
    assert_eq!(refused.len(), 1, "{log:?}");
    assert!(!refused[0].ok);
    assert_eq!(refused[0].user, "op@example.com");
    assert_eq!(refused[0].name_asked.as_deref(), Some("pc"));
    assert_eq!(refused[0].name_after, None);
    assert!(
        refused[0].message.contains("which its services name"),
        "{}",
        refused[0].message
    );
}

#[tokio::test]
async fn a_name_given_up_moves_only_the_parts_off_the_map_with_it() {
    // A machine its services name (`cam7`) whose operator's name was
    // `foh-snv` (#260): the request that gives that name up (`was`) names
    // one part. The server reads which parts are on the Map now: the v2
    // stand-in is (its services' read), its old alias join to `foh-snv`
    // stays; a part off the Map follows the name, as when a machine is
    // named anew; the place goes to the new name. The same for a take-out
    // that gives a name up (the read is made for it too).
    let capture = v2_service("cam7");
    let mut shared = off();
    let services = std::sync::Arc::new(dcontroller::services::Services::new(std::slice::from_ref(
        &capture,
    )));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    dcontroller::services::start(
        std::sync::Arc::clone(&services),
        std::sync::Arc::clone(&stop),
    );
    shared.services = std::sync::Arc::clone(&services);
    let said = || {
        services
            .snapshot(std::time::Instant::now())
            .iter()
            .any(|s| s.machine.is_some())
    };
    for _ in 0..100 {
        if said() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(said(), "the stand-in was not read");
    let stored = dcontroller_api::MachineSet {
        parts: vec![capture.clone(), "old-laptop".into(), "row-x".into()],
        machine: "foh-snv".into(),
        was: None,
    };
    shared.history.set_machine(&stored, 1, "owner").unwrap();
    shared.history.set_place("foh-snv", "FOH", None).unwrap();
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["row-x"],"machine":"cam7","was":"foh-snv"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::MachineReply = serde_json::from_str(&text).unwrap();
    assert!(r.ok, "{text}");
    assert_eq!(r.places.machine_of("row-x"), Some("cam7"));
    assert_eq!(r.places.machine_of("old-laptop"), Some("cam7"));
    assert_eq!(r.places.machine_of(&capture), Some("foh-snv"));
    let at = |r: &dcontroller_api::MachineReply, name: &str| {
        r.places
            .places
            .iter()
            .find(|p| p.device == name)
            .map(|p| p.place.clone())
    };
    assert_eq!(at(&r, "cam7").as_deref(), Some("FOH"));
    assert_eq!(at(&r, "foh-snv"), None);

    // A take-out that gives a name up: the stand-in on the Map keeps its
    // join, the part off the Map is taken out with the name, and the place
    // goes to the part taken out.
    let stored = dcontroller_api::MachineSet {
        parts: vec![capture.clone(), "old-pc".into(), "row-y".into()],
        machine: "foh-x".into(),
        was: None,
    };
    shared.history.set_machine(&stored, 2, "owner").unwrap();
    shared.history.set_place("foh-x", "Stage", None).unwrap();
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["row-y"],"machine":"","was":"foh-x"}"#,
    )
    .await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::MachineReply = serde_json::from_str(&text).unwrap();
    assert!(r.ok, "{text}");
    assert_eq!(r.places.machine_of(&capture), Some("foh-x"));
    assert_eq!(r.places.machine_of("old-pc"), None);
    assert_eq!(r.places.machine_of("row-y"), None);
    assert_eq!(at(&r, "row-y").as_deref(), Some("Stage"));
    assert_eq!(at(&r, "foh-x"), None);
}
