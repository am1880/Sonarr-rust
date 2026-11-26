//! Series and its embedded documents, ported from upstream `Tv/Series.cs`,
//! `SeriesTypes.cs`, `SeriesStatusType.cs`, `Season.cs`,
//! `AddSeriesOptions.cs`, `MonitoringOptions.cs`, `Ratings.cs`, `Actor.cs`,
//! `SeasonType.cs` and `MediaCover/MediaCover.cs`.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sonarr_parser::Language;

use crate::ids::{QualityProfileId, SeriesId, TagId};

int_enum! {
    /// `SeriesTypes`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum SeriesType {
        #[default]
        Standard = 0,
        Daily = 1,
        Anime = 2,
    }
}

int_enum! {
    /// `SeriesStatusType`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum SeriesStatus {
        Deleted = -1,
        #[default]
        Continuing = 0,
        Ended = 1,
        Upcoming = 2,
    }
}

int_enum! {
    /// `NewItemMonitorTypes`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum NewItemMonitorType {
        #[default]
        All = 0,
        None = 1,
    }
}

int_enum! {
    /// `MonitorTypes` (what to monitor when adding a series / season pass).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum MonitorType {
        #[default]
        Unknown = 0,
        All = 1,
        Future = 2,
        Missing = 3,
        Existing = 4,
        FirstSeason = 5,
        LastSeason = 6,
        /// Obsolete upstream; kept for stored values.
        LatestSeason = 7,
        Pilot = 8,
        Recent = 9,
        MonitorSpecials = 10,
        UnmonitorSpecials = 11,
        None = 12,
        Skip = 13,
    }
}

int_enum! {
    /// `MediaCoverTypes`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum MediaCoverType {
        #[default]
        Unknown = 0,
        Poster = 1,
        Banner = 2,
        Fanart = 3,
        Screenshot = 4,
        Headshot = 5,
        Clearlogo = 6,
    }
}

/// An image (`MediaCover`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaCover {
    pub cover_type: MediaCoverType,
    /// Local URL (served by Sonarr), filled at runtime.
    pub url: Option<String>,
    pub remote_url: Option<String>,
}

/// `Ratings`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Ratings {
    pub votes: i32,
    /// Upstream `decimal`.
    pub value: f64,
}

/// `Actor`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Actor {
    pub name: String,
    pub character: Option<String>,
    pub images: Vec<MediaCover>,
}

/// `Season` (embedded in `Series.Seasons`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Season {
    pub season_number: i32,
    pub monitored: bool,
    pub title: Option<String>,
    pub images: Vec<MediaCover>,
}

/// `SeasonType`: an alternative episode ordering (e.g. DVD, absolute).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeasonType {
    pub name: String,
    /// `"official"`, `"dvd"`, `"absolute"`, ...
    #[serde(rename = "type")]
    pub kind: String,
    pub season_numbers: Vec<i32>,
    pub episode_count: i32,
}

/// `AddSeriesOptions` (extends `MonitoringOptions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AddSeriesOptions {
    pub ignore_episodes_with_files: bool,
    pub ignore_episodes_without_files: bool,
    pub monitor: MonitorType,
    pub search_for_missing_episodes: bool,
    pub search_for_cutoff_unmet_episodes: bool,
}

/// `SeriesTranslation`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesTranslation {
    pub series_id: SeriesId,
    pub language: Language,
    pub title: String,
    pub clean_title: String,
    pub overview: Option<String>,
}

/// A series (`Series.cs`, table `Series`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Series {
    pub id: SeriesId,
    pub tvdb_id: i32,
    pub tv_rage_id: i32,
    pub tv_maze_id: i32,
    pub imdb_id: Option<String>,
    pub tmdb_id: i32,
    pub mal_ids: BTreeSet<i32>,
    pub ani_list_ids: BTreeSet<i32>,
    pub title: String,
    pub clean_title: String,
    pub sort_title: String,
    pub status: SeriesStatus,
    pub overview: Option<String>,
    /// Local air time, e.g. `"21:00"`.
    pub air_time: Option<String>,
    pub monitored: bool,
    pub monitor_new_items: NewItemMonitorType,
    pub quality_profile_id: QualityProfileId,
    pub season_folder: bool,
    pub last_info_sync: Option<DateTime<Utc>>,
    /// Minutes.
    pub runtime: i32,
    pub images: Vec<MediaCover>,
    pub series_type: SeriesType,
    pub network: Option<String>,
    pub use_scene_numbering: bool,
    pub title_slug: String,
    pub path: String,
    /// Not persisted; set while a series is being moved.
    #[serde(skip)]
    pub pending_path: Option<String>,
    pub year: i32,
    pub ratings: Ratings,
    pub genres: Vec<String>,
    pub actors: Vec<Actor>,
    pub certification: Option<String>,
    pub root_folder_path: Option<String>,
    pub added: DateTime<Utc>,
    pub first_aired: Option<DateTime<Utc>>,
    pub last_aired: Option<DateTime<Utc>>,
    pub original_language: Language,
    /// Metadata language chosen for the series (upstream `Series.Language`,
    /// column `Language`; NULL reads as Unknown).
    pub language: Language,
    pub original_country: Option<String>,
    pub original_title: Option<String>,
    pub clean_original_title: Option<String>,
    /// Selected episode ordering (`"official"` by default).
    pub season_type: Option<String>,
    pub season_types: Vec<SeasonType>,
    pub translations: Vec<SeriesTranslation>,
    pub seasons: Vec<Season>,
    pub tags: BTreeSet<TagId>,
    pub add_options: Option<AddSeriesOptions>,
}

impl Series {
    /// The season with this number, if any.
    pub fn season(&self, season_number: i32) -> Option<&Season> {
        self.seasons
            .iter()
            .find(|s| s.season_number == season_number)
    }
}

impl std::fmt::Display for Series {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}][{}]", self.tvdb_id, self.title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_map_to_upstream_ints_and_strings() {
        assert_eq!(SeriesStatus::Deleted.as_i32(), -1);
        assert_eq!(SeriesStatus::from_i32(2), Some(SeriesStatus::Upcoming));
        assert_eq!(MonitorType::from_i32(13), Some(MonitorType::Skip));
        assert_eq!(MonitorType::from_i32(14), None);
        assert_eq!(
            serde_json::to_string(&MonitorType::FirstSeason).unwrap(),
            "\"firstSeason\""
        );
    }

    #[test]
    fn season_embedded_document_shape() {
        let seasons: Vec<Season> =
            serde_json::from_str(r#"[{"seasonNumber":1,"monitored":true,"images":[]}]"#).unwrap();
        assert_eq!(seasons[0].season_number, 1);
        assert!(seasons[0].monitored);
    }
}
