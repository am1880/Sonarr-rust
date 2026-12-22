//! `Episodes` (upstream `Tv/EpisodeRepository.cs`).

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use sqlx::Row;

use super::common::{
    id_array, int_list, media_row, quality_like, quality_rank_join, resolve_sort, select_list,
    series_tags_clause, where_clause, MediaRow, Page, PagingSpec, Repository, SortTable,
};
use super::episode_files::EpisodeFileRow;
use super::series::SeriesRow;
use crate::encoding::DbDateTime;
use crate::error::{DbError, DbResult};

media_row! {
    /// An `Episodes` row (upstream `Tv/Episode.cs`).
    ///
    /// `EpisodeFileId` is 0 when the episode has no file (upstream never
    /// writes NULL; NULL reads as 0). `Ratings` and `Images` are
    /// `serde_json::Value` (shapes owned by `sonarr-core`).
    pub struct EpisodeRow in "Episodes" as "Episode" {
        "SeriesId" => series_id: i32,
        "SeasonNumber" => season_number: i32,
        "EpisodeNumber" => episode_number: i32,
        "Title" => title: Option<String>,
        "Overview" => overview: Option<String>,
        "EpisodeFileId" => episode_file_id: i32,
        "AbsoluteEpisodeNumber" => absolute_episode_number: Option<i32>,
        "SceneAbsoluteEpisodeNumber" => scene_absolute_episode_number: Option<i32>,
        "SceneSeasonNumber" => scene_season_number: Option<i32>,
        "SceneEpisodeNumber" => scene_episode_number: Option<i32>,
        "Monitored" => monitored: bool,
        "AirDateUtc" => air_date_utc: Option<DateTime<Utc>>,
        /// Local air date `yyyy-MM-dd`.
        "AirDate" => air_date: Option<String>,
        /// `Ratings`: `{"votes": 0, "value": 0.0}`.
        "Ratings" => ratings: Option<serde_json::Value>,
        /// `List<MediaCover>`.
        "Images" => images: Option<serde_json::Value>,
        "UnverifiedSceneNumbering" => unverified_scene_numbering: bool,
        "LastSearchTime" => last_search_time: Option<DateTime<Utc>>,
        "AiredAfterSeasonNumber" => aired_after_season_number: Option<i32>,
        "AiredBeforeSeasonNumber" => aired_before_season_number: Option<i32>,
        "AiredBeforeEpisodeNumber" => aired_before_episode_number: Option<i32>,
        "TvdbId" => tvdb_id: i32,
        "Runtime" => runtime: i32,
        "FinaleType" => finale_type: Option<String>,
    }
}

/// `Episodes` repository.
pub type EpisodeRepository = Repository<EpisodeRow>;

/// An episode with its series (upstream `Episode.Series` set by joined paged queries).
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeWithSeries {
    pub episode: EpisodeRow,
    pub series: SeriesRow,
}

/// An episode with its series and (left-joined) episode file.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeWithSeriesAndFile {
    pub episode: EpisodeRow,
    pub series: SeriesRow,
    pub episode_file: Option<EpisodeFileRow>,
}

/// The quality ids below the cutoff of one quality profile
/// (upstream `QualitiesBelowCutoff`, computed by `EpisodeCutoffService`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualitiesBelowCutoff {
    pub profile_id: i32,
    pub quality_ids: Vec<i32>,
}

/// The `monitored` filter the wanted/missing and cutoff-unmet endpoints add.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MonitoredFilter {
    /// No filter.
    #[default]
    Any,
    /// Episode and series monitored.
    Monitored,
    /// Episode or series unmonitored.
    Unmonitored,
}

impl MonitoredFilter {
    fn clause(self) -> Option<String> {
        match self {
            MonitoredFilter::Any => None,
            MonitoredFilter::Monitored => {
                Some("(\"Episodes\".\"Monitored\" = 1 AND \"Series\".\"Monitored\" = 1)".into())
            }
            MonitoredFilter::Unmonitored => {
                Some("(\"Episodes\".\"Monitored\" = 0 OR \"Series\".\"Monitored\" = 0)".into())
            }
        }
    }
}

