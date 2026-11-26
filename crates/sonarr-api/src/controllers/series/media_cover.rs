//! `Sonarr.Http/Frontend/Mappers` / `MediaCoverController`: serves
//! `/MediaCover/{seriesId}/{file}` from `<appdata>/MediaCover` and
//! `/MediaCoverProxy/{hash}/{file}` (remote covers of series that are not
//! in the library yet, registered by the lookup).

use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use sonarr_core::services::series::media_covers;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/MediaCoverProxy/{hash}/{filename}", get(proxy))
}

async fn proxy(
    State(state): State<AppState>,
    Path((hash, _filename)): Path<(String, String)>,
) -> ApiResult<Response> {
    let ctx = state.core()?;
    let url = media_covers::proxied_url(ctx, &hash)
        .ok_or_else(|| ApiError::Internal("Url no longer in cache".into()))?;
    let res = ctx
        .http()
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| ApiError::Internal(format!("unable to fetch cover: {e}")))?;
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = res
        .bytes()
        .await
        .map_err(|e| ApiError::Internal(format!("unable to fetch cover: {e}")))?;
    let mut response = (StatusCode::OK, bytes.to_vec()).into_response();
    let ct = content_type
        .and_then(|c| HeaderValue::from_str(&c).ok())
        .unwrap_or_else(|| HeaderValue::from_static("image/jpeg"));
    response.headers_mut().insert(header::CONTENT_TYPE, ct);
    Ok(response)
}
