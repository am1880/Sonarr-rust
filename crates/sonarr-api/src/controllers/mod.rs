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
pub mod language_profile;
pub mod localization;
pub mod ping;
pub mod system;

// Feature areas, one directory per owner. Each exposes `v3_routes()`,
// `ui_routes()` and `anonymous_routes()`.
pub mod activity;
pub mod commands;
pub mod episodes;
pub mod frontend;
pub mod imports;
pub mod library;
pub mod maintenance;
pub mod providers;
pub mod releases;
pub mod series;
pub mod settings;

/// `[V3ApiController]` routes, mounted at `/api/v3`; API-key policy.
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(health::routes())
        .merge(language::routes())
        .merge(language_profile::routes())
        .merge(localization::routes())
        .merge(system::routes())
        .merge(series::v3_routes())
        .merge(episodes::v3_routes())
        .merge(settings::v3_routes())
        .merge(providers::v3_routes())
        .merge(commands::v3_routes())
        .merge(activity::v3_routes())
        .merge(frontend::v3_routes())
        .merge(library::v3_routes())
        .merge(releases::v3_routes())
        .merge(imports::v3_routes())
        .merge(maintenance::v3_routes())
}

/// Other routes under the API-key fallback policy (`GET /api`).
pub fn api_routes() -> Router<AppState> {
    Router::new().merge(api_info::routes())
}

/// `[AllowAnonymous]` routes.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
        .merge(ping::routes())
        .merge(series::anonymous_routes())
        .merge(episodes::anonymous_routes())
        .merge(settings::anonymous_routes())
        .merge(providers::anonymous_routes())
        .merge(commands::anonymous_routes())
        .merge(activity::anonymous_routes())
        .merge(frontend::anonymous_routes())
        .merge(library::anonymous_routes())
        .merge(releases::anonymous_routes())
        .merge(imports::anonymous_routes())
        .merge(maintenance::anonymous_routes())
}

/// `[Authorize(Policy = "UI")]` routes (frontend).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
        .merge(initialize::routes())
        .merge(series::ui_routes())
        .merge(episodes::ui_routes())
        .merge(settings::ui_routes())
        .merge(providers::ui_routes())
        .merge(commands::ui_routes())
        .merge(activity::ui_routes())
        .merge(frontend::ui_routes())
        .merge(library::ui_routes())
        .merge(releases::ui_routes())
        .merge(imports::ui_routes())
        .merge(maintenance::ui_routes())
}
