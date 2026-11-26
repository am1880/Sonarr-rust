//! Ports: the narrow service interfaces the decision engine calls where
//! upstream injects services (history, queue, blocklist, pending releases,
//! disk, episodes, indexers, custom formats, parsing/mapping). Callers
//! implement them over the database, download clients and so on.
//!
//! Every port has a permissive no-op implementation ([`NoopPorts`]) so a
//! [`DecisionPorts`] can be built with only the ports a caller (or test)
//! cares about.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use super::search_criteria::SearchCriteria;
use super::term_matcher::TermMatcherService;
use crate::ids::{EpisodeFileId, EpisodeId, IndexerId, QualityProfileId, SeriesId, TagId};
use crate::models::{
    CustomFormat, Episode, EpisodeFile, Language, ParsedEpisodeInfo, QualityModel, QualityProfile,
    ReleaseInfo, RemoteEpisode, Series,
};

/// An error from a port implementation.
pub type PortError = Box<dyn std::error::Error + Send + Sync>;

/// Result of a port call.
pub type PortResult<T> = Result<T, PortError>;

int_enum! {
    /// `EpisodeHistoryEventType`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum EpisodeHistoryEventType {
        #[default]
        Unknown = 0,
        Grabbed = 1,
        SeriesFolderImported = 2,
        DownloadFolderImported = 3,
        DownloadFailed = 4,
        EpisodeFileDeleted = 5,
        EpisodeFileRenamed = 6,
        DownloadIgnored = 7,
    }
}

/// The fields of an upstream `EpisodeHistory` row the engine reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HistoryItem {
    pub episode_id: EpisodeId,
    pub series_id: SeriesId,
    pub source_title: String,
    pub quality: QualityModel,
    pub languages: Vec<Language>,
    pub date: DateTime<Utc>,
    pub event_type: EpisodeHistoryEventType,
    pub download_id: Option<String>,
    /// Upstream `Data` (e.g. `Size`, `IndexerFlags`, `ReleaseType`), used by
    /// custom format calculation.
    pub data: BTreeMap<String, String>,
}

/// `TrackedDownloadState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrackedDownloadState {
    #[default]
    Downloading,
    ImportBlocked,
    ImportPending,
    Importing,
    Imported,
    FailedPending,
    Failed,
    Ignored,
}

/// The fields of an upstream `Queue` item the engine reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueItem {
    pub remote_episode: Option<RemoteEpisode>,
    /// Bytes (upstream `decimal`).
    pub size: f64,
    pub tracked_download_state: Option<TrackedDownloadState>,
}

/// The fields of an upstream `IndexerDefinition` the engine reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexerInfo {
    pub id: IndexerId,
    pub name: String,
    pub tags: BTreeSet<TagId>,
    /// `ITorrentIndexerSettings.MinimumSeeders`; `None` for indexers without
    /// torrent settings.
    pub minimum_seeders: Option<i32>,
}

/// The fields of an upstream `IndexerStatus` the engine reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexerStatus {
    pub indexer_id: IndexerId,
    pub disabled_till: Option<DateTime<Utc>>,
}

/// Episode queries (`IEpisodeService`).
#[async_trait]
pub trait EpisodeLookup: Send + Sync {
    /// `GetEpisodesBySeason`.
    async fn episodes_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> PortResult<Vec<Episode>>;
    /// `GetEpisodesByFileId`.
    async fn episodes_by_file_id(&self, episode_file_id: EpisodeFileId)
        -> PortResult<Vec<Episode>>;
}

/// Episode files by id (upstream's lazy-loaded `Episode.EpisodeFile`).
#[async_trait]
pub trait EpisodeFileLookup: Send + Sync {
    async fn episode_file(&self, id: EpisodeFileId) -> PortResult<Option<EpisodeFile>>;
}

