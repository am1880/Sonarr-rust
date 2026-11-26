//! `EpisodeFiles` (upstream `MediaFiles/MediaFileRepository.cs`).

use chrono::{DateTime, Utc};

use super::common::{id_array, media_row, QualityModel, Repository};
use crate::encoding::Json;
use crate::error::DbResult;

media_row! {
    /// An `EpisodeFiles` row (upstream `MediaFiles/EpisodeFile.cs`).
    ///
    /// `Quality` is a typed [`QualityModel`]; `MediaInfo` is
    /// `serde_json::Value` (`MediaInfoModel`, owned by `sonarr-core`).
    pub struct EpisodeFileRow in "EpisodeFiles" as "EpisodeFile" {
        "SeriesId" => series_id: i32,
        "Quality" => quality: Json<QualityModel>,
        "Size" => size: i64,
        "DateAdded" => date_added: DateTime<Utc>,
        "SeasonNumber" => season_number: i32,
        "SceneName" => scene_name: Option<String>,
        "ReleaseGroup" => release_group: Option<String>,
        "MediaInfo" => media_info: Option<serde_json::Value>,
        /// Path relative to the series folder.
        "RelativePath" => relative_path: Option<String>,
        "OriginalFilePath" => original_file_path: Option<String>,
        /// Language ids.
        "Languages" => languages: Json<Vec<i32>>,
        /// `IndexerFlags` bit set.
        "IndexerFlags" => indexer_flags: i32,
        /// `ReleaseType`: Unknown=0, SingleEpisode=1, MultiEpisode=2, SeasonPack=3, MultiSeasonPack=4.
        "ReleaseType" => release_type: i32,
        "ReleaseHash" => release_hash: Option<String>,
    }
}

/// `EpisodeFiles` repository.
pub type EpisodeFileRepository = Repository<EpisodeFileRow>;

impl EpisodeFileRepository {
    /// `GetFilesBySeries`.
    pub async fn get_files_by_series(&self, series_id: i32) -> DbResult<Vec<EpisodeFileRow>> {
        self.query_where("\"EpisodeFiles\".\"SeriesId\" = ?", |q| q.bind(series_id))
            .await
    }

    /// `GetFilesBySeriesIds`.
    pub async fn get_files_by_series_ids(
        &self,
        series_ids: &[i32],
    ) -> DbResult<Vec<EpisodeFileRow>> {
        if series_ids.is_empty() {
            return Ok(Vec::new());
        }
        let array = id_array(series_ids);
        self.query_where(
            "\"EpisodeFiles\".\"SeriesId\" IN (SELECT value FROM json_each(?))",
            |q| q.bind(array),
        )
        .await
    }

    /// `GetFilesBySeason`.
    pub async fn get_files_by_season(
        &self,
        series_id: i32,
        season_number: i32,
    ) -> DbResult<Vec<EpisodeFileRow>> {
        self.query_where(
            "\"EpisodeFiles\".\"SeriesId\" = ? AND \"EpisodeFiles\".\"SeasonNumber\" = ?",
            |q| q.bind(series_id).bind(season_number),
        )
        .await
    }

    /// `GetFilesWithoutMediaInfo`.
    pub async fn get_files_without_media_info(&self) -> DbResult<Vec<EpisodeFileRow>> {
        self.query_where("\"EpisodeFiles\".\"MediaInfo\" IS NULL", |q| q)
            .await
    }

    /// `GetFilesWithRelativePath`.
    pub async fn get_files_with_relative_path(
        &self,
        series_id: i32,
        relative_path: &str,
    ) -> DbResult<Vec<EpisodeFileRow>> {
        let path = relative_path.to_owned();
        self.query_where(
            "\"EpisodeFiles\".\"SeriesId\" = ? AND \"EpisodeFiles\".\"RelativePath\" = ?",
            |q| q.bind(series_id).bind(path),
        )
        .await
    }

    /// `DeleteForSeries`.
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }
}