/// Filters of the wanted/missing query.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingFilter {
    pub monitored: MonitoredFilter,
    /// Include season 0.
    pub include_specials: bool,
    /// Only series having any of these tags (empty = no filter).
    pub series_tags: Vec<i32>,
}

/// Filters of the cutoff-unmet query.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CutoffUnmetFilter {
    pub monitored: MonitoredFilter,
    pub include_specials: bool,
    /// Only series having any of these tags (empty = no filter).
    pub series_tags: Vec<i32>,
    /// Only files of these quality ids (empty = no filter).
    pub qualities: Vec<i32>,
}

/// Upstream `MonitorTypes` as used by `SetMonitored(seriesId, monitor, …)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorSelection {
    Unknown,
    All,
    Future,
    Missing,
    Existing,
    FirstSeason,
    LastSeason,
    /// Obsolete upstream alias of `LastSeason`.
    LatestSeason,
    Pilot,
    Recent,
    MonitorSpecials,
    UnmonitorSpecials,
    None,
    Skip,
}

const EPISODE_PREFIX: &str = "e_";
const FILE_PREFIX: &str = "f_";

fn sort_tables() -> [SortTable; 3] {
    [
        SortTable::of::<EpisodeRow>(),
        SortTable::of::<SeriesRow>(),
        SortTable::of::<EpisodeFileRow>(),
    ]
}

/// Upstream's "has finished airing" clause: air time plus runtime <= now.
fn aired_before_clause() -> &'static str {
    "datetime(strftime('%s', \"Episodes\".\"AirDateUtc\") + \"Series\".\"Runtime\" * 60,  'unixepoch') <= ?"
}

fn cutoff_clause(qualities_below_cutoff: &[QualitiesBelowCutoff]) -> Option<String> {
    let clauses: Vec<String> = qualities_below_cutoff
        .iter()
        .flat_map(|p| {
            p.quality_ids.iter().map(move |q| {
                format!(
                    "(\"Series\".\"QualityProfileId\" = {} AND {})",
                    p.profile_id,
                    quality_like("\"EpisodeFiles\".\"Quality\"", *q)
                )
            })
        })
        .collect();
    if clauses.is_empty() {
        None
    } else {
        Some(format!("(({}))", clauses.join(" OR ")))
    }
}

/// `(Episodes.Id, SeriesId, EpisodeFileId)` of a page.
type PageKey = (i32, i32, Option<i32>);

/// `records` (fetched by id, in any order) in the order of `ids`.
fn in_id_order<R>(ids: &[i32], records: Vec<R>, id: impl Fn(&R) -> i32) -> Vec<R> {
    let mut by_id: HashMap<i32, R> = records.into_iter().map(|r| (id(&r), r)).collect();
    ids.iter().filter_map(|i| by_id.remove(i)).collect()
}

impl EpisodeRepository {
    /// The episode rows of a page's keys, and (each read once) their series
    /// and, with `with_files`, their files, by id.
    async fn page_rows(
        &self,
        keys: &[PageKey],
        with_files: bool,
    ) -> DbResult<(
        Vec<EpisodeRow>,
        HashMap<i32, SeriesRow>,
        HashMap<i32, EpisodeFileRow>,
    )> {
        let ids: Vec<i32> = keys.iter().map(|k| k.0).collect();
        let mut series_ids: Vec<i32> = keys.iter().map(|k| k.1).collect();
        series_ids.sort_unstable();
        series_ids.dedup();
        let mut file_ids: Vec<i32> = if with_files {
            keys.iter()
                .filter_map(|k| k.2)
                .filter(|id| *id > 0)
                .collect()
        } else {
            Vec::new()
        };
        file_ids.sort_unstable();
        file_ids.dedup();
        let series_repo = Repository::<SeriesRow>::new(&self.pool);
        let file_repo = Repository::<EpisodeFileRow>::new(&self.pool);
        let (episodes, series, files) = tokio::try_join!(
            self.find_many(&ids),
            series_repo.find_many(&series_ids),
            file_repo.find_many(&file_ids),
        )?;
        Ok((
            episodes,
            series.into_iter().map(|s| (s.id, s)).collect(),
            files.into_iter().map(|f| (f.id, f)).collect(),
        ))
    }

