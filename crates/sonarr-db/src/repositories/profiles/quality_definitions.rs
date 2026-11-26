//! `QualityDefinitions` (`Qualities/QualityDefinitionRepository.cs`).
//!
//! Only `Quality` (the quality id) and `Title` are persisted at schema 241;
//! `GroupName`, `Weight` and the size limits are computed by upstream (sizes
//! moved into quality-profile items in migration 207). Upstream seeds the
//! table at start-up from `Quality.DefaultQualityDefinitions`;
//! [`QualityDefinitionRepository::insert_missing`] does that with rows the
//! caller supplies.

use std::collections::BTreeSet;

use sqlx::sqlite::SqliteRow;

use super::crud::{col, fetch_where_on, insert_on, Entity, Repository, SqlValue};
use crate::error::DbResult;

/// One `QualityDefinitions` row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QualityDefinitionRow {
    pub id: i32,
    /// Quality id (`Qualities/Quality.cs`).
    pub quality: i32,
    pub title: String,
}

impl Entity for QualityDefinitionRow {
    const TABLE: &'static str = "QualityDefinitions";
    const COLUMNS: &'static [&'static str] = &["Quality", "Title"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(self.quality),
            SqlValue::from(&self.title),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(QualityDefinitionRow {
            id: col(row, "Id")?,
            quality: col(row, "Quality")?,
            title: col(row, "Title")?,
        })
    }
}

/// Repository over `QualityDefinitions`.
pub type QualityDefinitionRepository = Repository<QualityDefinitionRow>;

/// What [`QualityDefinitionRepository::insert_missing`] changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QualityDefinitionSync {
    /// Rows inserted for qualities that had no definition.
    pub inserted: Vec<QualityDefinitionRow>,
    /// Ids of rows deleted because their quality is not in the defaults.
    pub deleted_ids: Vec<i32>,
}

impl Repository<QualityDefinitionRow> {
    /// The definition of quality `quality`, if any.
    pub async fn find_by_quality(&self, quality: i32) -> DbResult<Option<QualityDefinitionRow>> {
        let mut rows = self
            .fetch_where("\"Quality\" = ?", vec![SqlValue::from(quality)])
            .await?;
        Ok(rows.pop())
    }

    /// Port of upstream `QualityDefinitionService.InsertMissingDefinitions`,
    /// in one transaction: insert every row of `defaults` whose quality has
    /// no definition yet, keep existing definitions (and their titles), and
    /// delete definitions of qualities that are not in `defaults`.
    pub async fn insert_missing(
        &self,
        defaults: Vec<QualityDefinitionRow>,
    ) -> DbResult<QualityDefinitionSync> {
        let mut tx = self.pool().begin().await?;
        let existing: Vec<QualityDefinitionRow> =
            fetch_where_on(&mut tx, "1 = 1 ORDER BY \"Id\"", Vec::new()).await?;
        let existing_qualities: BTreeSet<i32> = existing.iter().map(|d| d.quality).collect();
        let wanted: BTreeSet<i32> = defaults.iter().map(|d| d.quality).collect();

        let mut sync = QualityDefinitionSync::default();
        for mut row in defaults {
            if existing_qualities.contains(&row.quality) {
                continue;
            }
            row.id = 0;
            sync.inserted.push(insert_on(&mut tx, row).await?);
        }
        for row in existing.iter().filter(|d| !wanted.contains(&d.quality)) {
            sqlx::query("DELETE FROM \"QualityDefinitions\" WHERE \"Id\" = ?")
                .bind(row.id)
                .execute(&mut *tx)
                .await?;
            sync.deleted_ids.push(row.id);
        }
        tx.commit().await?;
        Ok(sync)
    }
}
