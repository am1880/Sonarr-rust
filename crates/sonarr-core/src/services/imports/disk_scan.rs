//! Upstream `MediaFiles/DiskScanService.cs` (`Scan`, `RescanSeriesCommand`),
//! `MediaFileTableCleanupService.cs`, and the `SeriesScannedEvent`
//! handlers of `UpdateMediaInfoService` and `UpdateEpisodeFileService`.
//!
//! Data safety: a series whose folder is missing is only treated as having
//! lost its files when its root folder exists and is not empty (a missing
//! or unmounted root folder skips the scan); a failure listing the series
//! folder fails the scan instead of being read as "no files".

use super::decision_maker::{filter_existing_files, get_import_decisions, DecisionRequest};
use super::env::ImportEnv;
use super::error::{ImportError, ImportResultT};
use super::events::{
    delete_episode_file, publish_series_scanned, SeriesScanSkippedReason, SeriesScanned,
};
use super::import_approved::import;
use crate::disk::path_ext::{combine, path_equals};
use crate::ids::CommandId;
use crate::media_files::disk_scan::{filter_paths, get_non_video_files, get_video_files};
use crate::media_files::file_date::change_file_date_for_file;
use crate::media_files::media_info::MINIMUM_MEDIA_INFO_SCHEMA_REVISION;
use crate::media_files::{attributes, FileDateType};
use crate::models::{EpisodeFile, Series};
use crate::services::commands::types::{ImportMode, RescanSeries};
use crate::services::commands::{CommandError, CommandModel, CommandQueueManager};
use crate::services::episodes::mapping::{episode_file_from_row, episode_from_row};
use crate::services::episodes::{DeleteMediaFileReason, EpisodeFileService, EpisodeService};
use crate::services::series::SeriesService;

fn progress(env: &ImportEnv, command: Option<CommandId>, message: String) {
    tracing::info!("{message}");
    if let Some(id) = command {
        CommandQueueManager::for_context(&env.ctx).set_message(id, message);
    }
}

/// `DiskScanService.Scan(series)`.
pub async fn scan(
    env: &ImportEnv,
    series: &Series,
    command: Option<CommandId>,
) -> ImportResultT<()> {
    let root_folder = env.best_root_folder_path(&series.path);
    let series_folder_exists = env.folder_exists(&series.path).await;

    if !series_folder_exists {
        if !env.folder_exists(&root_folder).await {
            tracing::warn!("Series' root folder ({root_folder}) doesn't exist.");
            return scan_skipped(env, series, SeriesScanSkippedReason::RootFolderDoesNotExist)
                .await;
        }
        let root = root_folder.clone();
        // An unreadable root folder counts as empty: never conclude that
        // files are gone from a folder that cannot be listed.
        let empty = env
            .disk(move |d| d.folder_empty(&root))
            .await
            .unwrap_or(true);
        if empty {
            tracing::warn!("Series' root folder ({root_folder}) is empty.");
            return scan_skipped(env, series, SeriesScanSkippedReason::RootFolderIsEmpty).await;
        }
    }

    progress(env, command, format!("Scanning {}", series.title));

    if !series_folder_exists {
        if env.config.create_empty_series_folders {
            if env.config.delete_empty_folders {
                tracing::debug!("Not creating missing series folder: {} because delete empty series folders is enabled", series.path);
            } else {
                tracing::debug!("Creating missing series folder: {}", series.path);
                let path = series.path.clone();
                let permissions = env.permissions();
                let result = env
                    .disk(move |d| {
                        d.create_folder(&path)?;
                        attributes::set_folder_permissions(d, &permissions, &path);
                        Ok(())
                    })
                    .await;
                if let Err(e) = result {
                    tracing::warn!("Unable to create series folder {}: {e}", series.path);
                }
            }
        } else {
            tracing::debug!("Series folder doesn't exist: {}", series.path);
        }
        clean_media_files(env, series, &[]).await?;
        return completed_scanning(env, series, Vec::new()).await;
    }

    let path = series.path.clone();
    let media_files = env
        .disk(move |d| Ok(filter_paths(&path, get_video_files(d, &path, true)?, true)))
        .await?;

    clean_media_files(env, series, &media_files).await?;

    let series_files = EpisodeFileService::new(&env.ctx)
        .by_series(series.id)
        .await?;
    let unmapped = filter_existing_files(media_files, &series_files, series);
    let decisions = get_import_decisions(
        env,
        &unmapped,
        series,
        DecisionRequest {
            filter_existing_files: false,
            ..Default::default()
        },
    )
    .await;
    import(env, decisions, false, None, ImportMode::Auto).await;

    // Update existing files that have a different file size
    let mut to_update = Vec::new();
    for mut file in series_files {
        let path = combine(&series.path, &file.relative_path);
        let size = env.file_size(&path).await;
        if file.size == size {
            continue;
        }
        file.size = size;
        if !update_media_info(env, &mut file, series).await {
            to_update.push(file);
        }
    }
    if !to_update.is_empty() {
        EpisodeFileService::new(&env.ctx)
            .update_many(&to_update)
            .await?;
    }

    remove_empty_series_folder(env, &series.path).await;

    let mut possible_extra_files = Vec::new();
    if env.folder_exists(&series.path).await {
        let path = series.path.clone();
        possible_extra_files = env
            .disk(move |d| {
                Ok(filter_paths(
                    &path,
                    get_non_video_files(d, &path, true)?,
                    true,
                ))
            })
            .await
            .unwrap_or_default();
    }
    completed_scanning(env, series, possible_extra_files).await
}