    fn single(mut rows: Vec<EpisodeRow>, what: &str) -> DbResult<Option<EpisodeRow>> {
        match rows.len() {
            0 => Ok(None),
            1 => Ok(rows.pop()),
            n => Err(DbError::InvalidValue {
                column: "Episodes",
                message: format!("expected one episode for {what}, found {n}"),
            }),
        }
    }

    /// `Find(seriesId, season, episodeNumber)`; an error if several match.
    pub async fn find_by_number(
        &self,
        series_id: i32,
        season_number: i32,
        episode_number: i32,
    ) -> DbResult<Option<EpisodeRow>> {
        let rows = self
            .query_where(
                "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"SeasonNumber\" = ? \
                 AND \"Episodes\".\"EpisodeNumber\" = ?",
                |q| q.bind(series_id).bind(season_number).bind(episode_number),
            )
            .await?;
        Self::single(rows, "season/episode number")
    }

    /// `Find(seriesId, absoluteEpisodeNumber)`; an error if several match.
    pub async fn find_by_absolute_number(
        &self,
        series_id: i32,
        absolute_episode_number: i32,
    ) -> DbResult<Option<EpisodeRow>> {
        let rows = self
            .query_where(
                "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"AbsoluteEpisodeNumber\" = ?",
                |q| q.bind(series_id).bind(absolute_episode_number),
            )
            .await?;
        Self::single(rows, "absolute episode number")
    }

    /// `Find(seriesId, date)`: episodes with this `AirDate` (`yyyy-MM-dd`).
    pub async fn find_by_air_date(
        &self,
        series_id: i32,
        air_date: &str,
    ) -> DbResult<Vec<EpisodeRow>> {
        let date = air_date.to_owned();
        self.query_where(
            "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"AirDate\" = ?",
            |q| q.bind(series_id).bind(date),
        )
        .await
    }

    /// `GetEpisodes(seriesId)`.
    pub async fn get_episodes(&self, series_id: i32) -> DbResult<Vec<EpisodeRow>> {
        self.query_where("\"Episodes\".\"SeriesId\" = ?", |q| q.bind(series_id))
            .await
    }

    /// `GetEpisodes(seriesId, seasonNumber)`.
    pub async fn get_episodes_by_season(
        &self,
        series_id: i32,
        season_number: i32,
    ) -> DbResult<Vec<EpisodeRow>> {
        self.query_where(
            "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"SeasonNumber\" = ?",
            |q| q.bind(series_id).bind(season_number),
        )
        .await
    }

    /// `GetEpisodesBySeriesIds`.
    pub async fn get_episodes_by_series_ids(
        &self,
        series_ids: &[i32],
    ) -> DbResult<Vec<EpisodeRow>> {
        if series_ids.is_empty() {
            return Ok(Vec::new());
        }
        let array = id_array(series_ids);
        self.query_where(
            "\"Episodes\".\"SeriesId\" IN (SELECT value FROM json_each(?))",
            |q| q.bind(array),
        )
        .await
    }

    /// `GetEpisodesBySceneSeason`.
    pub async fn get_episodes_by_scene_season(
        &self,
        series_id: i32,
        scene_season_number: i32,
    ) -> DbResult<Vec<EpisodeRow>> {
        self.query_where(
            "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"SceneSeasonNumber\" = ?",
            |q| q.bind(series_id).bind(scene_season_number),
        )
        .await
    }

    /// `GetEpisodeByFileId`.
    pub async fn get_episodes_by_file_id(&self, episode_file_id: i32) -> DbResult<Vec<EpisodeRow>> {
        self.query_where("\"Episodes\".\"EpisodeFileId\" = ?", |q| {
            q.bind(episode_file_id)
        })
        .await
    }

