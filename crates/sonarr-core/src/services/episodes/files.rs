//! `EpisodeFileService`: upstream `MediaFileService` (the parts the API
//! uses), `MediaFileDeletionService.DeleteEpisodeFile` and the custom
//! format / cutoff values `EpisodeFileResourceMapper` computes.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use sonarr_db::repositories::media::{EpisodeFileRepository, EpisodeRepository};
use sqlx::SqlitePool;

use super::error::{EpisodeError, EpisodeResult};
use super::lookups;
use super::mapping::{episode_file_from_row, episode_file_to_row, episode_from_row};
use crate::app::AppContext;
use crate::custom_formats::{
    custom_format_score, history_data_values, parse_custom_formats, CustomFormatInput,
    SourceTitleRelease,
};
use crate::decision::UpgradableSpecification;
use crate::disk::path_ext::{combine, get_parent_path, get_relative_path};
use crate::disk::{
    DiskProvider, DiskTransferService, LocalDiskProvider, RecycleBinProvider, RecycleBinSettings,
};
use crate::ids::{EpisodeFileId, EpisodeId, QualityProfileId, SeriesId};
use crate::models::{CustomFormat, Episode, EpisodeFile, QualityModel, QualityProfile, Series};
use crate::services::activity::blocklist::BlocklistItem;
use crate::services::activity::history::EpisodeHistory;
use crate::tv::episode_service::DeleteMediaFileReason;

/// What `EpisodeFileResourceMapper.ToResource` computes from services.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EpisodeFileDetails {
    /// `ParseCustomFormat(file, series)`, ordered by name.
    pub custom_formats: Vec<CustomFormat>,
    /// `series.QualityProfile.CalculateCustomFormatScore(formats)`.
    pub custom_format_score: i32,
    /// `UpgradableSpecification.QualityCutoffNotMet(profile, file.Quality)`.
    pub quality_cutoff_not_met: bool,
}

/// Custom formats and quality profiles loaded once for a batch of files.
#[derive(Debug, Clone, Default)]
pub struct EpisodeFileCalculator {
    formats: Vec<CustomFormat>,
    profiles: BTreeMap<QualityProfileId, QualityProfile>,
}

impl EpisodeFileCalculator {
    /// Loads all custom formats and quality profiles.
    pub async fn load(ctx: &AppContext) -> EpisodeResult<Self> {
        let pool = ctx.main_db().pool();
        let formats = lookups::all_custom_formats(pool).await?;
        let profiles = lookups::quality_profiles_by_id(pool, &formats).await?;
        Ok(Self { formats, profiles })
    }

    /// From already loaded formats and profiles.
    pub fn new(formats: Vec<CustomFormat>, profiles: Vec<QualityProfile>) -> Self {
        Self {
            formats,
            profiles: profiles.into_iter().map(|p| (p.id, p)).collect(),
        }
    }

    /// The series' quality profile, if it exists.
    pub fn profile(&self, id: QualityProfileId) -> Option<&QualityProfile> {
        self.profiles.get(&id)
    }

    /// All loaded custom formats.
    pub fn formats(&self) -> &[CustomFormat] {
        &self.formats
    }

    /// Custom formats, score and cutoff state of a file of `series`.
    pub fn details(&self, file: &EpisodeFile, series: &Series) -> EpisodeFileDetails {
        let input = CustomFormatInput::from_episode_file(file, series);
        let custom_formats = parse_custom_formats(&input, &self.formats);
        let profile = self.profiles.get(&series.quality_profile_id);
        EpisodeFileDetails {
            custom_format_score: profile
                .map(|p| custom_format_score(p, &custom_formats))
                .unwrap_or(0),
            quality_cutoff_not_met: profile
                .map(|p| {
                    UpgradableSpecification::default().quality_cutoff_not_met(
                        p,
                        &file.quality,
                        None,
                    )
                })
                .unwrap_or(false),
            custom_formats,
        }
    }

    /// What `HistoryResourceMapper.ToResource` and `HistoryController.
    /// MapToResource` compute for a history entry of `series`:
    /// `ParseCustomFormat(history, series)`, its score and
    /// `QualityCutoffNotMet(profile, history.Quality)`.
    pub fn history_details(&self, history: &EpisodeHistory, series: &Series) -> EpisodeFileDetails {
        let data: HashMap<String, String> = history
            .data
            .iter()
            .filter_map(|(k, v)| v.clone().map(|v| (k.clone(), v)))
            .collect();
        let (size, indexer_flags, release_type) = history_data_values(&data);
        let parsed = sonarr_parser::title::parse_title(&history.source_title);
        let release = SourceTitleRelease {
            source_title: &history.source_title,
            parsed: parsed.as_ref(),
            quality: history.quality,
            languages: &history.languages,
            size,
            indexer_flags,
            release_type,
        };
        self.source_title_details(&release, series, &history.quality)
    }