async fn remove_empty_series_folder(env: &ImportEnv, path: &str) {
    if !env.config.delete_empty_folders {
        return;
    }
    let path = path.to_string();
    let result = env
        .disk(move |d| {
            d.remove_empty_subfolders(&path)?;
            if d.folder_empty(&path)? {
                d.delete_folder(&path, true)?;
            }
            Ok(())
        })
        .await;
    if let Err(e) = result {
        tracing::warn!("Unable to remove empty series folder: {e}");
    }
}

async fn scan_skipped(
    env: &ImportEnv,
    series: &Series,
    reason: SeriesScanSkippedReason,
) -> ImportResultT<()> {
    publish_series_scanned(
        &env.ctx,
        SeriesScanned {
            series: series.clone(),
            possible_extra_files: Vec::new(),
            skipped: Some(reason),
        },
    )
    .await;
    Ok(())
}

async fn completed_scanning(
    env: &ImportEnv,
    series: &Series,
    possible_extra_files: Vec<String>,
) -> ImportResultT<()> {
    tracing::info!("Completed scanning disk for {}", series.title);
    update_media_info_for_series(env, series).await;
    update_file_dates(env, series).await;
    publish_series_scanned(
        &env.ctx,
        SeriesScanned {
            series: series.clone(),
            possible_extra_files,
            skipped: None,
        },
    )
    .await;
    Ok(())
}

async fn clean_media_files(
    env: &ImportEnv,
    series: &Series,
    files: &[String],
) -> ImportResultT<()> {
    tracing::debug!("{series} Cleaning up media files in DB");
    clean(env, series, files).await
}

/// `MediaFileTableCleanupService.Clean(series, filesOnDisk)`.
pub async fn clean(
    env: &ImportEnv,
    series: &Series,
    files_on_disk: &[String],
) -> ImportResultT<()> {
    let series_files = EpisodeFileService::new(&env.ctx)
        .by_series(series.id)
        .await?;
    let episodes = EpisodeService::new(&env.ctx).by_series(series.id).await?;

    for file in &series_files {
        let path = combine(&series.path, &file.relative_path);
        let outcome = if !files_on_disk.iter().any(|f| path_equals(f, &path)) {
            tracing::debug!("File [{path}] no longer exists on disk, removing from db");
            delete_episode_file(env, series, file, DeleteMediaFileReason::MissingFromDisk).await
        } else if !episodes.iter().any(|e| e.episode_file_id == file.id) {
            tracing::debug!("File [{path}] is not assigned to any episodes, removing from db");
            delete_episode_file(env, series, file, DeleteMediaFileReason::NoLinkedEpisodes).await
        } else {
            Ok(())
        };
        if let Err(e) = outcome {
            tracing::error!("Unable to cleanup EpisodeFile in DB: {}: {e}", file.id);
        }
    }

    let repo = sonarr_db::repositories::media::EpisodeRepository::new(env.ctx.main_db().pool());
    for episode in &episodes {
        if episode.episode_file_id.get() > 0
            && !series_files.iter().any(|f| f.id == episode.episode_file_id)
        {
            repo.clear_file_id(episode.id.get(), false).await?;
        }
    }
    Ok(())
}

