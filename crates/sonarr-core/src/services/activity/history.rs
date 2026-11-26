//! Episode history (upstream `History/HistoryService.cs`): queries and the
//! event handlers that record grabbed, imported, failed, deleted, renamed
//! and ignored events with upstream's `Data` keys.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sonarr_db::encoding::Json;
use sonarr_db::repositories::media::{
    HistoryFilter, HistoryRepository, HistoryRow, HistoryWithRelations, Page, PagingSpec,
    StringDictionary,
};

use super::error::{ActivityError, ActivityResult};
use super::mapping::{
    data_from_pairs, data_get, episode_from_row, language_ids, languages_from_ids, quality_from_db,
    quality_to_db, series_from_row,
};
use crate::app::AppContext;
use crate::decision::ports::{EpisodeHistoryEventType, HistoryItem, HistoryLookup, PortResult};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{DownloadProtocol, Episode, Language, QualityModel, RemoteEpisode, Series};

/// An `EpisodeHistory` entry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EpisodeHistory {
    pub id: i32,
    pub episode_id: EpisodeId,
    pub series_id: SeriesId,
    pub source_title: String,
    pub date: DateTime<Utc>,
    pub quality: QualityModel,
    /// Event data; keys camelCase as stored (look up with [`data_get`]).
    pub data: StringDictionary,
    pub event_type: EpisodeHistoryEventType,
    pub download_id: Option<String>,
    pub languages: Vec<Language>,
}

impl EpisodeHistory {
    /// A value of `Data`, key matched case-insensitively.
    pub fn data_value(&self, key: &str) -> Option<&str> {
        data_get(&self.data, key)
    }
}

/// A history entry with its series and episode (joined queries).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryWithSeries {
    pub history: EpisodeHistory,
    pub series: Series,
    pub episode: Episode,
}

/// Stored row → model.
pub fn history_from_row(row: &HistoryRow) -> EpisodeHistory {
    EpisodeHistory {
        id: row.id,
        episode_id: EpisodeId::new(row.episode_id),
        series_id: SeriesId::new(row.series_id),
        source_title: row.source_title.clone(),
        date: row.date,
        quality: quality_from_db(&row.quality.0),
        data: row.data.0.clone(),
        event_type: EpisodeHistoryEventType::from_i32(row.event_type).unwrap_or_default(),
        download_id: row.download_id.clone(),
        languages: languages_from_ids(&row.languages.0),
    }
}

fn history_to_row(h: &EpisodeHistory) -> HistoryRow {
    HistoryRow {
        id: h.id,
        episode_id: h.episode_id.get(),
        series_id: h.series_id.get(),
        source_title: h.source_title.clone(),
        date: h.date,
        quality: Json(quality_to_db(&h.quality)),
        data: Json(h.data.clone()),
        event_type: h.event_type.as_i32(),
        download_id: h.download_id.clone(),
        languages: Json(language_ids(&h.languages)),
    }
}

fn with_relations(r: &HistoryWithRelations) -> HistoryWithSeries {
    HistoryWithSeries {
        history: history_from_row(&r.history),
        series: series_from_row(&r.series),
        episode: episode_from_row(&r.episode),
    }
}

/// `EpisodeGrabbedEvent`.
#[derive(Debug, Clone)]
pub struct EpisodeGrabbed<'a> {
    pub remote_episode: &'a RemoteEpisode,
    /// Implementation name of the client (upstream `DownloadClient`).
    pub download_client: String,
    pub download_client_name: String,
    pub download_client_id: i32,
    pub download_id: Option<String>,
}

/// The parts of `EpisodeImportedEvent` the history records.
#[derive(Debug, Clone, Default)]
pub struct EpisodeImported {
    pub series_id: SeriesId,
    pub episode_ids: Vec<EpisodeId>,
    pub quality: QualityModel,
    pub languages: Vec<Language>,
    /// Scene name, or the file name without extension.
    pub source_title: String,
    pub download_id: Option<String>,
    pub episode_file_id: i32,
    pub dropped_path: String,
    pub imported_path: String,
    pub download_client: Option<String>,
    pub download_client_name: Option<String>,
    pub release_group: Option<String>,
    pub custom_format_score: i32,
    pub size: i64,
    pub indexer_flags: i32,
    pub release_type: String,
}

