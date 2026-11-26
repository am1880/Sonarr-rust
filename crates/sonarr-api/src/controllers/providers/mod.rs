//! Controllers for the `providers` feature area: indexers, download
//! clients, notifications (connections), import lists and metadata
//! consumers (upstream `ProviderControllerBase` and its subclasses), plus
//! `GET /api/v3/indexerflag`.

use axum::routing::get;
use axum::Router;

use crate::json::ApiJson;
use crate::resources::IndexerFlagResource;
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
        .route("/indexerflag", get(indexer_flags))
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

/// Upstream `IndexerFlags` (name, value), in declaration order.
const INDEXER_FLAGS: &[(&str, i32)] = &[
    ("Freeleech", 1),
    ("Halfleech", 2),
    ("DoubleUpload", 4),
    ("Internal", 8),
    ("Scene", 16),
    ("Freeleech75", 32),
    ("Freeleech25", 64),
    ("Nuked", 128),
];

/// `IndexerFlagController.GetAll`.
async fn indexer_flags() -> ApiJson<Vec<IndexerFlagResource>> {
    ApiJson::ok(
        INDEXER_FLAGS
            .iter()
            .map(|(name, id)| IndexerFlagResource {
                id: *id,
                name: Some((*name).to_string()),
                name_lower: Some(name.to_lowercase()),
            })
            .collect(),
    )
}
