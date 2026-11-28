//! Upstream `MediaFiles/RenameEpisodeFileService.cs` (rename previews,
//! `RenameFiles` and `RenameSeries`) with the parts of
//! `EpisodeFileMovingService.MoveEpisodeFile` a rename uses, and the
//! `EpisodeFileRenamedEvent` history entry.

use std::sync::Arc;

use crate::app::{AppContext, ResourceAction};
use crate::disk::path_ext::{combine, get_extension, get_parent_path, get_relative_path};
use crate::disk::{DiskProvider, DiskTransferService, LocalDiskProvider, TransferMode};
use crate::ids::{EpisodeFileId, SeriesId};
use crate::models::{Episode, EpisodeFile, NamingConfig, QualityDefinition, Series};
use crate::naming::FileNameBuilder;
use crate::services::activity::history::{EpisodeFileEvent, HistoryService};
use crate::services::commands::{types, CommandError, CommandModel, CommandQueueManager};
use crate::services::episodes::{EpisodeFileCalculator, EpisodeFileService, EpisodeService};
use crate::services::maintenance::notifications::{
    dispatch_in_background, NotificationDispatcher, RenameInput, RenamedFile,
};
use crate::services::series::events::publish_series;
use crate::services::series::naming::load_naming_config;
use crate::services::series::stores::best_root_folder;
use crate::services::series::{RootFolderService, SeriesError, SeriesResult, SeriesService};
use crate::services::settings::QualityDefinitionService;

use super::refresh::failed;

/// Upstream `RenameEpisodeFilePreview`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePreview {
    pub series_id: SeriesId,
    pub season_number: i32,
    pub episode_numbers: Vec<i32>,
    pub episode_file_id: EpisodeFileId,
    /// Relative to the series folder.
    pub existing_path: String,
    /// Relative to the series folder.
    pub new_path: String,
}

fn other(e: impl std::fmt::Display) -> SeriesError {
    SeriesError::Other(e.to_string())
}

/// Everything building file names needs, loaded once.
struct Naming {
    config: NamingConfig,
    definitions: Vec<QualityDefinition>,
    calculator: EpisodeFileCalculator,
}

impl Naming {
    async fn load(ctx: &AppContext) -> SeriesResult<Self> {
        Ok(Self {
            config: load_naming_config(ctx.main_db().pool()).await?,
            definitions: QualityDefinitionService::new(ctx)
                .all()
                .await
                .map_err(other)?,
            calculator: EpisodeFileCalculator::load(ctx).await.map_err(other)?,
        })
    }

    /// Upstream `BuildFilePath(episodes, series, file, extension)`.
    fn file_path(
        &self,
        episodes: &[Episode],
        series: &Series,
        file: &EpisodeFile,
    ) -> SeriesResult<String> {
        let formats = self.calculator.details(file, series).custom_formats;
        FileNameBuilder::new(&self.config)
            .with_quality_definitions(&self.definitions)
            .build_file_path(
                episodes,
                series,
                file,
                get_extension(&file.relative_path),
                &formats,
            )
            .map_err(other)
    }
}

fn previews(
    naming: &Naming,
    series: &Series,
    episodes: &[Episode],
    files: &[EpisodeFile],
) -> Vec<RenamePreview> {
    let mut out = Vec::new();
    for file in files {
        let mut in_file: Vec<Episode> = episodes
            .iter()
            .filter(|e| e.episode_file_id == file.id)
            .cloned()
            .collect();
        let current = combine(&series.path, &file.relative_path);
        if in_file.is_empty() {
            tracing::warn!("File ({current}) is not linked to any episodes");
            continue;
        }
        in_file.sort_by_key(|e| (e.season_number, e.episode_number));
        let new_path = match naming.file_path(&in_file, series, file) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!("Unable to build a file name for {current}: {e}");
                continue;
            }
        };
        if current != new_path {
            out.push(RenamePreview {
                series_id: series.id,
                season_number: in_file[0].season_number,
                episode_numbers: in_file.iter().map(|e| e.episode_number).collect(),
                episode_file_id: file.id,
                existing_path: file.relative_path.clone(),
                new_path: get_relative_path(&series.path, &new_path).unwrap_or(new_path),
            });
        }
    }
    out
}