/// Quality profiles by id (upstream's lazy-loaded `Series.QualityProfile`).
#[async_trait]
pub trait QualityProfileLookup: Send + Sync {
    async fn quality_profile(&self, id: QualityProfileId) -> PortResult<Option<QualityProfile>>;
}

/// Episode history (`IHistoryService`).
#[async_trait]
pub trait HistoryLookup: Send + Sync {
    /// `FindByEpisodeId`: newest first.
    async fn find_by_episode_id(&self, episode_id: EpisodeId) -> PortResult<Vec<HistoryItem>>;
    /// `MostRecentForEpisode`.
    async fn most_recent_for_episode(
        &self,
        episode_id: EpisodeId,
    ) -> PortResult<Option<HistoryItem>>;
}

/// Blocklist (`IBlocklistService`).
#[async_trait]
pub trait BlocklistLookup: Send + Sync {
    /// `Blocklisted(seriesId, release)`.
    async fn is_blocklisted(&self, series_id: SeriesId, release: &ReleaseInfo) -> PortResult<bool>;
}

/// Indexers and their failure status (`IIndexerFactory`,
/// `IIndexerStatusService`).
#[async_trait]
pub trait IndexerLookup: Send + Sync {
    /// `IIndexerFactory.Get`; `None` when the indexer does not exist.
    async fn indexer(&self, id: IndexerId) -> PortResult<Option<IndexerInfo>>;
    /// The indexer's status when it is blocked due to failures
    /// (`IIndexerStatusService.GetBlockedProviders`); `None` when it is not
    /// blocked. Upstream caches the blocked list for 15 seconds; caching is
    /// up to the implementation.
    async fn blocked_status(&self, id: IndexerId) -> PortResult<Option<IndexerStatus>>;
}

/// The download queue (`IQueueService.GetQueue`).
#[async_trait]
pub trait QueueLookup: Send + Sync {
    async fn queue(&self) -> PortResult<Vec<QueueItem>>;
}

/// Pending (delayed) releases (`IPendingReleaseService`).
#[async_trait]
pub trait PendingReleaseLookup: Send + Sync {
    /// `GetPendingQueue`: the remote episode of each pending item.
    async fn pending_queue(&self) -> PortResult<Vec<RemoteEpisode>>;
    /// `OldestPendingRelease(seriesId, episodeIds)`.
    async fn oldest_pending_release(
        &self,
        series_id: SeriesId,
        episode_ids: &[EpisodeId],
    ) -> PortResult<Option<RemoteEpisode>>;
}

/// File-system queries (`IDiskProvider`). Implementations should use
/// `tokio::fs` / `spawn_blocking`.
#[async_trait]
pub trait DiskLookup: Send + Sync {
    /// `GetAvailableSpace`; `None` when the path does not exist (upstream
    /// catches `DirectoryNotFoundException`). Upstream caches it for 5
    /// seconds per path; caching is up to the implementation.
    async fn available_space(&self, path: &str) -> PortResult<Option<i64>>;
    /// `FileExists`.
    async fn file_exists(&self, path: &str) -> PortResult<bool>;
}

/// Custom format calculation (`ICustomFormatCalculationService`); pure CPU
/// work, implemented over [`crate::custom_formats`].
pub trait CustomFormatCalculator: Send + Sync {
    /// `ParseCustomFormat(RemoteEpisode, size)`.
    fn for_remote_episode(&self, remote_episode: &RemoteEpisode, size: i64) -> Vec<CustomFormat>;
    /// `ParseCustomFormat(EpisodeFile[, Series])`.
    fn for_episode_file(&self, episode_file: &EpisodeFile, series: &Series) -> Vec<CustomFormat>;
    /// `ParseCustomFormat(EpisodeHistory, Series)`.
    fn for_history(&self, history: &HistoryItem, series: &Series) -> Vec<CustomFormat>;
}

