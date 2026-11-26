use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Download protocol (upstream `Indexers/DownloadProtocol.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i32)]
pub enum DownloadProtocol {
    #[default]
    Unknown = 0,
    Usenet = 1,
    Torrent = 2,
}

/// Indexer release flags (upstream `Parser/Model/IndexerFlags.cs`), as an
/// integer bit set. Same values as `sonarr_parser::IndexerFlags`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IndexerFlags(pub i32);

impl IndexerFlags {
    pub const NONE: IndexerFlags = IndexerFlags(0);
    pub const FREELEECH: IndexerFlags = IndexerFlags(1);
    pub const HALFLEECH: IndexerFlags = IndexerFlags(2);
    pub const DOUBLE_UPLOAD: IndexerFlags = IndexerFlags(4);
    pub const INTERNAL: IndexerFlags = IndexerFlags(8);
    pub const SCENE: IndexerFlags = IndexerFlags(16);
    pub const FREELEECH75: IndexerFlags = IndexerFlags(32);
    pub const FREELEECH25: IndexerFlags = IndexerFlags(64);
    pub const NUKED: IndexerFlags = IndexerFlags(128);
    pub const SUBTITLES: IndexerFlags = IndexerFlags(256);

    pub fn bits(self) -> i32 {
        self.0
    }

    pub fn contains(self, other: IndexerFlags) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: IndexerFlags) {
        self.0 |= other.0;
    }
}

impl std::ops::BitOr for IndexerFlags {
    type Output = IndexerFlags;
    fn bitor(self, rhs: Self) -> Self {
        IndexerFlags(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for IndexerFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// A release returned by an indexer (upstream `Parser/Model/ReleaseInfo.cs`
/// merged with `TorrentInfo.cs`; the torrent-only fields are `None` for
/// Usenet releases).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReleaseInfo {
    pub guid: String,
    pub title: String,
    /// Size in bytes (0 when unknown).
    pub size: i64,
    pub download_url: String,
    pub info_url: Option<String>,
    pub comment_url: Option<String>,
    pub indexer_id: i32,
    pub indexer: String,
    pub indexer_priority: i32,
    pub season_search_maximum_single_episode_age: i32,
    pub download_protocol: DownloadProtocol,
    /// 0 when unknown.
    pub tvdb_id: i32,
    /// 0 when unknown.
    pub tv_rage_id: i32,
    pub imdb_id: Option<String>,
    pub publish_date: DateTime<Utc>,
    pub origin: Option<String>,
    pub source: Option<String>,
    pub container: Option<String>,
    pub codec: Option<String>,
    pub resolution: Option<String>,
    /// Language names as reported by the indexer (mapped to
    /// `sonarr_parser::Language` by the caller).
    pub languages: Vec<String>,
    pub indexer_flags: IndexerFlags,

    // --- TorrentInfo ---
    pub magnet_url: Option<String>,
    pub info_hash: Option<String>,
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
}

impl ReleaseInfo {
    /// Age in whole days relative to `now` (upstream `Age`).
    pub fn age_days(&self, now: DateTime<Utc>) -> i64 {
        (now - self.publish_date).num_days()
    }

    /// Age in hours relative to `now` (upstream `AgeHours`).
    pub fn age_hours(&self, now: DateTime<Utc>) -> f64 {
        (now - self.publish_date).num_seconds() as f64 / 3600.0
    }

    /// Age in minutes relative to `now` (upstream `AgeMinutes`).
    pub fn age_minutes(&self, now: DateTime<Utc>) -> f64 {
        (now - self.publish_date).num_seconds() as f64 / 60.0
    }
}
