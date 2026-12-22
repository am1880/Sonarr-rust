//! `Blocklist` (upstream `Blocklisting/BlocklistRepository.cs`).

use chrono::{DateTime, Utc};
use sqlx::Row;

use super::common::{
    id_array, int_list, media_row, quality_rank_join, resolve_sort, select_list, where_clause,
    MediaRow, Page, PagingSpec, QualityModel, Repository, SortDirection, SortTable, SqliteQuery,
};
use super::series::SeriesRow;
use crate::encoding::Json;
use crate::error::DbResult;

media_row! {
    /// A `Blocklist` row (upstream `Blocklisting/Blocklist.cs`).
    pub struct BlocklistRow in "Blocklist" as "Blocklist" {
        "SeriesId" => series_id: i32,
        "EpisodeIds" => episode_ids: Json<Vec<i32>>,
        "SourceTitle" => source_title: String,
        "Quality" => quality: Json<QualityModel>,
        "Date" => date: DateTime<Utc>,
        "PublishedDate" => published_date: Option<DateTime<Utc>>,
        "Size" => size: Option<i64>,
        /// `DownloadProtocol`: Unknown=0, Usenet=1, Torrent=2.
        "Protocol" => protocol: i32,
        "Indexer" => indexer: Option<String>,
        "Message" => message: Option<String>,
        "TorrentInfoHash" => torrent_info_hash: Option<String>,
        /// Language ids.
        "Languages" => languages: Json<Vec<i32>>,
        /// `IndexerFlags` bit set.
        "IndexerFlags" => indexer_flags: i32,
        /// `ReleaseType`.
        "ReleaseType" => release_type: i32,
        "Source" => source: Option<String>,
    }
}

/// `Blocklist` repository.
pub type BlocklistRepository = Repository<BlocklistRow>;

/// A blocklist row with its series.
#[derive(Debug, Clone, PartialEq)]
pub struct BlocklistWithSeries {
    pub blocklist: BlocklistRow,
    pub series: SeriesRow,
}

/// Filters of the paged blocklist (`BlocklistController`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BlocklistFilter {
    /// Series ids (empty = any).
    pub series_ids: Vec<i32>,
    /// `DownloadProtocol` values (empty = any).
    pub protocols: Vec<i32>,
}

const B: &str = "b_";
const S: &str = "s_";

impl BlocklistRepository {
    /// `BlocklistedByTitle`: the series' entries whose source title contains
    /// `source_title` (SQL `LIKE`, as upstream: case-insensitive for ASCII).
    pub async fn blocklisted_by_title(
        &self,
        series_id: i32,
        source_title: &str,
    ) -> DbResult<Vec<BlocklistRow>> {
        let t = source_title.to_owned();
        self.query_where(
            "\"Blocklist\".\"SeriesId\" = ? AND (\"Blocklist\".\"SourceTitle\" LIKE '%' || ? || '%')",
            |q| q.bind(series_id).bind(t),
        )
        .await
    }

    /// `BlocklistedByTorrentInfoHash`.
    pub async fn blocklisted_by_torrent_info_hash(
        &self,
        series_id: i32,
        torrent_info_hash: &str,
    ) -> DbResult<Vec<BlocklistRow>> {
        let h = torrent_info_hash.to_owned();
        self.query_where(
            "\"Blocklist\".\"SeriesId\" = ? AND (\"Blocklist\".\"TorrentInfoHash\" LIKE '%' || ? || '%')",
            |q| q.bind(series_id).bind(h),
        )
        .await
    }

    /// `BlocklistedBySeries`.
    pub async fn blocklisted_by_series(&self, series_id: i32) -> DbResult<Vec<BlocklistRow>> {
        self.query_where("\"Blocklist\".\"SeriesId\" = ?", |q| q.bind(series_id))
            .await
    }

    /// `DeleteForSeriesIds`.
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> DbResult<()> {
        self.delete_for_series_ids(series_ids).await?;
        Ok(())
    }

    /// Paged blocklist joined to series (`GetPaged` override). The sort key
    /// `quality` sorts by the series' quality profile rank.
    pub async fn get_paged_filtered(
        &self,
        spec: &PagingSpec,
        filter: &BlocklistFilter,
    ) -> DbResult<Page<BlocklistWithSeries>> {
        let mut parts = Vec::new();
        if !filter.series_ids.is_empty() {
            parts.push("\"Blocklist\".\"SeriesId\" IN (SELECT value FROM json_each(?))".to_owned());
        }
        if !filter.protocols.is_empty() {
            parts.push(format!(
                "\"Blocklist\".\"Protocol\" IN ({})",
                int_list(filter.protocols.iter().copied())
            ));
        }
        let sorting_by_quality = spec
            .sort_key
            .as_deref()
            .is_some_and(|k| k.eq_ignore_ascii_case("quality"));
        let rank_join = if sorting_by_quality {
            quality_rank_join("\"Blocklist\".\"Quality\"")
        } else {
            String::new()
        };
        let from = format!(
            "FROM \"Blocklist\" JOIN \"Series\" ON \"Blocklist\".\"SeriesId\" = \"Series\".\"Id\" \
             {rank_join} {}",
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
                SortTable::of::<BlocklistRow>(),
                SortTable::of::<SeriesRow>(),
            ];
            let order = resolve_sort(spec, "Blocklist", &tables)?;
            (order.clause, order.key)
        };
        fn bind<'q>(sql: &'q str, filter: &BlocklistFilter) -> SqliteQuery<'q> {
            let q = sqlx::query(sqlx::AssertSqlSafe(sql));
            if filter.series_ids.is_empty() {
                q
            } else {
                q.bind(id_array(&filter.series_ids))
            }
        }

        let sql = format!(
            "SELECT {}, {} {from} ORDER BY {order_clause} {}",
            select_list::<BlocklistRow>(Some(B)),
            select_list::<SeriesRow>(Some(S)),
            spec.limit_offset()
        );
        let rows = bind(&sql, filter).fetch_all(&self.pool).await?;
        let records = rows
            .iter()
            .map(|r| {
                Ok(BlocklistWithSeries {
                    blocklist: BlocklistRow::from_row_prefixed(r, B)?,
                    series: SeriesRow::from_row_prefixed(r, S)?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        let count_sql = format!(
            "SELECT COUNT(*) FROM (SELECT {} {from}) AS \"Inner\"",
            select_list::<BlocklistRow>(None)
        );
        let total: i64 = bind(&count_sql, filter)
            .fetch_one(&self.pool)
            .await?
            .try_get(0)?;
        Ok(spec.page_of(sort_key, records, total))
    }
}
