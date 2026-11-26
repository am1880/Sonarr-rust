//! Parser result types, ported field-for-field from upstream
//! `NzbDrone.Core/Parser/Model` (`ParsedEpisodeInfo.cs`, `SeriesTitleInfo.cs`,
//! `ReleaseType.cs`, `IndexerFlags.cs`).
//!
//! Owner: the title-parser module (together with [`crate::title`]). These
//! types are used across the workspace; extend them only additively.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::language::Language;
use crate::quality::QualityModel;

/// Kind of release (`ReleaseType.cs`). Serialised as camelCase strings in
/// embedded documents; [`ReleaseType::as_i32`] gives the database integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i32)]
pub enum ReleaseType {
    #[default]
    Unknown = 0,
    SingleEpisode = 1,
    MultiEpisode = 2,
    SeasonPack = 3,
    MultiSeasonPack = 4,
}

impl ReleaseType {
    /// The integer value upstream stores in database columns.
    pub fn as_i32(self) -> i32 {
        self as i32
    }

    /// Inverse of [`ReleaseType::as_i32`].
    pub fn from_i32(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Unknown,
            1 => Self::SingleEpisode,
            2 => Self::MultiEpisode,
            3 => Self::SeasonPack,
            4 => Self::MultiSeasonPack,
            _ => return None,
        })
    }
}

/// Indexer release flags (`IndexerFlags.cs`, a `[Flags]` enum). Serialised
/// as its integer bit set, as upstream stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IndexerFlags(pub i32);

impl IndexerFlags {
    pub const NONE: IndexerFlags = IndexerFlags(0);
    /// Torrent download amount does not count.
    pub const FREELEECH: IndexerFlags = IndexerFlags(1);
    /// Torrent download amount only counts 50%.
    pub const HALFLEECH: IndexerFlags = IndexerFlags(2);
    /// Torrent upload amount is doubled.
    pub const DOUBLE_UPLOAD: IndexerFlags = IndexerFlags(4);
    /// Uploader is an internal release group.
    pub const INTERNAL: IndexerFlags = IndexerFlags(8);
    /// The release comes from a scene group.
    pub const SCENE: IndexerFlags = IndexerFlags(16);
    /// Torrent download amount only counts 75%.
    pub const FREELEECH75: IndexerFlags = IndexerFlags(32);
    /// Torrent download amount only counts 25%.
    pub const FREELEECH25: IndexerFlags = IndexerFlags(64);
    /// The release is nuked.
    pub const NUKED: IndexerFlags = IndexerFlags(128);
    /// The release contains subtitles.
    pub const SUBTITLES: IndexerFlags = IndexerFlags(256);

    /// Every named flag with its upstream name, in bit order.
    pub const NAMED: [(IndexerFlags, &'static str); 9] = [
        (Self::FREELEECH, "Freeleech"),
        (Self::HALFLEECH, "Halfleech"),
        (Self::DOUBLE_UPLOAD, "DoubleUpload"),
        (Self::INTERNAL, "Internal"),
        (Self::SCENE, "Scene"),
        (Self::FREELEECH75, "Freeleech75"),
        (Self::FREELEECH25, "Freeleech25"),
        (Self::NUKED, "Nuked"),
        (Self::SUBTITLES, "Subtitles"),
    ];

    pub fn bits(self) -> i32 {
        self.0
    }

    pub fn contains(self, other: IndexerFlags) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: IndexerFlags) {
        self.0 |= other.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Upstream names of the flags that are set.
    pub fn names(self) -> Vec<&'static str> {
        Self::NAMED
            .iter()
            .filter(|(flag, _)| self.contains(*flag))
            .map(|(_, name)| *name)
            .collect()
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

/// Series title details (`SeriesTitleInfo.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesTitleInfo {
    pub title: String,
    pub title_without_year: String,
    pub year: i32,
    pub all_titles: Vec<String>,
}

/// Details parsed from a subtitle file name (`SubtitleTitleInfo.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitleTitleInfo {
    pub language_tags: Vec<String>,
    pub language: Language,
    pub raw_title: Option<String>,
    pub title: Option<String>,
    pub copy: i32,
    pub title_first: bool,
}

/// The result of parsing a release title or file name
/// (`ParsedEpisodeInfo.cs`).
///
/// Upstream recently replaced the single `SeasonNumber` with a
/// `SeasonNumbers` list (multi-season packs); this follows upstream. Use
/// [`ParsedEpisodeInfo::season_number`] for the first season.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParsedEpisodeInfo {
    pub release_title: String,
    pub series_title: String,
    pub series_title_info: SeriesTitleInfo,
    pub quality: QualityModel,
    pub season_numbers: Vec<i32>,
    pub episode_numbers: Vec<i32>,
    pub absolute_episode_numbers: Vec<i32>,
    /// Upstream uses `decimal` (e.g. `12.5` for recap specials).
    pub special_absolute_episode_numbers: Vec<f64>,
    /// `yyyy-MM-dd`, when the release is a daily episode.
    pub air_date: Option<String>,
    pub languages: Vec<Language>,
    pub full_season: bool,
    pub is_partial_season: bool,
    pub is_season_extra: bool,
    pub is_season_title: bool,
    pub is_split_episode: bool,
    pub is_mini_series: bool,
    pub special: bool,
    pub release_group: Option<String>,
    pub release_hash: Option<String>,
    pub season_part: i32,
    pub release_tokens: Option<String>,
    pub daily_part: Option<i32>,
}

