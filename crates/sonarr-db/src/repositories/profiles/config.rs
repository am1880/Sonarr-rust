//! `Config`: upstream's key/value settings table
//! (`Configuration/ConfigRepository.cs`).
//!
//! Keys are always stored lower-case: upstream's `Config.Key` setter calls
//! `ToLowerInvariant()`, so every write path here lower-cases too, and
//! lookups lower-case the requested key (as upstream's `ConfigService` does
//! before calling the repository). Values are free text; upstream writes
//! booleans as `True`/`False` and numbers in invariant culture, but the
//! encoding of each setting belongs to the domain layer.

use std::collections::BTreeMap;

use sqlx::sqlite::SqliteRow;

use super::crud::{col, Entity, Repository, SqlValue};
use crate::error::DbResult;

/// One `Config` row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConfigRow {
    pub id: i32,
    /// Lower-cased on write.
    pub key: String,
    pub value: String,
}

impl ConfigRow {
    /// A new (not yet inserted) setting.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        ConfigRow {
            id: 0,
            key: key.into(),
            value: value.into(),
        }
    }
}

impl Entity for ConfigRow {
    const TABLE: &'static str = "Config";
    const COLUMNS: &'static [&'static str] = &["Key", "Value"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(normalise_key(&self.key)),
            SqlValue::from(&self.value),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(ConfigRow {
            id: col(row, "Id")?,
            key: col(row, "Key")?,
            value: col(row, "Value")?,
        })
    }
}

/// Repository over `Config`.
pub type ConfigRepository = Repository<ConfigRow>;

fn normalise_key(key: &str) -> String {
    key.to_lowercase()
}

impl Repository<ConfigRow> {
    /// The setting stored under `key` (case-insensitive), if any.
    pub async fn get_by_key(&self, key: &str) -> DbResult<Option<ConfigRow>> {
        let mut rows = self
            .fetch_where("\"Key\" = ?", vec![SqlValue::from(normalise_key(key))])
            .await?;
        Ok(rows.pop())
    }

    /// The value stored under `key`, if any.
    pub async fn get_value(&self, key: &str) -> DbResult<Option<String>> {
        Ok(self.get_by_key(key).await?.map(|row| row.value))
    }

    /// Insert or replace the value stored under `key` (upstream
    /// `ConfigRepository.Upsert`). Returns the stored row.
    pub async fn upsert_value(&self, key: &str, value: &str) -> DbResult<ConfigRow> {
        match self.get_by_key(key).await? {
            None => self.insert(ConfigRow::new(normalise_key(key), value)).await,
            Some(mut row) => {
                row.value = value.to_owned();
                self.update(&row).await?;
                Ok(row)
            }
        }
    }

    /// Upsert several settings in one transaction (upstream
    /// `ConfigService.SaveConfigDictionary` calls `Upsert` per changed key).
    pub async fn upsert_values(&self, values: &BTreeMap<String, String>) -> DbResult<()> {
        let mut tx = self.pool().begin().await?;
        for (key, value) in values {
            sqlx::query(
                "INSERT INTO \"Config\" (\"Key\", \"Value\") VALUES (?, ?) \
                 ON CONFLICT (\"Key\") DO UPDATE SET \"Value\" = excluded.\"Value\"",
            )
            .bind(normalise_key(key))
            .bind(value)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Every setting as a `key -> value` map (upstream `ConfigService.AllWithDefaults`
    /// starts from this).
    pub async fn all_as_map(&self) -> DbResult<BTreeMap<String, String>> {
        Ok(self
            .all()
            .await?
            .into_iter()
            .map(|row| (row.key, row.value))
            .collect())
    }

    /// Delete the setting stored under `key`, if any.
    pub async fn delete_key(&self, key: &str) -> DbResult<()> {
        sqlx::query("DELETE FROM \"Config\" WHERE \"Key\" = ?")
            .bind(normalise_key(key))
            .execute(self.pool())
            .await?;
        Ok(())
    }
}
