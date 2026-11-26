//! Search criteria, ported from upstream
//! `NzbDrone.Core/IndexerSearch/Definitions/*` with self-contained series and
//! episode summaries in place of the domain `Series`/`Episode` types.

use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};

/// How the indexer should be queried for a series (upstream
/// `DataAugmentation/Scene/SearchMode.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i32)]
pub enum SearchMode {
    /// Use ids when the indexer supports them, falling back to titles.
    #[default]
    Default = 0,
    /// Search by ids only.
    SearchId = 1,
    /// Search by titles only.
    SearchTitle = 2,
}

/// Series type, as needed by request generators (upstream `SeriesTypes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeriesType {
    #[default]
    Standard,
    Daily,
    Anime,
}

/// The series fields indexers use when building search requests.
/// Ids are `0` / `None` when unknown.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesSearchInfo {
    pub title: String,
    pub year: i32,
    pub series_type: SeriesType,
    pub tvdb_id: i32,
    pub tv_rage_id: i32,
    pub tv_maze_id: i32,
    pub tmdb_id: i32,
    pub imdb_id: Option<String>,
}

/// The episode fields indexers use when building search requests.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchEpisodeInfo {
    pub season_number: i32,
    pub episode_number: i32,
    pub absolute_episode_number: Option<i32>,
    pub scene_season_number: Option<i32>,
    pub scene_episode_number: Option<i32>,
    pub scene_absolute_episode_number: Option<i32>,
    pub title: Option<String>,
    pub air_date: Option<NaiveDate>,
}

/// Fields shared by every search (upstream `SearchCriteriaBase`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchCriteriaBase {
    pub series: SeriesSearchInfo,
    pub scene_titles: Vec<String>,
    pub episodes: Vec<SearchEpisodeInfo>,
    pub search_mode: SearchMode,
    pub monitored_episodes_only: bool,
    pub user_invoked_search: bool,
    pub interactive_search: bool,
}

impl SearchCriteriaBase {
    /// Scene titles cleaned for use in queries, de-duplicated (upstream
    /// `CleanSceneTitles`).
    pub fn clean_scene_titles(&self) -> Vec<String> {
        dedup(self.scene_titles.iter().map(|t| clean_scene_title(t)))
    }

    /// Raw scene titles followed by their cleaned forms, de-duplicated
    /// (upstream `AllSceneTitles`).
    pub fn all_scene_titles(&self) -> Vec<String> {
        dedup(
            self.scene_titles
                .iter()
                .cloned()
                .chain(self.clean_scene_titles()),
        )
    }
}

fn dedup(iter: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in iter {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

static BEGINNING_THE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^the\s").unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static SPECIAL_CHARACTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("['.\u{0060}\u{00B4}\u{2018}\u{2019}]")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static NON_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\W").unwrap_or_else(|_| unreachable!("static regex is valid")));
static REPEATED_PLUS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\+{2,}").unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Cleans a scene title for use in an indexer query (upstream
/// `SearchCriteriaBase.GetCleanSceneTitle`): drops a leading "The ",
/// `&` -> `and`, removes apostrophes and dots, joins words with `+` and
/// strips common Latin diacritics.
pub fn clean_scene_title(title: &str) -> String {
    let title = BEGINNING_THE.replace(title, "");
    let title = title.replace('&', "and");
    let title = SPECIAL_CHARACTER.replace_all(&title, "");
    let title = NON_WORD.replace_all(&title, "+");
    let title = REPEATED_PLUS.replace_all(&title, "+");
    let title = remove_diacritics(&title);
    title.trim_matches(|c| c == '+' || c == ' ').to_string()
}

/// Approximates .NET's `RemoveDiacritics` for common Latin letters.
fn remove_diacritics(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => 'A',
            'ç' | 'ć' | 'č' => 'c',
            'Ç' | 'Ć' | 'Č' => 'C',
            'ď' => 'd',
            'Ď' => 'D',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ė' | 'Ę' | 'Ě' => 'E',
            'ğ' => 'g',
            'Ğ' => 'G',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => 'i',
            'Ì' | 'Í' | 'Î' | 'Ï' | 'Ī' | 'Į' | 'İ' => 'I',
            'ñ' | 'ń' | 'ň' => 'n',
            'Ñ' | 'Ń' | 'Ň' => 'N',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ő' => 'o',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ō' | 'Ő' => 'O',
            'ř' => 'r',
            'Ř' => 'R',
            'ś' | 'š' | 'ş' => 's',
            'Ś' | 'Š' | 'Ş' => 'S',
            'ť' | 'ţ' => 't',
            'Ť' | 'Ţ' => 'T',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
            'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ū' | 'Ů' | 'Ű' | 'Ų' => 'U',
            'ý' | 'ÿ' => 'y',
            'Ý' | 'Ÿ' => 'Y',
            'ź' | 'ż' | 'ž' => 'z',
            'Ź' | 'Ż' | 'Ž' => 'Z',
            other => other,
        })
        .collect()
}

/// `SingleEpisodeSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleEpisodeSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub season_number: i32,
    pub episode_number: i32,
}

