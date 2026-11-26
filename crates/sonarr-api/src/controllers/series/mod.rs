//! Controllers for the `series` feature area: series, lookup, editor,
//! import, folder, season pass, root folders and media covers.

use axum::Router;

use crate::state::AppState;

pub mod media_cover;
pub mod resource;
pub mod root_folder;
#[allow(clippy::module_inception)]
pub mod series;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(series::routes())
        .merge(root_folder::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new().merge(media_cover::routes())
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}
