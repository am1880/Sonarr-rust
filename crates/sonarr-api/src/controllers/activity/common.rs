//! Shared helpers of the activity controllers: error mapping, paging
//! conversion and the small resource mappings they share.

use axum::http::StatusCode;
use sonarr_core::models::{Episode, Language, QualityModel, Series};
use sonarr_core::services::activity::{self as core_activity, ActivityError};

use crate::error::ApiError;
use crate::paging::PagingSpec as ApiPagingSpec;
use crate::resources::mappers;
use crate::resources::{self as api, SortDirection};

/// Maps a service error to upstream's response.
pub fn api_error(e: ActivityError) -> ApiError {
    match e {
        ActivityError::NotFound(m) if m.is_empty() => ApiError::Client {
            status: StatusCode::NOT_FOUND,
            message: "NotFound".into(),
        },
        ActivityError::NotFound(m) => ApiError::ModelNotFound(m),
        ActivityError::InvalidOperation(m) => ApiError::InvalidOperation(m),
        ActivityError::BadRequest(m) if m.is_empty() => ApiError::Client {
            status: StatusCode::BAD_REQUEST,
            message: "BadRequest".into(),
        },
        ActivityError::BadRequest(m) => ApiError::BadRequest(m),
        other => ApiError::Internal(other.to_string()),
    }
}

/// The API paging spec as a media repository spec.
pub fn db_spec(spec: &ApiPagingSpec) -> core_activity::PagingSpec {
    core_activity::PagingSpec {
        page: i64::from(spec.page.max(1)),
        page_size: i64::from(spec.page_size.max(0)),
        sort_key: Some(spec.sort_key.clone()),
        sort_direction: match spec.sort_direction {
            SortDirection::Descending => core_activity::SortDirection::Descending,
            SortDirection::Ascending => core_activity::SortDirection::Ascending,
            SortDirection::Default => core_activity::SortDirection::Default,
        },
    }
}

/// Saturating `i64` → `i32` for counts.
pub fn count_i32(n: i64) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

pub fn languages(langs: &[Language]) -> Vec<api::Language> {
    langs.iter().map(mappers::language).collect()
}

pub fn quality(q: &QualityModel) -> api::QualityModel {
    mappers::quality_model_resource(q)
}

pub fn series(s: &Series) -> api::SeriesResource {
    mappers::series_resource(s, false)
}

pub fn episode(e: &Episode) -> api::EpisodeResource {
    mappers::episode_resource(e)
}

pub fn protocol(p: sonarr_core::models::DownloadProtocol) -> api::DownloadProtocol {
    api::DownloadProtocol::from_i32(p.as_i32()).unwrap_or_default()
}

/// Whether `value` (an `int[]` query value) binds: a list of ids.
pub fn ids(q: &crate::query::QueryParams, key: &str) -> Result<Vec<i32>, ApiError> {
    q.parse_all(key)
}
