//! The scenes' HTTP routes (#168): every action answers [`api::SceneReply`]
//! (a refusal is a `200` with `ok: false`, so the browser logs nothing),
//! the work runs on a blocking thread, and each write is logged with the
//! user.

use std::time::Instant;

use axum::extract::State;
use axum::http::StatusCode;

use crate::asked::Asked;
use crate::{Shared, user};

/// A scene request's error as an HTTP answer, logged.
fn scene_error(what: &str, e: super::SceneError) -> (StatusCode, String) {
    let code = match &e {
        super::SceneError::Bad(_) => StatusCode::BAD_REQUEST,
        super::SceneError::NotFound(_) => StatusCode::NOT_FOUND,
        super::SceneError::Refused(_) => StatusCode::CONFLICT,
        super::SceneError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    tracing::warn!(what, status = %code, error = %e, "scene: request not done");
    (code, e.to_string())
}

/// A draft's, save's or switch's outcome as its answer: a refusal is a
/// `200` with `ok: false` (the page shows it), other errors stay HTTP errors.
fn scene_reply<T>(
    what: &str,
    r: Result<T, super::SceneError>,
) -> Result<axum::Json<dcontroller_api::SceneReply<T>>, (StatusCode, String)> {
    match r {
        Ok(v) => Ok(axum::Json(dcontroller_api::SceneReply {
            ok: true,
            message: String::new(),
            value: Some(v),
        })),
        Err(super::SceneError::Refused(m)) => {
            tracing::warn!(what, message = %m, "scene: refused");
            Ok(axum::Json(dcontroller_api::SceneReply {
                ok: false,
                message: m,
                value: None,
            }))
        }
        Err(e) => Err(scene_error(what, e)),
    }
}

fn task_failed(what: &str, e: tokio::task::JoinError) -> (StatusCode, String) {
    tracing::error!(what, error = %e, "scene: task failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "task failed".to_owned())
}

/// `GET /api/scenes`: every saved scene, the newest first (#168).
pub(crate) async fn scene_list(
    State(s): State<Shared>,
) -> Result<axum::Json<Vec<dcontroller_api::Scene>>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || s.history.scenes())
        .await
        .map_err(|e| task_failed("list", e))?
        .map(axum::Json)
        .map_err(|e| scene_error("list", super::SceneError::Store(e)))
}

/// `GET /api/scenes/services`: the rig services whose settings a scene can
/// hold (#252): the ones that serve settings, asked now.
pub(crate) async fn scene_services(
    State(s): State<Shared>,
) -> Result<axum::Json<Vec<dcontroller_api::SceneService>>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || s.scenes.services())
        .await
        .map_err(|e| task_failed("services", e))
        .map(axum::Json)
}

/// `POST /api/scenes/draft`: the rows a save of these receivers would
/// hold now, to show before the operator confirms. Stores nothing.
pub(crate) async fn scene_draft(
    State(s): State<Shared>,
    axum::Json(req): axum::Json<dcontroller_api::SceneSave>,
) -> Result<
    axum::Json<dcontroller_api::SceneReply<dcontroller_api::SceneDraft>>,
    (StatusCode, String),
> {
    let r = tokio::task::spawn_blocking(move || s.scenes.draft(&s.history, &s.dante, &req))
        .await
        .map_err(|e| task_failed("draft", e))?;
    scene_reply("draft", r)
}

/// `POST /api/scenes/save`: stores the draft the operator confirmed.
pub(crate) async fn scene_save(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<dcontroller_api::SceneSave>,
) -> Result<axum::Json<dcontroller_api::SceneReply<dcontroller_api::Scene>>, (StatusCode, String)> {
    let (who, since) = (user(&headers), Instant::now());
    let r = tokio::task::spawn_blocking(move || {
        let asked = Asked { user: &who, since };
        s.scenes.save(&s.history, &s.changes, &s.dante, asked, &req)
    })
    .await
    .map_err(|e| task_failed("save", e))?;
    scene_reply("save", r)
}

/// `POST /api/scenes/preview`: what a switch would change, row by row,
/// with warnings. Sends nothing.
pub(crate) async fn scene_preview(
    State(s): State<Shared>,
    axum::Json(req): axum::Json<dcontroller_api::SceneName>,
) -> Result<axum::Json<dcontroller_api::ScenePreview>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || s.scenes.preview(&s.history, &s.dante, &req.name))
        .await
        .map_err(|e| task_failed("preview", e))?
        .map(axum::Json)
        .map_err(|e| scene_error("preview", e))
}

/// `POST /api/scenes/apply`: switches to a scene the operator confirmed.
pub(crate) async fn scene_apply(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<dcontroller_api::SceneApply>,
) -> Result<
    axum::Json<dcontroller_api::SceneReply<dcontroller_api::SceneResult>>,
    (StatusCode, String),
> {
    let (who, since) = (user(&headers), Instant::now());
    let r = tokio::task::spawn_blocking(move || {
        let asked = Asked { user: &who, since };
        s.scenes
            .apply(&s.history, &s.changes, &s.dante, asked, &req)
    })
    .await
    .map_err(|e| task_failed("apply", e))?;
    scene_reply("apply", r)
}

/// `GET /api/scenes/last`: the last scene switched to and the rows that
/// differ from it now (read live); `null` before the first switch.
pub(crate) async fn scene_last(
    State(s): State<Shared>,
) -> Result<axum::Json<Option<dcontroller_api::LastSwitch>>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || s.scenes.last(&s.history, &s.dante))
        .await
        .map_err(|e| task_failed("last", e))?
        .map(axum::Json)
        .map_err(|e| scene_error("last", e))
}

/// `POST /api/scenes/delete`: deletes a scene the operator confirmed.
pub(crate) async fn scene_delete(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<dcontroller_api::SceneName>,
) -> Result<StatusCode, (StatusCode, String)> {
    let who = user(&headers);
    tokio::task::spawn_blocking(move || s.scenes.delete(&s.history, &s.changes, &who, &req.name))
        .await
        .map_err(|e| task_failed("delete", e))?
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| scene_error("delete", e))
}

/// `POST /api/scenes/rename`: the scene takes the new names of devices
/// renamed outside dcontroller that the operator confirmed (#251). The
/// answer is its preview under them; a refusal (they moved since) is a
/// `200` with `ok: false`.
pub(crate) async fn scene_rename(
    State(s): State<Shared>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<dcontroller_api::SceneRenames>,
) -> Result<
    axum::Json<dcontroller_api::SceneReply<dcontroller_api::ScenePreview>>,
    (StatusCode, String),
> {
    let (who, since) = (user(&headers), Instant::now());
    let r = tokio::task::spawn_blocking(move || {
        let asked = Asked { user: &who, since };
        s.scenes
            .rename(&s.history, &s.changes, &s.dante, asked, &req)
    })
    .await
    .map_err(|e| task_failed("rename", e))?;
    scene_reply("rename", r)
}
