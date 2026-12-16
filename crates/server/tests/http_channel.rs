//! A carried TX channel rename over HTTP (#164): the plan and the run
//! answer a refusal as a 200 with `ok: false` (the browser logs nothing),
//! in words, and nothing is sent or logged as a change.

use axum::http::StatusCode;
use dcontroller_api::{ChangeResult, ChannelPlan, RenameReply, RenameResult};

mod common;
use common::{off, post_as_op};

#[tokio::test]
async fn a_channel_rename_of_a_device_not_listed_is_refused_in_words() {
    let shared = off();
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/rename/channel/plan",
        r#"{"device":"stage-rack","channel":1,"name":"01","was":"ZUZKA mic 01"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: RenameReply<ChannelPlan> = serde_json::from_str(&text).unwrap();
    assert!(!r.ok && r.value.is_none());
    assert_eq!(
        r.message,
        "stage-rack is not listed (discovery off or device gone)"
    );
    let plan = r#"{"device":"stage-rack","channel":1,"label":"ZUZKA mic 01","name":"01","renamed":true,"subscriptions":[]}"#;
    let (status, text) = post_as_op(shared.clone(), "/api/rename/channel", plan).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: RenameReply<RenameResult> = serde_json::from_str(&text).unwrap();
    assert!(!r.ok && r.value.is_none());
    assert!(r.message.contains("not listed"), "{}", r.message);
    // Refused before anything was sent: no change in the log.
    assert_eq!(shared.changes.list().unwrap(), vec![]);
}

#[tokio::test]
async fn a_bare_tx_label_rename_is_refused_and_a_reset_is_not() {
    let shared = off();
    // A new TX label goes through the carried path: its receivers and scene
    // rows would be left on the old one.
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/rename",
        r#"{"device":"stage-rack","target":{"tx":3},"name":"TB"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: ChangeResult = serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert!(
        r.message.contains("/api/rename/channel/plan"),
        "{}",
        r.message
    );
    // A reset to the default (only the device knows it) is still sent bare;
    // here it is refused only for the device not being listed.
    let (_, text) = post_as_op(
        shared.clone(),
        "/api/rename",
        r#"{"device":"stage-rack","target":{"tx":3},"name":null}"#,
    )
    .await;
    let r: ChangeResult = serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert_eq!(
        r.message,
        "stage-rack is not listed (discovery off or device gone)"
    );
    // An RX label is renamed bare: nothing subscribes by it.
    let (_, text) = post_as_op(
        shared.clone(),
        "/api/rename",
        r#"{"device":"stage-rack","target":{"rx":1},"name":"In 1"}"#,
    )
    .await;
    let r: ChangeResult = serde_json::from_str(&text).unwrap();
    assert!(r.message.contains("not listed"), "{}", r.message);
}
