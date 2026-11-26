//! Small tables with plain scalar columns: `RootFolders`,
//! `RemotePathMappings`, `ImportListExclusions` and `CustomFilters`.

use sqlx::sqlite::SqliteRow;

use super::crud::{col, Entity, Repository, SqlValue};
use crate::error::DbResult;

/// One `RootFolders` row (`RootFolders/RootFolderRepository.cs`). Upstream's
/// `Accessible`, `IsEmpty`, `FreeSpace`, `TotalSpace` and `UnmappedFolders`
/// are computed, not stored.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RootFolderRow {
    pub id: i32,
    pub path: String,
}

impl Entity for RootFolderRow {
    const TABLE: &'static str = "RootFolders";
    const COLUMNS: &'static [&'static str] = &["Path"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![SqlValue::from(&self.path)])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(RootFolderRow {
            id: col(row, "Id")?,
            path: col(row, "Path")?,
        })
    }
}

/// Repository over `RootFolders`.
pub type RootFolderRepository = Repository<RootFolderRow>;

impl Repository<RootFolderRow> {
    /// The root folder with exactly this path (the column is unique; path
    /// normalisation and case rules belong to the caller).
    pub async fn find_by_path(&self, path: &str) -> DbResult<Option<RootFolderRow>> {
        let mut rows = self
            .fetch_where("\"Path\" = ?", vec![SqlValue::from(path)])
            .await?;
        Ok(rows.pop())
    }
}

/// One `RemotePathMappings` row
/// (`RemotePathMappings/RemotePathMappingRepository.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemotePathMappingRow {
    pub id: i32,
    pub host: String,
    pub remote_path: String,
    pub local_path: String,
}

impl Entity for RemotePathMappingRow {
    const TABLE: &'static str = "RemotePathMappings";
    const COLUMNS: &'static [&'static str] = &["Host", "RemotePath", "LocalPath"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(&self.host),
            SqlValue::from(&self.remote_path),
            SqlValue::from(&self.local_path),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(RemotePathMappingRow {
            id: col(row, "Id")?,
            host: col(row, "Host")?,
            remote_path: col(row, "RemotePath")?,
            local_path: col(row, "LocalPath")?,
        })
    }
}

/// Repository over `RemotePathMappings`.
pub type RemotePathMappingRepository = Repository<RemotePathMappingRow>;

/// One `ImportListExclusions` row
/// (`ImportLists/Exclusions/ImportListExclusionRepository.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportListExclusionRow {
    pub id: i32,
    pub tvdb_id: i32,
    pub title: String,
}

impl Entity for ImportListExclusionRow {
    const TABLE: &'static str = "ImportListExclusions";
    const COLUMNS: &'static [&'static str] = &["TvdbId", "Title"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(self.tvdb_id),
            SqlValue::from(&self.title),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(ImportListExclusionRow {
            id: col(row, "Id")?,
            tvdb_id: col(row, "TvdbId")?,
            title: col(row, "Title")?,
        })
    }
}

/// Repository over `ImportListExclusions`.
pub type ImportListExclusionRepository = Repository<ImportListExclusionRow>;

impl Repository<ImportListExclusionRow> {
    /// The exclusion for this TVDB id (upstream `FindByTvdbId`).
    pub async fn find_by_tvdb_id(&self, tvdb_id: i32) -> DbResult<Option<ImportListExclusionRow>> {
        let mut rows = self
            .fetch_where("\"TvdbId\" = ?", vec![SqlValue::from(tvdb_id)])
            .await?;
        Ok(rows.pop())
    }

    /// Exclusions ordered and paged by `Id` (for upstream's paged
    /// `/importlistexclusion/paged` endpoint), with the total count.
    pub async fn page(
        &self,
        page: i64,
        page_size: i64,
    ) -> DbResult<(Vec<ImportListExclusionRow>, i64)> {
        let page = page.max(1);
        let page_size = page_size.max(1);
        let total = self.count().await?;
        let rows = self
            .fetch_where(
                "1 = 1 ORDER BY \"Id\" LIMIT ? OFFSET ?",
                vec![
                    SqlValue::Integer(page_size),
                    SqlValue::Integer((page - 1).saturating_mul(page_size)),
                ],
            )
            .await?;
        Ok((rows, total))
    }
}

/// One `CustomFilters` row (`CustomFilters/CustomFilterRepository.cs`).
/// `Filters` is the frontend's JSON filter list, stored verbatim as text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CustomFilterRow {
    pub id: i32,
    /// The UI section the filter belongs to, e.g. `series` (`Type` column).
    pub filter_type: String,
    pub label: String,
    pub filters: String,
}

impl Entity for CustomFilterRow {
    const TABLE: &'static str = "CustomFilters";
    const COLUMNS: &'static [&'static str] = &["Type", "Label", "Filters"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(&self.filter_type),
            SqlValue::from(&self.label),
            SqlValue::from(&self.filters),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(CustomFilterRow {
            id: col(row, "Id")?,
            filter_type: col(row, "Type")?,
            label: col(row, "Label")?,
            filters: col(row, "Filters")?,
        })
    }
}

/// Repository over `CustomFilters`.
pub type CustomFilterRepository = Repository<CustomFilterRow>;
