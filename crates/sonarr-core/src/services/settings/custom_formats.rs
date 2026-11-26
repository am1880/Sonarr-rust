//! `CustomFormats/CustomFormatService.cs` over `CustomFormats`, and the
//! `ICustomFormatCalculationService` port over all stored formats.

use std::collections::HashMap;

use sonarr_db::repositories::profiles::{
    CustomFormatRepository, CustomFormatRow, SpecificationRow,
};

use super::quality_profiles::QualityProfileService;
use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::custom_formats::{
    history_data_values, parse_custom_formats, CustomFormatInput, SourceTitleRelease, Specification,
};
use crate::decision::ports::{CustomFormatCalculator, HistoryItem};
use crate::ids::CustomFormatId;
use crate::models::{CustomFormat, EpisodeFile, RemoteEpisode, Series};

pub(super) fn spec_from_row(row: &SpecificationRow) -> SettingsResult<Specification> {
    let wrapper = serde_json::json!({ "type": row.type_name, "body": row.body });
    Specification::from_stored_json(&wrapper)
        .map_err(|e| SettingsError::Invalid(format!("CustomFormats.Specifications: {e}")))
}

pub(super) fn spec_to_row(spec: &Specification) -> SpecificationRow {
    let stored = spec.to_stored_json();
    SpecificationRow {
        type_name: spec.kind.type_name().to_owned(),
        body: stored
            .get("body")
            .cloned()
            .unwrap_or(serde_json::Value::Object(Default::default())),
    }
}

fn row_to_model(row: CustomFormatRow) -> SettingsResult<CustomFormat> {
    Ok(CustomFormat {
        id: CustomFormatId::new(row.id),
        name: row.name,
        include_custom_format_when_renaming: row.include_custom_format_when_renaming,
        specifications: row
            .specifications
            .iter()
            .map(spec_from_row)
            .collect::<SettingsResult<_>>()?,
    })
}

fn model_to_row(cf: &CustomFormat) -> CustomFormatRow {
    CustomFormatRow {
        id: cf.id.get(),
        name: cf.name.clone(),
        include_custom_format_when_renaming: cf.include_custom_format_when_renaming,
        specifications: cf.specifications.iter().map(spec_to_row).collect(),
    }
}

/// Upstream `CustomFormatService`.
#[derive(Debug, Clone)]
pub struct CustomFormatService {
    ctx: AppContext,
    repo: CustomFormatRepository,
}

impl CustomFormatService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: CustomFormatRepository::new(ctx.main_db().pool()),
        }
    }

    /// Every format, ordered by id.
    pub async fn all(&self) -> SettingsResult<Vec<CustomFormat>> {
        self.repo
            .all()
            .await?
            .into_iter()
            .map(row_to_model)
            .collect()
    }

    /// Upstream `GetById`.
    pub async fn get(&self, id: CustomFormatId) -> SettingsResult<CustomFormat> {
        row_to_model(self.repo.get(id.get()).await?)
    }

    /// Upstream `Insert`: store, then add a zero score for it to every
    /// quality profile (`CustomFormatAddedEvent`).
    pub async fn insert(&self, format: &CustomFormat) -> SettingsResult<CustomFormat> {
        let mut row = model_to_row(format);
        row.id = 0;
        let saved = row_to_model(self.repo.insert(row).await?)?;
        QualityProfileService::new(&self.ctx)
            .on_custom_format_added(saved.id)
            .await?;
        publish(&self.ctx, "customformat", ResourceAction::Created, None);
        Ok(saved)
    }

    /// Upstream `Update`.
    pub async fn update(&self, format: &CustomFormat) -> SettingsResult<()> {
        self.repo.update(&model_to_row(format)).await?;
        publish(&self.ctx, "customformat", ResourceAction::Updated, None);
        Ok(())
    }

    /// Upstream `Update(List)`.
    pub async fn update_many(&self, formats: &[CustomFormat]) -> SettingsResult<()> {
        let rows: Vec<CustomFormatRow> = formats.iter().map(model_to_row).collect();
        self.repo.update_many(&rows).await?;
        publish(&self.ctx, "customformat", ResourceAction::Updated, None);
        Ok(())
    }

    /// Upstream `Delete`: remove it from every profile, then delete it.
    pub async fn delete(&self, id: CustomFormatId) -> SettingsResult<()> {
        self.delete_many(&[id]).await
    }

    /// Upstream `Delete(List)`. Every id must exist.
    pub async fn delete_many(&self, ids: &[CustomFormatId]) -> SettingsResult<()> {
        let profiles = QualityProfileService::new(&self.ctx);
        for id in ids {
            self.repo.get(id.get()).await?;
            profiles.on_custom_format_deleted(*id).await?;
            self.repo.delete(id.get()).await?;
            publish(
                &self.ctx,
                "customformat",
                ResourceAction::Deleted,
                Some(serde_json::json!({ "id": id.get() })),
            );
        }
        Ok(())
    }
}

/// The `CustomFormatCalculator` port over a snapshot of every stored
/// custom format (upstream `CustomFormatCalculationService`, whose format
/// list is cached the same way).
#[derive(Debug, Clone, Default)]
pub struct DbCustomFormatCalculator {
    formats: Vec<CustomFormat>,
}

impl DbCustomFormatCalculator {
    /// Loads every custom format.
    pub async fn load(ctx: &AppContext) -> SettingsResult<Self> {
        Ok(Self {
            formats: CustomFormatService::new(ctx).all().await?,
        })
    }

    /// A calculator over these formats.
    pub fn with_formats(formats: Vec<CustomFormat>) -> Self {
        Self { formats }
    }

    /// The formats it matches against.
    pub fn formats(&self) -> &[CustomFormat] {
        &self.formats
    }
}

impl CustomFormatCalculator for DbCustomFormatCalculator {
    fn for_remote_episode(&self, remote_episode: &RemoteEpisode, size: i64) -> Vec<CustomFormat> {
        let input = CustomFormatInput::from_remote_episode(remote_episode, size);
        parse_custom_formats(&input, &self.formats)
    }

    fn for_episode_file(&self, episode_file: &EpisodeFile, series: &Series) -> Vec<CustomFormat> {
        let input = CustomFormatInput::from_episode_file(episode_file, series);
        parse_custom_formats(&input, &self.formats)
    }

    fn for_history(&self, history: &HistoryItem, series: &Series) -> Vec<CustomFormat> {
        let data: HashMap<String, String> = history
            .data
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let (size, indexer_flags, release_type) = history_data_values(&data);
        let parsed = sonarr_parser::title::parse_title(&history.source_title);
        let release = SourceTitleRelease {
            source_title: &history.source_title,
            parsed: parsed.as_ref(),
            quality: history.quality,
            languages: &history.languages,
            size,
            indexer_flags,
            release_type,
        };
        let input = CustomFormatInput::from_source_title(&release, series);
        parse_custom_formats(&input, &self.formats)
    }
}
