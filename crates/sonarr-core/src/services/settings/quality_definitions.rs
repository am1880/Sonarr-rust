//! `Qualities/QualityDefinitionService.cs` over `QualityDefinitions`.
//!
//! # Where the sizes live
//!
//! At schema 241 the table stores only `Quality` and `Title`; upstream
//! migration 207 moved the size limits into every quality profile's items.
//! The v3 API (and the v4 UI, which edits sizes on the quality definitions
//! page) still presents them per definition, so this service maps them:
//!
//! * **read**: a definition's `min/max/preferredSize` are those of the
//!   quality's leaf item in the first profile (lowest id) that has any size
//!   set for it, else upstream's default definition sizes;
//! * **write**: sizes of an updated definition are applied to that quality
//!   in every profile (upstream `UpdateAllSizeLimits`), so the next read
//!   returns them. With no quality profile at all, sizes are not stored.
//!
//! `Weight` and `GroupName` always come from the default definitions.

use sonarr_db::repositories::profiles::{QualityDefinitionRepository, QualityDefinitionRow};
use sonarr_parser::quality::{default_quality_definition, DEFAULT_QUALITY_DEFINITIONS};
use sonarr_parser::Quality;

use super::quality_profiles::{leaf_mut, QualityProfileService, QualityProfileSizeLimit};
use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::ids::QualityDefinitionId;
use crate::models::{QualityDefinition, QualityProfile};

/// Upstream `QualityDefinitionService`.
#[derive(Debug, Clone)]
pub struct QualityDefinitionService {
    ctx: AppContext,
    repo: QualityDefinitionRepository,
}

fn sizes_from_profiles(
    profiles: &mut [QualityProfile],
    quality: Quality,
) -> Option<(Option<f64>, Option<f64>, Option<f64>)> {
    profiles.iter_mut().find_map(|p| {
        let item = leaf_mut(p, quality)?;
        (item.min_size.is_some() || item.max_size.is_some() || item.preferred_size.is_some())
            .then_some((item.min_size, item.max_size, item.preferred_size))
    })
}

impl QualityDefinitionService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: QualityDefinitionRepository::new(ctx.main_db().pool()),
        }
    }

    fn to_model(
        row: QualityDefinitionRow,
        profiles: &mut [QualityProfile],
    ) -> Option<QualityDefinition> {
        let quality = Quality::find_by_id(row.quality)?;
        let default = default_quality_definition(quality)?;
        let (min_size, max_size, preferred_size) = sizes_from_profiles(profiles, quality)
            .unwrap_or((
                Some(default.min_size),
                default.max_size,
                Some(default.preferred_size),
            ));
        Some(QualityDefinition {
            id: QualityDefinitionId::new(row.id),
            quality,
            title: row.title,
            group_name: default.group_name.map(str::to_owned),
            weight: default.weight,
            min_size,
            max_size,
            preferred_size,
        })
    }

    /// Every definition ordered by weight (upstream `All`). Rows for
    /// unknown qualities are skipped.
    pub async fn all(&self) -> SettingsResult<Vec<QualityDefinition>> {
        let mut profiles = QualityProfileService::new(&self.ctx).all().await?;
        let mut all: Vec<QualityDefinition> = self
            .repo
            .all()
            .await?
            .into_iter()
            .filter_map(|row| Self::to_model(row, &mut profiles))
            .collect();
        all.sort_by_key(|d| d.weight);
        Ok(all)
    }

    /// Upstream `GetById`.
    pub async fn get(&self, id: QualityDefinitionId) -> SettingsResult<QualityDefinition> {
        self.all()
            .await?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or(SettingsError::NotFound {
                entity: "QualityDefinition",
                id: i64::from(id.get()),
            })
    }

    /// Upstream `Get(Quality)`.
    pub async fn get_for_quality(&self, quality: Quality) -> SettingsResult<QualityDefinition> {
        self.all()
            .await?
            .into_iter()
            .find(|d| d.quality == quality)
            .ok_or(SettingsError::NotFound {
                entity: "QualityDefinition",
                id: i64::from(quality.id),
            })
    }

    /// Upstream `Update` (plus the v3 controller's size propagation).
    pub async fn update(&self, definition: &QualityDefinition) -> SettingsResult<()> {
        self.update_many(std::slice::from_ref(definition)).await
    }

    /// Upstream `UpdateMany` (plus the v3 controller's size propagation):
    /// titles are stored, sizes applied to every quality profile.
    pub async fn update_many(&self, definitions: &[QualityDefinition]) -> SettingsResult<()> {
        let mut rows = Vec::with_capacity(definitions.len());
        for d in definitions {
            let existing = self.repo.get(d.id.get()).await?;
            rows.push(QualityDefinitionRow {
                id: existing.id,
                // Upstream writes the quality from the request; keep the
                // stored one so a definition can't be re-pointed.
                quality: existing.quality,
                title: d.title.clone(),
            });
        }
        self.repo.update_many(&rows).await?;
        let limits: Vec<QualityProfileSizeLimit> = definitions
            .iter()
            .zip(&rows)
            .filter_map(|(d, row)| {
                let limit = QualityProfileSizeLimit {
                    quality: Quality::find_by_id(row.quality)?,
                    min_size: d.min_size,
                    max_size: d.max_size,
                    preferred_size: d.preferred_size,
                };
                limit.has_any().then_some(limit)
            })
            .collect();
        if !limits.is_empty() {
            QualityProfileService::new(&self.ctx)
                .update_all_size_limits(&limits)
                .await?;
        }
        for row in &rows {
            publish(
                &self.ctx,
                "qualitydefinition",
                ResourceAction::Updated,
                Some(serde_json::json!({ "id": row.id })),
            );
        }
        Ok(())
    }

    /// Upstream `InsertMissingDefinitions` (at start-up): one row per
    /// default quality, keeping existing titles, deleting unknown ones.
    pub async fn insert_missing_definitions(&self) -> SettingsResult<()> {
        let mut defaults: Vec<_> = DEFAULT_QUALITY_DEFINITIONS.iter().collect();
        defaults.sort_by_key(|d| d.weight);
        let rows = defaults
            .into_iter()
            .map(|d| QualityDefinitionRow {
                id: 0,
                quality: d.quality.id,
                title: d.title().to_owned(),
            })
            .collect();
        self.repo.insert_missing(rows).await?;
        Ok(())
    }
}
