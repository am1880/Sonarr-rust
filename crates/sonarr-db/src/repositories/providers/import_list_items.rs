//! `ImportListItems` (upstream `ImportLists/ImportListItems/ImportListItemRepository.cs`).

use chrono::{DateTime, Utc};

use super::base::{table_row, IntOrZero, Plain, Repository, UtcOpt};
use crate::error::DbResult;

/// A row of `ImportListItems` (upstream `ImportListItemInfo`; `ImportList`
/// and `Seasons` are not persisted).
///
/// `Year`, `TmdbId`, `MalId` and `AniListId` are C# `int`s in nullable
/// columns: NULL reads as 0 and they are always written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportListItemRow {
    pub id: i32,
    pub import_list_id: i32,
    pub title: String,
    pub tvdb_id: i32,
    pub year: i32,
    pub tmdb_id: i32,
    pub imdb_id: Option<String>,
    pub mal_id: i32,
    pub ani_list_id: i32,
    /// Upstream writes `0001-01-01 00:00:00Z` (`DateTime.MinValue`) when the
    /// list gave no date.
    pub release_date: Option<DateTime<Utc>>,
}

table_row!(ImportListItemRow, "ImportListItems", {
    import_list_id: "ImportListId" => Plain,
    title: "Title" => Plain,
    tvdb_id: "TvdbId" => Plain,
    year: "Year" => IntOrZero,
    tmdb_id: "TmdbId" => IntOrZero,
    imdb_id: "ImdbId" => Plain,
    mal_id: "MalId" => IntOrZero,
    ani_list_id: "AniListId" => IntOrZero,
    release_date: "ReleaseDate" => UtcOpt,
});

/// Upstream `ImportListItemRepository`.
pub type ImportListItemRepository = Repository<ImportListItemRow>;

impl Repository<ImportListItemRow> {
    /// Items of any of these lists, by id (upstream `GetAllForLists`).
    pub async fn get_all_for_lists(&self, list_ids: &[i32]) -> DbResult<Vec<ImportListItemRow>> {
        self.find_by_int_column("ImportListId", list_ids).await
    }

    /// Delete the items of these lists; returns the number deleted.
    pub async fn delete_for_lists(&self, list_ids: &[i32]) -> DbResult<u64> {
        self.delete_by_int_column("ImportListId", list_ids).await
    }
}
