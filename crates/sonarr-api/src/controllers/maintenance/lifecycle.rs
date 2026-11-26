//! `SystemController` `POST /system/shutdown` and `POST /system/restart`:
//! record the request; the binary then shuts down gracefully as on SIGTERM
//! (and restarts, or in Docker exits for the restart policy).

use axum::extract::State;
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use sonarr_core::services::maintenance::lifecycle::Lifecycle;

use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system/shutdown", post(shutdown))
        .route("/system/restart", post(restart))
}

async fn shutdown(State(state): State<AppState>) -> ApiResult<ApiJson<Value>> {
    Lifecycle::for_context(state.core()?).shutdown();
    Ok(ApiJson::ok(json!({ "shuttingDown": true })))
}

async fn restart(State(state): State<AppState>) -> ApiResult<ApiJson<Value>> {
    Lifecycle::for_context(state.core()?).restart();
    Ok(ApiJson::ok(json!({ "restarting": true })))
}
