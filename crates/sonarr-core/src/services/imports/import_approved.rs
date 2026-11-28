//! Upstream `MediaFiles/EpisodeImport/ImportApprovedEpisodes.cs`,
//! `MediaFiles/UpgradeMediaFileService.cs` and the import half of
//! `MediaFiles/EpisodeFileMovingService.cs`.
//!
//! Data safety: the source file is only ever moved by
//! [`crate::disk::DiskTransferService`], which verifies the destination
//! before removing the source and rolls back on failure. Existing files
//! replaced by an upgrade go to the recycle bin (or are deleted when none
//! is configured), as upstream; before touching them this also checks the
//! new file still exists and its destination path can be built, so a
//! failing import does not cost the existing file.

use chrono::Utc;
use sonarr_download::DownloadClientItem;

use super::env::ImportEnv;
use super::error::ImportError;
use super::events::{
    add_episode_file, delete_episode_file, episode_import_failed, episode_imported,
    EpisodeImportedEvent,
};
use super::script_import::{self, ScriptImportDecision};
use super::types::{ImportDecision, ImportResult};
use crate::decision::ports::EpisodeHistoryEventType;
use crate::decision::quality_comparer::QualityModelComparer;
use crate::disk::path_ext::{
    clean_file_path, combine, get_ancestor_path, get_extension, get_file_name, get_parent_path,
    get_relative_path, is_parent_path,
};
use crate::disk::{DiskError, FileTransfer, TransferMode};
use crate::media_files::moving::{
    check_transfer, ensure_episode_folder, finish_transfer, select_transfer_mode,
    transfer_episode_file, EpisodeFileTransfer, EpisodeFolderPaths, MoveEpisodeFileError,
};
use crate::media_files::FileDateType;
use crate::models::{DeletedEpisodeFile, EpisodeFile, LocalEpisode, ReleaseType, Series};
use crate::services::activity::blocklist::{parse_indexer_flags, parse_release_type};
use crate::services::activity::history::HistoryService;
use crate::services::commands::types::{ImportMode, RescanSeries};
use crate::services::commands::{
    CommandBody, CommandPriority, CommandQueueManager, CommandTrigger,
};
use crate::services::episodes::{DeleteMediaFileReason, EpisodeFileService};

/// Why moving a file into place failed.
#[derive(Debug, thiserror::Error)]
enum ImportFailure {
    #[error("{0}")]
    RootFolderNotFound(String),
    #[error("{0}")]
    DestinationAlreadyExists(String),
    #[error("{0}")]
    RecycleBin(String),
    #[error("{0}")]
    Other(String),
}