/// `SeasonSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeasonSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub season_number: i32,
}

/// `DailyEpisodeSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyEpisodeSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub air_date: NaiveDate,
}

/// `DailySeasonSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailySeasonSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub year: i32,
}

/// `AnimeEpisodeSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeEpisodeSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub absolute_episode_number: i32,
    pub episode_number: i32,
    pub season_number: i32,
    pub is_season_search: bool,
}

/// `AnimeSeasonSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeSeasonSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub season_number: i32,
    pub season_scene_titles: Vec<String>,
}

impl AnimeSeasonSearchCriteria {
    /// Upstream `CleanSeasonSceneTitles` (case-insensitive de-duplication).
    pub fn clean_season_scene_titles(&self) -> Vec<String> {
        dedup_ignore_case(
            self.season_scene_titles
                .iter()
                .map(|t| clean_scene_title(t)),
        )
    }

    /// Upstream `AllSeasonSceneTitles` (case-insensitive de-duplication).
    pub fn all_season_scene_titles(&self) -> Vec<String> {
        dedup_ignore_case(
            self.season_scene_titles
                .iter()
                .cloned()
                .chain(self.clean_season_scene_titles()),
        )
    }
}

fn dedup_ignore_case(iter: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in iter {
        if !out.iter().any(|o| o.to_lowercase() == item.to_lowercase()) {
            out.push(item);
        }
    }
    out
}

/// `SpecialEpisodeSearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecialEpisodeSearchCriteria {
    #[serde(flatten)]
    pub base: SearchCriteriaBase,
    pub episode_query_titles: Vec<String>,
}

/// A search request passed to [`crate::Indexer::search`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SearchCriteria {
    SingleEpisode(SingleEpisodeSearchCriteria),
    Season(SeasonSearchCriteria),
    DailyEpisode(DailyEpisodeSearchCriteria),
    DailySeason(DailySeasonSearchCriteria),
    AnimeEpisode(AnimeEpisodeSearchCriteria),
    AnimeSeason(AnimeSeasonSearchCriteria),
    Special(SpecialEpisodeSearchCriteria),
}

impl SearchCriteria {
    /// The fields shared by every kind of search.
    pub fn base(&self) -> &SearchCriteriaBase {
        match self {
            Self::SingleEpisode(c) => &c.base,
            Self::Season(c) => &c.base,
            Self::DailyEpisode(c) => &c.base,
            Self::DailySeason(c) => &c.base,
            Self::AnimeEpisode(c) => &c.base,
            Self::AnimeSeason(c) => &c.base,
            Self::Special(c) => &c.base,
        }
    }

    /// The searched series.
    pub fn series(&self) -> &SeriesSearchInfo {
        &self.base().series
    }
}

impl std::fmt::Display for SearchCriteria {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let title = &self.series().title;
        match self {
            Self::SingleEpisode(c) => write!(
                f,
                "[{title} : S{:02}E{:02}]",
                c.season_number, c.episode_number
            ),
            Self::Season(c) => write!(f, "[{title} : S{:02}]", c.season_number),
            Self::DailyEpisode(c) => write!(f, "[{title} : {}]", c.air_date.format("%Y-%m-%d")),
            Self::DailySeason(c) => write!(f, "[{title} : {}]", c.year),
            Self::AnimeEpisode(c) => write!(
                f,
                "[{title} : S{:02}E{:02} ({:02})]",
                c.season_number, c.episode_number, c.absolute_episode_number
            ),
            Self::AnimeSeason(c) => write!(f, "[{title} : S{:02}]", c.season_number),
            Self::Special(c) => write!(f, "[{title}: {}]", c.episode_query_titles.join(",")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_scene_titles_like_upstream() {
        assert_eq!(clean_scene_title("The Office (US)"), "Office+US");
        assert_eq!(clean_scene_title("Law & Order: SVU"), "Law+and+Order+SVU");
        assert_eq!(clean_scene_title("Grey's Anatomy"), "Greys+Anatomy");
        assert_eq!(clean_scene_title("Pokémon"), "Pokemon");
    }

    #[test]
    fn all_scene_titles_dedups() {
        let base = SearchCriteriaBase {
            scene_titles: vec!["Mr. Robot".into(), "Mr Robot".into()],
            ..Default::default()
        };
        assert_eq!(base.clean_scene_titles(), vec!["Mr+Robot".to_string()]);
        assert_eq!(
            base.all_scene_titles(),
            vec![
                "Mr. Robot".to_string(),
                "Mr Robot".to_string(),
                "Mr+Robot".to_string()
            ]
        );
    }
}
