//! `AutoTagging` (`AutoTagging/AutoTaggingRepository.cs`).
//!
//! `Specifications` uses the same `[{"type", "body"}]` wrapper as custom
//! formats (upstream `AutoTaggingSpecificationConverter`), see
//! [`SpecificationRow`]; `Tags` is a JSON int array.

use std::collections::BTreeSet;

use sqlx::sqlite::SqliteRow;

use super::crud::{col, json_col, json_or_default, json_value, Entity, Repository, SqlValue};
use super::custom_formats::SpecificationRow;
use crate::error::DbResult;

/// One `AutoTagging` row (upstream model `AutoTag`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AutoTagRow {
    pub id: i32,
    pub name: String,
    pub specifications: Vec<SpecificationRow>,
    pub remove_tags_automatically: bool,
    pub tags: BTreeSet<i32>,
}

impl Entity for AutoTagRow {
    const TABLE: &'static str = "AutoTagging";
    const COLUMNS: &'static [&'static str] =
        &["Name", "Specifications", "RemoveTagsAutomatically", "Tags"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(&self.name),
            json_value(&self.specifications, "AutoTagging.Specifications")?,
            SqlValue::from(self.remove_tags_automatically),
            json_value(&self.tags, "AutoTagging.Tags")?,
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(AutoTagRow {
            id: col(row, "Id")?,
            name: col(row, "Name")?,
            specifications: json_col(row, "Specifications")?,
            remove_tags_automatically: col(row, "RemoveTagsAutomatically")?,
            tags: json_or_default(row, "Tags")?,
        })
    }
}

/// Repository over `AutoTagging`.
pub type AutoTaggingRepository = Repository<AutoTagRow>;

impl Repository<AutoTagRow> {
    /// The rule named `name` (exact match; the column is unique).
    pub async fn find_by_name(&self, name: &str) -> DbResult<Option<AutoTagRow>> {
        let mut rows = self
            .fetch_where("\"Name\" = ?", vec![SqlValue::from(name)])
            .await?;
        Ok(rows.pop())
    }
}
