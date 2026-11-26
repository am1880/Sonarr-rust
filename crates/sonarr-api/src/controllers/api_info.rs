//! `Sonarr.Http/ApiInfoController.cs`: `GET /api`.
//!
//! Upstream's develop branch answers `{"current":"v5","deprecated":["v3"]}`;
//! this implementation only serves v3, so it answers like Sonarr v4
//! releases do: `{"current":"v3","deprecated":[]}`.

use axum::routing::get;
use axum::Router;

use crate::json::ApiJson;
use crate::resources::ApiInfoResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api", get(api_info))
}

async fn api_info() -> ApiJson<ApiInfoResource> {
    ApiJson::typed(ApiInfoResource {
        current: Some("v3".into()),
        deprecated: Some(Vec::new()),
    })
}
