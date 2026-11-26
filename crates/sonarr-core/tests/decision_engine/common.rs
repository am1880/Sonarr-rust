//! Shared fixtures for the decision-engine tests: stand-ins for upstream's
//! `Mocker` (small port mocks), `QualityFixture.GetDefaultQualities` and
//! `CustomFormatsTestHelpers`.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use sonarr_core::decision::ports::{
    BlocklistLookup, CustomFormatCalculator, DiskLookup, EpisodeLookup, HistoryItem, HistoryLookup,
    IndexerInfo, IndexerLookup, IndexerStatus, PendingReleaseLookup, PortResult, QueueItem,
    QueueLookup,
};
use sonarr_core::decision::{
    DecisionConfig, DecisionPorts, DecisionSettings, DownloadSpecDecision, DownloadSpecification,
    ProperDownloadTypes, ReleaseDecisionInformation, SeasonPackUpgradeType, SpecContext,
};
use sonarr_core::ids::{CustomFormatId, EpisodeFileId, EpisodeId, IndexerId, SeriesId};
use sonarr_core::models::{
    CustomFormat, Episode, EpisodeFile, ProfileFormatItem, Quality, QualityProfile,
    QualityProfileQualityItem, ReleaseInfo, RemoteEpisode, Series,
};

/// The fixed "now" of every test (upstream `DateTime.UtcNow`).
pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0)
        .single()
        .expect("valid date")
}

/// `n` MB in bytes (upstream `int.Megabytes()`).
pub fn mb(n: i64) -> i64 {
    n * 1024 * 1024
}

/// Moq's defaults for an unconfigured `IConfigService` mock.
pub fn mock_config() -> DecisionConfig {
    DecisionConfig {
        download_propers_and_repacks: ProperDownloadTypes::PreferAndUpgrade,
        enable_completed_download_handling: false,
        minimum_age: 0,
        retention: 0,
        maximum_size: 0,
        skip_free_space_check_when_grabbing: false,
        minimum_free_space_when_importing: 0,
        auto_unmonitor_previously_downloaded_episodes: false,
        season_pack_upgrade: SeasonPackUpgradeType::All,
        season_pack_upgrade_threshold: 0.0,
    }
}

/// Upstream `QualityFixture.GetDefaultQualities(allowed)`.
pub fn default_qualities(allowed: &[Quality]) -> Vec<QualityProfileQualityItem> {
    let qualities = [
        Quality::UNKNOWN,
        Quality::SDTV,
        Quality::WEBDL_480P,
        Quality::DVD,
        Quality::HDTV_720P,
        Quality::HDTV_1080P,
        Quality::HDTV_2160P,
        Quality::RAWHD,
        Quality::WEBDL_720P,
        Quality::WEBDL_1080P,
        Quality::WEBDL_2160P,
        Quality::BLURAY_720P,
        Quality::BLURAY_1080P,
        Quality::BLURAY_2160P,
    ];
    let allowed: Vec<Quality> = if allowed.is_empty() {
        qualities.to_vec()
    } else {
        allowed.to_vec()
    };

    qualities
        .iter()
        .filter(|q| !allowed.contains(q))
        .chain(allowed.iter())
        .map(|q| QualityProfileQualityItem {
            quality: Some(*q),
            allowed: allowed.contains(q),
            ..Default::default()
        })
        .collect()
}

pub fn custom_format(id: i32, name: &str) -> CustomFormat {
    CustomFormat {
        id: CustomFormatId::new(id),
        name: name.to_string(),
        ..Default::default()
    }
}

