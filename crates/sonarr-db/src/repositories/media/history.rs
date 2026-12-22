//! `History` (upstream `History/HistoryRepository.cs`).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use sqlx::Row;

use super::common::{
    id_array, int_list, media_row, quality_like, quality_rank_join, resolve_sort, select_list,
    where_clause, MediaRow, Page, PagingSpec, QualityModel, Repository, SortDirection, SortTable,
    SqliteQuery,
};
use super::episodes::EpisodeRow;
use super::series::SeriesRow;
use crate::encoding::{DbDateTime, Json};
use crate::error::DbResult;

/// `Dictionary<string, string>` columns (`History.Data`, `DownloadHistory.Data`).
/// Values are optional because upstream writes `null` dictionary values.
pub type StringDictionary = BTreeMap<String, Option<String>>;

media_row! {
    /// A `History` row (upstream `History/EpisodeHistory.cs`).
    pub struct HistoryRow in "History" as "EpisodeHistory" {
        "EpisodeId" => episode_id: i32,
        "SeriesId" => series_id: i32,
        "SourceTitle" => source_title: String,
        "Date" => date: DateTime<Utc>,
        "Quality" => quality: Json<QualityModel>,
        /// Event data (camelCase keys, e.g. `indexer`, `downloadClient`).
        "Data" => data: Json<StringDictionary>,
        /// `EpisodeHistoryEventType`: Unknown=0, Grabbed=1, SeriesFolderImported=2,
        /// DownloadFolderImported=3, DownloadFailed=4, EpisodeFileDeleted=5,
        /// EpisodeFileRenamed=6, DownloadIgnored=7.
        "EventType" => event_type: i32,
        "DownloadId" => download_id: Option<String>,
        /// Language ids.
        "Languages" => languages: Json<Vec<i32>>,
    }
}

/// `History` repository.
pub type HistoryRepository = Repository<HistoryRow>;

/// A history row with its series and episode.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryWithRelations {
    pub history: HistoryRow,
    pub series: SeriesRow,
    pub episode: EpisodeRow,
}

/// Filters of the paged history query (`HistoryController` + `GetPaged`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryFilter {
    /// Event types (empty = any).
    pub event_types: Vec<i32>,
    pub episode_id: Option<i32>,
    pub download_id: Option<String>,
    /// Series ids (empty = any).
    pub series_ids: Vec<i32>,
    /// Language ids (empty = any).
    pub languages: Vec<i32>,
    /// Quality ids (empty = any).
    pub qualities: Vec<i32>,
}

const H: &str = "h_";
const S: &str = "s_";
const E: &str = "e_";

const JOINS: &str = "JOIN \"Series\" ON \"History\".\"SeriesId\" = \"Series\".\"Id\" \
                     JOIN \"Episodes\" ON \"History\".\"EpisodeId\" = \"Episodes\".\"Id\"";

fn joined_select() -> String {
    format!(
        "{}, {}, {}",
        select_list::<HistoryRow>(Some(H)),
        select_list::<SeriesRow>(Some(S)),
        select_list::<EpisodeRow>(Some(E))
    )
}

fn decode_joined(row: &sqlx::sqlite::SqliteRow) -> Result<HistoryWithRelations, sqlx::Error> {
    Ok(HistoryWithRelations {
        history: HistoryRow::from_row_prefixed(row, H)?,
        series: SeriesRow::from_row_prefixed(row, S)?,
        episode: EpisodeRow::from_row_prefixed(row, E)?,
    })
}

/// Upstream's four `LIKE` patterns matching a language id in an indented
/// JSON array (middle element, last element with CR or LF, single element).
fn language_clause(languages: &[i32]) -> String {
    let col = "\"History\".\"Languages\"";
    let clauses: Vec<String> = languages
        .iter()
        .flat_map(|l| {
            [
                format!("{col} LIKE '[% {l},%]'"),
                format!("{col} LIKE '[% {l}' || CHAR(13) || '%]'"),
                format!("{col} LIKE '[% {l}' || CHAR(10) || '%]'"),
                format!("{col} LIKE '[{l}]'"),
            ]
        })
        .collect();
    format!("(({}))", clauses.join(" OR "))
}

fn sort_by_date_desc(rows: &mut [HistoryRow]) {
    rows.sort_by_key(|r| std::cmp::Reverse(r.date));
}

