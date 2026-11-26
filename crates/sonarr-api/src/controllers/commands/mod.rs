//! Controllers for the `commands` feature area: the command queue
//! (`/api/v3/command`), the scheduled tasks (`/api/v3/system/task`) and the
//! SignalR hub (`/signalr/messages`).

use axum::Router;

use crate::state::AppState;

pub mod command;
pub mod signalr;
pub mod task;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new().merge(command::routes()).merge(task::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without the API/UI policies. The SignalR hub checks its
/// own API key (`access_token` query, as upstream's `SignalR` scheme).
pub fn anonymous_routes() -> Router<AppState> {
    signalr::routes()
}