/// Upstream `CustomFormatsTestHelpers.GetSampleFormatItems(allowed)` over
/// the formats given to `GivenCustomFormats`.
pub fn sample_format_items(formats: &[CustomFormat], allowed: &[&str]) -> Vec<ProfileFormatItem> {
    let allowed_items: Vec<ProfileFormatItem> = formats
        .iter()
        .filter(|f| allowed.contains(&f.name.as_str()))
        .enumerate()
        .map(|(i, f)| ProfileFormatItem {
            format: f.id,
            score: 2i32.pow(i as u32),
        })
        .collect();
    let disallowed_score = -(2i32.pow(allowed_items.len() as u32));
    formats
        .iter()
        .filter(|f| !allowed.contains(&f.name.as_str()))
        .map(|f| ProfileFormatItem {
            format: f.id,
            score: disallowed_score,
        })
        .chain(allowed_items)
        .collect()
}

pub fn series(id: i32) -> Series {
    Series {
        id: SeriesId::new(id),
        title: format!("Title{id}"),
        ..Default::default()
    }
}

pub fn episode(id: i32) -> Episode {
    Episode {
        id: EpisodeId::new(id),
        episode_number: id,
        season_number: 1,
        ..Default::default()
    }
}

/// `Builder<ReleaseInfo>.CreateNew()`: sequential values.
pub fn builder_release() -> ReleaseInfo {
    ReleaseInfo {
        guid: "Guid1".to_string(),
        title: "Title1".to_string(),
        size: 1,
        download_url: "DownloadUrl1".to_string(),
        indexer_id: IndexerId::new(1),
        indexer: "Indexer1".to_string(),
        indexer_priority: 1,
        publish_date: now(),
        ..Default::default()
    }
}

/// Everything one specification evaluation needs (upstream's `Mocker` +
/// `Subject`).
pub struct Harness {
    pub settings: DecisionSettings,
    pub ports: DecisionPorts,
    pub profile: QualityProfile,
    /// Episode files by episode position.
    pub files: Vec<Option<EpisodeFile>>,
}

impl Default for Harness {
    fn default() -> Self {
        Self::new()
    }
}

impl Harness {
    pub fn new() -> Self {
        Self {
            settings: DecisionSettings {
                config: mock_config(),
                delay_profiles: Vec::new(),
                release_profiles: Vec::new(),
                now: now(),
            },
            ports: DecisionPorts::default(),
            profile: QualityProfile::default(),
            files: Vec::new(),
        }
    }

    pub async fn run(
        &self,
        spec: &dyn DownloadSpecification,
        remote: &RemoteEpisode,
        information: &ReleaseDecisionInformation,
    ) -> DownloadSpecDecision {
        let default_series = Series::default();
        let ctx = SpecContext {
            remote_episode: remote,
            series: remote.series.as_ref().unwrap_or(&default_series),
            quality_profile: &self.profile,
            episode_files: &self.files,
            information,
            settings: &self.settings,
            ports: &self.ports,
        };
        spec.is_satisfied_by(&ctx)
            .await
            .expect("specification evaluated")
    }

    pub async fn accepted(&self, spec: &dyn DownloadSpecification, remote: &RemoteEpisode) -> bool {
        self.run(spec, remote, &ReleaseDecisionInformation::default())
            .await
            .accepted()
    }

    pub async fn accepted_with(
        &self,
        spec: &dyn DownloadSpecification,
        remote: &RemoteEpisode,
        information: &ReleaseDecisionInformation,
    ) -> bool {
        self.run(spec, remote, information).await.accepted()
    }
}

// ---- port mocks ----

#[derive(Default)]
pub struct MockEpisodes {
    pub by_season: Vec<Episode>,
    pub by_file: HashMap<EpisodeFileId, Vec<Episode>>,
    /// Returned for any file id not in `by_file`.
    pub any_file: Vec<Episode>,
}

#[async_trait]
impl EpisodeLookup for MockEpisodes {
    async fn episodes_by_season(&self, _: SeriesId, _: i32) -> PortResult<Vec<Episode>> {
        Ok(self.by_season.clone())
    }
    async fn episodes_by_file_id(&self, id: EpisodeFileId) -> PortResult<Vec<Episode>> {
        Ok(self
            .by_file
            .get(&id)
            .cloned()
            .unwrap_or_else(|| self.any_file.clone()))
    }
}

