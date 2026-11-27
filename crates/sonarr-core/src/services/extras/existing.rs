//! Upstream `ExistingExtraFileService` and `ImportExistingExtraFilesBase`:
//! claims extra files already in a series folder (after a disk scan, or
//! for script imports), metadata first, then subtitles, then others.

use std::collections::HashMap;

use super::files::ExtraKind;
use super::{metadata, others, subtitles, ExtrasEnv, ExtrasResult};
use crate::disk::path_ext::{combine, path_equals};
use crate::ids::{EpisodeFileId, SeriesId};
use crate::models::{EpisodeFile, LocalEpisode, Series};
use crate::services::episodes::EpisodeFileService;
use crate::services::imports::aggregation::augment;
use crate::services::imports::ImportEnv;

/// Upstream `ImportExistingExtraFileFilterResult`.
#[derive(Debug, Clone)]
pub struct FilterResult<T> {
    /// Rows already tracking files on disk.
    pub previously_imported: Vec<T>,
    /// Files on disk no row (and no earlier importer) claims yet.
    pub files_on_disk: Vec<String>,
}

fn contains_path(paths: &[String], path: &str) -> bool {
    paths.iter().any(|p| path_equals(p, path))
}

/// Upstream `ImportExistingExtraFilesBase.FilterAndClean`.
pub async fn filter_and_clean<T: ExtraKind>(
    ctx: &crate::app::AppContext,
    series: &Series,
    files_on_disk: &[String],
    imported_files: &[String],
    keep_existing_entries: bool,
) -> ExtrasResult<FilterResult<T>> {
    let series_files = T::by_series(ctx, series.id).await?;
    let full = |f: &T| combine(&series.path, f.relative_path());

    if keep_existing_entries {
        let incomplete: Vec<_> = series_files
            .iter()
            .filter(|f| contains_path(files_on_disk, &full(f)))
            .map(|f| f.id())
            .collect();
        T::delete_many(ctx, &incomplete).await?;
        return Ok(filter(series, files_on_disk, imported_files, Vec::new()));
    }

    // Clean: rows of files another importer claimed, and of files gone.
    let already_imported: Vec<_> = series_files
        .iter()
        .filter(|f| contains_path(imported_files, &full(f)))
        .map(|f| f.id())
        .collect();
    let deleted: Vec<_> = series_files
        .iter()
        .filter(|f| !contains_path(files_on_disk, &full(f)))
        .map(|f| f.id())
        .collect();
    T::delete_many(ctx, &already_imported).await?;
    T::delete_many(ctx, &deleted).await?;

    Ok(filter(series, files_on_disk, imported_files, series_files))
}

fn filter<T: ExtraKind>(
    series: &Series,
    files_on_disk: &[String],
    imported_files: &[String],
    series_files: Vec<T>,
) -> FilterResult<T> {
    let previously_imported: Vec<T> = series_files
        .into_iter()
        .filter(|f| contains_path(files_on_disk, &combine(&series.path, f.relative_path())))
        .collect();
    let previous_paths: Vec<String> = previously_imported
        .iter()
        .map(|f| combine(&series.path, f.relative_path()))
        .collect();
    let files_on_disk = files_on_disk
        .iter()
        .filter(|f| !contains_path(&previous_paths, f) && !contains_path(imported_files, f))
        .cloned()
        .collect();
    FilterResult {
        previously_imported,
        files_on_disk,
    }
}

/// The episode file an existing extra belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Augmented {
    pub season_number: i32,
    pub episode_file_id: EpisodeFileId,
}

/// The `Augment` step of the existing importers: parse the extra's path,
/// find its episodes, and require that they share one episode file.
pub async fn augment_extra(
    import_env: &ImportEnv,
    series: &Series,
    path: &str,
    file_name_before_rename: Option<&str>,
    kind: &str,
) -> Option<Augmented> {
    let mut local = LocalEpisode {
        file_episode_info: sonarr_parser::title::parse_path(path),
        series: Some(series.clone()),
        path: path.to_string(),
        file_name_before_rename: file_name_before_rename.map(str::to_string),
        ..Default::default()
    };
    if augment(import_env, &mut local, None).await.is_err() {
        tracing::debug!("Unable to parse extra file: {path}");
        return None;
    }
    if local.episodes.is_empty() {
        tracing::debug!("Cannot find related episodes for: {path}");
        return None;
    }
    let first = local.episodes[0].episode_file_id;
    if local.episodes.iter().any(|e| e.episode_file_id != first) {
        tracing::debug!("{kind} file: {path} does not match existing files.");
        return None;
    }
    if first.get() == 0 {
        // Upstream would store a row for no episode file; such a row is
        // only removed by housekeeping, so it is not created.
        tracing::debug!("{kind} file: {path} belongs to episodes without a file.");
        return None;
    }
    let season_number = local
        .season_number()
        .unwrap_or(local.episodes[0].season_number);
    Some(Augmented {
        season_number,
        episode_file_id: first,
    })
}

async fn episode_file_map(
    env: &ExtrasEnv,
    series_id: SeriesId,
) -> HashMap<EpisodeFileId, EpisodeFile> {
    match EpisodeFileService::new(&env.ctx).by_series(series_id).await {
        Ok(files) => files.into_iter().map(|f| (f.id, f)).collect(),
        Err(e) => {
            tracing::warn!("Unable to load episode files of series {series_id}: {e}");
            HashMap::new()
        }
    }
}

/// Upstream `ExistingExtraFileService.ImportExtraFiles`: returns the
/// absolute paths of every claimed file.
pub async fn import_extra_files(
    env: &ExtrasEnv,
    series: &Series,
    possible_extra_files: &[String],
    file_name_before_rename: Option<&str>,
) -> Vec<String> {
    tracing::debug!("Looking for existing extra files in {}", series.path);
    let mut imported: Vec<String> = Vec::new();

    let import_env = match ImportEnv::load(&env.ctx).await {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!("Unable to load import settings for existing extras: {e}");
            return imported;
        }
    };
    let files = episode_file_map(env, series.id).await;
    let to_paths = |paths: Vec<String>, imported: &mut Vec<String>| imported.extend(paths);

    match metadata::process_existing(
        env,
        &import_env,
        series,
        possible_extra_files,
        &imported,
        file_name_before_rename,
    )
    .await
    {
        Ok(found) => to_paths(
            found
                .iter()
                .map(|f| combine(&series.path, &f.relative_path))
                .collect(),
            &mut imported,
        ),
        Err(e) => tracing::warn!("Unable to import existing metadata files: {e}"),
    }

    match subtitles::process_existing(
        env,
        &import_env,
        series,
        possible_extra_files,
        &imported,
        file_name_before_rename,
        &files,
    )
    .await
    {
        Ok(found) => to_paths(
            found
                .iter()
                .map(|f| combine(&series.path, &f.relative_path))
                .collect(),
            &mut imported,
        ),
        Err(e) => tracing::warn!("Unable to import existing subtitle files: {e}"),
    }

    match others::process_existing(
        env,
        &import_env,
        series,
        possible_extra_files,
        &imported,
        file_name_before_rename,
    )
    .await
    {
        Ok(found) => to_paths(
            found
                .iter()
                .map(|f| combine(&series.path, &f.relative_path))
                .collect(),
            &mut imported,
        ),
        Err(e) => tracing::warn!("Unable to import existing extra files: {e}"),
    }

    imported
}
