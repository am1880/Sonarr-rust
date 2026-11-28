//! Small reads outside this area's tables, written privately here: series
//! (read-only), quality profiles, custom formats, tags, root folders and
//! the config values the episode services need.

use std::collections::{BTreeMap, BTreeSet};

use sonarr_db::encoding::parse_bool_text;
use sonarr_db::repositories::media::SeriesRepository;
use sonarr_db::repositories::profiles::{
    ConfigRepository, CustomFormatRepository, QualityProfileRepository, RootFolderRepository,
    TagRepository,
};
use sqlx::SqlitePool;

use super::error::{EpisodeError, EpisodeResult};
use super::mapping::{custom_format_from_row, quality_profile_from_row, series_from_row};
use crate::disk::path_ext::{get_parent_path, is_parent_path};
use crate::disk::RecycleBinSettings;
use crate::ids::{QualityProfileId, SeriesId};
use crate::models::{CustomFormat, QualityProfile, Series};

/// `ISeriesService.GetSeries`: `NotFound` when missing.
pub async fn get_series(pool: &SqlitePool, id: SeriesId) -> EpisodeResult<Series> {
    let row = SeriesRepository::new(pool)
        .find(id.get())
        .await?
        .ok_or(EpisodeError::NotFound {
            entity: "Series",
            id: id.get(),
        })?;
    Ok(series_from_row(&row))
}

/// `ISeriesService.FindSeries(ids)`: the series that exist, by id.
pub async fn find_series(
    pool: &SqlitePool,
    ids: &[SeriesId],
) -> EpisodeResult<BTreeMap<SeriesId, Series>> {
    let mut raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
    raw.sort_unstable();
    raw.dedup();
    Ok(SeriesRepository::new(pool)
        .find_many(&raw)
        .await?
        .iter()
        .map(|r| (SeriesId::new(r.id), series_from_row(r)))
        .collect())
}

/// All custom formats.
pub async fn all_custom_formats(pool: &SqlitePool) -> EpisodeResult<Vec<CustomFormat>> {
    Ok(CustomFormatRepository::new(pool)
        .all()
        .await?
        .iter()
        .map(custom_format_from_row)
        .collect())
}

/// All quality profiles, with format items of deleted formats dropped.
pub async fn all_quality_profiles(
    pool: &SqlitePool,
    formats: &[CustomFormat],
) -> EpisodeResult<Vec<QualityProfile>> {
    let known: BTreeSet<i32> = formats.iter().map(|f| f.id.get()).collect();
    Ok(QualityProfileRepository::new(pool)
        .all()
        .await?
        .iter()
        .map(|r| quality_profile_from_row(r, &known))
        .collect())
}

/// Quality profiles keyed by id.
pub async fn quality_profiles_by_id(
    pool: &SqlitePool,
    formats: &[CustomFormat],
) -> EpisodeResult<BTreeMap<QualityProfileId, QualityProfile>> {
    Ok(all_quality_profiles(pool, formats)
        .await?
        .into_iter()
        .map(|p| (p.id, p))
        .collect())
}

/// Upstream `TagService.GetTag(string)`: a numeric value is a tag id,
/// anything else a label.
pub async fn tag_id(pool: &SqlitePool, tag: &str) -> EpisodeResult<i32> {
    let tag = tag.trim();
    let repo = TagRepository::new(pool);
    if !tag.is_empty() && tag.chars().all(|c| c.is_ascii_digit()) {
        let id: i32 = tag
            .parse()
            .map_err(|_| EpisodeError::Invalid(format!("Invalid tag id {tag}")))?;
        let row = repo
            .find(id)
            .await?
            .ok_or(EpisodeError::NotFound { entity: "Tag", id })?;
        return Ok(row.id);
    }
    repo.find_by_label(&tag.to_lowercase())
        .await?
        .map(|r| r.id)
        .ok_or_else(|| EpisodeError::Invalid(format!("Tag '{tag}' does not exist")))
}

/// Parses a comma-separated tag list (calendar `tags`).
pub async fn parse_tags(pool: &SqlitePool, tags: Option<&str>) -> EpisodeResult<Vec<i32>> {
    let Some(tags) = tags.filter(|t| !t.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let mut ids = Vec::new();
    for tag in tags.split(',') {
        ids.push(tag_id(pool, tag).await?);
    }
    Ok(ids)
}

/// Upstream `RootFolderService.GetBestRootFolderPath`: the longest root
/// folder containing `path`, else the parent of `path`.
pub async fn best_root_folder_path(pool: &SqlitePool, path: &str) -> EpisodeResult<String> {
    let best = RootFolderRepository::new(pool)
        .all()
        .await?
        .into_iter()
        .map(|r| r.path)
        .filter(|root| is_parent_path(root, path))
        .max_by_key(String::len);
    Ok(best
        .or_else(|| get_parent_path(path))
        .unwrap_or_else(|| path.to_string()))
}

async fn config_value(pool: &SqlitePool, key: &str) -> EpisodeResult<Option<String>> {
    Ok(ConfigRepository::new(pool).get_value(key).await?)
}

/// `AutoUnmonitorPreviouslyDownloadedEpisodes` (default false).
pub async fn auto_unmonitor_previously_downloaded(pool: &SqlitePool) -> EpisodeResult<bool> {
    Ok(
        config_value(pool, "autounmonitorpreviouslydownloadedepisodes")
            .await?
            .and_then(|v| parse_bool_text(&v))
            .unwrap_or(false),
    )
}

/// `DeleteEmptyFolders` (default false).
pub async fn delete_empty_folders(pool: &SqlitePool) -> EpisodeResult<bool> {
    Ok(config_value(pool, "deleteemptyfolders")
        .await?
        .and_then(|v| parse_bool_text(&v))
        .unwrap_or(false))
}

/// `RecycleBin` and `RecycleBinCleanupDays` (default 7).
pub async fn recycle_bin_settings(pool: &SqlitePool) -> EpisodeResult<RecycleBinSettings> {
    let path = config_value(pool, "recyclebin")
        .await?
        .filter(|p| !p.trim().is_empty());
    let cleanup_days = config_value(pool, "recyclebincleanupdays")
        .await?
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(7);
    Ok(RecycleBinSettings { path, cleanup_days })
}
