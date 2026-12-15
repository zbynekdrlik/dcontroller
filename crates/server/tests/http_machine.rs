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

#[tokio::test]
async fn a_join_that_would_rename_a_named_machine_through_one_of_its_parts_is_refused() {
    // Two configured services (never asked): one joined to the other's id
    // is one machine with it, named by that join; the service that carries
    // the name is held there whatever its own join (the grouping's "part
    // that carries the name" link), so another name on it would only
    // rename the machine (#260, the join-name line).
    let mut shared = off();
    shared.services = std::sync::Arc::new(dcontroller::services::Services::new(&[
        "10.0.0.1:80".to_owned(),
        "10.0.0.2:80".to_owned(),
    ]));
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["10.0.0.2:80"],"machine":"10.0.0.1:80"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::MachineReply = serde_json::from_str(&text).unwrap();
    assert!(r.ok, "{text}");
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/machine",
        r#"{"parts":["10.0.0.1:80"],"machine":"pc"}"#,
    )
    .await;
    // A 200 with the reason (never an HTTP error the browser would log);
    // nothing stored; the refusal logged for the part, by the operator.
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::MachineReply = serde_json::from_str(&text).unwrap();
    assert!(!r.ok, "{text}");
    assert_eq!(
        r.message,
        "10.0.0.1:80 stays in the machine 10.0.0.1:80 whatever its join: rename the machine itself"
    );
    assert_eq!(r.places.machine_of("10.0.0.1:80"), None);
    assert_eq!(r.places.machine_of("10.0.0.2:80"), Some("10.0.0.1:80"));
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/changes").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    let log: Vec<dcontroller_api::ChangeEntry> = serde_json::from_slice(&text).unwrap();
    let refused: Vec<_> = log
        .iter()
        .filter(|e| e.kind == "place" && e.what == "machine" && e.rx_device == "10.0.0.1:80")
        .collect();
    assert_eq!(refused.len(), 1, "{log:?}");
    assert!(!refused[0].ok);
    assert_eq!(refused[0].user, "op@example.com");
    assert_eq!(refused[0].name_asked.as_deref(), Some("pc"));
    assert_eq!(refused[0].name_after, None);
    assert!(
        refused[0].message.contains("rename the machine itself"),
        "{}",
        refused[0].message
    );
}