impl HistoryRepository {
    /// `MostRecentForEpisode`.
    pub async fn most_recent_for_episode(&self, episode_id: i32) -> DbResult<Option<HistoryRow>> {
        let mut rows = self.find_by_episode_id(episode_id).await?;
        Ok(if rows.is_empty() {
            None
        } else {
            Some(rows.remove(0))
        })
    }

    /// `FindByEpisodeId`, newest first.
    pub async fn find_by_episode_id(&self, episode_id: i32) -> DbResult<Vec<HistoryRow>> {
        let mut rows = self
            .query_where("\"History\".\"EpisodeId\" = ?", |q| q.bind(episode_id))
            .await?;
        sort_by_date_desc(&mut rows);
        Ok(rows)
    }

    /// `MostRecentForDownloadId`.
    pub async fn most_recent_for_download_id(
        &self,
        download_id: &str,
    ) -> DbResult<Option<HistoryRow>> {
        let mut rows = self.find_by_download_id(download_id).await?;
        sort_by_date_desc(&mut rows);
        Ok(if rows.is_empty() {
            None
        } else {
            Some(rows.remove(0))
        })
    }

    /// `FindByDownloadId` (stored order).
    pub async fn find_by_download_id(&self, download_id: &str) -> DbResult<Vec<HistoryRow>> {
        let id = download_id.to_owned();
        self.query_where("\"History\".\"DownloadId\" = ?", |q| q.bind(id))
            .await
    }

    async fn joined_query(
        &self,
        clause: &str,
        bind_id: i32,
        bind_second: Option<i32>,
        event_type: Option<i32>,
    ) -> DbResult<Vec<HistoryWithRelations>> {
        let mut parts = vec![clause.to_owned()];
        if event_type.is_some() {
            parts.push("\"History\".\"EventType\" = ?".to_owned());
        }
        let sql = format!(
            "SELECT {} FROM \"History\" {JOINS} {} ORDER BY \"History\".\"Date\" DESC",
            joined_select(),
            where_clause(&parts)
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(bind_id);
        if let Some(second) = bind_second {
            q = q.bind(second);
        }
        if let Some(e) = event_type {
            q = q.bind(e);
        }
        let rows = q.fetch_all(&self.pool).await?;
        let mut out = rows
            .iter()
            .map(decode_joined)
            .collect::<Result<Vec<_>, _>>()?;
        out.sort_by_key(|r| std::cmp::Reverse(r.history.date));
        Ok(out)
    }

    /// `GetBySeries`: the series' history (with existing series and
    /// episode), newest first.
    pub async fn get_by_series(
        &self,
        series_id: i32,
        event_type: Option<i32>,
    ) -> DbResult<Vec<HistoryWithRelations>> {
        self.joined_query("\"History\".\"SeriesId\" = ?", series_id, None, event_type)
            .await
    }

    /// `GetBySeason`, newest first.
    pub async fn get_by_season(
        &self,
        series_id: i32,
        season_number: i32,
        event_type: Option<i32>,
    ) -> DbResult<Vec<HistoryWithRelations>> {
        self.joined_query(
            "\"History\".\"SeriesId\" = ? AND \"Episodes\".\"SeasonNumber\" = ?",
            series_id,
            Some(season_number),
            event_type,
        )
        .await
    }

    /// `GetByEpisode`, newest first.
    pub async fn get_by_episode(
        &self,
        episode_id: i32,
        event_type: Option<i32>,
    ) -> DbResult<Vec<HistoryWithRelations>> {
        self.joined_query(
            "\"History\".\"EpisodeId\" = ?",
            episode_id,
            None,
            event_type,
        )
        .await
    }

    /// `FindDownloadHistory`: grabbed, failed and download-folder-imported
    /// events of the series with this quality.
    ///
    /// Upstream compares the serialised `QualityModel` text; this compares
    /// the quality id and revision (version, real) instead, which is what
    /// `QualityModel` equality means and does not depend on JSON layout.
    pub async fn find_download_history(
        &self,
        series_id: i32,
        quality: &QualityModel,
    ) -> DbResult<Vec<HistoryRow>> {
        let q = *quality;
        self.query_where(
            "\"History\".\"SeriesId\" = ? \
             AND json_extract(\"History\".\"Quality\", '$.quality') = ? \
             AND COALESCE(json_extract(\"History\".\"Quality\", '$.revision.version'), 1) = ? \
             AND COALESCE(json_extract(\"History\".\"Quality\", '$.revision.real'), 0) = ? \
             AND \"History\".\"EventType\" IN (1, 4, 3)",
            |b| {
                b.bind(series_id)
                    .bind(q.quality)
                    .bind(q.revision.version)
                    .bind(q.revision.real)
            },
        )
        .await
    }

    /// `DeleteForSeries`.
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }

