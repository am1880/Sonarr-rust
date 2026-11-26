//! Search criteria as the decision engine sees them, ported from upstream
//! `IndexerSearch/Definitions/*SearchCriteria.cs`. Upstream's class
//! hierarchy is an enum ([`SearchKind`]) here.

use chrono::NaiveDate;

use crate::models::{Episode, SearchMode, Series};

/// The kind of search and its kind-specific fields.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchKind {
    /// `SingleEpisodeSearchCriteria`.
    SingleEpisode {
        season_number: i32,
        episode_number: i32,
    },
    /// `SeasonSearchCriteria`.
    Season { season_number: i32 },
    /// `AnimeEpisodeSearchCriteria`.
    AnimeEpisode {
        absolute_episode_number: i32,
        season_number: i32,
        episode_number: i32,
        is_season_search: bool,
    },
    /// `AnimeSeasonSearchCriteria`.
    AnimeSeason { season_number: i32 },
    /// `DailyEpisodeSearchCriteria`.
    DailyEpisode { air_date: NaiveDate },
    /// `DailySeasonSearchCriteria`.
    DailySeason { year: i32 },
    /// `SpecialEpisodeSearchCriteria`.
    SpecialEpisode { episode_queries: Vec<String> },
}

impl Default for SearchKind {
    fn default() -> Self {
        SearchKind::SingleEpisode {
            season_number: 0,
            episode_number: 0,
        }
    }
}

/// `SearchCriteriaBase` plus its [`SearchKind`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchCriteria {
    pub series: Series,
    pub scene_titles: Vec<String>,
    pub episodes: Vec<Episode>,
    pub search_mode: SearchMode,
    pub monitored_episodes_only: bool,
    pub user_invoked_search: bool,
    pub interactive_search: bool,
    pub kind: SearchKind,
}

impl SearchCriteria {
    /// Criteria of this kind with every other field defaulted.
    pub fn new(kind: SearchKind) -> Self {
        Self {
            kind,
            ..Default::default()
        }
    }

    /// `SingleEpisodeSearchCriteria`.
    pub fn single_episode(season_number: i32, episode_number: i32) -> Self {
        Self::new(SearchKind::SingleEpisode {
            season_number,
            episode_number,
        })
    }

    /// `SeasonSearchCriteria`.
    pub fn season(season_number: i32) -> Self {
        Self::new(SearchKind::Season { season_number })
    }

    /// `AnimeEpisodeSearchCriteria`.
    pub fn anime_episode(
        absolute_episode_number: i32,
        season_number: i32,
        episode_number: i32,
        is_season_search: bool,
    ) -> Self {
        Self::new(SearchKind::AnimeEpisode {
            absolute_episode_number,
            season_number,
            episode_number,
            is_season_search,
        })
    }
}