/// Parsing and mapping of raw releases, used by
/// [`super::DownloadDecisionMaker`] (upstream `Parser.ParseTitle`,
/// `Parser.ParseSeasonTitle`, `IParsingService`, `ISceneMappingService`,
/// `IRemoteEpisodeAggregationService`, `LanguageParser`, `QualityParser`).
#[async_trait]
pub trait ReleaseMapper: Send + Sync {
    /// `Parser.ParseTitle`.
    fn parse_title(&self, title: &str) -> Option<ParsedEpisodeInfo> {
        sonarr_parser::title::parse_title(title)
    }

    /// `Parser.ParseSeasonTitle`: a release naming the season by title
    /// only. Defaults to `None` until the parser provides it.
    fn parse_season_title(&self, title: &str) -> Option<ParsedEpisodeInfo> {
        let _ = title;
        None
    }

    /// `LanguageParser.ParseLanguages`.
    fn parse_languages(&self, title: &str) -> Vec<Language> {
        sonarr_parser::language::parse_languages(title)
    }

    /// `QualityParser.ParseQuality`.
    fn parse_quality(&self, title: &str) -> QualityModel {
        sonarr_parser::quality::parse_quality(title)
    }

    /// `IParsingService.ParseSpecialEpisodeTitle`.
    async fn parse_special_episode_title(
        &self,
        parsed: Option<&ParsedEpisodeInfo>,
        release: &ReleaseInfo,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Option<ParsedEpisodeInfo>>;

    /// `IParsingService.Map(parsed, tvdbId, tvRageId, imdbId, criteria)`:
    /// matches series and episodes. The returned `release` and
    /// `release_source` are overwritten by the caller.
    async fn map(
        &self,
        parsed: &ParsedEpisodeInfo,
        release: &ReleaseInfo,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<RemoteEpisode>;

    /// `ISceneMappingService.FindTvdbId(seriesTitle, releaseTitle, season)`.
    async fn find_tvdb_id(
        &self,
        series_title: &str,
        release_title: &str,
        season_number: i32,
    ) -> PortResult<Option<i32>>;

    /// `IRemoteEpisodeAggregationService.Augment` (languages, release group,
    /// ...).
    async fn augment(&self, remote_episode: &mut RemoteEpisode) -> PortResult<()>;
}

/// Permissive no-op implementations of every port: nothing is in history,
/// the queue, the blocklist or pending; indexers are unknown; free space is
/// unknown and files exist; nothing maps to a series.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopPorts;

#[async_trait]
impl EpisodeLookup for NoopPorts {
    async fn episodes_by_season(&self, _: SeriesId, _: i32) -> PortResult<Vec<Episode>> {
        Ok(Vec::new())
    }
    async fn episodes_by_file_id(&self, _: EpisodeFileId) -> PortResult<Vec<Episode>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl EpisodeFileLookup for NoopPorts {
    async fn episode_file(&self, _: EpisodeFileId) -> PortResult<Option<EpisodeFile>> {
        Ok(None)
    }
}

#[async_trait]
impl QualityProfileLookup for NoopPorts {
    async fn quality_profile(&self, _: QualityProfileId) -> PortResult<Option<QualityProfile>> {
        Ok(None)
    }
}

#[async_trait]
impl HistoryLookup for NoopPorts {
    async fn find_by_episode_id(&self, _: EpisodeId) -> PortResult<Vec<HistoryItem>> {
        Ok(Vec::new())
    }
    async fn most_recent_for_episode(&self, _: EpisodeId) -> PortResult<Option<HistoryItem>> {
        Ok(None)
    }
}

#[async_trait]
impl BlocklistLookup for NoopPorts {
    async fn is_blocklisted(&self, _: SeriesId, _: &ReleaseInfo) -> PortResult<bool> {
        Ok(false)
    }
}

#[async_trait]
impl IndexerLookup for NoopPorts {
    async fn indexer(&self, _: IndexerId) -> PortResult<Option<IndexerInfo>> {
        Ok(None)
    }
    async fn blocked_status(&self, _: IndexerId) -> PortResult<Option<IndexerStatus>> {
        Ok(None)
    }
}

#[async_trait]
impl QueueLookup for NoopPorts {
    async fn queue(&self) -> PortResult<Vec<QueueItem>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl PendingReleaseLookup for NoopPorts {
    async fn pending_queue(&self) -> PortResult<Vec<RemoteEpisode>> {
        Ok(Vec::new())
    }
    async fn oldest_pending_release(
        &self,
        _: SeriesId,
        _: &[EpisodeId],
    ) -> PortResult<Option<RemoteEpisode>> {
        Ok(None)
    }
}

#[async_trait]
impl DiskLookup for NoopPorts {
    async fn available_space(&self, _: &str) -> PortResult<Option<i64>> {
        Ok(None)
    }
    async fn file_exists(&self, _: &str) -> PortResult<bool> {
        Ok(true)
    }
}

impl CustomFormatCalculator for NoopPorts {
    fn for_remote_episode(&self, _: &RemoteEpisode, _: i64) -> Vec<CustomFormat> {
        Vec::new()
    }
    fn for_episode_file(&self, _: &EpisodeFile, _: &Series) -> Vec<CustomFormat> {
        Vec::new()
    }
    fn for_history(&self, _: &HistoryItem, _: &Series) -> Vec<CustomFormat> {
        Vec::new()
    }
}

#[async_trait]
impl ReleaseMapper for NoopPorts {
    async fn parse_special_episode_title(
        &self,
        _: Option<&ParsedEpisodeInfo>,
        _: &ReleaseInfo,
        _: Option<&SearchCriteria>,
    ) -> PortResult<Option<ParsedEpisodeInfo>> {
        Ok(None)
    }

    async fn map(
        &self,
        parsed: &ParsedEpisodeInfo,
        release: &ReleaseInfo,
        _: Option<&SearchCriteria>,
    ) -> PortResult<RemoteEpisode> {
        Ok(RemoteEpisode {
            release: release.clone(),
            parsed_episode_info: parsed.clone(),
            languages: parsed.languages.clone(),
            ..Default::default()
        })
    }

    async fn find_tvdb_id(&self, _: &str, _: &str, _: i32) -> PortResult<Option<i32>> {
        Ok(None)
    }

    async fn augment(&self, _: &mut RemoteEpisode) -> PortResult<()> {
        Ok(())
    }
}

/// The ports a decision run uses. [`Default`] wires every port to
/// [`NoopPorts`]; replace the ones you implement.
#[derive(Clone)]
pub struct DecisionPorts {
    pub episodes: Arc<dyn EpisodeLookup>,
    pub episode_files: Arc<dyn EpisodeFileLookup>,
    pub quality_profiles: Arc<dyn QualityProfileLookup>,
    pub history: Arc<dyn HistoryLookup>,
    pub blocklist: Arc<dyn BlocklistLookup>,
    pub indexers: Arc<dyn IndexerLookup>,
    pub queue: Arc<dyn QueueLookup>,
    pub pending: Arc<dyn PendingReleaseLookup>,
    pub disk: Arc<dyn DiskLookup>,
    pub custom_formats: Arc<dyn CustomFormatCalculator>,
    pub release_mapper: Arc<dyn ReleaseMapper>,
    pub term_matcher: Arc<TermMatcherService>,
}

impl Default for DecisionPorts {
    fn default() -> Self {
        let noop = Arc::new(NoopPorts);
        Self {
            episodes: noop.clone(),
            episode_files: noop.clone(),
            quality_profiles: noop.clone(),
            history: noop.clone(),
            blocklist: noop.clone(),
            indexers: noop.clone(),
            queue: noop.clone(),
            pending: noop.clone(),
            disk: noop.clone(),
            custom_formats: noop.clone(),
            release_mapper: noop,
            term_matcher: Arc::new(TermMatcherService::new()),
        }
    }
}

impl std::fmt::Debug for DecisionPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecisionPorts").finish_non_exhaustive()
    }
}