#[derive(Default)]
pub struct MockHistory {
    pub all: Vec<HistoryItem>,
    pub most_recent: HashMap<EpisodeId, HistoryItem>,
}

#[async_trait]
impl HistoryLookup for MockHistory {
    async fn find_by_episode_id(&self, _: EpisodeId) -> PortResult<Vec<HistoryItem>> {
        Ok(self.all.clone())
    }
    async fn most_recent_for_episode(&self, id: EpisodeId) -> PortResult<Option<HistoryItem>> {
        Ok(self.most_recent.get(&id).cloned())
    }
}

pub struct MockBlocklist(pub bool);

#[async_trait]
impl BlocklistLookup for MockBlocklist {
    async fn is_blocklisted(&self, _: SeriesId, _: &ReleaseInfo) -> PortResult<bool> {
        Ok(self.0)
    }
}

#[derive(Default)]
pub struct MockIndexers {
    pub indexers: HashMap<IndexerId, IndexerInfo>,
    pub blocked: HashMap<IndexerId, IndexerStatus>,
}

#[async_trait]
impl IndexerLookup for MockIndexers {
    async fn indexer(&self, id: IndexerId) -> PortResult<Option<IndexerInfo>> {
        Ok(self.indexers.get(&id).cloned())
    }
    async fn blocked_status(&self, id: IndexerId) -> PortResult<Option<IndexerStatus>> {
        Ok(self.blocked.get(&id).cloned())
    }
}

pub struct MockQueue(pub Vec<QueueItem>);

#[async_trait]
impl QueueLookup for MockQueue {
    async fn queue(&self) -> PortResult<Vec<QueueItem>> {
        Ok(self.0.clone())
    }
}

#[derive(Default)]
pub struct MockPending {
    pub queue: Vec<RemoteEpisode>,
    pub oldest: Option<RemoteEpisode>,
    pub queue_calls: AtomicUsize,
}

impl MockPending {
    pub fn queue_calls(&self) -> usize {
        self.queue_calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl PendingReleaseLookup for MockPending {
    async fn pending_queue(&self) -> PortResult<Vec<RemoteEpisode>> {
        self.queue_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.queue.clone())
    }
    async fn oldest_pending_release(
        &self,
        _: SeriesId,
        _: &[EpisodeId],
    ) -> PortResult<Option<RemoteEpisode>> {
        Ok(self.oldest.clone())
    }
}

#[derive(Default)]
pub struct MockDisk {
    /// `None` = directory not found.
    pub available_space: Option<i64>,
    pub existing_files: HashSet<String>,
}

#[async_trait]
impl DiskLookup for MockDisk {
    async fn available_space(&self, _: &str) -> PortResult<Option<i64>> {
        Ok(self.available_space)
    }
    async fn file_exists(&self, path: &str) -> PortResult<bool> {
        Ok(self.existing_files.contains(path))
    }
}

#[derive(Default)]
pub struct MockCustomFormats {
    pub remote: Mutex<Vec<CustomFormat>>,
    pub file: Mutex<Vec<CustomFormat>>,
    pub history: Mutex<Vec<CustomFormat>>,
}

impl CustomFormatCalculator for MockCustomFormats {
    fn for_remote_episode(&self, _: &RemoteEpisode, _: i64) -> Vec<CustomFormat> {
        self.remote.lock().map(|v| v.clone()).unwrap_or_default()
    }
    fn for_episode_file(&self, _: &EpisodeFile, _: &Series) -> Vec<CustomFormat> {
        self.file.lock().map(|v| v.clone()).unwrap_or_default()
    }
    fn for_history(&self, _: &HistoryItem, _: &Series) -> Vec<CustomFormat> {
        self.history.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

pub fn arc<T>(value: T) -> Arc<T> {
    Arc::new(value)
}
