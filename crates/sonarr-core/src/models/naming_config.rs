//! `Organizer/NamingConfig.cs` (table `NamingConfig`) and its enums from
//! `FileNameBuilder.cs`.

use serde::{Deserialize, Serialize};

use crate::ids::NamingConfigId;

int_enum! {
    /// `MultiEpisodeStyle`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum MultiEpisodeStyle {
        Extend = 0,
        Duplicate = 1,
        Repeat = 2,
        Scene = 3,
        Range = 4,
        #[default]
        PrefixedRange = 5,
    }
}

int_enum! {
    /// `ColonReplacementFormat`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum ColonReplacementFormat {
        Delete = 0,
        Dash = 1,
        SpaceDash = 2,
        SpaceDashSpace = 3,
        #[default]
        Smart = 4,
        Custom = 5,
    }
}

/// File and folder naming settings. [`Default`] is upstream's
/// `NamingConfig.Default`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NamingConfig {
    pub id: NamingConfigId,
    pub rename_episodes: bool,
    pub replace_illegal_characters: bool,
    pub colon_replacement_format: ColonReplacementFormat,
    pub custom_colon_replacement_format: String,
    pub multi_episode_style: MultiEpisodeStyle,
    pub standard_episode_format: String,
    pub daily_episode_format: String,
    pub anime_episode_format: String,
    pub series_folder_format: String,
    pub season_folder_format: String,
    pub specials_folder_format: String,
}

impl Default for NamingConfig {
    fn default() -> Self {
        Self {
            id: NamingConfigId::default(),
            rename_episodes: false,
            replace_illegal_characters: true,
            colon_replacement_format: ColonReplacementFormat::Smart,
            custom_colon_replacement_format: String::new(),
            multi_episode_style: MultiEpisodeStyle::PrefixedRange,
            standard_episode_format:
                "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}"
                    .to_string(),
            daily_episode_format: "{Series Title} - {Air-Date} - {Episode Title} {Quality Full}"
                .to_string(),
            anime_episode_format:
                "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}"
                    .to_string(),
            series_folder_format: "{Series Title}".to_string(),
            season_folder_format: "Season {season}".to_string(),
            specials_folder_format: "Specials".to_string(),
        }
    }
}
