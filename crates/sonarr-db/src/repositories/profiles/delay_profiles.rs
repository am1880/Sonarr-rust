//! `DelayProfiles` (`Profiles/Delay/DelayProfileRepository.cs`).
//!
//! The baseline seeds the default profile (Id 1, `Order` = `i32::MAX`, no
//! tags) that upstream never deletes. `MinimumCustomFormatScore` is nullable
//! in the schema (the seeded row holds NULL) but an `int` in upstream's
//! model, so NULL reads as 0; we always write a number, as upstream does.

use std::collections::BTreeSet;

use sqlx::sqlite::SqliteRow;

use super::crud::{col, int_or_zero, json_or_default, json_value, Entity, Repository, SqlValue};
use crate::error::DbResult;

/// Id of the default delay profile seeded by upstream's migration 70.
pub const DEFAULT_DELAY_PROFILE_ID: i32 = 1;

/// One `DelayProfiles` row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DelayProfileRow {
    pub id: i32,
    pub enable_usenet: bool,
    pub enable_torrent: bool,
    /// `DownloadProtocol`: Unknown=0, Usenet=1, Torrent=2.
    pub preferred_protocol: i32,
    /// Minutes.
    pub usenet_delay: i32,
    /// Minutes.
    pub torrent_delay: i32,
    pub order: i32,
    pub bypass_if_highest_quality: bool,
    pub bypass_if_above_custom_format_score: bool,
    /// NULL reads as 0.
    pub minimum_custom_format_score: i32,
    pub tags: BTreeSet<i32>,
}

impl Entity for DelayProfileRow {
    const TABLE: &'static str = "DelayProfiles";
    const COLUMNS: &'static [&'static str] = &[
        "EnableUsenet",
        "EnableTorrent",
        "PreferredProtocol",
        "UsenetDelay",
        "TorrentDelay",
        "Order",
        "BypassIfHighestQuality",
        "BypassIfAboveCustomFormatScore",
        "MinimumCustomFormatScore",
        "Tags",
    ];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(self.enable_usenet),
            SqlValue::from(self.enable_torrent),
            SqlValue::from(self.preferred_protocol),
            SqlValue::from(self.usenet_delay),
            SqlValue::from(self.torrent_delay),
            SqlValue::from(self.order),
            SqlValue::from(self.bypass_if_highest_quality),
            SqlValue::from(self.bypass_if_above_custom_format_score),
            SqlValue::from(self.minimum_custom_format_score),
            json_value(&self.tags, "DelayProfiles.Tags")?,
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(DelayProfileRow {
            id: col(row, "Id")?,
            enable_usenet: col(row, "EnableUsenet")?,
            enable_torrent: col(row, "EnableTorrent")?,
            preferred_protocol: col(row, "PreferredProtocol")?,
            usenet_delay: col(row, "UsenetDelay")?,
            torrent_delay: col(row, "TorrentDelay")?,
            order: col(row, "Order")?,
            bypass_if_highest_quality: col(row, "BypassIfHighestQuality")?,
            bypass_if_above_custom_format_score: col(row, "BypassIfAboveCustomFormatScore")?,
            minimum_custom_format_score: int_or_zero(row, "MinimumCustomFormatScore")?,
            tags: json_or_default(row, "Tags")?,
        })
    }
}

/// Repository over `DelayProfiles`.
pub type DelayProfileRepository = Repository<DelayProfileRow>;

impl Repository<DelayProfileRow> {
    /// Every profile ordered by `Order` (then `Id`), as upstream's
    /// `DelayProfileService` sorts them.
    pub async fn all_ordered(&self) -> DbResult<Vec<DelayProfileRow>> {
        self.fetch_where("1 = 1 ORDER BY \"Order\", \"Id\"", Vec::new())
            .await
    }
}