    /// `EpisodesWithFiles`: the series' episodes joined to their files.
    pub async fn episodes_with_files(
        &self,
        series_id: i32,
    ) -> DbResult<Vec<(EpisodeRow, EpisodeFileRow)>> {
        let sql = format!(
            "SELECT {}, {} FROM \"Episodes\" JOIN \"EpisodeFiles\" ON \"Episodes\".\"EpisodeFileId\" = \
             \"EpisodeFiles\".\"Id\" WHERE \"Episodes\".\"SeriesId\" = ?",
            select_list::<EpisodeRow>(Some(EPISODE_PREFIX)),
            select_list::<EpisodeFileRow>(Some(FILE_PREFIX)),
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(series_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    EpisodeRow::from_row_prefixed(r, EPISODE_PREFIX)?,
                    EpisodeFileRow::from_row_prefixed(r, FILE_PREFIX)?,
                ))
            })
            .collect()
    }

    /// `FindEpisodesBySceneNumbering(seriesId, season, episode)`.
    pub async fn find_by_scene_numbering(
        &self,
        series_id: i32,
        scene_season_number: i32,
        scene_episode_number: i32,
    ) -> DbResult<Vec<EpisodeRow>> {
        self.query_where(
            "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"SceneSeasonNumber\" = ? \
             AND \"Episodes\".\"SceneEpisodeNumber\" = ?",
            |q| {
                q.bind(series_id)
                    .bind(scene_season_number)
                    .bind(scene_episode_number)
            },
        )
        .await
    }

    /// `FindEpisodesBySceneNumbering(seriesId, sceneAbsoluteEpisodeNumber)`.
    pub async fn find_by_scene_absolute_number(
        &self,
        series_id: i32,
        scene_absolute_episode_number: i32,
    ) -> DbResult<Vec<EpisodeRow>> {
        self.query_where(
            "\"Episodes\".\"SeriesId\" = ? AND \"Episodes\".\"SceneAbsoluteEpisodeNumber\" = ?",
            |q| q.bind(series_id).bind(scene_absolute_episode_number),
        )
        .await
    }

    /// `EpisodesBetweenDates` (calendar): `AirDateUtc` within `[start, end]`,
    /// only episodes of existing series; specials and unmonitored episodes or
    /// series excluded unless asked for.
    pub async fn episodes_between_dates(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        include_unmonitored: bool,
        include_specials: bool,
    ) -> DbResult<Vec<EpisodeRow>> {
        let mut parts = vec![
            "\"Episodes\".\"AirDateUtc\" >= ? AND \"Episodes\".\"AirDateUtc\" <= ?".to_owned(),
        ];
        if !include_specials {
            parts.push("\"Episodes\".\"SeasonNumber\" <> 0".to_owned());
        }
        if !include_unmonitored {
            parts.push("\"Episodes\".\"Monitored\" = 1".to_owned());
            parts.push("\"Series\".\"Monitored\" = 1".to_owned());
        }
        let rest = format!(
            "JOIN \"Series\" ON \"Episodes\".\"SeriesId\" = \"Series\".\"Id\" {}",
            where_clause(&parts)
        );
        self.fetch_bulk(&rest, |q| q.bind(DbDateTime(start)).bind(DbDateTime(end)))
            .await
    }

    /// `EpisodesWithoutFiles` (wanted/missing): episodes with no file that
    /// finished airing before `now`, joined to their series.
    pub async fn episodes_without_files(
        &self,
        spec: &PagingSpec,
        filter: &MissingFilter,
        now: DateTime<Utc>,
    ) -> DbResult<Page<EpisodeWithSeries>> {
        let start_season = if filter.include_specials { 0 } else { 1 };
        let mut parts = vec![
            "\"Episodes\".\"EpisodeFileId\" = 0".to_owned(),
            format!("\"Episodes\".\"SeasonNumber\" >= {start_season}"),
            aired_before_clause().to_owned(),
        ];
        if !filter.series_tags.is_empty() {
            parts.push(series_tags_clause(&filter.series_tags));
        }
        parts.extend(filter.monitored.clause());
        let from = format!(
            "FROM \"Episodes\" JOIN \"Series\" ON \"Episodes\".\"SeriesId\" = \"Series\".\"Id\" {}",
            where_clause(&parts)
        );
        let now_text = now.format("%Y-%m-%d %H:%M:%S").to_string();

        let tables = sort_tables();
        let order = resolve_sort(spec, "Episodes", &tables[..2])?;
        // The page's keys first, then its rows: sorting only the keys keeps
        // SQLite from carrying every matching joined row (series overview,
        // images, seasons, ...) through the ORDER BY, and each series of the
        // page is read once rather than once per episode.
        let keys_sql = format!(
            "SELECT \"Episodes\".\"Id\", \"Episodes\".\"SeriesId\", \"Episodes\".\"EpisodeFileId\" \
             {from} ORDER BY {} {}",
            order.clause,
            spec.limit_offset()
        );
        let count_sql = format!("SELECT COUNT(DISTINCT \"Episodes\".\"Id\") {from}");
        let (keys, total) = tokio::try_join!(
            sqlx::query_as::<_, PageKey>(sqlx::AssertSqlSafe(keys_sql))
                .bind(now_text.clone())
                .fetch_all(&self.pool),
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(count_sql))
                .bind(now_text.clone())
                .fetch_one(&self.pool),
        )?;
        let (episodes, series, _) = self.page_rows(&keys, false).await?;
        let records = episodes
            .into_iter()
            .filter_map(|episode| {
                let series = series.get(&episode.series_id)?.clone();
                Some(EpisodeWithSeries { episode, series })
            })
            .collect();
        let ids: Vec<i32> = keys.iter().map(|k| k.0).collect();
        let records = in_id_order(&ids, records, |r: &EpisodeWithSeries| r.episode.id);
        Ok(spec.page_of(order.key, records, total))
    }

    /// `EpisodesWhereCutoffUnmet`: episodes whose file's quality is below
    /// the cutoff of the series' quality profile. The sort key `quality`
    /// sorts by the profile's quality rank (`QualityProfileQualityRanks`).
    /// With no `qualities_below_cutoff` the result is empty (as
    /// `EpisodeCutoffService` returns).
    pub async fn episodes_where_cutoff_unmet(
        &self,
        spec: &PagingSpec,
        qualities_below_cutoff: &[QualitiesBelowCutoff],
        filter: &CutoffUnmetFilter,
    ) -> DbResult<Page<EpisodeWithSeriesAndFile>> {
        let Some(cutoff) = cutoff_clause(qualities_below_cutoff) else {
            return Ok(spec.page_of(
                spec.sort_key
                    .clone()
                    .unwrap_or_else(|| "Episodes.Id".into()),
                Vec::new(),
                0,
            ));
        };
        let start_season = if filter.include_specials { 0 } else { 1 };
        let mut parts = vec![
            "\"Episodes\".\"EpisodeFileId\" <> 0".to_owned(),
            format!("\"Episodes\".\"SeasonNumber\" >= {start_season}"),
            cutoff,
        ];
        if !filter.series_tags.is_empty() {
            parts.push(series_tags_clause(&filter.series_tags));
        }
        if !filter.qualities.is_empty() {
            let q: Vec<String> = filter
                .qualities
                .iter()
                .map(|id| quality_like("\"EpisodeFiles\".\"Quality\"", *id))
                .collect();
            parts.push(format!("({})", q.join(" OR ")));
        }
        parts.extend(filter.monitored.clause());

        let sorting_by_quality = spec
            .sort_key
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("quality"));
        let rank_join = if sorting_by_quality {
            quality_rank_join("\"EpisodeFiles\".\"Quality\"")
        } else {
            String::new()
        };
        let from = format!(
            "FROM \"Episodes\" JOIN \"Series\" ON \"Episodes\".\"SeriesId\" = \"Series\".\"Id\" \
             LEFT JOIN \"EpisodeFiles\" ON \"Episodes\".\"EpisodeFileId\" = \"EpisodeFiles\".\"Id\" \
             {rank_join} {} GROUP BY \"Episodes\".\"Id\", \"Series\".\"Id\"",
            where_clause(&parts)
        );

        let (order_clause, sort_key) = if sorting_by_quality {
            (
                format!(
                    "MAX(COALESCE(\"r\".\"Score\", -1)) {}",
                    match spec.sort_direction {
                        super::common::SortDirection::Descending => "DESC",
                        _ => "ASC",
                    }
                ),
                spec.sort_key.clone().unwrap_or_default(),
            )
        } else {
            let tables = sort_tables();
            let order = resolve_sort(spec, "Episodes", &tables)?;
            (order.clause, order.key)
        };

        // Keys of the page first, then its rows (see `episodes_without_files`).
        let keys_sql = format!(
            "SELECT \"Episodes\".\"Id\", \"Episodes\".\"SeriesId\", \"Episodes\".\"EpisodeFileId\" \
             {from} ORDER BY {order_clause} {}",
            spec.limit_offset()
        );
        let count_sql =
            format!("SELECT COUNT(*) FROM (SELECT \"Episodes\".\"Id\" {from}) AS \"Inner\"");
        let (keys, total) = tokio::try_join!(
            sqlx::query_as::<_, PageKey>(sqlx::AssertSqlSafe(keys_sql)).fetch_all(&self.pool),
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(count_sql)).fetch_one(&self.pool),
        )?;
        let (episodes, series, files) = self.page_rows(&keys, true).await?;
        let records = episodes
            .into_iter()
            .filter_map(|episode| {
                let series = series.get(&episode.series_id)?.clone();
                let episode_file = files.get(&episode.episode_file_id).cloned();
                Some(EpisodeWithSeriesAndFile {
                    episode,
                    series,
                    episode_file,
                })
            })
            .collect();
        let ids: Vec<i32> = keys.iter().map(|k| k.0).collect();
        let records = in_id_order(&ids, records, |r: &EpisodeWithSeriesAndFile| r.episode.id);
        Ok(spec.page_of(sort_key, records, total))
    }

    /// `SetMonitoredFlat` / `SetMonitored(ids, monitored)` for one episode.
    pub async fn set_monitored_flat(&self, episode_id: i32, monitored: bool) -> DbResult<()> {
        sqlx::query("UPDATE \"Episodes\" SET \"Monitored\" = ? WHERE \"Id\" = ?")
            .bind(monitored)
            .bind(episode_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// `SetMonitored(ids, monitored)`.
    pub async fn set_monitored(&self, episode_ids: &[i32], monitored: bool) -> DbResult<()> {
        if episode_ids.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE \"Episodes\" SET \"Monitored\" = ? WHERE \"Id\" IN (SELECT value FROM json_each(?))",
        )
        .bind(monitored)
        .bind(id_array(episode_ids))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// `SetMonitoredBySeason`.
    pub async fn set_monitored_by_season(
        &self,
        series_id: i32,
        season_number: i32,
        monitored: bool,
    ) -> DbResult<()> {
        sqlx::query(
            "UPDATE \"Episodes\" SET \"Monitored\" = ? WHERE \"SeriesId\" = ? AND \
             \"SeasonNumber\" = ? AND \"Monitored\" != ?",
        )
        .bind(monitored)
        .bind(series_id)
        .bind(season_number)
        .bind(monitored)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// `SetMonitored(seriesId, monitor, firstSeason, lastSeason)`: applies a
    /// monitoring selection to a series' episodes and returns the season
    /// numbers that now have monitored episodes. `now` is the current time
    /// (`Future` and `Recent` are relative to it).
    pub async fn set_monitored_for_series(
        &self,
        series_id: i32,
        monitor: MonitorSelection,
        first_season: i32,
        last_season: i32,
        now: DateTime<Utc>,
    ) -> DbResult<Vec<i32>> {
        enum Arg {
            None,
            Int(i32),
            Date(DateTime<Utc>),
        }
        let mut conn = self.pool.acquire().await?;

        let (predicate, arg) = match monitor {
            MonitorSelection::MonitorSpecials | MonitorSelection::UnmonitorSpecials => {
                sqlx::query(
                    "UPDATE \"Episodes\" SET \"Monitored\" = ? WHERE \"SeriesId\" = ? AND \
                     \"SeasonNumber\" = 0 AND \"Monitored\" <> ?",
                )
                .bind(monitor == MonitorSelection::MonitorSpecials)
                .bind(series_id)
                .bind(monitor == MonitorSelection::MonitorSpecials)
                .execute(&mut *conn)
                .await?;
                return seasons_with_monitored(&mut conn, series_id).await;
            }
            MonitorSelection::None => {
                sqlx::query(
                    "UPDATE \"Episodes\" SET \"Monitored\" = 0 WHERE \"SeriesId\" = ? AND \"Monitored\" <> 0",
                )
                .bind(series_id)
                .execute(&mut *conn)
                .await?;
                return Ok(Vec::new());
            }
            MonitorSelection::All => ("\"SeasonNumber\" > 0", Arg::None),
            MonitorSelection::Future => (
                "\"SeasonNumber\" > 0 AND (\"AirDateUtc\" IS NULL OR \"AirDateUtc\" >= ?)",
                Arg::Date(now),
            ),
            MonitorSelection::Missing => {
                ("\"SeasonNumber\" > 0 AND \"EpisodeFileId\" = 0", Arg::None)
            }
            MonitorSelection::Existing => {
                ("\"SeasonNumber\" > 0 AND \"EpisodeFileId\" <> 0", Arg::None)
            }
            MonitorSelection::Pilot => (
                "\"SeasonNumber\" > 0 AND \"SeasonNumber\" = ? AND \"EpisodeNumber\" = 1",
                Arg::Int(first_season),
            ),
            MonitorSelection::FirstSeason => (
                "\"SeasonNumber\" > 0 AND \"SeasonNumber\" = ?",
                Arg::Int(first_season),
            ),
            MonitorSelection::LastSeason | MonitorSelection::LatestSeason => (
                "\"SeasonNumber\" > 0 AND \"SeasonNumber\" = ?",
                Arg::Int(last_season),
            ),
            MonitorSelection::Recent => (
                "\"SeasonNumber\" > 0 AND (\"AirDateUtc\" IS NULL OR \"AirDateUtc\" >= ?)",
                Arg::Date(now - Duration::days(90)),
            ),
            MonitorSelection::Unknown | MonitorSelection::Skip => {
                return seasons_with_monitored(&mut conn, series_id).await;
            }
        };

        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        for (negate, monitored) in [("", true), ("NOT ", false)] {
            let sql = format!(
                "UPDATE \"Episodes\" SET \"Monitored\" = ? WHERE \"SeriesId\" = ? AND \
                 {negate}({predicate}) AND \"Monitored\" <> ?"
            );
            let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(monitored)
                .bind(series_id);
            q = match &arg {
                Arg::None => q,
                Arg::Int(i) => q.bind(*i),
                Arg::Date(d) => q.bind(DbDateTime(*d)),
            };
            q.bind(monitored).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        seasons_with_monitored(&mut conn, series_id).await
    }

    /// `SetFileId`.
    pub async fn set_file_id(&self, episode_id: i32, episode_file_id: i32) -> DbResult<()> {
        sqlx::query("UPDATE \"Episodes\" SET \"EpisodeFileId\" = ? WHERE \"Id\" = ?")
            .bind(episode_file_id)
            .bind(episode_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// `ClearFileId`: sets `EpisodeFileId` to 0 and, when `unmonitor`,
    /// unmonitors the episode.
    pub async fn clear_file_id(&self, episode_id: i32, unmonitor: bool) -> DbResult<()> {
        sqlx::query(
            "UPDATE \"Episodes\" SET \"EpisodeFileId\" = 0, \"Monitored\" = \
             CASE WHEN ? THEN 0 ELSE COALESCE(\"Monitored\", 0) END WHERE \"Id\" = ?",
        )
        .bind(unmonitor)
        .bind(episode_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Ids of all episodes of these series.
    pub async fn episode_ids_for_series(&self, series_ids: &[i32]) -> DbResult<Vec<i32>> {
        let sql = format!(
            "SELECT \"Id\" FROM \"Episodes\" WHERE \"SeriesId\" IN ({})",
            int_list(series_ids.iter().copied())
        );
        if series_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| r.try_get("Id").map_err(DbError::from))
            .collect()
    }

    /// Delete all episodes of these series (upstream `EpisodeService`
    /// handling `SeriesDeletedEvent`).
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }
}

async fn seasons_with_monitored(
    conn: &mut sqlx::SqliteConnection,
    series_id: i32,
) -> DbResult<Vec<i32>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT \"SeasonNumber\" FROM \"Episodes\" WHERE \"SeriesId\" = ? AND \
         \"Monitored\" = 1 ORDER BY \"SeasonNumber\"",
    )
    .bind(series_id)
    .fetch_all(conn)
    .await?)
}
