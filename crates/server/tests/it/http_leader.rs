//! `POST /api/leader` over HTTP (#334): a refusal is a 200 with `ok: false`
//! (the browser logs nothing), in words, logged in Changes with what was
//! asked.

use axum::http::StatusCode;

use crate::common::{off, post_as_op};

#[tokio::test]
async fn a_preferred_leader_set_of_a_device_not_listed_is_refused_in_words_and_logged() {
    let shared = off();
    let (status, text) = post_as_op(
        shared.clone(),
        "/api/leader",
        r#"{"device":"stage-rack","clock":"00:1d:c1:1a:44:30","on":true}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let r: dcontroller_api::netcfg::LeaderReply = serde_json::from_str(&text).unwrap();
    assert!(!r.ok);
    assert!(
        r.message
            .starts_with("refused: the device does not answer its clock status")
            && r.message.ends_with("nothing sent"),
        "{}",
        r.message
    );
    assert_eq!(r.value, None);
    let log = shared.changes.list().unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (log[0].kind.as_str(), log[0].what.as_str(), log[0].ok),
        ("addressing", "leader", false)
    );
    assert_eq!(
        (log[0].rx_device.as_str(), log[0].user.as_str()),
        ("stage-rack", "op@example.com")
    );
    assert_eq!(log[0].name_asked.as_deref(), Some("preferred leader on"));
}
