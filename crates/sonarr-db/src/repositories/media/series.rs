//! `Series` and `SeriesTranslations` (upstream `Tv/SeriesRepository.cs`,
//! `Tv/SeriesTranslationRepository.cs`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use sqlx::Row;

use super::common::{id_array, media_row, Repository};
use crate::encoding::{Json, StringList};
use crate::error::DbResult;

media_row! {
    /// A `Series` row (upstream `Tv/Series.cs`).
    ///
    /// JSON columns: `Images`, `Seasons`, `Actors`, `Ratings`, `AddOptions`
    /// and `SeasonTypes` are `serde_json::Value` (their shapes belong to
    /// `sonarr-core`); `Tags`, `MalIds`, `AniListIds` are id sets and
    /// `Genres` a string list. The legacy `LastDiskSync` / `NextAiring`
    /// columns have no model property and are never read or written.
    pub struct SeriesRow in "Series" as "Series" {
        "TvdbId" => tvdb_id: i32,
        "TvRageId" => tv_rage_id: i32,
        "ImdbId" => imdb_id: Option<String>,
        "Title" => title: String,
        "TitleSlug" => title_slug: Option<String>,
        "CleanTitle" => clean_title: String,
        /// `SeriesStatusType`: Deleted=-1, Continuing=0, Ended=1, Upcoming=2.
        "Status" => status: i32,
        "Overview" => overview: Option<String>,
        "AirTime" => air_time: Option<String>,
        /// `List<MediaCover>`: `[{"coverType": "poster", "url", "remoteUrl"}]`.
        "Images" => images: serde_json::Value,
        "Path" => path: String,
        "Monitored" => monitored: bool,
        "SeasonFolder" => season_folder: bool,
        "LastInfoSync" => last_info_sync: Option<DateTime<Utc>>,
        "Runtime" => runtime: i32,
        /// `SeriesTypes`: Standard=0, Daily=1, Anime=2.
        "SeriesType" => series_type: i32,
        "Network" => network: Option<String>,
        "UseSceneNumbering" => use_scene_numbering: bool,
        "FirstAired" => first_aired: Option<DateTime<Utc>>,
        "Year" => year: i32,
        /// `List<Season>`: `[{"seasonNumber", "monitored", "title"?, "images"}]`.
        "Seasons" => seasons: Option<serde_json::Value>,
        /// `List<Actor>`.
        "Actors" => actors: Option<serde_json::Value>,
        /// `Ratings`: `{"votes": 0, "value": 0.0}`.
        "Ratings" => ratings: Option<serde_json::Value>,
        "Genres" => genres: StringList,
        "Certification" => certification: Option<String>,
        "SortTitle" => sort_title: Option<String>,
        "QualityProfileId" => quality_profile_id: i32,
        "Tags" => tags: Json<BTreeSet<i32>>,
        "Added" => added: DateTime<Utc>,
        /// `AddSeriesOptions`, NULL once the series has been added.
        "AddOptions" => add_options: Option<serde_json::Value>,
        "TvMazeId" => tv_maze_id: i32,
        /// Language id.
        "OriginalLanguage" => original_language: i32,
        "LastAired" => last_aired: Option<DateTime<Utc>>,
        /// `NewItemMonitorTypes`: All=0, None=1.
        "MonitorNewItems" => monitor_new_items: i32,
        "TmdbId" => tmdb_id: i32,
        /// Language id (NULL reads as 0 = Unknown).
        "Language" => language: i32,
        "OriginalTitle" => original_title: Option<String>,
        "CleanOriginalTitle" => clean_original_title: Option<String>,
        "SeasonType" => season_type: Option<String>,
        /// `List<SeasonType>`: `[{"name", "type", "seasonNumbers", "episodeCount"}]`.
        "SeasonTypes" => season_types: Option<serde_json::Value>,
        "MalIds" => mal_ids: Json<BTreeSet<i32>>,
        "AniListIds" => ani_list_ids: Json<BTreeSet<i32>>,
        "OriginalCountry" => original_country: Option<String>,
        "PendingPath" => pending_path: Option<String>,
    }
}

media_row! {
    /// A `SeriesTranslations` row (upstream `Tv/SeriesTranslation.cs`).
    pub struct SeriesTranslationRow in "SeriesTranslations" as "SeriesTranslation" {
        "SeriesId" => series_id: i32,
        "Title" => title: Option<String>,
        "CleanTitle" => clean_title: Option<String>,
        "Overview" => overview: Option<String>,
        /// Language id.
        "Language" => language: i32,
    }
}

