//! `QualityProfiles` (`Profiles/Qualities/QualityProfileRepository.cs`) and
//! `QualityProfileQualityRanks` (`QualityProfileRankRepository.cs`).
//!
//! # `Items`
//!
//! `List<QualityProfileQualityItem>`: a tree whose leaves are qualities and
//! whose inner nodes are groups. Upstream writes each item as
//! `{"id": 1000, "name": "WEB 1080p", "quality": 3, "items": [...],
//! "allowed": true, "minSize": 0, "maxSize": 100, "preferredSize": 95}`
//! with `id` omitted when 0, `name`/`quality`/sizes omitted when null, and
//! `quality` as the integer quality id. The domain layer (sonarr-core) owns
//! that model, so the column is kept as raw JSON values here, preserving any
//! property this crate does not know about.
//!
//! # `FormatItems`
//!
//! `List<ProfileFormatItem>`: `[{"format": <custom format id>, "score": 10}]`,
//! a fixed shape, so it is typed ([`ProfileFormatItemRow`]). Upstream's
//! repository drops items whose custom format no longer exists when it loads
//! a profile; [`QualityProfileRow::retain_known_formats`] does the same once
//! the caller has the set of custom format ids.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;

use super::crud::{
    bool_or_false, col, json_col, json_value, placeholders, real_col, Entity, Repository, SqlValue,
};
use crate::error::DbResult;

/// One entry of `QualityProfiles.FormatItems`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileFormatItemRow {
    /// Custom format id (upstream `CustomFormatIntConverter`).
    #[serde(alias = "Format")]
    pub format: i32,
    #[serde(alias = "Score")]
    pub score: i32,
}

/// One `QualityProfiles` row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QualityProfileRow {
    pub id: i32,
    pub name: String,
    /// NULL reads as `false`.
    pub upgrade_allowed: bool,
    /// Quality id, or a group id (>= 1000) from `items`.
    pub cutoff: i32,
    pub min_format_score: i32,
    pub cutoff_format_score: i32,
    pub min_upgrade_format_score: i32,
    pub format_items: Vec<ProfileFormatItemRow>,
    /// `List<QualityProfileQualityItem>` as raw JSON (see the module docs).
    pub items: Vec<serde_json::Value>,
}

impl QualityProfileRow {
    /// Drop format items whose custom format id is not in `known`, as
    /// upstream's `QualityProfileRepository.Query` does on every load.
    pub fn retain_known_formats(&mut self, known: &BTreeSet<i32>) {
        self.format_items
            .retain(|item| known.contains(&item.format));
    }
}

impl Entity for QualityProfileRow {
    const TABLE: &'static str = "QualityProfiles";
    const COLUMNS: &'static [&'static str] = &[
        "Name",
        "UpgradeAllowed",
        "Cutoff",
        "MinFormatScore",
        "CutoffFormatScore",
        "MinUpgradeFormatScore",
        "FormatItems",
        "Items",
    ];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(&self.name),
            SqlValue::from(self.upgrade_allowed),
            SqlValue::from(self.cutoff),
            SqlValue::from(self.min_format_score),
            SqlValue::from(self.cutoff_format_score),
            SqlValue::from(self.min_upgrade_format_score),
            json_value(&self.format_items, "QualityProfiles.FormatItems")?,
            json_value(&self.items, "QualityProfiles.Items")?,
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(QualityProfileRow {
            id: col(row, "Id")?,
            name: col(row, "Name")?,
            upgrade_allowed: bool_or_false(row, "UpgradeAllowed")?,
            cutoff: col(row, "Cutoff")?,
            min_format_score: col(row, "MinFormatScore")?,
            cutoff_format_score: col(row, "CutoffFormatScore")?,
            min_upgrade_format_score: col(row, "MinUpgradeFormatScore")?,
            format_items: json_col(row, "FormatItems")?,
            items: json_col(row, "Items")?,
        })
    }
}

/// Repository over `QualityProfiles`.
pub type QualityProfileRepository = Repository<QualityProfileRow>;

