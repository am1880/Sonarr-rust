//! `Parser/Model/RemoteEpisode.cs`: a release matched to a series and
//! episodes, the subject of the decision engine.

use chrono::{DateTime, Duration, Utc};
use sonarr_parser::{Language, ParsedEpisodeInfo};

use super::custom_format::CustomFormat;
use super::episode::Episode;
use super::release::{ReleaseInfo, TorrentSeedConfiguration};
use super::scene_mapping::SceneMapping;
use super::series::Series;

int_enum! {
    /// How the series was matched (`SeriesMatchType`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum SeriesMatchType {
        #[default]
        Unknown = 0,
        Title = 1,
        Alias = 2,
        Id = 3,
    }
}

int_enum! {
    /// Where the release came from (`ReleaseSourceType`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum ReleaseSourceType {
        #[default]
        Unknown = 0,
        Rss = 1,
        Search = 2,
        UserInvokedSearch = 3,
        InteractiveSearch = 4,
        ReleasePush = 5,
    }
}

/// A release with its parse result and the series/episodes it maps to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RemoteEpisode {
    pub release: ReleaseInfo,
    pub parsed_episode_info: ParsedEpisodeInfo,
    pub scene_mapping: Option<SceneMapping>,
    pub mapped_season_number: Option<i32>,
    /// `None` until the series is matched.
    pub series: Option<Series>,
    pub ambiguous_series: Vec<Series>,
    pub episodes: Vec<Episode>,
    pub episode_requested: bool,
    pub download_allowed: bool,
    pub seed_configuration: Option<TorrentSeedConfiguration>,
    pub custom_formats: Vec<CustomFormat>,
    pub custom_format_score: i32,
    pub series_match_type: SeriesMatchType,
    pub languages: Vec<Language>,
    pub release_source: ReleaseSourceType,
}

impl RemoteEpisode {
    /// Upstream `IsRecentEpisode`: any episode aired on or after the start
    /// of the day 14 days before `now`.
    pub fn is_recent_episode(&self, now: DateTime<Utc>) -> bool {
        let threshold = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|d| d.and_utc() - Duration::days(14));
        match threshold {
            Some(threshold) => self
                .episodes
                .iter()
                .any(|e| e.air_date_utc.is_some_and(|aired| aired >= threshold)),
            None => false,
        }
    }
}

impl std::fmt::Display for RemoteEpisode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.release.title)
    }
}
