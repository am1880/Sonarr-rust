//! Controllers for the `episodes` feature area: episodes, episode files,
//! calendar (and its iCal feed) and wanted (missing / cutoff unmet).

use axum::Router;

use crate::state::AppState;

pub mod calendar;
pub mod common;
pub mod episode;
pub mod episode_file;
pub mod wanted;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(episode::routes())
        .merge(episode_file::routes())
        .merge(calendar::routes())
        .merge(wanted::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication: the iCal feed, which checks
/// the API key itself (`/feed` is outside the `/api` route group).
pub fn anonymous_routes() -> Router<AppState> {
    calendar::feed_routes()
}