    /// `ParseCustomFormat(blocklist, series)` (blocklist resources carry the
    /// formats only, no score or cutoff).
    pub fn blocklist_formats(&self, item: &BlocklistItem, series: &Series) -> Vec<CustomFormat> {
        let parsed = sonarr_parser::title::parse_title(&item.source_title);
        let release = SourceTitleRelease {
            source_title: &item.source_title,
            parsed: parsed.as_ref(),
            quality: item.quality,
            languages: &item.languages,
            size: item.size.unwrap_or(0),
            indexer_flags: item.indexer_flags,
            release_type: item.release_type,
        };
        self.source_title_details(&release, series, &item.quality)
            .custom_formats
    }

    fn source_title_details(
        &self,
        release: &SourceTitleRelease<'_>,
        series: &Series,
        quality: &QualityModel,
    ) -> EpisodeFileDetails {
        let input = CustomFormatInput::from_source_title(release, series);
        let custom_formats = parse_custom_formats(&input, &self.formats);
        let profile = self.profiles.get(&series.quality_profile_id);
        EpisodeFileDetails {
            custom_format_score: profile
                .map(|p| custom_format_score(p, &custom_formats))
                .unwrap_or(0),
            quality_cutoff_not_met: profile
                .map(|p| {
                    UpgradableSpecification::default().quality_cutoff_not_met(p, quality, None)
                })
                .unwrap_or(false),
            custom_formats,
        }
    }
}

/// Episode file queries and changes.
#[derive(Debug, Clone)]
pub struct EpisodeFileService {
    ctx: AppContext,
}

impl EpisodeFileService {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    fn pool(&self) -> &SqlitePool {
        self.ctx.main_db().pool()
    }

    fn repo(&self) -> EpisodeFileRepository {
        EpisodeFileRepository::new(self.pool())
    }

    /// `Get(id)`: `NotFound` when missing.
    pub async fn get(&self, id: EpisodeFileId) -> EpisodeResult<EpisodeFile> {
        self.find(id).await?.ok_or(EpisodeError::NotFound {
            entity: "EpisodeFile",
            id: id.get(),
        })
    }

    /// The file, if it exists.
    pub async fn find(&self, id: EpisodeFileId) -> EpisodeResult<Option<EpisodeFile>> {
        Ok(self
            .repo()
            .find(id.get())
            .await?
            .as_ref()
            .map(episode_file_from_row))
    }

    /// `GetFiles(ids)`: the files that exist, in id order.
    pub async fn get_many(&self, ids: &[EpisodeFileId]) -> EpisodeResult<Vec<EpisodeFile>> {
        let raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
        let mut files: Vec<EpisodeFile> = self
            .repo()
            .find_many(&raw)
            .await?
            .iter()
            .map(episode_file_from_row)
            .collect();
        files.sort_by_key(|f| f.id);
        Ok(files)
    }

    /// `GetFilesBySeries`.
    pub async fn by_series(&self, series_id: SeriesId) -> EpisodeResult<Vec<EpisodeFile>> {
        Ok(self
            .repo()
            .get_files_by_series(series_id.get())
            .await?
            .iter()
            .map(episode_file_from_row)
            .collect())
    }

    /// `Add`: inserts and returns the file with its id.
    pub async fn add(&self, file: &EpisodeFile) -> EpisodeResult<EpisodeFile> {
        let id = self.repo().insert(&episode_file_to_row(file)).await?;
        let mut file = file.clone();
        file.id = EpisodeFileId::new(id);
        Ok(file)
    }

    /// `Update(file)`.
    pub async fn update(&self, file: &EpisodeFile) -> EpisodeResult<()> {
        Ok(self.repo().update(&episode_file_to_row(file)).await?)
    }

    /// `Update(files)`.
    pub async fn update_many(&self, files: &[EpisodeFile]) -> EpisodeResult<()> {
        let rows: Vec<_> = files.iter().map(episode_file_to_row).collect();
        Ok(self.repo().update_many(&rows).await?)
    }

    /// The series of a file (`ISeriesService.GetSeries`).
    pub async fn series(&self, id: SeriesId) -> EpisodeResult<Series> {
        lookups::get_series(self.pool(), id).await
    }

