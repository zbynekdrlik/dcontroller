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
