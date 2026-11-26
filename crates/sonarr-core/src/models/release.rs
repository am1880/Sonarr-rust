//! Release types used by the decision engine: `Parser/Model/ReleaseInfo.cs`
//! (+ `TorrentInfo.cs`), `Indexers/DownloadProtocol.cs`,
//! `Download/Clients/TorrentSeedConfiguration.cs` and
//! `Parser/Model/GrabbedReleaseInfo.cs`.
//!
//! `sonarr-indexers` has its own wire-level `ReleaseInfo`; core maps it into
//! this domain type (languages as [`Language`], flags as [`IndexerFlags`]).

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sonarr_parser::{IndexerFlags, Language, ReleaseType};

use crate::ids::{EpisodeId, IndexerId};

int_enum! {
    /// `DownloadProtocol`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum DownloadProtocol {
        #[default]
        Unknown = 0,
        Usenet = 1,
        Torrent = 2,
    }
}

/// A release found by an indexer (`ReleaseInfo` merged with `TorrentInfo`;
/// torrent fields are `None` for Usenet).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReleaseInfo {
    pub guid: String,
    pub title: String,
    /// Bytes.
    pub size: i64,
    pub download_url: String,
    pub info_url: Option<String>,
    pub comment_url: Option<String>,
    pub indexer_id: IndexerId,
    pub indexer: String,
    pub indexer_priority: i32,
    pub season_search_maximum_single_episode_age: i32,
    pub download_protocol: DownloadProtocol,
    pub tvdb_id: i32,
    pub tv_rage_id: i32,
    pub imdb_id: Option<String>,
    pub publish_date: DateTime<Utc>,
    pub origin: Option<String>,
    pub source: Option<String>,
    pub container: Option<String>,
    pub codec: Option<String>,
    pub resolution: Option<String>,
    pub languages: Vec<Language>,
    /// Not persisted in embedded `ReleaseInfo` documents upstream.
    #[serde(skip)]
    pub indexer_flags: IndexerFlags,
    pub magnet_url: Option<String>,
    pub info_hash: Option<String>,
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
}

impl ReleaseInfo {
    /// Age in whole days (upstream `Age`).
    pub fn age_days(&self, now: DateTime<Utc>) -> i64 {
        (now - self.publish_date).num_days()
    }

    /// Age in hours (upstream `AgeHours`).
    pub fn age_hours(&self, now: DateTime<Utc>) -> f64 {
        (now - self.publish_date).num_seconds() as f64 / 3600.0
    }

    /// Age in minutes (upstream `AgeMinutes`).
    pub fn age_minutes(&self, now: DateTime<Utc>) -> f64 {
        (now - self.publish_date).num_seconds() as f64 / 60.0
    }
}

/// Seeding goals for a torrent (`TorrentSeedConfiguration`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TorrentSeedConfiguration {
    pub ratio: Option<f64>,
    pub seed_time: Option<Duration>,
}

/// What was grabbed for a download, rebuilt from grab history
/// (`GrabbedReleaseInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GrabbedReleaseInfo {
    pub title: String,
    pub indexer: String,
    pub size: i64,
    pub indexer_flags: IndexerFlags,
    pub release_type: ReleaseType,
    pub episode_ids: Vec<EpisodeId>,
}
