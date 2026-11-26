//! Per-season episode/file statistics (upstream
//! `SeriesStats/SeriesStatisticsRepository.cs`).

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{Row, SqlitePool};

use crate::encoding::{parse_datetime, DbDateTime};
use crate::error::DbResult;

/// One season's statistics (upstream `SeasonStatistics`). The `*_string`
/// fields are the raw aggregates; use the accessor methods for parsed values.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeasonStatisticsRow {
    pub series_id: i32,
    pub season_number: i32,
    pub next_airing_string: Option<String>,
    pub previous_airing_string: Option<String>,
    pub last_aired_string: Option<String>,
    pub episode_file_count: i64,
    pub episode_count: i64,
    pub available_episode_count: i64,
    pub total_episode_count: i64,
    pub monitored_episode_count: i64,
    pub size_on_disk: i64,
    pub release_groups_string: Option<String>,
    pub release_types_string: Option<String>,
    pub episode_file_qualities_string: Option<String>,
}

fn parse_air(text: Option<&str>) -> Option<DateTime<Utc>> {
    let text = text?;
    parse_datetime(text).or_else(|| {
        NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
            .ok()
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .map(|d| d.and_utc())
    })
}

fn split_ints(text: Option<&str>) -> Vec<i32> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for part in text.unwrap_or_default().split('|') {
        if let Ok(n) = part.trim().parse::<i32>() {
            if seen.insert(n) {
                out.push(n);
            }
        }
    }
    out
}

impl SeasonStatisticsRow {
    /// Earliest monitored air date at or after now.
    pub fn next_airing(&self) -> Option<DateTime<Utc>> {
        parse_air(self.next_airing_string.as_deref())
    }

    /// Latest monitored air date before now.
    pub fn previous_airing(&self) -> Option<DateTime<Utc>> {
        parse_air(self.previous_airing_string.as_deref())
    }

    /// Latest `AirDate` (local date) of the season.
    pub fn last_aired(&self) -> Option<DateTime<Utc>> {
        parse_air(self.last_aired_string.as_deref())
    }

    /// Distinct, non-blank release groups, sorted.
    pub fn release_groups(&self) -> Vec<String> {
        let set: BTreeSet<String> = self
            .release_groups_string
            .as_deref()
            .unwrap_or_default()
            .split('|')
            .filter(|g| !g.trim().is_empty())
            .map(str::to_owned)
            .collect();
        set.into_iter().collect()
    }

    /// Distinct `ReleaseType` values (0–4) in first-seen order.
    pub fn release_types(&self) -> Vec<i32> {
        split_ints(self.release_types_string.as_deref())
            .into_iter()
            .filter(|t| (0..=4).contains(t))
            .collect()
    }

    /// Distinct quality ids of the season's files in first-seen order.
    pub fn episode_file_qualities(&self) -> Vec<i32> {
        split_ints(self.episode_file_qualities_string.as_deref())
    }
}

/// Statistics repository (no table of its own).
#[derive(Debug, Clone)]
pub struct SeriesStatisticsRepository {
    pool: SqlitePool,
}

const EPISODES_SELECT: &str = "SELECT \"Episodes\".\"SeriesId\" AS SeriesId, \
    \"Episodes\".\"SeasonNumber\" AS SeasonNumber, \
    COUNT(*) AS TotalEpisodeCount, \
    SUM(CASE WHEN \"AirDateUtc\" <= ?1 OR \"EpisodeFileId\" > 0 THEN 1 ELSE 0 END) AS AvailableEpisodeCount, \
    SUM(CASE WHEN (\"Monitored\" = 1 AND \"AirDateUtc\" <= ?1) OR \"EpisodeFileId\" > 0 THEN 1 ELSE 0 END) AS EpisodeCount, \
    SUM(CASE WHEN \"EpisodeFileId\" > 0 THEN 1 ELSE 0 END) AS EpisodeFileCount, \
    SUM(CASE WHEN \"Monitored\" = 1 THEN 1 ELSE 0 END) AS MonitoredEpisodeCount, \
    MIN(CASE WHEN \"AirDateUtc\" < ?1 OR \"Monitored\" = 0 THEN NULL ELSE \"AirDateUtc\" END) AS NextAiringString, \
    MAX(CASE WHEN \"AirDateUtc\" >= ?1 OR \"Monitored\" = 0 THEN NULL ELSE \"AirDateUtc\" END) AS PreviousAiringString, \
    MAX(\"AirDate\") AS LastAiredString \
    FROM \"Episodes\"";

