//! `NamingConfig` (`Organizer/NamingConfigRepository.cs`): a single row.
//!
//! Upstream's `NamingConfigService.GetConfig` reads the only row and, when
//! the table is empty, inserts `NamingConfig.Default`;
//! [`NamingConfigRepository::get_or_insert`] does that with the default
//! row supplied by the caller.

use sqlx::sqlite::SqliteRow;

use super::crud::{bool_or_false, col, Entity, Repository, SqlValue};
use crate::error::DbResult;

/// The `NamingConfig` row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NamingConfigRow {
    pub id: i32,
    /// NULL reads as `false`.
    pub rename_episodes: bool,
    pub replace_illegal_characters: bool,
    /// `ColonReplacementFormat`: Delete=0, Dash=1, SpaceDash=2,
    /// SpaceDashSpace=3, Smart=4, Custom=5.
    pub colon_replacement_format: i32,
    pub custom_colon_replacement_format: String,
    /// `MultiEpisodeStyle`: Extend=0, Duplicate=1, Repeat=2, Scene=3,
    /// Range=4, PrefixedRange=5.
    pub multi_episode_style: i32,
    pub standard_episode_format: Option<String>,
    pub daily_episode_format: Option<String>,
    pub anime_episode_format: Option<String>,
    pub series_folder_format: Option<String>,
    pub season_folder_format: Option<String>,
    pub specials_folder_format: Option<String>,
}

impl Entity for NamingConfigRow {
    const TABLE: &'static str = "NamingConfig";
    const COLUMNS: &'static [&'static str] = &[
        "RenameEpisodes",
        "ReplaceIllegalCharacters",
        "ColonReplacementFormat",
        "CustomColonReplacementFormat",
        "MultiEpisodeStyle",
        "StandardEpisodeFormat",
        "DailyEpisodeFormat",
        "AnimeEpisodeFormat",
        "SeriesFolderFormat",
        "SeasonFolderFormat",
        "SpecialsFolderFormat",
    ];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![
            SqlValue::from(self.rename_episodes),
            SqlValue::from(self.replace_illegal_characters),
            SqlValue::from(self.colon_replacement_format),
            SqlValue::from(&self.custom_colon_replacement_format),
            SqlValue::from(self.multi_episode_style),
            SqlValue::from(self.standard_episode_format.clone()),
            SqlValue::from(self.daily_episode_format.clone()),
            SqlValue::from(self.anime_episode_format.clone()),
            SqlValue::from(self.series_folder_format.clone()),
            SqlValue::from(self.season_folder_format.clone()),
            SqlValue::from(self.specials_folder_format.clone()),
        ])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        let custom: Option<String> = col(row, "CustomColonReplacementFormat")?;
        Ok(NamingConfigRow {
            id: col(row, "Id")?,
            rename_episodes: bool_or_false(row, "RenameEpisodes")?,
            replace_illegal_characters: col(row, "ReplaceIllegalCharacters")?,
            colon_replacement_format: col(row, "ColonReplacementFormat")?,
            custom_colon_replacement_format: custom.unwrap_or_default(),
            multi_episode_style: col(row, "MultiEpisodeStyle")?,
            standard_episode_format: col(row, "StandardEpisodeFormat")?,
            daily_episode_format: col(row, "DailyEpisodeFormat")?,
            anime_episode_format: col(row, "AnimeEpisodeFormat")?,
            series_folder_format: col(row, "SeriesFolderFormat")?,
            season_folder_format: col(row, "SeasonFolderFormat")?,
            specials_folder_format: col(row, "SpecialsFolderFormat")?,
        })
    }
}

/// Repository over `NamingConfig`.
pub type NamingConfigRepository = Repository<NamingConfigRow>;

impl Repository<NamingConfigRow> {
    /// The naming config row, inserting `default` first when the table is
    /// empty (upstream `NamingConfigService.GetConfig`).
    pub async fn get_or_insert(&self, default: NamingConfigRow) -> DbResult<NamingConfigRow> {
        if let Some(existing) = self.single_or_default().await? {
            return Ok(existing);
        }
        let mut inserted = self.insert_many_if_empty(vec![default]).await?;
        match inserted.pop() {
            Some(row) => Ok(row),
            // Another writer inserted concurrently: read theirs.
            None => self
                .single_or_default()
                .await?
                .ok_or(crate::error::DbError::NotFound {
                    entity: "NamingConfig",
                    id: 0,
                }),
        }
    }
}
