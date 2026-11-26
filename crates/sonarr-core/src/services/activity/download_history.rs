//! Download history (upstream `Download/History/DownloadHistoryService.cs`).

use chrono::{DateTime, Utc};
use sonarr_db::encoding::Json;
use sonarr_db::repositories::media::{
    DownloadHistoryRepository, DownloadHistoryRow, StringDictionary,
};

use super::error::ActivityResult;
use super::history::{DownloadFailed, DownloadIgnored, EpisodeGrabbed};
use super::mapping::data_from_pairs;
use crate::app::AppContext;
use crate::ids::SeriesId;
use crate::models::DownloadProtocol;

int_enum! {
    /// `DownloadHistoryEventType`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum DownloadHistoryEventType {
        #[default]
        DownloadGrabbed = 1,
        DownloadImported = 2,
        DownloadFailed = 3,
        DownloadIgnored = 4,
        FileImported = 5,
    }
}

/// A `DownloadHistory` entry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DownloadHistory {
    pub id: i32,
    pub event_type: DownloadHistoryEventType,
    pub series_id: SeriesId,
    pub download_id: String,
    pub source_title: String,
    pub date: DateTime<Utc>,
    pub protocol: DownloadProtocol,
    pub indexer_id: i32,
    pub download_client_id: i32,
    /// The grabbed `ReleaseInfo` document, when recorded.
    pub release: Option<serde_json::Value>,
    pub data: StringDictionary,
}

fn from_row(r: &DownloadHistoryRow) -> DownloadHistory {
    DownloadHistory {
        id: r.id,
        event_type: DownloadHistoryEventType::from_i32(r.event_type).unwrap_or_default(),
        series_id: SeriesId::new(r.series_id),
        download_id: r.download_id.clone(),
        source_title: r.source_title.clone(),
        date: r.date,
        protocol: DownloadProtocol::from_i32(r.protocol).unwrap_or_default(),
        indexer_id: r.indexer_id,
        download_client_id: r.download_client_id,
        release: r.release.clone(),
        data: r.data.0.clone(),
    }
}

fn to_row(h: &DownloadHistory) -> DownloadHistoryRow {
    DownloadHistoryRow {
        id: 0,
        event_type: h.event_type.as_i32(),
        series_id: h.series_id.get(),
        download_id: h.download_id.clone(),
        source_title: h.source_title.clone(),
        date: h.date,
        protocol: h.protocol.as_i32(),
        indexer_id: h.indexer_id,
        download_client_id: h.download_client_id,
        release: h.release.clone(),
        data: Json(h.data.clone()),
    }
}

/// `IDownloadHistoryService`.
#[derive(Debug, Clone)]
pub struct DownloadHistoryService {
    repo: DownloadHistoryRepository,
}

