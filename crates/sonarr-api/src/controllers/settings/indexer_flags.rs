//! `Indexers/IndexerFlagController.cs`: `GET indexerflag`, every
//! `IndexerFlags` member as `{id, name, nameLower}` (`id` always written).

use axum::routing::get;
use axum::Router;
use serde::Serialize;
use sonarr_core::models::IndexerFlags;

use crate::json::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/indexerflag", get(list))
}

/// `IndexerFlagResource` (its `id` uses `DefaultValueHandling.Include`, so
/// it is not the generated DTO, which omits a zero id).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IndexerFlagResource {
    pub id: i32,
    pub name: String,
    #[serde(rename = "nameLower")]
    pub name_lower: String,
}

/// Every named flag, in bit order. Includes `Subtitles` (256), which the
/// parser can report, so clients can name it.
pub fn indexer_flag_resources() -> Vec<IndexerFlagResource> {
    IndexerFlags::NAMED
        .iter()
        .map(|(flag, name)| IndexerFlagResource {
            id: flag.bits(),
            name: (*name).to_owned(),
            name_lower: name.to_lowercase(),
        })
        .collect()
}

async fn list() -> ApiJson<Vec<IndexerFlagResource>> {
    ApiJson::ok(indexer_flag_resources())
}
