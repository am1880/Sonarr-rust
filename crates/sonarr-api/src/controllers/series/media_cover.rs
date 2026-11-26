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
    Router::new()
        .route("/MediaCover/{series_id}/{filename}", get(cover))
        .route("/MediaCoverProxy/{hash}/{filename}", get(proxy))
}

fn content_type(filename: &str) -> Option<&'static str> {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".jpg") {
        Some("image/jpeg")
    } else if lower.ends_with(".png") {
        Some("image/png")
    } else if lower.ends_with(".gif") {
        Some("image/gif")
    } else {
        None
    }
}

/// `poster-500.jpg` → `poster.jpg` (upstream `RegexResizedImage`).
fn without_size(filename: &str) -> Option<String> {
    let (stem, ext) = filename.rsplit_once('.')?;
    let (base, size) = stem.rsplit_once('-')?;
    (!size.is_empty() && size.bytes().all(|b| b.is_ascii_digit())).then(|| format!("{base}.{ext}"))
}

fn image(bytes: Vec<u8>, content_type: &'static str) -> Response {
    let mut res = (StatusCode::OK, bytes).into_response();
    res.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    res
}

async fn read_non_empty(path: &std::path::Path) -> Option<Vec<u8>> {
    tokio::fs::read(path).await.ok().filter(|b| !b.is_empty())
}

async fn cover(
    State(state): State<AppState>,
    Path((series_id, filename)): Path<(String, String)>,
) -> ApiResult<Response> {
    let series_id: i32 = series_id.parse().map_err(|_| ApiError::NotFound)?;
    let content_type = content_type(&filename).ok_or(ApiError::NotFound)?;
    if filename.contains(['/', '\\']) || filename.contains("..") {
        return Err(ApiError::NotFound);
    }
    let folder = media_covers::series_cover_folder(state.core()?, series_id);
    if let Some(bytes) = read_non_empty(&folder.join(&filename)).await {
        return Ok(image(bytes, content_type));
    }
    if let Some(base) = without_size(&filename) {
        if let Some(bytes) = read_non_empty(&folder.join(base)).await {
            return Ok(image(bytes, content_type));
        }
    }
    Err(ApiError::NotFound)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_resize_suffix() {
        assert_eq!(
            without_size("poster-500.jpg").as_deref(),
            Some("poster.jpg")
        );
        assert_eq!(without_size("poster.jpg"), None);
        assert_eq!(without_size("clear-logo.png"), None);
    }
}
