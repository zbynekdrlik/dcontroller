//! `GET /api/addresses` (#345): the pages the box's config names, with
//! nothing read yet.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dcontroller::app;
use http_body_util::BodyExt;
use tower::ServiceExt;

use crate::common::{off, web};

#[tokio::test]
async fn the_configs_pages_are_given_before_anything_is_read() {
    let page = dcontroller_api::Page {
        on: "desk".into(),
        name: "Desk".into(),
        url: "https://desk.example.org/".into(),
        local: vec!["http://desk.lan:8490/".into()],
    };
    let mut shared = off();
    shared.addresses =
        std::sync::Arc::new(dcontroller::addresses::Addresses::new(vec![page.clone()]));
    let dir = web();
    let res = app(dir.path(), shared)
        .oneshot(Request::get("/api/addresses").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let got: dcontroller_api::Addresses = serde_json::from_slice(&body).unwrap();
    assert_eq!(got.pages, [page]);
    assert!(got.names.is_empty());
}
