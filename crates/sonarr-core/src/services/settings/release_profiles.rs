//! `Profiles/Releases/ReleaseProfileService.cs` over `ReleaseProfiles`.

use sonarr_db::repositories::profiles::{ReleaseProfileRepository, ReleaseProfileRow};

use super::{publish, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::ids::{IndexerId, ReleaseProfileId, TagId};
use crate::models::ReleaseProfile;

pub(super) fn row_to_model(row: ReleaseProfileRow) -> ReleaseProfile {
    ReleaseProfile {
        id: ReleaseProfileId::new(row.id),
        name: row.name,
        enabled: row.enabled,
        required: row.required,
        ignored: row.ignored,
        air_date_restriction: row.air_date_restriction,
        air_date_grace_period: row.air_date_grace_period,
        allow_season_pack_without_all_episodes_aired: row
            .allow_season_pack_without_all_episodes_aired,
        // `0` (any indexer) written by older clients means "all indexers".
        indexer_ids: row
            .indexer_ids
            .into_iter()
            .filter(|i| *i != 0)
            .map(IndexerId::new)
            .collect(),
        tags: row.tags.into_iter().map(TagId::new).collect(),
        excluded_tags: row.excluded_tags.into_iter().map(TagId::new).collect(),
    }
}

fn model_to_row(p: &ReleaseProfile) -> ReleaseProfileRow {
    ReleaseProfileRow {
        id: p.id.get(),
        name: p.name.clone(),
        enabled: p.enabled,
        required: p.required.clone(),
        ignored: p.ignored.clone(),
        air_date_restriction: p.air_date_restriction,
        air_date_grace_period: p.air_date_grace_period,
        allow_season_pack_without_all_episodes_aired: p
            .allow_season_pack_without_all_episodes_aired,
        indexer_ids: p
            .indexer_ids
            .iter()
            .map(|i| i.get())
            .filter(|i| *i != 0)
            .collect(),
        tags: p.tags.iter().map(|t| t.get()).collect(),
        excluded_tags: p.excluded_tags.iter().map(|t| t.get()).collect(),
    }
}

/// Upstream `ReleaseProfileService`.
#[derive(Debug, Clone)]
pub struct ReleaseProfileService {
    ctx: AppContext,
    repo: ReleaseProfileRepository,
}

impl ReleaseProfileService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: ReleaseProfileRepository::new(ctx.main_db().pool()),
        }
    }

    pub async fn all(&self) -> SettingsResult<Vec<ReleaseProfile>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(row_to_model)
            .collect())
    }

    pub async fn get(&self, id: ReleaseProfileId) -> SettingsResult<ReleaseProfile> {
        Ok(row_to_model(self.repo.get(id.get()).await?))
    }

    pub async fn add(&self, profile: &ReleaseProfile) -> SettingsResult<ReleaseProfile> {
        let mut row = model_to_row(profile);
        row.id = 0;
        let saved = row_to_model(self.repo.insert(row).await?);
        publish(&self.ctx, "releaseprofile", ResourceAction::Created, None);
        Ok(saved)
    }

    pub async fn update(&self, profile: &ReleaseProfile) -> SettingsResult<()> {
        self.repo.update(&model_to_row(profile)).await?;
        publish(&self.ctx, "releaseprofile", ResourceAction::Updated, None);
        Ok(())
    }

    pub async fn delete(&self, id: ReleaseProfileId) -> SettingsResult<()> {
        self.repo.delete(id.get()).await?;
        publish(&self.ctx, "releaseprofile", ResourceAction::Deleted, None);
        Ok(())
    }

    /// Whether an indexer with `id` exists (`IIndexerFactory.Exists`).
    pub async fn indexer_exists(&self, id: IndexerId) -> SettingsResult<bool> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM \"Indexers\" WHERE \"Id\" = ?")
            .bind(id.get())
            .fetch_one(self.ctx.main_db().pool())
            .await?;
        Ok(n > 0)
    }
}