/// `DownloadFailedEvent`.
#[derive(Debug, Clone, Default)]
pub struct DownloadFailed {
    pub series_id: SeriesId,
    pub episode_ids: Vec<EpisodeId>,
    pub quality: QualityModel,
    pub source_title: String,
    pub download_client: Option<String>,
    pub download_id: Option<String>,
    pub message: String,
    pub source: Option<String>,
    pub data: StringDictionary,
    pub languages: Vec<Language>,
    pub skip_redownload: bool,
    /// Set when the failure came from a tracked download.
    pub tracked: Option<FailedTrackedInfo>,
}

/// What the failure handlers read from the tracked download.
#[derive(Debug, Clone, Default)]
pub struct FailedTrackedInfo {
    pub download_client_id: i32,
    pub download_client_type: String,
    pub download_client_name: String,
    pub protocol: DownloadProtocol,
    pub download_id: String,
    pub total_size: i64,
    pub release_group: Option<String>,
    pub indexer: Option<String>,
    pub release_type: Option<String>,
}

/// `DownloadIgnoredEvent`.
#[derive(Debug, Clone, Default)]
pub struct DownloadIgnored {
    pub series_id: SeriesId,
    pub episode_ids: Vec<EpisodeId>,
    pub languages: Vec<Language>,
    pub quality: QualityModel,
    pub source_title: String,
    pub download_client_id: i32,
    pub download_client_type: String,
    pub download_client_name: String,
    pub protocol: DownloadProtocol,
    pub download_id: String,
    pub message: String,
    pub release_group: Option<String>,
    pub size: Option<i64>,
    pub indexer: Option<String>,
    pub release_type: Option<String>,
}

/// An episode file event (`EpisodeFileDeletedEvent` / `EpisodeFileRenamedEvent`).
#[derive(Debug, Clone, Default)]
pub struct EpisodeFileEvent {
    pub series_id: SeriesId,
    pub episode_ids: Vec<EpisodeId>,
    pub quality: QualityModel,
    pub languages: Vec<Language>,
    /// Deleted: the file path; renamed: the original path.
    pub source_title: String,
    pub release_group: Option<String>,
    pub size: i64,
    pub indexer_flags: i32,
    pub release_type: String,
}

/// `DeleteMediaFileReason` names whose deletion records no history.
const SILENT_DELETE_REASONS: [&str; 2] = ["NoLinkedEpisodes", "ManualOverride"];

/// Upstream `IndexerFlags.ToString()`: flag names joined by `", "`, `0`
/// when empty.
pub fn indexer_flags_string(flags: crate::models::IndexerFlags) -> String {
    let names = flags.names();
    if names.is_empty() {
        flags.bits().to_string()
    } else {
        names.join(", ")
    }
}