impl DownloadHistoryService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: DownloadHistoryRepository::new(ctx.main_db().pool()),
        }
    }

    /// Entries for a download id, newest first.
    pub async fn find_by_download_id(
        &self,
        download_id: &str,
    ) -> ActivityResult<Vec<DownloadHistory>> {
        Ok(self
            .repo
            .find_by_download_id(download_id)
            .await?
            .iter()
            .map(from_row)
            .collect())
    }

    /// `DownloadAlreadyImported`.
    pub async fn download_already_imported(&self, download_id: &str) -> ActivityResult<bool> {
        for e in self.find_by_download_id(download_id).await? {
            match e.event_type {
                DownloadHistoryEventType::DownloadGrabbed => return Ok(false),
                DownloadHistoryEventType::DownloadImported => return Ok(true),
                _ => {}
            }
        }
        Ok(false)
    }

    /// `GetLatestDownloadHistoryItem`: the newest grabbed, imported, failed
    /// or ignored entry (file-imported entries are skipped).
    pub async fn latest_download_history_item(
        &self,
        download_id: &str,
    ) -> ActivityResult<Option<DownloadHistory>> {
        Ok(self
            .find_by_download_id(download_id)
            .await?
            .into_iter()
            .find(|e| e.event_type != DownloadHistoryEventType::FileImported))
    }

    /// `GetLatestGrab`.
    pub async fn latest_grab(&self, download_id: &str) -> ActivityResult<Option<DownloadHistory>> {
        Ok(self
            .find_by_download_id(download_id)
            .await?
            .into_iter()
            .find(|e| e.event_type == DownloadHistoryEventType::DownloadGrabbed))
    }

    /// Inserts an entry and returns its id.
    pub async fn insert(&self, entry: &DownloadHistory) -> ActivityResult<i32> {
        Ok(self.repo.insert(&to_row(entry)).await?)
    }

    /// `Handle(EpisodeGrabbedEvent)`: only for clients that return ids.
    pub async fn record_grabbed(&self, event: &EpisodeGrabbed<'_>) -> ActivityResult<()> {
        let Some(download_id) = event.download_id.as_ref().filter(|d| !d.trim().is_empty()) else {
            return Ok(());
        };
        let Some(series) = event.remote_episode.series.as_ref() else {
            return Ok(());
        };
        let release = &event.remote_episode.release;
        let entry = DownloadHistory {
            event_type: DownloadHistoryEventType::DownloadGrabbed,
            series_id: series.id,
            download_id: download_id.clone(),
            source_title: release.title.clone(),
            date: Utc::now(),
            protocol: release.download_protocol,
            indexer_id: release.indexer_id.get(),
            download_client_id: event.download_client_id,
            release: serde_json::to_value(release).ok(),
            data: data_from_pairs([
                ("Indexer", Some(release.indexer.clone())),
                ("DownloadClient", Some(event.download_client.clone())),
                (
                    "DownloadClientName",
                    Some(event.download_client_name.clone()),
                ),
                (
                    "CustomFormatScore",
                    Some(event.remote_episode.custom_format_score.to_string()),
                ),
            ]),
            id: 0,
        };
        self.insert(&entry).await?;
        Ok(())
    }

    /// `Handle(DownloadFailedEvent)`: only for tracked downloads.
    pub async fn record_failed(&self, event: &DownloadFailed) -> ActivityResult<()> {
        let Some(tracked) = event.tracked.as_ref() else {
            return Ok(());
        };
        let entry = DownloadHistory {
            event_type: DownloadHistoryEventType::DownloadFailed,
            series_id: event.series_id,
            download_id: event.download_id.clone().unwrap_or_default(),
            source_title: event.source_title.clone(),
            date: Utc::now(),
            protocol: tracked.protocol,
            download_client_id: tracked.download_client_id,
            data: data_from_pairs([
                ("DownloadClient", Some(tracked.download_client_type.clone())),
                (
                    "DownloadClientName",
                    Some(tracked.download_client_name.clone()),
                ),
            ]),
            ..Default::default()
        };
        self.insert(&entry).await?;
        Ok(())
    }

    /// `Handle(DownloadIgnoredEvent)`.
    pub async fn record_ignored(&self, event: &DownloadIgnored) -> ActivityResult<()> {
        let entry = DownloadHistory {
            event_type: DownloadHistoryEventType::DownloadIgnored,
            series_id: event.series_id,
            download_id: event.download_id.clone(),
            source_title: event.source_title.clone(),
            date: Utc::now(),
            protocol: event.protocol,
            download_client_id: event.download_client_id,
            data: data_from_pairs([
                ("DownloadClient", Some(event.download_client_type.clone())),
                (
                    "DownloadClientName",
                    Some(event.download_client_name.clone()),
                ),
            ]),
            ..Default::default()
        };
        self.insert(&entry).await?;
        Ok(())
    }

    /// `DeleteBySeriesIds`.
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> ActivityResult<()> {
        self.repo.delete_by_series_ids(series_ids).await?;
        Ok(())
    }
}
