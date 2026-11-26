//! `CustomFormats` (`CustomFormats/CustomFormatRepository.cs`).
//!
//! `Specifications` is upstream's polymorphic list, written by
//! `CustomFormatSpecificationListConverter` as
//! `[{"type": "ReleaseTitleSpecification", "body": {...}}]`. The wrapper is a
//! fixed shape and typed ([`SpecificationRow`]; upstream's reader requires
//! `type` before `body`, which the struct's field order guarantees); the
//! `body` belongs to the domain layer and stays raw JSON.

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;

use super::crud::{col, json_col, json_value, Entity, Repository, SqlValue};
use crate::error::DbResult;

/// One element of a `Specifications` column (`CustomFormats` and
/// `AutoTagging`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecificationRow {
    /// C# class name of the specification, e.g. `ReleaseTitleSpecification`
    /// (resolved in `NzbDrone.Core.CustomFormats` or
    /// `NzbDrone.Core.AutoTagging.Specifications`).
    #[serde(rename = "type", alias = "Type")]
    pub type_name: String,
    /// The specification object (camelCase properties: `name`, `negate`,
    /// `required`, `value`, ... as upstream serialises the runtime type).
    #[serde(alias = "Body")]
    pub body: serde_json::Value,
}

/// One `CustomFormats` row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CustomFormatRow {
    pub id: i32,
    pub name: String,
    pub include_custom_format_when_renaming: bool,
    pub specifications: Vec<SpecificationRow>,
}

impl Entity for CustomFormatRow {
    const TABLE: &'static str = "CustomFormats";
    const COLUMNS: &'static [&'static str] =
        &["Name", "IncludeCustomFormatWhenRenaming", "Specifications"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(&self.name),
            SqlValue::from(self.include_custom_format_when_renaming),
            json_value(&self.specifications, "CustomFormats.Specifications")?,
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(CustomFormatRow {
            id: col(row, "Id")?,
            name: col(row, "Name")?,
            include_custom_format_when_renaming: col(row, "IncludeCustomFormatWhenRenaming")?,
            specifications: json_col(row, "Specifications")?,
        })
    }
}

/// Repository over `CustomFormats`.
pub type CustomFormatRepository = Repository<CustomFormatRow>;

impl Repository<CustomFormatRow> {
    /// The format named `name` (exact match; the column is unique).
    pub async fn find_by_name(&self, name: &str) -> DbResult<Option<CustomFormatRow>> {
        let mut rows = self
            .fetch_where("\"Name\" = ?", vec![SqlValue::from(name)])
            .await?;
        Ok(rows.pop())
    }

    /// Ids of every custom format (to resolve `QualityProfiles.FormatItems`).
    pub async fn all_ids(&self) -> DbResult<Vec<i32>> {
        Ok(
            sqlx::query_scalar("SELECT \"Id\" FROM \"CustomFormats\" ORDER BY \"Id\"")
                .fetch_all(self.pool())
                .await?,
        )
    }

    /// Ids of quality profiles whose `FormatItems` reference the format
    /// (whatever the score). Upstream removes the format from these profiles
    /// before deleting it (`CustomFormatDeletedEvent`).
    pub async fn quality_profile_ids_using(&self, format_id: i32) -> DbResult<Vec<i32>> {
        Ok(sqlx::query_scalar(
            "SELECT q.\"Id\" FROM \"QualityProfiles\" q \
             WHERE EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(q.\"FormatItems\") \
                                THEN q.\"FormatItems\" ELSE '[]' END) j \
                           WHERE json_extract(j.value, '$.format') = ?) \
             ORDER BY q.\"Id\"",
        )
        .bind(format_id)
        .fetch_all(self.pool())
        .await?)
    }

    /// Ids of quality profiles that give the format a non-zero score.
    pub async fn quality_profile_ids_scoring(&self, format_id: i32) -> DbResult<Vec<i32>> {
        Ok(sqlx::query_scalar(
            "SELECT q.\"Id\" FROM \"QualityProfiles\" q \
             WHERE EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(q.\"FormatItems\") \
                                THEN q.\"FormatItems\" ELSE '[]' END) j \
                           WHERE json_extract(j.value, '$.format') = ? \
                             AND COALESCE(json_extract(j.value, '$.score'), 0) <> 0) \
             ORDER BY q.\"Id\"",
        )
        .bind(format_id)
        .fetch_all(self.pool())
        .await?)
    }

    /// Whether any quality profile references the format.
    pub async fn is_in_use(&self, format_id: i32) -> DbResult<bool> {
        Ok(!self.quality_profile_ids_using(format_id).await?.is_empty())
    }
}
