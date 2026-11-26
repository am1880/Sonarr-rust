//! Result types produced by the metadata source.
//!
//! These mirror what upstream's `SkyHookProxy` maps onto its `Series`,
//! `Episode`, `Season`, `Actor`, `MediaCover`, `Ratings`, `SeasonType` and
//! `SeriesTranslation` domain models. `sonarr-core` converts them into its
//! own domain types.
//!
//! A few fields need helpers that live in other crates (`sonarr-parser`) and
//! are therefore left for core to compute when mapping:
//!
//! * `CleanTitle` / `CleanOriginalTitle` / translation `CleanTitle`:
//!   `Parser.CleanSeriesTitle(title)`.
//! * `SortTitle`: `SeriesTitleNormalizer.Normalize(title, tvdbId)`.
//! * `OriginalLanguage`: `IsoLanguages.Find(code)?.Language ?? English`; the
//!   raw lower-cased ISO code is provided here.
//! * Translation languages: upstream drops translations whose ISO code
//!   `IsoLanguages.Find` does not know; the raw code is provided here and
//!   core should drop the unknown ones.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Upstream `SeasonType.Official`, the default episode ordering.
pub const SEASON_TYPE_OFFICIAL: &str = "official";

/// A series and all of its episodes, as returned by
/// [`crate::SeriesMetadataSource::get_series_info`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeriesInfo {
    pub series: RemoteSeries,
    pub episodes: Vec<RemoteEpisode>,
}

/// Upstream `SeriesStatusType` (values are the upstream integer encoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SeriesStatus {
    #[default]
    Continuing = 0,
    Ended = 1,
    Upcoming = 2,
}

impl SeriesStatus {
    /// Upstream `MapSeriesStatus`: `ended` / `upcoming` (case-insensitive),
    /// anything else is continuing.
    pub fn from_skyhook(status: &str) -> Self {
        if status.eq_ignore_ascii_case("ended") {
            Self::Ended
        } else if status.eq_ignore_ascii_case("upcoming") {
            Self::Upcoming
        } else {
            Self::Continuing
        }
    }
}

/// Upstream `SeriesTypes` (values are the upstream integer encoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SeriesType {
    #[default]
    Standard = 0,
    Daily = 1,
    Anime = 2,
}

/// Upstream `MediaCoverTypes` (values are the upstream integer encoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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

impl MediaCoverType {
    /// Upstream `MapCoverType` (case-insensitive; unknown values map to
    /// `Unknown`).
    pub fn from_skyhook(cover_type: &str) -> Self {
        match cover_type.to_ascii_lowercase().as_str() {
            "poster" => Self::Poster,
            "banner" => Self::Banner,
            "fanart" => Self::Fanart,
            "clearlogo" => Self::Clearlogo,
            _ => Self::Unknown,
        }
    }
}

/// An image (upstream `MediaCover` with only `CoverType`/`RemoteUrl` set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaCover {
    pub cover_type: MediaCoverType,
    pub remote_url: String,
}

/// Upstream `Ratings`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Ratings {
    pub votes: i32,
    pub value: f64,
}

/// Upstream `Actor`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Actor {
    pub name: String,
    pub character: Option<String>,
    /// A single `Headshot` when SkyHook provides an image, otherwise empty.
    pub images: Vec<MediaCover>,
}

/// Upstream `Season`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSeason {
    pub season_number: i32,
    pub title: Option<String>,
    pub images: Vec<MediaCover>,
    /// `true` for every season except specials (season 0).
    pub monitored: bool,
}

/// Upstream `SeasonType` (an alternative episode ordering).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonType {
    pub name: Option<String>,
    /// e.g. `official`, `dvd`, `absolute`, `alternate`.
    pub kind: Option<String>,
    pub season_numbers: Vec<i32>,
    pub episode_count: i32,
}

/// Upstream `SeriesTranslation`, before language resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesTranslation {
    /// Raw ISO code from SkyHook (`eng`, `pt`, `zhtw`, ...).
    pub language: String,
    pub title: String,
    pub overview: Option<String>,
}

/// A series as mapped by upstream `SkyHookProxy.MapSeries`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteSeries {
    pub tvdb_id: i32,
    /// `0` when SkyHook has none (upstream's `int` default).
    pub tv_rage_id: i32,
    pub tv_maze_id: i32,
    pub tmdb_id: i32,
    pub imdb_id: Option<String>,
    pub mal_ids: Vec<i32>,
    pub ani_list_ids: Vec<i32>,
    pub title: String,
    /// Title of the translation in the original language, if any.
    pub original_title: Option<String>,
    /// Lower-cased ISO code of the original language, `None` when SkyHook
    /// sends none (upstream then uses English).
    pub original_language: Option<String>,
    /// Midnight UTC of the first air date.
    pub first_aired: Option<DateTime<Utc>>,
    /// Year of `first_aired`, `0` when unknown.
    pub year: i32,
    pub last_aired: Option<DateTime<Utc>>,
    pub overview: Option<String>,
    /// Minutes, `0` when unknown.
    pub runtime: i32,
    pub network: Option<String>,
    /// `HH:mm` local air time.
    pub air_time: Option<String>,
    pub title_slug: Option<String>,
    pub status: SeriesStatus,
    pub ratings: Ratings,
    pub genres: Vec<String>,
    pub original_country: Option<String>,
    /// Upper-cased content rating, `None` when blank.
    pub certification: Option<String>,
    /// `Daily` when the daily-series list contains the TVDB id, otherwise
    /// `Standard`.
    pub series_type: SeriesType,
    pub actors: Vec<Actor>,
    /// Seasons, de-duplicated by season number (first wins).
    pub seasons: Vec<RemoteSeason>,
    pub images: Vec<MediaCover>,
    /// Always `true` for freshly mapped series.
    pub monitored: bool,
    pub season_types: Vec<SeasonType>,
    /// Translations with a non-blank title.
    pub translations: Vec<SeriesTranslation>,
}

/// An episode as mapped by upstream `SkyHookProxy.MapEpisode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteEpisode {
    pub tvdb_id: i32,
    pub season_number: i32,
    pub episode_number: i32,
    pub absolute_episode_number: Option<i32>,
    pub aired_after_season_number: Option<i32>,
    pub aired_before_season_number: Option<i32>,
    pub aired_before_episode_number: Option<i32>,
    pub title: Option<String>,
    pub overview: Option<String>,
    /// `yyyy-MM-dd`, as upstream stores it (a string, no time zone).
    pub air_date: Option<String>,
    pub air_date_utc: Option<DateTime<Utc>>,
    pub runtime: i32,
    /// e.g. `series`, `season`, `midseason`.
    pub finale_type: Option<String>,
    pub ratings: Ratings,
    /// A single `Screenshot` when SkyHook provides one, otherwise empty.
    pub images: Vec<MediaCover>,
}
