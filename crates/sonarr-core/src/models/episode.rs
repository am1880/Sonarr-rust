//! `Tv/Episode.cs` (table `Episodes`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::series::{MediaCover, Ratings};
use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};

/// An episode. Upstream's lazy-loaded `Series` / `EpisodeFile` navigation
/// properties are not modelled; load them by id.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Episode {
    pub id: EpisodeId,
    pub series_id: SeriesId,
    pub tvdb_id: i32,
    /// `0` when the episode has no file.
    pub episode_file_id: EpisodeFileId,
    pub season_number: i32,
    pub episode_number: i32,
    pub title: String,
    /// `yyyy-MM-dd` ([`Episode::AIR_DATE_FORMAT`]).
    pub air_date: Option<String>,
    pub air_date_utc: Option<DateTime<Utc>>,
    pub overview: Option<String>,
    pub monitored: bool,
    pub absolute_episode_number: Option<i32>,
    pub scene_absolute_episode_number: Option<i32>,
    pub scene_season_number: Option<i32>,
    pub scene_episode_number: Option<i32>,
    pub aired_after_season_number: Option<i32>,
    pub aired_before_season_number: Option<i32>,
    pub aired_before_episode_number: Option<i32>,
    pub unverified_scene_numbering: bool,
    pub ratings: Ratings,
    pub images: Vec<MediaCover>,
    pub last_search_time: Option<DateTime<Utc>>,
    /// Minutes.
    pub runtime: i32,
    /// `"series"`, `"season"`, `"midseason"`, when this is a finale.
    pub finale_type: Option<String>,
    /// Not persisted (upstream `AbsoluteEpisodeNumberAdded`).
    #[serde(skip)]
    pub absolute_episode_number_added: bool,
}

impl Episode {
    /// Upstream `Episode.AIR_DATE_FORMAT` (chrono syntax).
    pub const AIR_DATE_FORMAT: &'static str = "%Y-%m-%d";

    /// Upstream `HasFile`.
    pub fn has_file(&self) -> bool {
        self.episode_file_id.get() > 0
    }
}

impl std::fmt::Display for Episode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{}]{}",
            self.id,
            if self.title.is_empty() {
                "Unknown"
            } else {
                &self.title
            }
        )
    }
}
