//! `POST /api/ports` over HTTP (#268): a refusal is a 200 with `ok: false`
//! (the browser logs nothing), in words, logged in Changes with what was
//! asked; a mode the server does not know is no request.

use axum::http::StatusCode;

mod common;
use common::{off, post_as_op};

#[tokio::test]
async fn a_port_mode_set_of_a_device_not_listed_is_refused_in_words_and_logged() {
    let shared = off();
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/ports",
        r#"{"device":"stage-rack","mode":"switched"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::netcfg::PortsReply = serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert!(
        r.message
            .starts_with("refused: the device does not answer its network info"),
        "{}",
        r.message
    );
    assert!(r.message.ends_with("nothing sent"), "{}", r.message);
    assert_eq!(r.value, None);
    let log = shared.changes.list().unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (log[0].kind.as_str(), log[0].what.as_str(), log[0].ok),
        ("addressing", "ports", false)
    );
    assert_eq!(log[0].rx_device, "stage-rack");
    assert_eq!(log[0].user, "op@example.com");
    assert_eq!(log[0].name_asked.as_deref(), Some("ports switched"));
    // A mode the server does not know: not a request (nothing logged).
    let (status, _) = post_as_op(
        shared.clone(),
        "/api/ports",
        r#"{"device":"stage-rack","mode":"split"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(shared.changes.list().unwrap().len(), 1);
}
