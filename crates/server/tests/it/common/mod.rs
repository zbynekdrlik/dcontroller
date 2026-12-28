//! What the http test files share: a server with nothing on, a web
//! directory, and a JSON POST by the operator.

pub mod card;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dcontroller::app;
use http_body_util::BodyExt;
use tower::ServiceExt;

pub fn off() -> dcontroller::Shared {
    let log = tempfile::NamedTempFile::new()
        .unwrap()
        .into_temp_path()
        .to_path_buf();
    dcontroller::Shared {
        clocks: dcontroller::clocks::Latest::default(),
        losses: dcontroller::losses::Latest::default(),
        dsync: dcontroller::dsync::Latest::default(),
        video: dcontroller::video::Latest::default(),
        dante: std::sync::Arc::new(std::sync::RwLock::new(dcontroller::dante::State::off(
            None, None,
        ))),
        changes: std::sync::Arc::new(dcontroller::change::Changes::new(log)),
        history: std::sync::Arc::new(dcontroller::history::Store::memory().unwrap()),
        meters: std::sync::Arc::default(),
        far: std::sync::Arc::default(),
        mdns: std::sync::Arc::default(),
        scenes: std::sync::Arc::default(),
        carry: std::sync::Arc::default(),
        reroute: std::sync::Arc::default(),
        elsewhere: std::sync::Arc::default(),
        services: std::sync::Arc::default(),
        switches: std::sync::Arc::default(),
        resend: std::sync::Arc::default(),
        resend_switch: std::sync::Arc::default(),
        netcfg: std::sync::Arc::default(),
        tls: None,
        dstack_pins: std::sync::Arc::default(),
        addresses: std::sync::Arc::default(),
        tally_wifi: std::sync::Arc::default(),
        late_accepted: std::sync::Arc::default(),
        readiness: std::sync::Arc::default(),
        rigtest: std::sync::Arc::default(),
        alarms: std::sync::Arc::default(),
        locks: std::sync::Arc::default(),
    }
}

pub fn web() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("index.html"), "<html>shell</html>").unwrap();
    std::fs::write(d.path().join("manifest.webmanifest"), "{\"name\":\"x\"}").unwrap();
    d
}

/// A JSON POST by the operator through Access on `shared`: status, body.
pub async fn post_as_op(
    shared: dcontroller::Shared,
    uri: &str,
    body: &str,
) -> (StatusCode, String) {
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(
            Request::post(uri)
                .header("content-type", "application/json")
                .header("cf-access-authenticated-user-email", "op@example.com")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}
