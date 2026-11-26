//! Controllers for the `providers` feature area: indexers, download
//! clients, notifications (connections), import lists and metadata
//! consumers (upstream `ProviderControllerBase` and its subclasses), plus
//! `GET /api/v3/indexerflag`.

use axum::Router;

use crate::state::AppState;

pub mod common;
pub mod kinds;

pub use common::ProviderApi;
pub use kinds::{DownloadClientApi, ImportListApi, IndexerApi, MetadataApi, NotificationApi};

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(common::routes::<IndexerApi>())
        .merge(common::routes::<DownloadClientApi>())
        .merge(common::routes::<NotificationApi>())
        .merge(common::routes::<ImportListApi>())
        .merge(common::routes::<MetadataApi>())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}