impl From<MoveEpisodeFileError> for ImportFailure {
    fn from(e: MoveEpisodeFileError) -> Self {
        match e {
            MoveEpisodeFileError::RootFolderNotFound(m) => Self::RootFolderNotFound(m),
            MoveEpisodeFileError::Disk(d) => d.into(),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<DiskError> for ImportFailure {
    fn from(e: DiskError) -> Self {
        match e {
            DiskError::DestinationAlreadyExists(_) | DiskError::FileAlreadyExists(_) => {
                Self::DestinationAlreadyExists(e.to_string())
            }
            DiskError::RecycleBin { .. } => Self::RecycleBin(e.to_string()),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<ImportError> for ImportFailure {
    fn from(e: ImportError) -> Self {
        Self::Other(e.to_string())
    }
}

/// Upstream `Import(decisions, newDownload, downloadClientItem, importMode)`.
pub async fn import(
    env: &ImportEnv,
    decisions: Vec<ImportDecision>,
    new_download: bool,
    item: Option<&DownloadClientItem>,
    import_mode: ImportMode,
) -> Vec<ImportResult> {
    let (approved, rejected): (Vec<_>, Vec<_>) =
        decisions.into_iter().partition(ImportDecision::approved);

    // Group by series (first-seen order), best quality then largest first.
    let mut groups: Vec<Vec<ImportDecision>> = Vec::new();
    for d in approved {
        let series_id = d
            .local_episode
            .as_ref()
            .and_then(|l| l.series.as_ref())
            .map(|s| s.id);
        match groups.iter_mut().find(|g| {
            g[0].local_episode
                .as_ref()
                .and_then(|l| l.series.as_ref())
                .map(|s| s.id)
                == series_id
        }) {
            Some(g) => g.push(d),
            None => groups.push(vec![d]),
        }
    }
    let mut qualified: Vec<ImportDecision> = Vec::new();
    for mut group in groups {
        let profile = group[0]
            .local_episode
            .as_ref()
            .and_then(|l| l.series.as_ref())
            .and_then(|s| env.profile(s))
            .cloned();
        group.sort_by(|a, b| {
            let (Some(a), Some(b)) = (a.local_episode.as_ref(), b.local_episode.as_ref()) else {
                return std::cmp::Ordering::Equal;
            };
            let quality = profile
                .as_ref()
                .map(|p| QualityModelComparer::new(p).compare(&b.quality, &a.quality))
                .unwrap_or(std::cmp::Ordering::Equal);
            quality.then(b.size.cmp(&a.size))
        });
        qualified.extend(group);
    }
    let min_episode = |d: &ImportDecision| {
        d.local_episode
            .as_ref()
            .and_then(|l| l.episodes.iter().map(|e| e.episode_number).min())
            .unwrap_or(0)
    };
    let size = |d: &ImportDecision| d.local_episode.as_ref().map_or(0, |l| l.size);
    qualified.sort_by(|a, b| {
        min_episode(a)
            .cmp(&min_episode(b))
            .then(size(b).cmp(&size(a)))
    });

    let mut results: Vec<ImportResult> = Vec::new();
    for decision in qualified {
        let Some(local) = decision.local_episode.clone() else {
            continue;
        };

        let already = results
            .iter()
            .filter_map(|r| r.local_episode())
            .flat_map(|l| l.episodes.iter().map(|e| e.id))
            .any(|id| local.episodes.iter().any(|e| e.id == id));
        if already {
            results.push(ImportResult::error(
                decision,
                "Episode has already been imported",
            ));
            continue;
        }

        match import_one(env, local, new_download, item, import_mode).await {
            Ok((local, file)) => {
                let mut decision = decision;
                decision.local_episode = Some(local);
                results.push(ImportResult::imported(decision, file));
            }
            Err((local, failure)) => {
                tracing::warn!("Couldn't import episode {}: {failure}", local.path);
                let message = match &failure {
                    ImportFailure::RootFolderNotFound(_) => {
                        episode_import_failed(&env.ctx);
                        "Failed to import episode, Root folder missing."
                    }
                    ImportFailure::DestinationAlreadyExists(_) => {
                        if let Some(series) = &local.series {
                            queue_rescan(env, series.id).await;
                        }
                        "Failed to import episode, Destination already exists."
                    }
                    ImportFailure::RecycleBin(_) => {
                        episode_import_failed(&env.ctx);
                        "Failed to import episode, unable to move existing file to the Recycle Bin."
                    }
                    ImportFailure::Other(_) => "Failed to import episode",
                };
                results.push(ImportResult::error(decision, message));
            }
        }
    }

    // Adding all the rejected decisions
    for d in rejected {
        let errors = d.rejections.iter().map(|r| r.message.clone()).collect();
        results.push(ImportResult::with_errors(d, errors));
    }
    results
}

async fn queue_rescan(env: &ImportEnv, series_id: crate::ids::SeriesId) {
    let body = match CommandBody::from_typed(&RescanSeries {
        series_id: Some(series_id),
    }) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("Unable to queue a rescan: {e}");
            return;
        }
    };
    if let Err(e) = CommandQueueManager::for_context(&env.ctx)
        .push(body, CommandPriority::Normal, CommandTrigger::Unspecified)
        .await
    {
        tracing::warn!("Unable to queue a rescan: {e}");
    }
}

fn parsed_release_type(local: &LocalEpisode) -> ReleaseType {
    local
        .download_client_episode_info
        .as_ref()
        .or(local.folder_episode_info.as_ref())
        .or(local.file_episode_info.as_ref())
        .map(|i| i.release_type())
        .unwrap_or_default()
}

type ImportOutcome = Result<(LocalEpisode, EpisodeFile), (LocalEpisode, ImportFailure)>;

async fn import_one(
    env: &ImportEnv,
    mut local: LocalEpisode,
    new_download: bool,
    item: Option<&DownloadClientItem>,
    import_mode: ImportMode,
) -> ImportOutcome {
    let result = import_inner(env, &mut local, new_download, item, import_mode).await;
    match result {
        Ok(file) => Ok((local, file)),
        Err(e) => Err((local, e)),
    }
}

async fn import_inner(
    env: &ImportEnv,
    local: &mut LocalEpisode,
    new_download: bool,
    item: Option<&DownloadClientItem>,
    import_mode: ImportMode,
) -> Result<EpisodeFile, ImportFailure> {
    let series = local
        .series
        .clone()
        .ok_or_else(|| ImportFailure::Other("No series".into()))?;
    let season_number = local
        .season_number()
        .ok_or_else(|| ImportFailure::Other("Expected one season".into()))?;

    let mut file = EpisodeFile {
        date_added: Utc::now(),
        series_id: series.id,
        path: Some(clean_file_path(&local.path).unwrap_or_else(|_| local.path.clone())),
        size: env.file_size(&local.path).await,
        quality: local.quality,
        media_info: local.media_info.clone(),
        season_number,
        release_group: local.release_group.clone(),
        release_hash: local.release_hash.clone(),
        languages: local.languages.clone(),
        release_type: parsed_release_type(local),
        ..Default::default()
    };

    if let Some(download_id) = item
        .map(|i| i.download_id.as_str())
        .filter(|d| !d.trim().is_empty())
    {
        let mut history = HistoryService::new(&env.ctx)
            .find_by_download_id(download_id)
            .await
            .map_err(|e| ImportFailure::Other(e.to_string()))?;
        history.sort_by_key(|h| std::cmp::Reverse(h.date));
        let grab = history
            .iter()
            .find(|h| h.event_type == EpisodeHistoryEventType::Grabbed);
        if let Some(flags) = grab.and_then(|g| g.data_value("indexerFlags")) {
            file.indexer_flags = parse_indexer_flags(flags);
        }
        // Prefer the release type from the grabbed history
        if let Some(t) = grab
            .and_then(|g| g.data_value("releaseType"))
            .and_then(parse_release_type)
        {
            file.release_type = t;
        }
    } else {
        file.indexer_flags = local.indexer_flags;
        file.release_type = local.release_type;
    }

    // Fall back to parsed information if history is unavailable or missing
    if file.release_type == ReleaseType::Unknown {
        file.release_type = parsed_release_type(local);
    }

    let copy_only = match import_mode {
        ImportMode::Auto => item.is_some_and(|i| !i.can_move_files),
        ImportMode::Move => false,
        ImportMode::Copy => true,
    };

    let old_files = if new_download {
        file.scene_name = local.scene_name.clone();
        file.original_file_path = Some(original_file_path(item, local));
        upgrade_episode_file(env, &mut file, local, copy_only).await?
    } else {
        let source = file.path.clone().unwrap_or_default();
        file.relative_path = get_relative_path(&series.path, &source)?;
        // Delete existing files from the DB mapped to this path
        let previous: Vec<EpisodeFile> = EpisodeFileService::new(&env.ctx)
            .by_series(series.id)
            .await
            .map_err(|e| ImportFailure::Other(e.to_string()))?
            .into_iter()
            .filter(|f| f.relative_path == file.relative_path)
            .collect();
        for previous_file in previous {
            delete_episode_file(
                env,
                &series,
                &previous_file,
                DeleteMediaFileReason::ManualOverride,
            )
            .await?;
        }
        Vec::new()
    };
    local.old_files = old_files;

    let episode_ids: Vec<_> = local.episodes.iter().map(|e| e.id).collect();
    let added = add_episode_file(env, &file, &episode_ids).await?;

    // Upstream `ImportApprovedEpisodes`: extras travel with a new download.
    if new_download {
        crate::services::extras::import_episode(&env.ctx, local, &added, copy_only).await;
    }

    episode_imported(
        env,
        EpisodeImportedEvent {
            local,
            imported: &added,
            new_download,
            item,
        },
    )
    .await;

    Ok(added)
}

/// Upstream `GetOriginalFilePath`.
fn original_file_path(item: Option<&DownloadClientItem>, local: &LocalEpisode) -> String {
    let path = local.path.as_str();
    if let Some(output) = item
        .and_then(|i| i.output_path.as_deref())
        .filter(|p| !p.trim().is_empty())
    {
        let output_directory = crate::disk::OsPath::new(output)
            .directory()
            .full_path()
            .to_string();
        if is_parent_path(&output_directory, path) {
            if let Ok(relative) = get_relative_path(&output_directory, path) {
                return relative;
            }
        }
    }

    if let Some(folder) = &local.folder_episode_info {
        if let Some(folder_path) = get_ancestor_path(path, &folder.release_title) {
            if let Some(relative) =
                get_parent_path(&folder_path).and_then(|p| get_relative_path(&p, path).ok())
            {
                return relative;
            }
        }
    }

    if let Some(grandparent) = get_parent_path(path).and_then(|p| get_parent_path(&p)) {
        if let Ok(relative) = get_relative_path(&grandparent, path) {
            return relative;
        }
    }
    get_file_name(path).to_string()
}

/// Upstream `UpgradeMediaFileService.UpgradeEpisodeFile` followed by
/// `MoveEpisodeFile` / `CopyEpisodeFile`. Returns the replaced files.
async fn upgrade_episode_file(
    env: &ImportEnv,
    file: &mut EpisodeFile,
    local: &mut LocalEpisode,
    copy_only: bool,
) -> Result<Vec<DeletedEpisodeFile>, ImportFailure> {
    let series = local
        .series
        .clone()
        .ok_or_else(|| ImportFailure::Other("No series".into()))?;
    let source = file.path.clone().unwrap_or_default();

    // Build the destination first: nothing may be removed when the new
    // file cannot be placed anyway.
    let extension = get_extension(&local.path).to_string();
    let destination = env
        .file_name_builder()
        .build_file_path(
            &local.episodes,
            &series,
            file,
            &extension,
            &local.custom_formats,
        )
        .map_err(|e| ImportFailure::Other(e.to_string()))?;
    if !env.file_exists(&source).await {
        return Err(ImportFailure::Other(format!(
            "Episode file path does not exist: {source}"
        )));
    }

    // Existing files of the episodes.
    let files = EpisodeFileService::new(&env.ctx);
    let mut existing: Vec<EpisodeFile> = Vec::new();
    for e in local
        .episodes
        .iter()
        .filter(|e| e.episode_file_id.get() > 0)
    {
        if existing.iter().any(|f| f.id == e.episode_file_id) {
            continue;
        }
        if let Some(f) = files
            .find(e.episode_file_id)
            .await
            .map_err(|e| ImportFailure::Other(e.to_string()))?
        {
            existing.push(f);
        }
    }

    let series_path = series.path.clone();
    let root_folder = {
        let p = series_path.clone();
        env.disk(move |d| Ok(d.get_parent_folder(&p)))
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
    };

    // If there are existing episode files and the root folder is missing, throw, so the old file isn't left behind during the import process.
    if !existing.is_empty() && !env.folder_exists(&root_folder).await {
        return Err(ImportFailure::RootFolderNotFound(format!(
            "Root folder '{root_folder}' was not found."
        )));
    }

    let mut old_files = Vec::new();
    for existing_file in existing {
        let path = combine(&series_path, &existing_file.relative_path);
        let settings = env.recycle_bin_settings();
        let bin = env.recycle_bin();
        let root = root_folder.clone();
        let recycle_path = env
            .disk(move |d| {
                if !d.file_exists(&path) {
                    return Ok(None);
                }
                let parent = d.get_parent_folder(&path).unwrap_or_default();
                let subfolder = get_relative_path(&root, &parent).unwrap_or_default();
                tracing::debug!("Removing existing episode file: {path}");
                bin.delete_file(&settings, &path, &subfolder)
            })
            .await?;
        old_files.push(DeletedEpisodeFile {
            episode_file: existing_file.clone(),
            recycle_bin_path: recycle_path,
        });
        delete_episode_file(env, &series, &existing_file, DeleteMediaFileReason::Upgrade).await?;
    }
    local.old_files = old_files.clone();

    move_into_place(env, file, local, &destination, copy_only).await?;
    Ok(old_files)
}

/// `MoveEpisodeFile` / `CopyEpisodeFile(episodeFile, localEpisode)`:
/// creates the folders and transfers the file.
async fn move_into_place(
    env: &ImportEnv,
    file: &mut EpisodeFile,
    local: &mut LocalEpisode,
    destination: &str,
    copy_only: bool,
) -> Result<(), ImportFailure> {
    let series = local
        .series
        .clone()
        .ok_or_else(|| ImportFailure::Other("No series".into()))?;
    let season_number = file.season_number;
    let season_folder = env
        .file_name_builder()
        .build_season_path(&series, season_number);
    let root_folder = env.best_root_folder_path(&series.path);
    let mode = if copy_only {
        select_transfer_mode(true, env.config.copy_using_hardlinks)
    } else {
        TransferMode::MOVE
    };
    tracing::debug!(
        "{} episode file: {} to {destination}",
        if copy_only { "Copying" } else { "Moving" },
        file.path.as_deref().unwrap_or_default()
    );

    let permissions = env.permissions();
    let transfer = env.transfer();
    let source = file.path.clone().unwrap_or_default();
    let destination = destination.to_string();
    let date_added = file.date_added;
    let first = local.episodes.first();
    let air_date = crate::media_files::file_date::AirDate {
        local: crate::media_files::file_date::local_air_date(
            first.and_then(|e| e.air_date.as_deref()),
            series.air_time.as_deref(),
        ),
        utc: first.and_then(|e| e.air_date_utc),
    };
    let file_date = FileDateType::from_i32(env.config.file_date).unwrap_or_default();
    let series_path = series.path.clone();
    let season_folders = series.season_folder;
    // `ScriptImportDecider.TryImport` (upstream runs it inside
    // `TransferFile`, after the folders are created).
    let script = if env.config.use_script_import {
        let vars =
            script_import::environment(env, &source, &destination, local, &series, mode).await;
        Some((env.config.script_import_path.clone(), vars))
    } else {
        None
    };
    // `FileNameBeforeRename`: the relative destination.
    local.file_name_before_rename = get_relative_path(&series.path, &destination).ok();

    let destination_for_script = destination.clone();
    let outcome = env
        .with_disk(move |disk| {
            ensure_episode_folder(
                disk,
                &permissions,
                EpisodeFolderPaths {
                    file_path: &destination,
                    season_folder: &season_folder,
                    series_folder: &series_path,
                    root_folder: Some(&root_folder),
                },
            )?;
            let input = EpisodeFileTransfer {
                source_path: &source,
                destination_path: &destination,
                series_path: &series_path,
                season_folder: season_folders,
                date_added,
                mode,
                air_date,
                file_date,
                permissions: &permissions,
            };
            if let Some((script, vars)) = script {
                check_transfer(disk, &input)?;
                let lines = script_import::run(&script, &source, &destination, &vars)
                    .map_err(MoveEpisodeFileError::ScriptImport)?;
                let info = script_import::process_output(disk, &lines)
                    .map_err(MoveEpisodeFileError::ScriptImport)?;
                if info.decision != ScriptImportDecision::DeferMove {
                    let media_file = info
                        .media_file
                        .clone()
                        .unwrap_or_else(|| destination.clone());
                    finish_transfer(disk, &input, &media_file);
                    return Ok::<_, MoveEpisodeFileError>(Err(info));
                }
            }
            transfer_episode_file(disk, transfer.as_ref() as &dyn FileTransfer, &input).map(Ok)
        })
        .await
        .ok_or_else(|| ImportFailure::Other("Disk task failed".into()))??;

    match outcome {
        Ok(transferred) => {
            file.relative_path = transferred.relative_path.clone();
            local.file_name_before_rename = Some(transferred.relative_path);
        }
        Err(info) => {
            script_import::apply(&info, &destination_for_script, &series, file, local);
            if info.decision == ScriptImportDecision::RenameRequested {
                rename_after_script(env, file, local, &series).await?;
            }
        }
    }
    Ok(())
}

/// `RenameRequested`: the media info of the file the script produced, then
/// upstream's `MoveEpisodeFile(episodeFile, series, episodes)` to the name
/// built from it (already being there is fine).
async fn rename_after_script(
    env: &ImportEnv,
    file: &mut EpisodeFile,
    local: &LocalEpisode,
    series: &Series,
) -> Result<(), ImportFailure> {
    let current = file
        .path
        .clone()
        .unwrap_or_else(|| combine(&series.path, &file.relative_path));
    file.media_info = env.media_info.media_info(&current).await;
    file.path = None;
    let extension = get_extension(&current).to_string();
    let destination = env
        .file_name_builder()
        .build_file_path(
            &local.episodes,
            series,
            file,
            &extension,
            &local.custom_formats,
        )
        .map_err(|e| ImportFailure::Other(e.to_string()))?;
    let transfer = env.transfer();
    let permissions = env.permissions();
    let series_path = series.path.clone();
    let season_folders = series.season_folder;
    let date_added = file.date_added;
    let first = local.episodes.first();
    let air_date = crate::media_files::file_date::AirDate {
        local: crate::media_files::file_date::local_air_date(
            first.and_then(|e| e.air_date.as_deref()),
            series.air_time.as_deref(),
        ),
        utc: first.and_then(|e| e.air_date_utc),
    };
    let file_date = FileDateType::from_i32(env.config.file_date).unwrap_or_default();
    let result = env
        .with_disk(move |disk| {
            transfer_episode_file(
                disk,
                transfer.as_ref() as &dyn FileTransfer,
                &EpisodeFileTransfer {
                    source_path: &current,
                    destination_path: &destination,
                    series_path: &series_path,
                    season_folder: season_folders,
                    date_added,
                    mode: TransferMode::MOVE,
                    air_date,
                    file_date,
                    permissions: &permissions,
                },
            )
        })
        .await
        .ok_or_else(|| ImportFailure::Other("Disk task failed".into()))?;
    match result {
        Ok(moved) => file.relative_path = moved.relative_path,
        Err(MoveEpisodeFileError::SameFilename(_)) => {
            tracing::debug!("No rename was required. File already exists at destination.");
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
