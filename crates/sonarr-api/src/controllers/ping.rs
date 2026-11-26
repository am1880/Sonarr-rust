//! `Sonarr.Http/Ping/PingController.cs`: `GET|HEAD /ping`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use crate::json::ApiJson;
use crate::resources::PingResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    // `get` also answers HEAD (without a body).
    Router::new().route("/ping", get(ping))
}

async fn ping(State(state): State<AppState>) -> Response {
    match state.system.ping().await {
        Ok(()) => ApiJson::typed(PingResource {
            status: Some("OK".into()),
        })
        .into_response(),
        Err(_) => ApiJson::typed(PingResource {
            status: Some("Error".into()),
        })
        .with_status(StatusCode::INTERNAL_SERVER_ERROR)
        .into_response(),
    }
}