/// Upstream `GetRenamePreviews(seriesId[, seasonNumber])`, newest first.
pub async fn rename_previews(
    ctx: &AppContext,
    series_id: SeriesId,
    season_number: Option<i32>,
) -> SeriesResult<Vec<RenamePreview>> {
    let series = SeriesService::new(ctx).get(series_id).await?;
    let mut episodes = EpisodeService::new(ctx)
        .by_series(series_id)
        .await
        .map_err(other)?;
    let mut files = EpisodeFileService::new(ctx)
        .by_series(series_id)
        .await
        .map_err(other)?;
    if let Some(season) = season_number {
        episodes.retain(|e| e.season_number == season);
        files.retain(|f| f.season_number == season);
    }
    let naming = Naming::load(ctx).await?;
    let mut out = previews(&naming, &series, &episodes, &files);
    let first = |p: &RenamePreview| p.episode_numbers.first().copied().unwrap_or(0);
    out.sort_by(|a, b| {
        b.season_number
            .cmp(&a.season_number)
            .then_with(|| first(b).cmp(&first(a)))
    });
    Ok(out)
}

/// Why one file was not renamed.
#[derive(Debug)]
enum RenameSkip {
    Same,
    Failed(String),
}

/// `EpisodeFileMovingService.MoveEpisodeFile` for a rename: the new path,
/// folders, the move and the new relative path on `file`.
async fn move_file(
    naming: &Naming,
    roots: &[String],
    transfer: &Arc<DiskTransferService>,
    series: &Series,
    episodes: &[Episode],
    file: &mut EpisodeFile,
) -> Result<String, RenameSkip> {
    let new_path = naming
        .file_path(episodes, series, file)
        .map_err(|e| RenameSkip::Failed(e.to_string()))?;
    let source = combine(&series.path, &file.relative_path);

    // `EnsureEpisodeFolder`.
    let root = best_root_folder(roots, &series.path).unwrap_or_default();
    if root.trim().is_empty() || !tokio::fs::try_exists(&root).await.unwrap_or(false) {
        return Err(RenameSkip::Failed(format!(
            "Root folder '{root}' was not found."
        )));
    }
    if !tokio::fs::try_exists(&source).await.unwrap_or(false) {
        return Err(RenameSkip::Failed(format!(
            "Episode file path does not exist: {source}"
        )));
    }
    if source == new_path {
        return Err(RenameSkip::Same);
    }
    if let Some(parent) = get_parent_path(&new_path) {
        tokio::fs::create_dir_all(&parent)
            .await
            .map_err(|e| RenameSkip::Failed(format!("Unable to create {parent}: {e}")))?;
    }
    transfer
        .transfer_file_async(source.clone(), new_path.clone(), TransferMode::MOVE, false)
        .await
        .map_err(|e| RenameSkip::Failed(e.to_string()))?;
    file.relative_path = get_relative_path(&series.path, &new_path)
        .map_err(|e| RenameSkip::Failed(e.to_string()))?;
    Ok(source)
}

