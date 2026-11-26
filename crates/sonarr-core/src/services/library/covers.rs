//! Upstream `MediaCover/MediaCoverService.EnsureCovers` (run on
//! `SeriesUpdatedEvent`): downloads the series' images into
//! `<app_data>/MediaCover/<id>/` when they changed and writes the resized
//! variants.
//!
//! No image library is linked, so the "resized" files are copies of the
//! full-size image (upstream does the same when resizing fails: "using full
//! size image instead").

use std::path::Path;

use reqwest::header::CONTENT_LENGTH;

use crate::app::AppContext;
use crate::models::{MediaCover, MediaCoverType, Series};
use crate::services::series::media_covers::cover_path;

/// Upstream `EnsureResizedCovers` heights per cover type.
pub fn resize_heights(cover_type: MediaCoverType) -> &'static [i32] {
    match cover_type {
        MediaCoverType::Poster | MediaCoverType::Headshot => &[500, 250],
        MediaCoverType::Banner => &[70, 35],
        MediaCoverType::Fanart | MediaCoverType::Screenshot => &[360, 180],
        _ => &[],
    }
}

async fn file_size(path: &Path) -> Option<u64> {
    match tokio::fs::metadata(path).await {
        Ok(m) if m.is_file() => Some(m.len()),
        _ => None,
    }
}

/// Upstream `CoverAlreadyExistsSpecification`: the file exists and has the
/// size the server reports for the URL.
async fn already_exists(ctx: &AppContext, url: &str, path: &Path) -> Result<bool, String> {
    let Some(size) = file_size(path).await else {
        return Ok(false);
    };
    let response = ctx
        .http()
        .head(url)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let length = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    Ok(length == Some(size))
}

async fn download(ctx: &AppContext, url: &str, target: &Path) -> Result<(), String> {
    let response = ctx.http().get(url).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("part");
    tokio::fs::write(&tmp, &bytes)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, target)
        .await
        .map_err(|e| e.to_string())
}

async fn ensure_resized(ctx: &AppContext, series: &Series, cover: &MediaCover, force: bool) {
    let main = cover_path(ctx, series.id.get(), cover.cover_type, None);
    if file_size(&main).await.unwrap_or(0) == 0 {
        return;
    }
    for &height in resize_heights(cover.cover_type) {
        let resized = cover_path(ctx, series.id.get(), cover.cover_type, Some(height));
        if force || file_size(&resized).await.unwrap_or(0) == 0 {
            tracing::debug!("Resizing {:?}-{} for {}", cover.cover_type, height, series);
            if let Err(e) = tokio::fs::copy(&main, &resized).await {
                tracing::debug!(
                    "Couldn't resize media cover {:?}-{} for {}: {e}",
                    cover.cover_type,
                    height,
                    series
                );
            }
        }
    }
}

/// Upstream `EnsureCovers`: returns whether any cover was downloaded.
pub async fn ensure_covers(ctx: &AppContext, series: &Series) -> bool {
    let mut updated = false;
    for cover in &series.images {
        if cover.cover_type == MediaCoverType::Unknown {
            continue;
        }
        let Some(url) = cover
            .remote_url
            .as_deref()
            .filter(|u| u.starts_with("http"))
        else {
            continue;
        };
        let path = cover_path(ctx, series.id.get(), cover.cover_type, None);
        let exists = match already_exists(ctx, url, &path).await {
            Ok(true) => true,
            Ok(false) => {
                tracing::info!(
                    "Downloading {:?} for {} {}",
                    cover.cover_type,
                    series,
                    url
                );
                match download(ctx, url, &path).await {
                    Ok(()) => updated = true,
                    Err(e) => {
                        tracing::warn!("Couldn't download media cover for {}. {}", series, e)
                    }
                }
                false
            }
            Err(e) => {
                tracing::warn!("Couldn't download media cover for {}. {}", series, e);
                false
            }
        };
        ensure_resized(ctx, series, cover, !exists).await;
    }
    updated
}