/// `UpdateMediaInfoService.UpdateMediaInfo` (when media info is enabled):
/// reads and stores the file's media info; `false` when it could not.
pub async fn update_media_info(env: &ImportEnv, file: &mut EpisodeFile, series: &Series) -> bool {
    if !env.config.enable_media_info {
        tracing::debug!("MediaInfo is disabled");
        return false;
    }
    let path = match file.path.as_deref().filter(|p| !p.trim().is_empty()) {
        Some(p) => p.to_string(),
        None => combine(&series.path, &file.relative_path),
    };
    if !env.file_exists(&path).await {
        tracing::debug!("Can't update MediaInfo because '{path}' does not exist");
        return false;
    }
    let Some(info) = env.media_info.media_info(&path).await else {
        return false;
    };
    file.media_info = Some(info);
    if let Err(e) = EpisodeFileService::new(&env.ctx).update(file).await {
        tracing::warn!("Unable to save media info for '{path}': {e}");
        return false;
    }
    tracing::debug!("Updated MediaInfo for '{path}'");
    true
}

/// `UpdateMediaInfoService.Handle(SeriesScannedEvent)`.
async fn update_media_info_for_series(env: &ImportEnv, series: &Series) {
    if !env.config.enable_media_info {
        tracing::debug!("MediaInfo is disabled");
        return;
    }
    let files = match EpisodeFileService::new(&env.ctx).by_series(series.id).await {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("Unable to load files of {series}: {e}");
            return;
        }
    };
    for mut file in files.into_iter().filter(|f| {
        f.media_info
            .as_ref()
            .is_none_or(|m| m.schema_revision < MINIMUM_MEDIA_INFO_SCHEMA_REVISION)
    }) {
        update_media_info(env, &mut file, series).await;
    }
}

/// `UpdateEpisodeFileService.Handle(SeriesScannedEvent)`.
async fn update_file_dates(env: &ImportEnv, series: &Series) {
    let file_date = FileDateType::from_i32(env.config.file_date).unwrap_or_default();
    if file_date == FileDateType::None {
        return;
    }
    let rows =
        match sonarr_db::repositories::media::EpisodeRepository::new(env.ctx.main_db().pool())
            .episodes_with_files(series.id.get())
            .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("Unable to load episodes with files of {series}: {e}");
                return;
            }
        };
    let mut groups: Vec<(EpisodeFile, Vec<crate::models::Episode>)> = Vec::new();
    for (episode, file) in &rows {
        let episode = episode_from_row(episode);
        match groups.iter_mut().find(|(f, _)| f.id.get() == file.id) {
            Some((_, eps)) => eps.push(episode),
            None => groups.push((episode_file_from_row(file), vec![episode])),
        }
    }
    let total = groups.len();
    let series_clone = series.clone();
    let updated = env
        .with_disk(move |d| {
            groups
                .iter()
                .filter(|(f, eps)| change_file_date_for_file(d, file_date, f, &series_clone, eps))
                .count()
        })
        .await
        .unwrap_or(0);
    if updated > 0 {
        tracing::debug!(
            "Changed file date for {updated} files of {total} in {}",
            series.title
        );
    } else {
        tracing::debug!("No file dates changed for {}", series.title);
    }
}

/// `Execute(RescanSeriesCommand)`.
pub async fn rescan_series(env: &ImportEnv, command: &CommandModel) -> Result<(), CommandError> {
    let body: RescanSeries = command.body.typed()?;
    let series_service = SeriesService::new(&env.ctx);
    let series = match body.series_id {
        Some(id) => vec![series_service
            .get(id)
            .await
            .map_err(|e| CommandError::from(ImportError::from(e)))?],
        None => series_service
            .all()
            .await
            .map_err(|e| CommandError::from(ImportError::from(e)))?,
    };
    for s in &series {
        scan(env, s, Some(command.id)).await?;
    }
    Ok(())
}