/// .NET `double.ToString()` for an age value (shortest round-trip form).
fn number_string(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// History queries and recording (`IHistoryService`).
#[derive(Debug, Clone)]
pub struct HistoryService {
    repo: HistoryRepository,
}

impl HistoryService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: HistoryRepository::new(ctx.main_db().pool()),
        }
    }

    /// `Paged` with the controller's filters.
    pub async fn paged(
        &self,
        spec: &PagingSpec,
        filter: &HistoryFilter,
    ) -> ActivityResult<Page<HistoryWithSeries>> {
        let page = self.repo.get_paged_filtered(spec, filter).await?;
        Ok(Page {
            page: page.page,
            page_size: page.page_size,
            sort_key: page.sort_key,
            sort_direction: page.sort_direction,
            total_records: page.total_records,
            records: page.records.iter().map(with_relations).collect(),
        })
    }

    /// `Get`.
    pub async fn get(&self, id: i32) -> ActivityResult<EpisodeHistory> {
        self.repo
            .find(id)
            .await?
            .map(|r| history_from_row(&r))
            .ok_or_else(|| {
                ActivityError::NotFound(format!("EpisodeHistory with ID {id} does not exist"))
            })
    }

    /// `MostRecentForEpisode`.
    pub async fn most_recent_for_episode(
        &self,
        episode_id: EpisodeId,
    ) -> ActivityResult<Option<EpisodeHistory>> {
        Ok(self
            .repo
            .most_recent_for_episode(episode_id.get())
            .await?
            .as_ref()
            .map(history_from_row))
    }

    /// `FindByEpisodeId`, newest first.
    pub async fn find_by_episode_id(
        &self,
        episode_id: EpisodeId,
    ) -> ActivityResult<Vec<EpisodeHistory>> {
        Ok(self
            .repo
            .find_by_episode_id(episode_id.get())
            .await?
            .iter()
            .map(history_from_row)
            .collect())
    }

    /// `MostRecentForDownloadId`.
    pub async fn most_recent_for_download_id(
        &self,
        download_id: &str,
    ) -> ActivityResult<Option<EpisodeHistory>> {
        Ok(self
            .repo
            .most_recent_for_download_id(download_id)
            .await?
            .as_ref()
            .map(history_from_row))
    }

    /// `FindByDownloadId`.
    pub async fn find_by_download_id(
        &self,
        download_id: &str,
    ) -> ActivityResult<Vec<EpisodeHistory>> {
        Ok(self
            .repo
            .find_by_download_id(download_id)
            .await?
            .iter()
            .map(history_from_row)
            .collect())
    }

    /// `Find(downloadId, eventType)`.
    pub async fn find(
        &self,
        download_id: &str,
        event_type: EpisodeHistoryEventType,
    ) -> ActivityResult<Vec<EpisodeHistory>> {
        let mut all = self.find_by_download_id(download_id).await?;
        all.retain(|h| h.event_type == event_type);
        Ok(all)
    }

    /// `GetBySeries`, newest first.
    pub async fn get_by_series(
        &self,
        series_id: SeriesId,
        event_type: Option<EpisodeHistoryEventType>,
    ) -> ActivityResult<Vec<HistoryWithSeries>> {
        let rows = self
            .repo
            .get_by_series(series_id.get(), event_type.map(|e| e.as_i32()))
            .await?;
        Ok(rows.iter().map(with_relations).collect())
    }

    /// `GetBySeason`, newest first.
    pub async fn get_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
        event_type: Option<EpisodeHistoryEventType>,
    ) -> ActivityResult<Vec<HistoryWithSeries>> {
        let rows = self
            .repo
            .get_by_season(
                series_id.get(),
                season_number,
                event_type.map(|e| e.as_i32()),
            )
            .await?;
        Ok(rows.iter().map(with_relations).collect())
    }

    /// `GetByEpisode`, newest first.
    pub async fn get_by_episode(
        &self,
        episode_id: EpisodeId,
        event_type: Option<EpisodeHistoryEventType>,
    ) -> ActivityResult<Vec<HistoryWithSeries>> {
        let rows = self
            .repo
            .get_by_episode(episode_id.get(), event_type.map(|e| e.as_i32()))
            .await?;
        Ok(rows.iter().map(with_relations).collect())
    }

    /// `Since`, oldest first.
    pub async fn since(
        &self,
        date: DateTime<Utc>,
        event_type: Option<EpisodeHistoryEventType>,
    ) -> ActivityResult<Vec<HistoryWithSeries>> {
        let rows = self
            .repo
            .since(date, event_type.map(|e| e.as_i32()))
            .await?;
        Ok(rows.iter().map(with_relations).collect())
    }

    /// `DeleteForSeries` (`SeriesDeletedEvent`).
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> ActivityResult<()> {
        self.repo.delete_for_series(series_ids).await?;
        Ok(())
    }

    /// Inserts one entry and returns its id.
    pub async fn insert(&self, history: &EpisodeHistory) -> ActivityResult<i32> {
        let mut row = history_to_row(history);
        row.id = 0;
        Ok(self.repo.insert(&row).await?)
    }

    async fn insert_many(&self, items: &[EpisodeHistory]) -> ActivityResult<()> {
        let rows: Vec<HistoryRow> = items
            .iter()
            .map(|h| {
                let mut row = history_to_row(h);
                row.id = 0;
                row
            })
            .collect();
        self.repo.insert_many(&rows).await?;
        Ok(())
    }

    /// `Handle(EpisodeGrabbedEvent)`: one `Grabbed` entry per episode.
    pub async fn record_grabbed(&self, event: &EpisodeGrabbed<'_>) -> ActivityResult<()> {
        let remote = event.remote_episode;
        let release = &remote.release;
        let parsed = &remote.parsed_episode_info;
        let now = Utc::now();
        let mut pairs: Vec<(&str, Option<String>)> = vec![
            ("Indexer", Some(release.indexer.clone())),
            ("NzbInfoUrl", release.info_url.clone()),
            ("ReleaseGroup", parsed.release_group.clone()),
            ("Age", Some(release.age_days(now).to_string())),
            ("AgeHours", Some(number_string(release.age_hours(now)))),
            ("AgeMinutes", Some(number_string(release.age_minutes(now)))),
            (
                "PublishedDate",
                Some(format!(
                    "{}Z",
                    release.publish_date.format("%Y-%m-%dT%H:%M:%S")
                )),
            ),
            ("DownloadClient", Some(event.download_client.clone())),
            (
                "DownloadClientName",
                Some(event.download_client_name.clone()),
            ),
            ("Size", Some(release.size.to_string())),
            ("DownloadUrl", Some(release.download_url.clone())),
            ("Guid", Some(release.guid.clone())),
            ("TvdbId", Some(release.tvdb_id.to_string())),
            ("TvRageId", Some(release.tv_rage_id.to_string())),
            ("ImdbId", release.imdb_id.clone()),
            (
                "Protocol",
                Some(release.download_protocol.as_i32().to_string()),
            ),
            (
                "CustomFormatScore",
                Some(remote.custom_format_score.to_string()),
            ),
            (
                "SeriesMatchType",
                Some(format!("{:?}", remote.series_match_type)),
            ),
            (
                "ReleaseSource",
                Some(format!("{:?}", remote.release_source)),
            ),
            (
                "IndexerFlags",
                Some(indexer_flags_string(release.indexer_flags)),
            ),
            ("ReleaseType", Some(format!("{:?}", parsed.release_type()))),
        ];
        if let Some(hash) = parsed
            .release_hash
            .as_ref()
            .filter(|h| !h.trim().is_empty())
        {
            pairs.push(("ReleaseHash", Some(hash.clone())));
        }
        if release.download_protocol == DownloadProtocol::Torrent {
            pairs.push(("TorrentInfoHash", release.info_hash.clone()));
        }
        let data = data_from_pairs(pairs);
        let items: Vec<EpisodeHistory> = remote
            .episodes
            .iter()
            .map(|episode| EpisodeHistory {
                event_type: EpisodeHistoryEventType::Grabbed,
                date: now,
                quality: parsed.quality,
                source_title: release.title.clone(),
                series_id: episode.series_id,
                episode_id: episode.id,
                download_id: event.download_id.clone(),
                languages: remote.languages.clone(),
                data: data.clone(),
                id: 0,
            })
            .collect();
        self.insert_many(&items).await
    }

    /// `Handle(EpisodeImportedEvent)` for a new download.
    pub async fn record_imported(&self, event: &EpisodeImported) -> ActivityResult<()> {
        let data = data_from_pairs([
            ("FileId", Some(event.episode_file_id.to_string())),
            ("DroppedPath", Some(event.dropped_path.clone())),
            ("ImportedPath", Some(event.imported_path.clone())),
            ("DownloadClient", event.download_client.clone()),
            ("DownloadClientName", event.download_client_name.clone()),
            ("ReleaseGroup", event.release_group.clone()),
            (
                "CustomFormatScore",
                Some(event.custom_format_score.to_string()),
            ),
            ("Size", Some(event.size.to_string())),
            (
                "IndexerFlags",
                Some(indexer_flags_string(crate::models::IndexerFlags(
                    event.indexer_flags,
                ))),
            ),
            ("ReleaseType", Some(event.release_type.clone())),
        ]);
        let now = Utc::now();
        let items: Vec<EpisodeHistory> = event
            .episode_ids
            .iter()
            .map(|id| EpisodeHistory {
                event_type: EpisodeHistoryEventType::DownloadFolderImported,
                date: now,
                quality: event.quality,
                source_title: event.source_title.clone(),
                series_id: event.series_id,
                episode_id: *id,
                download_id: event.download_id.clone(),
                languages: event.languages.clone(),
                data: data.clone(),
                id: 0,
            })
            .collect();
        self.insert_many(&items).await
    }

    /// `Handle(DownloadFailedEvent)`.
    pub async fn record_failed(&self, event: &DownloadFailed) -> ActivityResult<()> {
        let tracked = event.tracked.as_ref();
        let data = data_from_pairs([
            ("DownloadClient", event.download_client.clone()),
            (
                "DownloadClientName",
                tracked.map(|t| t.download_client_name.clone()),
            ),
            ("Message", Some(event.message.clone())),
            ("Source", event.source.clone()),
            (
                "ReleaseGroup",
                tracked
                    .and_then(|t| t.release_group.clone())
                    .or_else(|| data_get(&event.data, "releaseGroup").map(str::to_string)),
            ),
            (
                "Size",
                tracked
                    .map(|t| t.total_size.to_string())
                    .or_else(|| data_get(&event.data, "size").map(str::to_string)),
            ),
            (
                "Indexer",
                tracked
                    .and_then(|t| t.indexer.clone())
                    .or_else(|| data_get(&event.data, "indexer").map(str::to_string)),
            ),
        ]);
        let now = Utc::now();
        let items: Vec<EpisodeHistory> = event
            .episode_ids
            .iter()
            .map(|id| EpisodeHistory {
                event_type: EpisodeHistoryEventType::DownloadFailed,
                date: now,
                quality: event.quality,
                source_title: event.source_title.clone(),
                series_id: event.series_id,
                episode_id: *id,
                download_id: event.download_id.clone(),
                languages: event.languages.clone(),
                data: data.clone(),
                id: 0,
            })
            .collect();
        self.insert_many(&items).await
    }

    /// `Handle(EpisodeFileDeletedEvent)`; `reason` is the
    /// `DeleteMediaFileReason` name. Cleanup and manual-override deletions
    /// record nothing.
    pub async fn record_file_deleted(
        &self,
        event: &EpisodeFileEvent,
        reason: &str,
    ) -> ActivityResult<()> {
        if SILENT_DELETE_REASONS.contains(&reason) {
            return Ok(());
        }
        let data = data_from_pairs([
            ("Reason", Some(reason.to_string())),
            ("ReleaseGroup", event.release_group.clone()),
            ("Size", Some(event.size.to_string())),
            (
                "IndexerFlags",
                Some(indexer_flags_string(crate::models::IndexerFlags(
                    event.indexer_flags,
                ))),
            ),
            ("ReleaseType", Some(event.release_type.clone())),
        ]);
        self.record_file_event(event, EpisodeHistoryEventType::EpisodeFileDeleted, data)
            .await
    }

    /// `Handle(EpisodeFileRenamedEvent)`.
    pub async fn record_file_renamed(
        &self,
        event: &EpisodeFileEvent,
        series_path: &str,
        relative_path: &str,
    ) -> ActivityResult<()> {
        let source = event.source_title.clone();
        let source_relative = source
            .strip_prefix(series_path)
            .map(|s| s.trim_start_matches(['/', '\\']).to_string())
            .unwrap_or_else(|| source.clone());
        let path = std::path::Path::new(series_path)
            .join(relative_path)
            .to_string_lossy()
            .into_owned();
        let data = data_from_pairs([
            ("SourcePath", Some(source)),
            ("SourceRelativePath", Some(source_relative)),
            ("Path", Some(path)),
            ("RelativePath", Some(relative_path.to_string())),
            ("ReleaseGroup", event.release_group.clone()),
            ("Size", Some(event.size.to_string())),
            (
                "IndexerFlags",
                Some(indexer_flags_string(crate::models::IndexerFlags(
                    event.indexer_flags,
                ))),
            ),
            ("ReleaseType", Some(event.release_type.clone())),
        ]);
        self.record_file_event(event, EpisodeHistoryEventType::EpisodeFileRenamed, data)
            .await
    }

    async fn record_file_event(
        &self,
        event: &EpisodeFileEvent,
        event_type: EpisodeHistoryEventType,
        data: StringDictionary,
    ) -> ActivityResult<()> {
        let now = Utc::now();
        let items: Vec<EpisodeHistory> = event
            .episode_ids
            .iter()
            .map(|id| EpisodeHistory {
                event_type,
                date: now,
                quality: event.quality,
                source_title: event.source_title.clone(),
                series_id: event.series_id,
                episode_id: *id,
                download_id: None,
                languages: event.languages.clone(),
                data: data.clone(),
                id: 0,
            })
            .collect();
        self.insert_many(&items).await
    }

    /// `Handle(DownloadIgnoredEvent)`.
    pub async fn record_ignored(&self, event: &DownloadIgnored) -> ActivityResult<()> {
        let data = data_from_pairs([
            ("DownloadClient", Some(event.download_client_type.clone())),
            (
                "DownloadClientName",
                Some(event.download_client_name.clone()),
            ),
            ("Message", Some(event.message.clone())),
            ("ReleaseGroup", event.release_group.clone()),
            ("Size", event.size.map(|s| s.to_string())),
            ("Indexer", event.indexer.clone()),
            ("ReleaseType", event.release_type.clone()),
        ]);
        let now = Utc::now();
        let items: Vec<EpisodeHistory> = event
            .episode_ids
            .iter()
            .map(|id| EpisodeHistory {
                event_type: EpisodeHistoryEventType::DownloadIgnored,
                date: now,
                quality: event.quality,
                source_title: event.source_title.clone(),
                series_id: event.series_id,
                episode_id: *id,
                download_id: Some(event.download_id.clone()),
                languages: event.languages.clone(),
                data: data.clone(),
                id: 0,
            })
            .collect();
        self.insert_many(&items).await
    }
}

fn history_item(h: EpisodeHistory) -> HistoryItem {
    HistoryItem {
        episode_id: h.episode_id,
        series_id: h.series_id,
        source_title: h.source_title,
        quality: h.quality,
        languages: h.languages,
        date: h.date,
        event_type: h.event_type,
        download_id: h.download_id,
        data: h
            .data
            .into_iter()
            .filter_map(|(k, v)| v.map(|v| (k, v)))
            .collect(),
    }
}

#[async_trait]
impl HistoryLookup for HistoryService {
    async fn find_by_episode_id(&self, episode_id: EpisodeId) -> PortResult<Vec<HistoryItem>> {
        Ok(HistoryService::find_by_episode_id(self, episode_id)
            .await
            .map_err(Box::new)?
            .into_iter()
            .map(history_item)
            .collect())
    }

    async fn most_recent_for_episode(
        &self,
        episode_id: EpisodeId,
    ) -> PortResult<Option<HistoryItem>> {
        Ok(HistoryService::most_recent_for_episode(self, episode_id)
            .await
            .map_err(Box::new)?
            .map(history_item))
    }
}