const FILES_SELECT: &str = "SELECT \"SeriesId\", \"SeasonNumber\", \
    SUM(COALESCE(\"Size\", 0)) AS SizeOnDisk, \
    GROUP_CONCAT(\"ReleaseGroup\", '|') AS ReleaseGroupsString, \
    GROUP_CONCAT(\"ReleaseType\", '|') AS ReleaseTypesString, \
    GROUP_CONCAT(JSON_EXTRACT(\"Quality\", '$.quality'), '|') AS EpisodeFileQualitiesString \
    FROM \"EpisodeFiles\"";

const GROUP_BY: &str = "GROUP BY \"SeriesId\", \"SeasonNumber\"";

struct FileStats {
    size_on_disk: i64,
    release_groups: Option<String>,
    release_types: Option<String>,
    qualities: Option<String>,
}

impl SeriesStatisticsRepository {
    /// A repository over `pool`.
    pub fn new(pool: &SqlitePool) -> Self {
        SeriesStatisticsRepository { pool: pool.clone() }
    }

    /// `SeriesStatistics()` for every series, relative to `now`.
    pub async fn series_statistics(
        &self,
        now: DateTime<Utc>,
    ) -> DbResult<Vec<SeasonStatisticsRow>> {
        self.query(None, now).await
    }

    /// `SeriesStatistics(seriesId)`, relative to `now`.
    pub async fn series_statistics_for(
        &self,
        series_id: i32,
        now: DateTime<Utc>,
    ) -> DbResult<Vec<SeasonStatisticsRow>> {
        self.query(Some(series_id), now).await
    }

    async fn query(
        &self,
        series_id: Option<i32>,
        now: DateTime<Utc>,
    ) -> DbResult<Vec<SeasonStatisticsRow>> {
        let (ep_where, file_where) = match series_id {
            Some(_) => (
                "WHERE \"Episodes\".\"SeriesId\" = ?2",
                "WHERE \"EpisodeFiles\".\"SeriesId\" = ?1",
            ),
            None => ("", ""),
        };

        let ep_sql = format!(
            "{EPISODES_SELECT} {ep_where} GROUP BY \"Episodes\".\"SeriesId\", \"Episodes\".\"SeasonNumber\""
        );
        let mut ep_query = sqlx::query(&ep_sql).bind(DbDateTime(now));
        if let Some(id) = series_id {
            ep_query = ep_query.bind(id);
        }
        let ep_rows = ep_query.fetch_all(&self.pool).await?;

        let file_sql = format!("{FILES_SELECT} {file_where} {GROUP_BY}");
        let mut file_query = sqlx::query(&file_sql);
        if let Some(id) = series_id {
            file_query = file_query.bind(id);
        }
        let file_rows = file_query.fetch_all(&self.pool).await?;

        let mut files: HashMap<(i32, i32), FileStats> = HashMap::new();
        for r in &file_rows {
            files.insert(
                (r.try_get("SeriesId")?, r.try_get("SeasonNumber")?),
                FileStats {
                    size_on_disk: r.try_get::<Option<i64>, _>("SizeOnDisk")?.unwrap_or(0),
                    release_groups: r.try_get("ReleaseGroupsString")?,
                    release_types: r.try_get("ReleaseTypesString")?,
                    qualities: r.try_get("EpisodeFileQualitiesString")?,
                },
            );
        }

        let mut out = Vec::with_capacity(ep_rows.len());
        for r in &ep_rows {
            let series_id: i32 = r.try_get("SeriesId")?;
            let season_number: i32 = r.try_get("SeasonNumber")?;
            let count = |name: &str| -> Result<i64, sqlx::Error> {
                Ok(r.try_get::<Option<i64>, _>(name)?.unwrap_or(0))
            };
            let mut row = SeasonStatisticsRow {
                series_id,
                season_number,
                next_airing_string: r.try_get("NextAiringString")?,
                previous_airing_string: r.try_get("PreviousAiringString")?,
                last_aired_string: r.try_get("LastAiredString")?,
                episode_file_count: count("EpisodeFileCount")?,
                episode_count: count("EpisodeCount")?,
                available_episode_count: count("AvailableEpisodeCount")?,
                total_episode_count: count("TotalEpisodeCount")?,
                monitored_episode_count: count("MonitoredEpisodeCount")?,
                ..SeasonStatisticsRow::default()
            };
            if let Some(f) = files.remove(&(series_id, season_number)) {
                row.size_on_disk = f.size_on_disk;
                row.release_groups_string = f.release_groups;
                row.release_types_string = f.release_types;
                row.episode_file_qualities_string = f.qualities;
            }
            out.push(row);
        }
        Ok(out)
    }
}
