//! Series, episodes, episode files, history, blocklist and related tables.
//!
//! Each repository is a [`Repository<Row>`](Repository) alias: the generic
//! part ports upstream's `BasicRepository<T>` (`all`, `count`, `find`, `get`,
//! `get_many`, `insert`, `insert_many`, `update`, `update_many`, `upsert`,
//! `set_fields`, `delete`, `delete_many`, `purge`, `get_paged`) and each
//! alias adds the queries of the matching upstream repository class.
//!
//! # Row types
//!
//! Rows are plain structs (`SeriesRow`, `EpisodeRow`, …) with one field per
//! upstream column: scalars as Rust primitives, date-times as
//! `DateTime<Utc>` (stored as upstream's `yyyy-MM-dd HH:mm:ss.fffffffZ`),
//! upstream enums as their `i32` values, booleans as `bool` (0/1). Columns
//! that are nullable in SQL but non-nullable in upstream's model read NULL as
//! the type's default, as Dapper does.
//!
//! Embedded JSON documents:
//!
//! * typed: `QualityModel` ([`QualityModel`], written in upstream's
//!   property order because queries match on its text), language lists and
//!   id lists/sets (`Json<Vec<i32>>`, `Json<BTreeSet<i32>>`), string lists
//!   ([`StringList`](crate::encoding::StringList)), and the `Data`
//!   dictionaries ([`StringDictionary`]);
//! * `serde_json::Value` (shape owned by `sonarr-core`): images, seasons,
//!   actors, ratings, `AddOptions`, `SeasonTypes`, `MediaInfo`,
//!   `ReleaseInfo`, `ParsedEpisodeInfo`, `PendingReleaseAdditionalInfo`.
//!   These are written indented like upstream, but with object keys in
//!   alphabetical order (upstream reads properties by name, so either order
//!   works).
//!
//! IDs are plain `i32` here; `sonarr-core` wraps them in its ID newtypes.

mod blocklist;
pub(crate) mod common;
mod downloads;
mod episode_files;
mod episodes;
mod extra_files;
mod history;
mod scene_mappings;
mod series;
mod statistics;

use sqlx::SqlitePool;

pub use blocklist::{BlocklistFilter, BlocklistRepository, BlocklistRow, BlocklistWithSeries};
pub use common::{
    select_list, ColumnValue, MediaRow, Page, PagingSpec, QualityModel, Repository, Revision,
    Scalar, SortDirection, SqliteQuery,
};
pub use downloads::{
    DownloadHistoryRepository, DownloadHistoryRow, PendingReleaseRepository, PendingReleaseRow,
};
pub use episode_files::{EpisodeFileRepository, EpisodeFileRow};
pub use episodes::{
    CutoffUnmetFilter, EpisodeRepository, EpisodeRow, EpisodeWithSeries, EpisodeWithSeriesAndFile,
    MissingFilter, MonitorSelection, MonitoredFilter, QualitiesBelowCutoff,
};
pub use extra_files::{
    ExtraFileRepository, ExtraFileRow, MetadataFileRepository, MetadataFileRow,
    SubtitleFileRepository, SubtitleFileRow,
};
pub use history::{
    HistoryFilter, HistoryRepository, HistoryRow, HistoryWithRelations, StringDictionary,
};
pub use scene_mappings::{SceneMappingRepository, SceneMappingRow};
pub use series::{SeriesRepository, SeriesRow, SeriesTranslationRepository, SeriesTranslationRow};
pub use statistics::{SeasonStatisticsRow, SeriesStatisticsRepository};

use crate::error::DbResult;

/// Tables holding rows of a series, deleted together with it.
const SERIES_CHILD_TABLES: &[&str] = &[
    "Episodes",
    "EpisodeFiles",
    "History",
    "Blocklist",
    "DownloadHistory",
    "PendingReleases",
    "ExtraFiles",
    "SubtitleFiles",
    "MetadataFiles",
    "SeriesTranslations",
];

/// Delete series and everything upstream's `SeriesDeletedEvent` handlers
/// delete with them (episodes, episode files, history, blocklist, download
/// history, pending releases, extra/subtitle/metadata files and
/// translations), in one transaction. Files on disk, import list
/// exclusions and media covers are the caller's business.
pub async fn delete_series_cascade(pool: &SqlitePool, series_ids: &[i32]) -> DbResult<()> {
    if series_ids.is_empty() {
        return Ok(());
    }
    let ids = common::id_array(series_ids);
    let mut tx = pool.begin().await?;
    for table in SERIES_CHILD_TABLES {
        let sql = format!(
            "DELETE FROM \"{table}\" WHERE \"SeriesId\" IN (SELECT value FROM json_each(?))"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(ids.clone())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM \"Series\" WHERE \"Id\" IN (SELECT value FROM json_each(?))")
        .bind(ids)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
