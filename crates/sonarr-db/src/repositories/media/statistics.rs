//! Per-season episode/file statistics (upstream
//! `SeriesStats/SeriesStatisticsRepository.cs`).

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::SqlitePool;

use crate::encoding::{parse_datetime, DbDateTime};
use crate::error::{DbError, DbResult};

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
    SUM(CASE WHEN +\"AirDateUtc\" <= ?1 OR \"EpisodeFileId\" > 0 THEN 1 ELSE 0 END) AS AvailableEpisodeCount, \
    SUM(CASE WHEN (\"Monitored\" = 1 AND +\"AirDateUtc\" <= ?1) OR \"EpisodeFileId\" > 0 THEN 1 ELSE 0 END) AS EpisodeCount, \
    SUM(CASE WHEN \"EpisodeFileId\" > 0 THEN 1 ELSE 0 END) AS EpisodeFileCount, \
    SUM(CASE WHEN \"Monitored\" = 1 THEN 1 ELSE 0 END) AS MonitoredEpisodeCount, \
    MIN(CASE WHEN +\"AirDateUtc\" < ?1 OR \"Monitored\" = 0 THEN NULL ELSE \"AirDateUtc\" END) AS NextAiringString, \
    MAX(CASE WHEN +\"AirDateUtc\" >= ?1 OR \"Monitored\" = 0 THEN NULL ELSE \"AirDateUtc\" END) AS PreviousAiringString, \
    MAX(\"AirDate\") AS LastAiredString \
    FROM \"Episodes\"";

const FILES_SELECT: &str = "SELECT \"SeriesId\", \"SeasonNumber\", \
    SUM(COALESCE(\"Size\", 0)) AS SizeOnDisk, \
    GROUP_CONCAT(\"ReleaseGroup\", '|') AS ReleaseGroupsString, \
    GROUP_CONCAT(\"ReleaseType\", '|') AS ReleaseTypesString, \
    GROUP_CONCAT(JSON_EXTRACT(\"Quality\", '$.quality'), '|') AS EpisodeFileQualitiesString \
    FROM \"EpisodeFiles\"";

const GROUP_BY: &str = "GROUP BY \"SeriesId\", \"SeasonNumber\"";

/// A row of the episode aggregate: series, season, total, available,
/// episode, file and monitored counts, next / previous airing, last aired.
type EpisodeStatsJson = (
    i32,
    i32,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<JsonText>,
    Option<JsonText>,
    Option<JsonText>,
);

/// A row of the file aggregate: series, season, size, release groups,
/// release types, qualities.
type FileStatsJson = (
    i32,
    i32,
    Option<i64>,
    Option<JsonText>,
    Option<JsonText>,
    Option<JsonText>,
);

/// A TEXT aggregate as JSON: normally a string, but a numeric value (e.g.
/// a lone `ReleaseType`) is written as a number, as `GROUP_CONCAT` of one
/// integer stays an integer.
#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
enum JsonText {
    Text(String),
    Number(serde_json::Number),
}

impl JsonText {
    fn into_string(self) -> String {
        match self {
            JsonText::Text(s) => s,
            JsonText::Number(n) => n.to_string(),
        }
    }
}

fn parse_rows<T: serde::de::DeserializeOwned>(json: Option<&str>) -> DbResult<Vec<T>> {
    match json {
        None | Some("") => Ok(Vec::new()),
        Some(text) => serde_json::from_str(text).map_err(|e| DbError::InvalidValue {
            column: "SeriesStatistics",
            message: format!("unreadable statistics: {e}"),
        }),
    }
}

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

        // Each query's rows come back as one JSON array (one message from
        // sqlx's connection thread instead of one per row, see
        // `Repository::fetch_bulk`); the two run concurrently.
        let ep_sql = format!(
            "SELECT json_group_array(json_array(SeriesId, SeasonNumber, TotalEpisodeCount, \
             AvailableEpisodeCount, EpisodeCount, EpisodeFileCount, MonitoredEpisodeCount, \
             NextAiringString, PreviousAiringString, LastAiredString)) FROM \
             ({EPISODES_SELECT} {ep_where} GROUP BY \"Episodes\".\"SeriesId\", \"Episodes\".\"SeasonNumber\") AS \"S\""
        );
        let mut ep_query = sqlx::query_scalar::<_, Option<String>>(sqlx::AssertSqlSafe(ep_sql))
            .bind(DbDateTime(now));
        if let Some(id) = series_id {
            ep_query = ep_query.bind(id);
        }

        let file_sql = format!(
            "SELECT json_group_array(json_array(SeriesId, SeasonNumber, SizeOnDisk, \
             ReleaseGroupsString, ReleaseTypesString, EpisodeFileQualitiesString)) FROM \
             ({FILES_SELECT} {file_where} {GROUP_BY}) AS \"F\""
        );
        let mut file_query = sqlx::query_scalar::<_, Option<String>>(sqlx::AssertSqlSafe(file_sql));
        if let Some(id) = series_id {
            file_query = file_query.bind(id);
        }
        let (ep_json, file_json) = tokio::try_join!(
            ep_query.fetch_one(&self.pool),
            file_query.fetch_one(&self.pool)
        )?;
        let ep_rows: Vec<EpisodeStatsJson> = parse_rows(ep_json.as_deref())?;
        let file_rows: Vec<FileStatsJson> = parse_rows(file_json.as_deref())?;

        let mut files: HashMap<(i32, i32), FileStats> = HashMap::new();
        for (series_id, season_number, size, groups, types, qualities) in file_rows {
            files.insert(
                (series_id, season_number),
                FileStats {
                    size_on_disk: size.unwrap_or(0),
                    release_groups: groups.map(JsonText::into_string),
                    release_types: types.map(JsonText::into_string),
                    qualities: qualities.map(JsonText::into_string),
                },
            );
        }

        let mut out = Vec::with_capacity(ep_rows.len());
        for (
            series_id,
            season_number,
            total,
            available,
            count,
            file_count,
            monitored,
            next,
            previous,
            last,
        ) in ep_rows
        {
            let mut row = SeasonStatisticsRow {
                series_id,
                season_number,
                next_airing_string: next.map(JsonText::into_string),
                previous_airing_string: previous.map(JsonText::into_string),
                last_aired_string: last.map(JsonText::into_string),
                episode_file_count: file_count.unwrap_or(0),
                episode_count: count.unwrap_or(0),
                available_episode_count: available.unwrap_or(0),
                total_episode_count: total.unwrap_or(0),
                monitored_episode_count: monitored.unwrap_or(0),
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