impl Repository<QualityProfileRow> {
    /// Whether a profile with `id` exists (upstream `Exists`).
    pub async fn exists(&self, id: i32) -> DbResult<bool> {
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM \"QualityProfiles\" WHERE \"Id\" = ?")
                .bind(id)
                .fetch_one(self.pool())
                .await?;
        Ok(n == 1)
    }

    /// The profile named `name` (exact match; the column is unique).
    pub async fn find_by_name(&self, name: &str) -> DbResult<Option<QualityProfileRow>> {
        let mut rows = self
            .fetch_where("\"Name\" = ?", vec![SqlValue::from(name)])
            .await?;
        Ok(rows.pop())
    }

    /// Ids of series using the profile (`Series.QualityProfileId`).
    pub async fn series_ids_using(&self, profile_id: i32) -> DbResult<Vec<i32>> {
        Ok(sqlx::query_scalar(
            "SELECT \"Id\" FROM \"Series\" WHERE \"QualityProfileId\" = ? ORDER BY \"Id\"",
        )
        .bind(profile_id)
        .fetch_all(self.pool())
        .await?)
    }

    /// Ids of import lists using the profile (`ImportLists.QualityProfileId`).
    pub async fn import_list_ids_using(&self, profile_id: i32) -> DbResult<Vec<i32>> {
        Ok(sqlx::query_scalar(
            "SELECT \"Id\" FROM \"ImportLists\" WHERE \"QualityProfileId\" = ? ORDER BY \"Id\"",
        )
        .bind(profile_id)
        .fetch_all(self.pool())
        .await?)
    }

    /// Upstream `QualityProfileService.Delete` refuses to delete a profile
    /// that any series or import list still uses.
    pub async fn is_in_use(&self, profile_id: i32) -> DbResult<bool> {
        let n: i64 = sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM \"Series\" WHERE \"QualityProfileId\" = ?1) \
                  + (SELECT COUNT(*) FROM \"ImportLists\" WHERE \"QualityProfileId\" = ?1)",
        )
        .bind(profile_id)
        .fetch_one(self.pool())
        .await?;
        Ok(n > 0)
    }
}

/// One `QualityProfileQualityRanks` row: the normalised position (0.0–1.0)
/// of a quality inside a profile, used for sorting by quality in SQL.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct QualityProfileQualityRankRow {
    pub id: i32,
    pub profile_id: i32,
    pub quality_id: i32,
    pub score: f64,
}

impl Entity for QualityProfileQualityRankRow {
    const TABLE: &'static str = "QualityProfileQualityRanks";
    const COLUMNS: &'static [&'static str] = &["ProfileId", "QualityId", "Score"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(self.profile_id),
            SqlValue::from(self.quality_id),
            SqlValue::from(self.score),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(QualityProfileQualityRankRow {
            id: col(row, "Id")?,
            profile_id: col(row, "ProfileId")?,
            quality_id: col(row, "QualityId")?,
            score: real_col(row, "Score")?,
        })
    }
}

/// Repository over `QualityProfileQualityRanks`.
pub type QualityProfileRankRepository = Repository<QualityProfileQualityRankRow>;

impl Repository<QualityProfileQualityRankRow> {
    /// Replace every rank of `profile_id` with `ranks` in one transaction
    /// (upstream `ReplaceForProfile`). The rows' `profile_id` is set to
    /// `profile_id`; their ids must be 0.
    pub async fn replace_for_profile(
        &self,
        profile_id: i32,
        ranks: Vec<QualityProfileQualityRankRow>,
    ) -> DbResult<Vec<QualityProfileQualityRankRow>> {
        let mut tx = self.pool().begin().await?;
        sqlx::query("DELETE FROM \"QualityProfileQualityRanks\" WHERE \"ProfileId\" = ?")
            .bind(profile_id)
            .execute(&mut *tx)
            .await?;
        let mut inserted = Vec::with_capacity(ranks.len());
        for mut rank in ranks {
            rank.profile_id = profile_id;
            inserted.push(super::crud::insert_on(&mut tx, rank).await?);
        }
        tx.commit().await?;
        Ok(inserted)
    }

    /// Delete every rank of `profile_id` (upstream `DeleteForProfile`).
    pub async fn delete_for_profile(&self, profile_id: i32) -> DbResult<()> {
        sqlx::query("DELETE FROM \"QualityProfileQualityRanks\" WHERE \"ProfileId\" = ?")
            .bind(profile_id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Ranks of one profile, ordered by score then quality id.
    pub async fn for_profile(
        &self,
        profile_id: i32,
    ) -> DbResult<Vec<QualityProfileQualityRankRow>> {
        self.fetch_where(
            "\"ProfileId\" = ? ORDER BY \"Score\", \"QualityId\"",
            vec![SqlValue::from(profile_id)],
        )
        .await
    }

    /// Profiles that have at least one rank row (upstream `SeedAll` skips them).
    pub async fn profile_ids_with_ranks(&self) -> DbResult<BTreeSet<i32>> {
        let ids: Vec<i32> =
            sqlx::query_scalar("SELECT DISTINCT \"ProfileId\" FROM \"QualityProfileQualityRanks\"")
                .fetch_all(self.pool())
                .await?;
        Ok(ids.into_iter().collect())
    }

    /// Delete the ranks of profiles not in `profile_ids` (orphans).
    pub async fn delete_except_profiles(&self, profile_ids: &[i32]) -> DbResult<()> {
        if profile_ids.is_empty() {
            sqlx::query("DELETE FROM \"QualityProfileQualityRanks\"")
                .execute(self.pool())
                .await?;
            return Ok(());
        }
        let sql = format!(
            "DELETE FROM \"QualityProfileQualityRanks\" WHERE \"ProfileId\" NOT IN ({})",
            placeholders(profile_ids.len())
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in profile_ids {
            query = query.bind(*id);
        }
        query.execute(self.pool()).await?;
        Ok(())
    }
}