    /// `Since`: history at or after `date`, oldest first.
    pub async fn since(
        &self,
        date: DateTime<Utc>,
        event_type: Option<i32>,
    ) -> DbResult<Vec<HistoryWithRelations>> {
        let mut parts = vec!["\"History\".\"Date\" >= ?".to_owned()];
        if event_type.is_some() {
            parts.push("\"History\".\"EventType\" = ?".to_owned());
        }
        let sql = format!(
            "SELECT {} FROM \"History\" {JOINS} {}",
            joined_select(),
            where_clause(&parts)
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(DbDateTime(date));
        if let Some(e) = event_type {
            q = q.bind(e);
        }
        let rows = q.fetch_all(&self.pool).await?;
        let mut out = rows
            .iter()
            .map(decode_joined)
            .collect::<Result<Vec<_>, _>>()?;
        out.sort_by_key(|r| r.history.date);
        Ok(out)
    }

    /// Paged history joined to series and episodes (`GetPaged` with the
    /// `HistoryController` filters). The sort key `quality` sorts by the
    /// series' quality profile rank.
    pub async fn get_paged_filtered(
        &self,
        spec: &PagingSpec,
        filter: &HistoryFilter,
    ) -> DbResult<Page<HistoryWithRelations>> {
        let mut parts = Vec::new();
        if !filter.languages.is_empty() {
            parts.push(language_clause(&filter.languages));
        }
        if !filter.qualities.is_empty() {
            let q: Vec<String> = filter
                .qualities
                .iter()
                .map(|id| quality_like("\"History\".\"Quality\"", *id))
                .collect();
            parts.push(format!("(({}))", q.join(" OR ")));
        }
        if !filter.event_types.is_empty() {
            parts.push(format!(
                "\"History\".\"EventType\" IN ({})",
                int_list(filter.event_types.iter().copied())
            ));
        }
        if filter.episode_id.is_some() {
            parts.push("\"History\".\"EpisodeId\" = ?".to_owned());
        }
        if filter.download_id.is_some() {
            parts.push("\"History\".\"DownloadId\" = ?".to_owned());
        }
        if !filter.series_ids.is_empty() {
            parts.push("\"History\".\"SeriesId\" IN (SELECT value FROM json_each(?))".to_owned());
        }

        let sorting_by_quality = spec
            .sort_key
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("quality"));
        let rank_join = if sorting_by_quality {
            quality_rank_join("\"History\".\"Quality\"")
        } else {
            String::new()
        };
        let from = format!(
            "FROM \"History\" {JOINS} {rank_join} {}",
            where_clause(&parts)
        );
        let (order_clause, sort_key) = if sorting_by_quality {
            let dir = if spec.sort_direction == SortDirection::Descending {
                "DESC"
            } else {
                "ASC"
            };
            (
                format!("COALESCE(\"r\".\"Score\", -1) {dir}"),
                spec.sort_key.clone().unwrap_or_default(),
            )
        } else {
            let tables = [
                SortTable::of::<HistoryRow>(),
                SortTable::of::<SeriesRow>(),
                SortTable::of::<EpisodeRow>(),
            ];
            let order = resolve_sort(spec, "History", &tables)?;
            (order.clause, order.key)
        };

        fn bind<'q>(sql: &'q str, filter: &HistoryFilter) -> SqliteQuery<'q> {
            let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
            if let Some(id) = filter.episode_id {
                q = q.bind(id);
            }
            if let Some(d) = &filter.download_id {
                q = q.bind(d.clone());
            }
            if !filter.series_ids.is_empty() {
                q = q.bind(id_array(&filter.series_ids));
            }
            q
        }

        let sql = format!(
            "SELECT {} {from} ORDER BY {order_clause} {}",
            joined_select(),
            spec.limit_offset()
        );
        let rows = bind(&sql, filter).fetch_all(&self.pool).await?;
        let records = rows
            .iter()
            .map(decode_joined)
            .collect::<Result<Vec<_>, _>>()?;

        let count_sql = format!(
            "SELECT COUNT(*) FROM (SELECT {} {from}) AS \"Inner\"",
            select_list::<HistoryRow>(None)
        );
        let total: i64 = bind(&count_sql, filter)
            .fetch_one(&self.pool)
            .await?
            .try_get(0)?;
        Ok(spec.page_of(sort_key, records, total))
    }
}
