//! Narrow async ports for everything upstream's `Tv` services reach through
//! repositories or other services. The database crate (or the binary)
//! implements them; [`super::memory`] has in-memory versions for tests.

use std::collections::BTreeSet;

use async_trait::async_trait;

use super::commands::{CommandTrigger, TvCommand};
use super::error::TvResult;
use super::events::TvEvent;
use crate::ids::{EpisodeId, SeriesId, TagId};
use crate::models::{AddSeriesOptions, Episode, Series, SeriesTranslation};

/// The `Series` table (upstream `ISeriesRepository`, the parts `Tv` uses).
#[async_trait]
pub trait SeriesStore: Send + Sync {
    /// The series, or [`super::TvError::SeriesNotFound`].
    async fn get(&self, id: SeriesId) -> TvResult<Series>;
    async fn all(&self) -> TvResult<Vec<Series>>;
    /// Inserts and returns the series with its new id.
    async fn insert(&self, series: Series) -> TvResult<Series>;
    /// Inserts several and returns them with their new ids.
    async fn insert_many(&self, series: Vec<Series>) -> TvResult<Vec<Series>>;
    async fn update(&self, series: &Series) -> TvResult<()>;
    async fn update_many(&self, series: &[Series]) -> TvResult<()>;
    /// Upstream `SetFields(series, s => s.AddOptions)`.
    async fn set_add_options(
        &self,
        id: SeriesId,
        add_options: Option<AddSeriesOptions>,
    ) -> TvResult<()>;
    /// Upstream `SetFields(series, s => s.PendingPath)` for each series.
    async fn set_pending_paths(&self, series: &[(SeriesId, Option<String>)]) -> TvResult<()>;
    /// Upstream `AllSeriesTvdbIds` (series id, tvdb id).
    async fn all_tvdb_ids(&self) -> TvResult<Vec<(SeriesId, i32)>> {
        Ok(self
            .all()
            .await?
            .iter()
            .map(|s| (s.id, s.tvdb_id))
            .collect())
    }
    /// Upstream `AllSeriesPaths` (series id, path).
    async fn all_paths(&self) -> TvResult<Vec<(SeriesId, String)>> {
        Ok(self
            .all()
            .await?
            .into_iter()
            .map(|s| (s.id, s.path))
            .collect())
    }
}

/// The `Episodes` table (upstream `IEpisodeRepository`, the parts `Tv`
/// uses).
#[async_trait]
pub trait EpisodeStore: Send + Sync {
    async fn get(&self, id: EpisodeId) -> TvResult<Episode>;
    async fn get_many(&self, ids: &[EpisodeId]) -> TvResult<Vec<Episode>>;
    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<Episode>>;
    /// Inserts and returns the episodes with their new ids.
    async fn insert_many(&self, episodes: Vec<Episode>) -> TvResult<Vec<Episode>>;
    async fn update_many(&self, episodes: &[Episode]) -> TvResult<()>;
    async fn delete_many(&self, ids: &[EpisodeId]) -> TvResult<()>;
    /// Upstream `SetMonitoredBySeason`.
    async fn set_monitored_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
        monitored: bool,
    ) -> TvResult<()>;
    /// Upstream `SetMonitored(ids, monitored)`.
    async fn set_monitored(&self, ids: &[EpisodeId], monitored: bool) -> TvResult<()>;
}

/// The `SeriesTranslations` table.
#[async_trait]
pub trait SeriesTranslationStore: Send + Sync {
    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<SeriesTranslation>>;
    /// Applies a [`super::series_service::TranslationChanges`].
    async fn apply(
        &self,
        series_id: SeriesId,
        changes: &super::series_service::TranslationChanges,
    ) -> TvResult<()>;
}

/// Upstream `AutoTaggingChanges`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagChanges {
    pub tags_to_add: BTreeSet<TagId>,
    pub tags_to_remove: BTreeSet<TagId>,
}

/// Upstream `IAutoTaggingService.GetTagChanges`.
#[async_trait]
pub trait AutoTagger: Send + Sync {
    async fn tag_changes(&self, series: &Series) -> TvResult<TagChanges>;
}

/// The command queue (upstream `IManageCommandQueue`).
#[async_trait]
pub trait TvCommandQueue: Send + Sync {
    /// Queued or started commands of the kinds `Tv` cares about.
    async fn active(&self) -> TvResult<Vec<TvCommand>>;
    async fn push(&self, command: TvCommand, trigger: CommandTrigger) -> TvResult<()>;
}

/// Event publication (upstream `IEventAggregator`).
pub trait TvEventSink: Send + Sync {
    fn publish(&self, event: TvEvent);
}

/// Upstream `IDiskScanService.Scan`.
#[async_trait]
pub trait SeriesScanner: Send + Sync {
    async fn scan(&self, series: &Series) -> TvResult<()>;
}

/// Root folder lookups (upstream `IRootFolderService`).
#[async_trait]
pub trait RootFolderLookup: Send + Sync {
    /// Upstream `GetBestRootFolderPath`.
    async fn best_root_folder_path(&self, path: &str) -> TvResult<Option<String>>;
    /// Paths of all configured root folders.
    async fn all_paths(&self) -> TvResult<Vec<String>>;
}

/// Disk operations a series move needs (upstream `IDiskProvider` +
/// `IDiskTransferService`). Implementations must not block the runtime.
#[async_trait]
pub trait SeriesMoveFs: Send + Sync {
    async fn folder_exists(&self, path: &str) -> bool;
    async fn create_folder(&self, path: &str) -> TvResult<()>;
    /// Moves `source` to `destination` (`TransferFolder(.., Move)`).
    async fn move_folder(&self, source: &str, destination: &str) -> TvResult<()>;
}

/// Upstream `IBuildFileNames.GetSeriesFolder`: naming lives in another
/// module, so callers pass it in (closures implement this).
pub trait SeriesFolderNamer: Send + Sync {
    fn series_folder(&self, series: &Series) -> String;
}

impl<F> SeriesFolderNamer for F
where
    F: Fn(&Series) -> String + Send + Sync,
{
    fn series_folder(&self, series: &Series) -> String {
        self(series)
    }
}
