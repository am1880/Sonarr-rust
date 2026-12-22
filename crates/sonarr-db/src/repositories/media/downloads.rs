//! `DownloadHistory` and `PendingReleases` (upstream
//! `Download/History/DownloadHistoryRepository.cs`,
//! `Download/Pending/PendingReleaseRepository.cs`).

use chrono::{DateTime, Utc};

use super::common::{media_row, select_list, Repository};
use super::history::StringDictionary;
use crate::encoding::Json;
use crate::error::DbResult;

media_row! {
    /// A `DownloadHistory` row (upstream `Download/History/DownloadHistory.cs`).
    ///
    /// `Release` is `serde_json::Value` (`ReleaseInfo`, owned by `sonarr-core`).
    pub struct DownloadHistoryRow in "DownloadHistory" as "DownloadHistory" {
        /// `DownloadHistoryEventType`: DownloadGrabbed=1, DownloadImported=2,
        /// DownloadFailed=3, DownloadIgnored=4, FileImported=5.
        "EventType" => event_type: i32,
        "SeriesId" => series_id: i32,
        "DownloadId" => download_id: String,
        "SourceTitle" => source_title: String,
        "Date" => date: DateTime<Utc>,
        /// `DownloadProtocol`: Unknown=0, Usenet=1, Torrent=2.
        "Protocol" => protocol: i32,
        "IndexerId" => indexer_id: i32,
        "DownloadClientId" => download_client_id: i32,
        "Release" => release: Option<serde_json::Value>,
        "Data" => data: Json<StringDictionary>,
    }
}

media_row! {
    /// A `PendingReleases` row (upstream `Download/Pending/PendingRelease.cs`).
    ///
    /// `ParsedEpisodeInfo`, `Release` and `AdditionalInfo` are
    /// `serde_json::Value` (shapes owned by `sonarr-core`; `AdditionalInfo` is
    /// `{"seriesMatchType": "…", "releaseSource": "…"}`).
    pub struct PendingReleaseRow in "PendingReleases" as "PendingRelease" {
        "SeriesId" => series_id: i32,
        "Title" => title: String,
        "Added" => added: DateTime<Utc>,
        "ParsedEpisodeInfo" => parsed_episode_info: serde_json::Value,
        "Release" => release: serde_json::Value,
        /// `PendingReleaseReason`: Delay=0, DownloadClientUnavailable=1, Fallback=2.
        "Reason" => reason: i32,
        "AdditionalInfo" => additional_info: Option<serde_json::Value>,
    }
}

/// `DownloadHistory` repository.
pub type DownloadHistoryRepository = Repository<DownloadHistoryRow>;

/// `PendingReleases` repository.
pub type PendingReleaseRepository = Repository<PendingReleaseRow>;

/// `PendingReleaseReason.Fallback`.
const REASON_FALLBACK: i32 = 2;

impl DownloadHistoryRepository {
    /// `FindByDownloadId`, newest first.
    pub async fn find_by_download_id(
        &self,
        download_id: &str,
    ) -> DbResult<Vec<DownloadHistoryRow>> {
        let id = download_id.to_owned();
        let mut rows = self
            .query_where("\"DownloadHistory\".\"DownloadId\" = ?", |q| q.bind(id))
            .await?;
        rows.sort_by_key(|r| std::cmp::Reverse(r.date));
        Ok(rows)
    }

    /// `DeleteBySeriesIds`.
    pub async fn delete_by_series_ids(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }
}

impl PendingReleaseRepository {
    /// `DeleteBySeriesIds`.
    pub async fn delete_by_series_ids(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }

    /// `AllBySeriesId`.
    pub async fn all_by_series_id(&self, series_id: i32) -> DbResult<Vec<PendingReleaseRow>> {
        self.query_where("\"PendingReleases\".\"SeriesId\" = ?", |q| {
            q.bind(series_id)
        })
        .await
    }

    /// `WithoutFallback`: pending releases of existing series whose reason
    /// is not `Fallback`.
    pub async fn without_fallback(&self) -> DbResult<Vec<PendingReleaseRow>> {
        let sql = format!(
            "SELECT {} FROM \"PendingReleases\" INNER JOIN \"Series\" ON \
             \"PendingReleases\".\"SeriesId\" = \"Series\".\"Id\" WHERE \
             \"PendingReleases\".\"Reason\" <> ?",
            select_list::<PendingReleaseRow>(None)
        );
        self.fetch(sqlx::query(sqlx::AssertSqlSafe(sql)).bind(REASON_FALLBACK))
            .await
    }
}
