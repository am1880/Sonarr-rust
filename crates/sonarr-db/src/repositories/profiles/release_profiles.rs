//! `ReleaseProfiles` (`Profiles/Releases/ReleaseProfileRepository.cs`).
//!
//! `Required`/`Ignored` are `List<string>` read with upstream's
//! `StringListConverter` fallbacks (NULL/blank = empty, comma-separated text
//! tolerated) and written as JSON arrays. `Tags`/`ExcludedTags` are
//! `HashSet<int>` and `IndexerIds` a `List<int>`, all JSON int arrays.

use std::collections::BTreeSet;

use sqlx::sqlite::SqliteRow;

use super::crud::{
    col, json_or_default, json_value, string_list, Entity, Repository, SqlValue,
};
use crate::error::DbResult;

/// One `ReleaseProfiles` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseProfileRow {
    pub id: i32,
    pub name: Option<String>,
    pub enabled: bool,
    pub required: Vec<String>,
    pub ignored: Vec<String>,
    pub air_date_restriction: bool,
    /// Days.
    pub air_date_grace_period: i32,
    pub allow_season_pack_without_all_episodes_aired: bool,
    /// Empty = every indexer.
    pub indexer_ids: Vec<i32>,
    pub tags: BTreeSet<i32>,
    pub excluded_tags: BTreeSet<i32>,
}

impl Default for ReleaseProfileRow {
    /// Upstream's constructor: enabled, everything else empty.
    fn default() -> Self {
        ReleaseProfileRow {
            id: 0,
            name: None,
            enabled: true,
            required: Vec::new(),
            ignored: Vec::new(),
            air_date_restriction: false,
            air_date_grace_period: 0,
            allow_season_pack_without_all_episodes_aired: false,
            indexer_ids: Vec::new(),
            tags: BTreeSet::new(),
            excluded_tags: BTreeSet::new(),
        }
    }
}

impl Entity for ReleaseProfileRow {
    const TABLE: &'static str = "ReleaseProfiles";
    const COLUMNS: &'static [&'static str] = &[
        "Name",
        "Enabled",
        "Required",
        "Ignored",
        "AirDateRestriction",
        "AirDateGracePeriod",
        "AllowSeasonPackWithoutAllEpisodesAired",
        "IndexerIds",
        "Tags",
        "ExcludedTags",
    ];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(self.name.clone()),
            SqlValue::from(self.enabled),
            json_value(&self.required, "ReleaseProfiles.Required")?,
            json_value(&self.ignored, "ReleaseProfiles.Ignored")?,
            SqlValue::from(self.air_date_restriction),
            SqlValue::from(self.air_date_grace_period),
            SqlValue::from(self.allow_season_pack_without_all_episodes_aired),
            json_value(&self.indexer_ids, "ReleaseProfiles.IndexerIds")?,
            json_value(&self.tags, "ReleaseProfiles.Tags")?,
            json_value(&self.excluded_tags, "ReleaseProfiles.ExcludedTags")?,
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(ReleaseProfileRow {
            id: col(row, "Id")?,
            name: col(row, "Name")?,
            enabled: col(row, "Enabled")?,
            required: string_list(row, "Required")?,
            ignored: string_list(row, "Ignored")?,
            air_date_restriction: col(row, "AirDateRestriction")?,
            air_date_grace_period: col(row, "AirDateGracePeriod")?,
            allow_season_pack_without_all_episodes_aired: col(
                row,
                "AllowSeasonPackWithoutAllEpisodesAired",
            )?,
            indexer_ids: json_or_default(row, "IndexerIds")?,
            tags: json_or_default(row, "Tags")?,
            excluded_tags: json_or_default(row, "ExcludedTags")?,
        })
    }
}

/// Repository over `ReleaseProfiles`.
pub type ReleaseProfileRepository = Repository<ReleaseProfileRow>;
