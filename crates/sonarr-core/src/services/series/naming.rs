//! The naming config and series folder names (upstream
//! `IBuildFileNames.GetSeriesFolder`) for the series area.
//!
//! Reads the `NamingConfig` row without inserting one: an empty table means
//! upstream's defaults (the settings area owns writing it).

use std::sync::Arc;

use sonarr_db::repositories::profiles::{NamingConfigRepository, NamingConfigRow};
use sqlx::SqlitePool;

use super::SeriesResult;
use crate::ids::NamingConfigId;
use crate::models::{ColonReplacementFormat, MultiEpisodeStyle, NamingConfig, Series};
use crate::naming::FileNameBuilder;
use crate::tv::ports::SeriesFolderNamer;

fn or_default(value: &Option<String>, default: &str) -> String {
    value
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// `NamingConfigRow` → `NamingConfig` (blank formats read as defaults).
pub fn naming_config_from_row(row: &NamingConfigRow) -> NamingConfig {
    let d = NamingConfig::default();
    NamingConfig {
        id: NamingConfigId::new(row.id),
        rename_episodes: row.rename_episodes,
        replace_illegal_characters: row.replace_illegal_characters,
        colon_replacement_format: ColonReplacementFormat::from_i32(row.colon_replacement_format)
            .unwrap_or(d.colon_replacement_format),
        custom_colon_replacement_format: row.custom_colon_replacement_format.clone(),
        multi_episode_style: MultiEpisodeStyle::from_i32(row.multi_episode_style)
            .unwrap_or(d.multi_episode_style),
        standard_episode_format: or_default(
            &row.standard_episode_format,
            &d.standard_episode_format,
        ),
        daily_episode_format: or_default(&row.daily_episode_format, &d.daily_episode_format),
        anime_episode_format: or_default(&row.anime_episode_format, &d.anime_episode_format),
        series_folder_format: or_default(&row.series_folder_format, &d.series_folder_format),
        season_folder_format: or_default(&row.season_folder_format, &d.season_folder_format),
        specials_folder_format: or_default(&row.specials_folder_format, &d.specials_folder_format),
    }
}

/// The stored naming config, or upstream's defaults.
pub async fn load_naming_config(pool: &SqlitePool) -> SeriesResult<NamingConfig> {
    Ok(NamingConfigRepository::new(pool)
        .single_or_default()
        .await?
        .as_ref()
        .map(naming_config_from_row)
        .unwrap_or_default())
}

/// [`SeriesFolderNamer`] over a loaded naming config.
#[derive(Debug, Clone)]
pub struct ConfigNamer {
    config: NamingConfig,
}

impl ConfigNamer {
    pub fn new(config: NamingConfig) -> Self {
        Self { config }
    }

    /// `GetSeriesFolder(series)`.
    pub fn folder(&self, series: &Series) -> String {
        FileNameBuilder::new(&self.config).get_series_folder(series)
    }

    /// `GetSeriesFolder(series, title)`.
    pub fn folder_with_title(&self, series: &Series, title: &str) -> String {
        FileNameBuilder::new(&self.config).get_series_folder_with_title(series, title)
    }

    pub fn into_arc(self) -> Arc<dyn SeriesFolderNamer> {
        Arc::new(self)
    }
}

impl SeriesFolderNamer for ConfigNamer {
    fn series_folder(&self, series: &Series) -> String {
        self.folder(series)
    }
}
