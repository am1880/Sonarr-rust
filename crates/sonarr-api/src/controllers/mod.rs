//! Controllers, one module per upstream controller.
//!
//! To add a controller: create a module exposing `pub fn routes() ->
//! Router<AppState>` (paths relative to its group, lowercase as upstream's
//! `LowercaseUrls`, ids as `/{id}` read with [`crate::extract::IdPath`]),
//! then add one `.merge(..)` line to the matching group below.

use axum::Router;

use crate::state::AppState;

pub mod api_info;
pub mod health;
pub mod initialize;
pub mod language;
pub mod localization;
pub mod ping;
pub mod system;

/// `[V3ApiController]` routes, mounted at `/api/v3`; API-key policy.
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(health::routes())
        .merge(language::routes())
        .merge(localization::routes())
        .merge(system::routes())
}

/// Other routes under the API-key fallback policy (`GET /api`).
pub fn api_routes() -> Router<AppState> {
    Router::new().merge(api_info::routes())
}

/// `[AllowAnonymous]` routes.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new().merge(ping::routes())
}

/// `[Authorize(Policy = "UI")]` routes (frontend).
pub fn ui_routes() -> Router<AppState> {
    Router::new().merge(initialize::routes())
}