/// `Series` repository.
pub type SeriesRepository = Repository<SeriesRow>;

/// `SeriesTranslations` repository.
pub type SeriesTranslationRepository = Repository<SeriesTranslationRow>;

fn prefer_clean_title_matches(series: Vec<SeriesRow>, clean_title: &str) -> Vec<SeriesRow> {
    if series.len() <= 1 {
        return series;
    }
    let exact: Vec<SeriesRow> = series
        .iter()
        .filter(|s| s.clean_title == clean_title)
        .cloned()
        .collect();
    if exact.is_empty() {
        series
    } else {
        exact
    }
}

impl SeriesRepository {
    /// `SeriesPathExists`.
    pub async fn series_path_exists(&self, path: &str) -> DbResult<bool> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM \"Series\" WHERE \"Path\" = ?")
            .bind(path)
            .fetch_one(&self.pool)
            .await?;
        Ok(n > 0)
    }

    /// `FindAllByTitle(cleanTitle)`: clean or clean original title match,
    /// preferring clean title matches when several series match.
    pub async fn find_all_by_title(&self, clean_title: &str) -> DbResult<Vec<SeriesRow>> {
        let clean_title = clean_title.to_lowercase();
        let rows = self
            .query_where(
                "(\"Series\".\"CleanOriginalTitle\" = ? OR \"Series\".\"CleanTitle\" = ?)",
                |q| q.bind(clean_title.clone()).bind(clean_title.clone()),
            )
            .await?;
        Ok(prefer_clean_title_matches(rows, &clean_title))
    }

    /// `FindAllByTitle(cleanTitle, year)`.
    pub async fn find_all_by_title_and_year(
        &self,
        clean_title: &str,
        year: i32,
    ) -> DbResult<Vec<SeriesRow>> {
        let clean_title = clean_title.to_lowercase();
        let rows = self
            .query_where(
                "(\"Series\".\"CleanOriginalTitle\" = ? OR \"Series\".\"CleanTitle\" = ?) \
                 AND \"Series\".\"Year\" = ?",
                |q| {
                    q.bind(clean_title.clone())
                        .bind(clean_title.clone())
                        .bind(year)
                },
            )
            .await?;
        Ok(prefer_clean_title_matches(rows, &clean_title))
    }

    /// `FindByTitleInexact`: series whose clean (original) title occurs
    /// inside `clean_title`.
    pub async fn find_by_title_inexact(&self, clean_title: &str) -> DbResult<Vec<SeriesRow>> {
        let t = clean_title.to_owned();
        self.query_where(
            "(instr(?, \"Series\".\"CleanOriginalTitle\") OR instr(?, \"Series\".\"CleanTitle\"))",
            |q| q.bind(t.clone()).bind(t),
        )
        .await
    }

    /// Series with exactly this `CleanTitle`.
    pub async fn find_by_clean_title(&self, clean_title: &str) -> DbResult<Vec<SeriesRow>> {
        let t = clean_title.to_owned();
        self.query_where("\"Series\".\"CleanTitle\" = ?", |q| q.bind(t))
            .await
    }

    /// `FindByTvdbId` (TvdbId is unique).
    pub async fn find_by_tvdb_id(&self, tvdb_id: i32) -> DbResult<Option<SeriesRow>> {
        Ok(self
            .query_where("\"Series\".\"TvdbId\" = ?", |q| q.bind(tvdb_id))
            .await?
            .into_iter()
            .next())
    }

    /// `FindByTvRageId`.
    pub async fn find_by_tv_rage_id(&self, tv_rage_id: i32) -> DbResult<Vec<SeriesRow>> {
        self.query_where("\"Series\".\"TvRageId\" = ?", |q| q.bind(tv_rage_id))
            .await
    }

    /// Series with this TVmaze id.
    pub async fn find_by_tv_maze_id(&self, tv_maze_id: i32) -> DbResult<Vec<SeriesRow>> {
        self.query_where("\"Series\".\"TvMazeId\" = ?", |q| q.bind(tv_maze_id))
            .await
    }

    /// Series with this TMDb id.
    pub async fn find_by_tmdb_id(&self, tmdb_id: i32) -> DbResult<Vec<SeriesRow>> {
        self.query_where("\"Series\".\"TmdbId\" = ?", |q| q.bind(tmdb_id))
            .await
    }

    /// `FindByImdbId`.
    pub async fn find_by_imdb_id(&self, imdb_id: &str) -> DbResult<Vec<SeriesRow>> {
        let id = imdb_id.to_owned();
        self.query_where("\"Series\".\"ImdbId\" = ?", |q| q.bind(id))
            .await
    }

    /// The series with this `TitleSlug`.
    pub async fn find_by_title_slug(&self, title_slug: &str) -> DbResult<Option<SeriesRow>> {
        let slug = title_slug.to_owned();
        Ok(self
            .query_where("\"Series\".\"TitleSlug\" = ?", |q| q.bind(slug))
            .await?
            .into_iter()
            .next())
    }

    /// `FindByPath` (first match).
    pub async fn find_by_path(&self, path: &str) -> DbResult<Option<SeriesRow>> {
        let p = path.to_owned();
        Ok(self
            .query_where("\"Series\".\"Path\" = ? ORDER BY \"Series\".\"Id\"", |q| {
                q.bind(p)
            })
            .await?
            .into_iter()
            .next())
    }

    /// `FindByIds` (missing ids are skipped).
    pub async fn find_by_ids(&self, ids: &[i32]) -> DbResult<Vec<SeriesRow>> {
        self.find_many(ids).await
    }

    /// `FindByStatus`.
    pub async fn find_by_status(&self, status: i32) -> DbResult<Vec<SeriesRow>> {
        self.query_where("\"Series\".\"Status\" = ?", |q| q.bind(status))
            .await
    }

    /// `AllSeriesTvdbIds`: series id → TVDB id.
    pub async fn all_series_tvdb_ids(&self) -> DbResult<BTreeMap<i32, i32>> {
        let rows = sqlx::query("SELECT \"Id\", \"TvdbId\" FROM \"Series\"")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok((r.try_get("Id")?, r.try_get("TvdbId")?)))
            .collect()
    }

    /// `AllSeriesPaths`: series id → path.
    pub async fn all_series_paths(&self) -> DbResult<BTreeMap<i32, String>> {
        let rows = sqlx::query("SELECT \"Id\", \"Path\" FROM \"Series\"")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok((r.try_get("Id")?, r.try_get("Path")?)))
            .collect()
    }

    /// `AllSeriesTags`: series id → tag ids (series with NULL tags omitted).
    pub async fn all_series_tags(&self) -> DbResult<BTreeMap<i32, Vec<i32>>> {
        let rows =
            sqlx::query("SELECT \"Id\", \"Tags\" FROM \"Series\" WHERE \"Tags\" IS NOT NULL")
                .fetch_all(&self.pool)
                .await?;
        rows.iter()
            .map(|r| {
                let tags: Json<Vec<i32>> = r.try_get("Tags")?;
                Ok((r.try_get("Id")?, tags.0))
            })
            .collect()
    }

    /// `AllSeriesQualityProfiles`: series id → quality profile id.
    pub async fn all_series_quality_profiles(&self) -> DbResult<BTreeMap<i32, i32>> {
        let rows = sqlx::query("SELECT \"Id\", \"QualityProfileId\" FROM \"Series\"")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                let profile: Option<i32> = r.try_get("QualityProfileId")?;
                Ok((r.try_get("Id")?, profile.unwrap_or_default()))
            })
            .collect()
    }
}

impl SeriesTranslationRepository {
    /// `GetTranslations`.
    pub async fn get_translations(&self, series_id: i32) -> DbResult<Vec<SeriesTranslationRow>> {
        self.query_where("\"SeriesTranslations\".\"SeriesId\" = ?", |q| {
            q.bind(series_id)
        })
        .await
    }

    /// `DeleteTranslations` for these series.
    pub async fn delete_translations(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }

    /// Translations of several series.
    pub async fn get_translations_for_series(
        &self,
        series_ids: &[i32],
    ) -> DbResult<Vec<SeriesTranslationRow>> {
        if series_ids.is_empty() {
            return Ok(Vec::new());
        }
        let array = id_array(series_ids);
        self.query_where(
            "\"SeriesTranslations\".\"SeriesId\" IN (SELECT value FROM json_each(?))",
            |q| q.bind(array),
        )
        .await
    }
}