/// Upstream `RenameFiles(files, series)`: returns how many were renamed.
async fn rename_files(
    ctx: &AppContext,
    series: &Series,
    files: Vec<EpisodeFile>,
) -> SeriesResult<usize> {
    let naming = Naming::load(ctx).await?;
    let roots: Vec<String> = RootFolderService::new(ctx)
        .all()
        .await?
        .into_iter()
        .map(|r| r.path)
        .collect();
    let disk: Arc<dyn DiskProvider> = Arc::new(LocalDiskProvider::new());
    let transfer = Arc::new(DiskTransferService::new(disk.clone()));
    let file_service = EpisodeFileService::new(ctx);
    let history = HistoryService::new(ctx);

    let mut renamed: Vec<RenamedFile> = Vec::new();
    let mut renamed_episodes: Vec<Episode> = Vec::new();
    for mut file in files {
        let mut episodes = file_service.episodes_of(file.id).await.map_err(other)?;
        if episodes.is_empty() {
            tracing::warn!(
                "File ({}) is not linked to any episodes",
                file.relative_path
            );
            continue;
        }
        episodes.sort_by_key(|e| (e.season_number, e.episode_number));
        tracing::debug!("Renaming episode file: {}", file.relative_path);
        let previous_relative_path = file.relative_path.clone();
        match move_file(&naming, &roots, &transfer, series, &episodes, &mut file).await {
            Ok(previous_path) => {
                file_service.update(&file).await.map_err(other)?;
                renamed.push(RenamedFile {
                    episode_file: file.clone(),
                    previous_path: previous_path.clone(),
                    previous_relative_path,
                });
                renamed_episodes.extend(episodes.iter().cloned());
                tracing::debug!("Renamed episode file: {}", file.relative_path);
                // `HistoryService.Handle(EpisodeFileRenamedEvent)`.
                let event = EpisodeFileEvent {
                    series_id: series.id,
                    episode_ids: episodes.iter().map(|e| e.id).collect(),
                    quality: file.quality,
                    languages: file.languages.clone(),
                    source_title: previous_path,
                    release_group: file.release_group.clone(),
                    size: file.size,
                    indexer_flags: file.indexer_flags.0,
                    release_type: format!("{:?}", file.release_type),
                };
                if let Err(e) = history
                    .record_file_renamed(&event, &series.path, &file.relative_path)
                    .await
                {
                    tracing::warn!("Unable to record the rename in history: {e}");
                }
            }
            Err(RenameSkip::Same) => tracing::debug!(
                "File not renamed, source and destination are the same: {}",
                file.relative_path
            ),
            Err(RenameSkip::Failed(e)) => {
                tracing::error!("Failed to rename file {}: {e}", file.relative_path)
            }
        }
    }

    let count = renamed.len();
    if count > 0 {
        let path = series.path.clone();
        let cleanup = crate::disk::blocking(move || disk.remove_empty_subfolders(&path)).await;
        if let Err(e) = cleanup {
            tracing::warn!("Unable to remove empty folders in {}: {e}", series.path);
        }
        // `ExtraService.Handle(SeriesRenamedEvent)`: the extra files follow
        // before the command completes.
        crate::services::extras::series_renamed(ctx, series.id).await;
        // `SeriesController.Handle(SeriesRenamedEvent)`.
        publish_series(ctx, ResourceAction::Updated, series).await;
        // `NotificationService.Handle(SeriesRenamedEvent)`.
        let input = RenameInput {
            series: series.clone(),
            renamed_files: renamed,
            episodes: renamed_episodes,
        };
        let dispatcher = NotificationDispatcher::new(ctx);
        dispatch_in_background(ctx, async move { dispatcher.on_rename(&input).await });
    }
    Ok(count)
}

/// `RenameCompletedEvent` → `NotificationService.ProcessQueue`.
fn rename_completed(ctx: &AppContext) {
    let dispatcher = NotificationDispatcher::new(ctx);
    dispatch_in_background(ctx, async move { dispatcher.process_queue().await });
}

/// The `RenameFiles` handler.
pub async fn execute_rename_files(
    ctx: &AppContext,
    command: &CommandModel,
) -> Result<(), CommandError> {
    let body: types::RenameFiles = command.body.typed()?;
    let series = SeriesService::new(ctx)
        .get(body.series_id)
        .await
        .map_err(failed)?;
    let files = EpisodeFileService::new(ctx)
        .get_many(&body.files.unwrap_or_default())
        .await
        .map_err(failed)?;
    let queue = CommandQueueManager::for_context(ctx);
    queue.set_message(
        command.id,
        format!("Renaming {} files for {}", files.len(), series.title),
    );
    let renamed = rename_files(ctx, &series, files).await.map_err(failed)?;
    queue.set_message(
        command.id,
        format!(
            "{renamed} selected episode files renamed for {}",
            series.title
        ),
    );
    rename_completed(ctx);
    Ok(())
}

/// The `RenameSeries` handler.
pub async fn execute_rename_series(
    ctx: &AppContext,
    command: &CommandModel,
) -> Result<(), CommandError> {
    let body: types::RenameSeries = command.body.typed()?;
    tracing::debug!("Renaming all files for selected series");
    let queue = CommandQueueManager::for_context(ctx);
    let all = SeriesService::new(ctx)
        .get_many(&body.series_ids)
        .await
        .map_err(failed)?;
    for series in all {
        let files = EpisodeFileService::new(ctx)
            .by_series(series.id)
            .await
            .map_err(failed)?;
        queue.set_message(
            command.id,
            format!("Renaming all files in series: {}", series.title),
        );
        let renamed = rename_files(ctx, &series, files).await.map_err(failed)?;
        queue.set_message(
            command.id,
            format!("{renamed} episode files renamed for {}", series.title),
        );
    }
    rename_completed(ctx);
    Ok(())
}