impl ParsedEpisodeInfo {
    /// The first parsed season number, or `0` (upstream
    /// `SeasonNumbers.FirstOrDefault()`).
    pub fn season_number(&self) -> i32 {
        self.season_numbers.first().copied().unwrap_or(0)
    }

    /// `true` when more than one season was parsed.
    pub fn is_multi_season(&self) -> bool {
        self.season_numbers.len() > 1
    }

    /// `true` when an air date was parsed.
    pub fn is_daily(&self) -> bool {
        self.air_date
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty())
    }

    /// `true` when absolute episode numbers were parsed.
    pub fn is_absolute_numbering(&self) -> bool {
        !self.absolute_episode_numbers.is_empty()
    }

    /// Upstream `IsPossibleSpecialEpisode`.
    pub fn is_possible_special_episode(&self) -> bool {
        let title_blank = self.series_title.trim().is_empty();
        let first_season = self.season_numbers.first().copied().unwrap_or(-1);
        (!self.is_daily() && title_blank && (self.episode_numbers.is_empty() || first_season == 0))
            || (!title_blank && self.special)
            || (self.episode_numbers.len() == 1 && self.episode_numbers[0] == 0)
    }

    /// Upstream `IsPossibleSceneSeasonSpecial`.
    pub fn is_possible_scene_season_special(&self) -> bool {
        self.season_number() != 0 && self.episode_numbers.len() == 1 && self.episode_numbers[0] == 0
    }

    /// Upstream `ReleaseType` (derived).
    pub fn release_type(&self) -> ReleaseType {
        if self.episode_numbers.len() > 1 || self.absolute_episode_numbers.len() > 1 {
            ReleaseType::MultiEpisode
        } else if self.episode_numbers.len() == 1 || self.absolute_episode_numbers.len() == 1 {
            ReleaseType::SingleEpisode
        } else if self.full_season {
            if self.is_multi_season() {
                ReleaseType::MultiSeasonPack
            } else {
                ReleaseType::SeasonPack
            }
        } else {
            ReleaseType::Unknown
        }
    }
}

impl fmt::Display for ParsedEpisodeInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let join = |nums: &[i32], width: usize| {
            nums.iter()
                .map(|n| format!("{n:0width$}"))
                .collect::<Vec<_>>()
                .join("-")
        };
        let episode = if self.is_daily() && self.episode_numbers.is_empty() {
            self.air_date.clone().unwrap_or_default()
        } else if self.full_season {
            if self.season_numbers.is_empty() {
                "[Unknown Season]".to_string()
            } else {
                // Upstream SeasonNumbersFormatter: "S01" or "S01-S03".
                self.season_numbers
                    .iter()
                    .map(|s| format!("S{s:02}"))
                    .collect::<Vec<_>>()
                    .join("-")
            }
        } else if !self.episode_numbers.is_empty() {
            format!(
                "S{:02}E{}",
                self.season_number(),
                join(&self.episode_numbers, 2)
            )
        } else if !self.absolute_episode_numbers.is_empty() {
            join(&self.absolute_episode_numbers, 3)
        } else if self.special {
            if self.season_number() != 0 {
                format!("[Unknown Season {:02} Special]", self.season_number())
            } else {
                "[Unknown Special]".to_string()
            }
        } else {
            "[Unknown Episode]".to_string()
        };
        write!(f, "{} - {} {}", self.series_title, episode, self.quality)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_type_is_derived() {
        let mut info = ParsedEpisodeInfo {
            season_numbers: vec![1],
            episode_numbers: vec![1, 2],
            ..Default::default()
        };
        assert_eq!(info.release_type(), ReleaseType::MultiEpisode);
        info.episode_numbers.clear();
        info.full_season = true;
        assert_eq!(info.release_type(), ReleaseType::SeasonPack);
        info.season_numbers.push(2);
        assert_eq!(info.release_type(), ReleaseType::MultiSeasonPack);
    }

    #[test]
    fn indexer_flags_names() {
        let flags = IndexerFlags::FREELEECH | IndexerFlags::SCENE;
        assert_eq!(flags.bits(), 17);
        assert_eq!(flags.names(), vec!["Freeleech", "Scene"]);
    }
}
