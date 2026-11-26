//! Controllers for the `activity` feature area: history, blocklist, queue,
//! logs and the system utilities (disk space, file system, updates,
//! backups, media covers, parse, release, manual import, rename).

use axum::Router;

use crate::state::AppState;

pub mod blocklist;
pub mod common;
pub mod history;
pub mod logs;
pub mod parse;
pub mod queue;
pub mod system;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(history::routes())
        .merge(blocklist::routes())
        .merge(queue::routes())
        .merge(logs::v3_routes())
        .merge(system::v3_routes())
        .merge(parse::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
        .merge(logs::ui_routes())
        .merge(system::ui_routes())
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}