    /// `MediaFileService.Delete(file, reason)`: removes the row and runs
    /// upstream's `EpisodeFileDeletedEvent` handler in `EpisodeService`
    /// (detach the episodes, unmonitoring them when configured and the
    /// reason allows it). Returns the episodes that were detached.
    pub async fn delete_record(
        &self,
        file: &EpisodeFile,
        reason: DeleteMediaFileReason,
    ) -> EpisodeResult<Vec<EpisodeId>> {
        let unmonitor_config = lookups::auto_unmonitor_previously_downloaded(self.pool()).await?;
        let unmonitor_for_reason = !matches!(
            reason,
            DeleteMediaFileReason::Upgrade
                | DeleteMediaFileReason::ManualOverride
                | DeleteMediaFileReason::MissingFromDisk
        );
        self.repo().delete(file.id.get()).await?;
        // Upstream `ExtraService.Handle(EpisodeFileDeletedEvent)`: the file's
        // subtitles and metadata go with it.
        crate::services::extras::on_episode_file_deleted(&self.ctx, file, reason).await;

        let episodes = EpisodeRepository::new(self.pool());
        let mut detached = Vec::new();
        for row in episodes.get_episodes_by_file_id(file.id.get()).await? {
            tracing::debug!("Detaching episode {} from file.", row.id);
            episodes
                .clear_file_id(row.id, unmonitor_for_reason && unmonitor_config)
                .await?;
            detached.push(EpisodeId::new(row.id));
        }
        Ok(detached)
    }

    /// `MediaFileDeletionService.DeleteEpisodeFile(series, file)`: moves
    /// the file to the recycle bin (or deletes it) when it exists, then
    /// deletes the record. Returns the episodes that were detached.
    pub async fn delete(
        &self,
        series: &Series,
        file: &EpisodeFile,
    ) -> EpisodeResult<Vec<EpisodeId>> {
        let full_path = combine(&series.path, &file.relative_path);
        let root_folder = lookups::best_root_folder_path(self.pool(), &series.path).await?;
        let settings = lookups::recycle_bin_settings(self.pool()).await?;
        let delete_empty_folders = lookups::delete_empty_folders(self.pool()).await?;
        let series_path = series.path.clone();

        tokio::task::spawn_blocking(move || {
            delete_from_disk(&root_folder, &series_path, &full_path, &settings)?;
            // `MediaFileDeletionService.Handle(EpisodeFileDeletedEvent)`
            // (reason Manual).
            if delete_empty_folders {
                let disk = LocalDiskProvider::new();
                if let Err(e) = crate::services::imports::events::remove_empty_folders_after_delete(
                    &disk,
                    &series_path,
                    &full_path,
                ) {
                    tracing::warn!("Unable to remove empty folders: {e}");
                }
            }
            Ok::<(), EpisodeError>(())
        })
        .await
        .map_err(|e| EpisodeError::Disk(format!("Disk task failed: {e}")))??;

        let episodes = self.episodes_of(file.id).await?;
        let detached = self
            .delete_record(file, DeleteMediaFileReason::Manual)
            .await?;
        // Upstream `EpisodeFileDeletedEvent` -> notifications, then
        // `DeleteCompletedEvent` flushes the media-server update queues.
        crate::services::imports::events::notify_episode_file_deleted(
            &self.ctx,
            series,
            episodes,
            file,
            DeleteMediaFileReason::Manual,
        );
        crate::services::imports::events::delete_completed(&self.ctx);
        Ok(detached)
    }

    /// Episodes linked to a file.
    pub async fn episodes_of(&self, id: EpisodeFileId) -> EpisodeResult<Vec<Episode>> {
        Ok(EpisodeRepository::new(self.pool())
            .get_episodes_by_file_id(id.get())
            .await?
            .iter()
            .map(episode_from_row)
            .collect())
    }
}

/// The disk part of `DeleteEpisodeFile` (blocking).
fn delete_from_disk(
    root_folder: &str,
    series_path: &str,
    full_path: &str,
    settings: &RecycleBinSettings,
) -> EpisodeResult<()> {
    let disk: Arc<dyn DiskProvider> = Arc::new(LocalDiskProvider::new());

    if !disk.folder_exists(root_folder) {
        tracing::warn!("Series' root folder ({root_folder}) doesn't exist.");
        return Err(EpisodeError::Conflict(format!(
            "Series' root folder ({root_folder}) doesn't exist."
        )));
    }

    if disk
        .get_directories(root_folder)
        .map(|d| d.is_empty())
        .unwrap_or(true)
    {
        tracing::warn!("Series' root folder ({root_folder}) is empty.");
        return Err(EpisodeError::Conflict(format!(
            "Series' root folder ({root_folder}) is empty."
        )));
    }

    if disk.folder_exists(series_path) && disk.file_exists(full_path) {
        tracing::info!("Deleting episode file: {full_path}");
        let subfolder = match (get_parent_path(series_path), get_parent_path(full_path)) {
            (Some(parent), Some(file_dir)) => {
                get_relative_path(&parent, &file_dir).unwrap_or_default()
            }
            _ => String::new(),
        };
        let transfer = Arc::new(DiskTransferService::new(disk.clone()));
        RecycleBinProvider::new(disk, transfer)
            .delete_file(settings, full_path, &subfolder)
            .map_err(|e| {
                tracing::error!("Unable to delete episode file: {e}");
                EpisodeError::Disk("Unable to delete episode file".into())
            })?;
    }
    Ok(())
}
