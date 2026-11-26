//! The media cover cache `<app_data>/MediaCover/{seriesId}/` (upstream
//! `MediaCover/MediaCoverService.cs` and `MediaCoverController`).
//!
//! A missing cover is downloaded from the series' remote image URL into the
//! cache when it is first requested. Resized variants (`poster-500.jpg`,
//! `fanart-360.jpg`, ...) are not generated; a request for one is served
//! the full-size image, as upstream does when the resized file is missing.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use sonarr_db::repositories::media::SeriesRepository;

use super::error::{ActivityError, ActivityResult};
use super::mapping::series_from_row;
use crate::app::AppContext;
use crate::models::MediaCoverType;

fn file_name_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^[A-Za-z0-9_.-]+\.(jpg|png|gif)$").ok())
        .as_ref()
}

fn resized_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)-\d+\.jpg$").ok())
        .as_ref()
}

/// The cache folder of a series.
pub fn series_cover_folder(ctx: &AppContext, series_id: i32) -> PathBuf {
    ctx.app_data()
        .join("MediaCover")
        .join(series_id.to_string())
}

/// The content type of an image file name.
pub fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        _ => "application/octet-stream",
    }
}

async fn non_empty_file(path: &Path) -> bool {
    matches!(tokio::fs::metadata(path).await, Ok(m) if m.is_file() && m.len() > 0)
}

fn cover_type_for(stem: &str) -> Option<MediaCoverType> {
    Some(match stem.to_ascii_lowercase().as_str() {
        "poster" => MediaCoverType::Poster,
        "banner" => MediaCoverType::Banner,
        "fanart" => MediaCoverType::Fanart,
        "screenshot" => MediaCoverType::Screenshot,
        "headshot" => MediaCoverType::Headshot,
        "clearlogo" => MediaCoverType::Clearlogo,
        _ => return None,
    })
}

/// The cached cover file for `filename` of a series, downloading it when it
/// is not cached yet. `None` when the name is invalid or no image exists.
pub async fn cover_file(
    ctx: &AppContext,
    series_id: i32,
    filename: &str,
) -> ActivityResult<Option<PathBuf>> {
    if !file_name_regex().is_some_and(|re| re.is_match(filename)) || filename.contains("..") {
        return Ok(None);
    }
    let folder = series_cover_folder(ctx, series_id);
    let path = folder.join(filename);
    if non_empty_file(&path).await {
        return Ok(Some(path));
    }
    // A missing resized image falls back to the full-size one.
    let base_name = resized_regex()
        .map(|re| re.replace(filename, ".jpg").into_owned())
        .unwrap_or_else(|| filename.to_string());
    let base = folder.join(&base_name);
    if base_name != filename && non_empty_file(&base).await {
        return Ok(Some(base));
    }
    if download_cover(ctx, series_id, &base_name, &base).await? {
        return Ok(Some(base));
    }
    Ok(None)
}

/// Downloads the series' remote image for `base_name` (`poster.jpg`, ...)
/// to `target`. `false` when the series or image is unknown or the
/// download fails.
async fn download_cover(
    ctx: &AppContext,
    series_id: i32,
    base_name: &str,
    target: &Path,
) -> ActivityResult<bool> {
    let stem = Path::new(base_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(cover_type) = cover_type_for(&stem) else {
        return Ok(false);
    };
    let Some(row) = SeriesRepository::new(ctx.main_db().pool())
        .find(series_id)
        .await?
    else {
        return Ok(false);
    };
    let series = series_from_row(&row);
    let Some(url) = series
        .images
        .iter()
        .find(|i| i.cover_type == cover_type)
        .and_then(|i| i.remote_url.clone().or_else(|| i.url.clone()))
        .filter(|u| u.starts_with("http"))
    else {
        return Ok(false);
    };
    let response = match ctx.http().get(&url).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            tracing::debug!(status = %r.status(), "media cover download failed");
            return Ok(false);
        }
        Err(e) => {
            tracing::debug!(error = %e, "media cover download failed");
            return Ok(false);
        }
    };
    let bytes = response
        .bytes()
        .await
        .map_err(|e| ActivityError::Http(e.to_string()))?;
    if bytes.is_empty() {
        return Ok(false);
    }
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // Write to a temporary name first so a partial file is never served.
    let tmp = target.with_extension("part");
    tokio::fs::write(&tmp, &bytes).await?;
    tokio::fs::rename(&tmp, target).await?;
    Ok(true)
}
