//! `Organizer/NamingConfigService.cs` over the single `NamingConfig` row.

use sonarr_db::repositories::profiles::{NamingConfigRepository, NamingConfigRow};

use super::{publish, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::ids::NamingConfigId;
use crate::models::{ColonReplacementFormat, MultiEpisodeStyle, NamingConfig};

fn row_to_model(row: NamingConfigRow) -> NamingConfig {
    NamingConfig {
        id: NamingConfigId::new(row.id),
        rename_episodes: row.rename_episodes,
        replace_illegal_characters: row.replace_illegal_characters,
        colon_replacement_format: ColonReplacementFormat::from_i32(row.colon_replacement_format)
            .unwrap_or_default(),
        custom_colon_replacement_format: row.custom_colon_replacement_format,
        multi_episode_style: MultiEpisodeStyle::from_i32(row.multi_episode_style)
            .unwrap_or_default(),
        standard_episode_format: row.standard_episode_format.unwrap_or_default(),
        daily_episode_format: row.daily_episode_format.unwrap_or_default(),
        anime_episode_format: row.anime_episode_format.unwrap_or_default(),
        series_folder_format: row.series_folder_format.unwrap_or_default(),
        season_folder_format: row.season_folder_format.unwrap_or_default(),
        specials_folder_format: row.specials_folder_format.unwrap_or_default(),
    }
}

fn model_to_row(n: &NamingConfig) -> NamingConfigRow {
    NamingConfigRow {
        id: n.id.get(),
        rename_episodes: n.rename_episodes,
        replace_illegal_characters: n.replace_illegal_characters,
        colon_replacement_format: n.colon_replacement_format.as_i32(),
        custom_colon_replacement_format: n.custom_colon_replacement_format.clone(),
        multi_episode_style: n.multi_episode_style.as_i32(),
        standard_episode_format: Some(n.standard_episode_format.clone()),
        daily_episode_format: Some(n.daily_episode_format.clone()),
        anime_episode_format: Some(n.anime_episode_format.clone()),
        series_folder_format: Some(n.series_folder_format.clone()),
        season_folder_format: Some(n.season_folder_format.clone()),
        specials_folder_format: Some(n.specials_folder_format.clone()),
    }
}

/// Upstream `NamingConfigService`.
#[derive(Debug, Clone)]
pub struct NamingConfigService {
    ctx: AppContext,
    repo: NamingConfigRepository,
}

impl NamingConfigService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: NamingConfigRepository::new(ctx.main_db().pool()),
        }
    }

    /// Upstream `GetConfig`: the row, inserting `NamingConfig.Default` when
    /// the table is empty.
    pub async fn get(&self) -> SettingsResult<NamingConfig> {
        let mut default = model_to_row(&NamingConfig::default());
        default.id = 0;
        Ok(row_to_model(self.repo.get_or_insert(default).await?))
    }

    /// Upstream `Save`: the stored row is replaced (its id kept).
    pub async fn save(&self, config: &NamingConfig) -> SettingsResult<NamingConfig> {
        let current = self.get().await?;
        let mut row = model_to_row(config);
        row.id = current.id.get();
        self.repo.update(&row).await?;
        publish(&self.ctx, "namingconfig", ResourceAction::Updated, None);
        Ok(row_to_model(row))
    }
}
