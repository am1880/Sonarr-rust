//! `Profiles/Delay/DelayProfileService.cs` over `DelayProfiles`.

use std::collections::BTreeSet;

use sonarr_db::repositories::profiles::{
    DelayProfileRepository, DelayProfileRow, DEFAULT_DELAY_PROFILE_ID,
};

use super::{publish, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::decision::settings::{best_delay_profile_for_tags, default_delay_profile};
use crate::ids::{DelayProfileId, TagId};
use crate::models::{DelayProfile, DownloadProtocol};

pub(super) fn row_to_model(row: DelayProfileRow) -> DelayProfile {
    DelayProfile {
        id: DelayProfileId::new(row.id),
        enable_usenet: row.enable_usenet,
        enable_torrent: row.enable_torrent,
        preferred_protocol: DownloadProtocol::from_i32(row.preferred_protocol).unwrap_or_default(),
        usenet_delay: row.usenet_delay,
        torrent_delay: row.torrent_delay,
        order: row.order,
        bypass_if_highest_quality: row.bypass_if_highest_quality,
        bypass_if_above_custom_format_score: row.bypass_if_above_custom_format_score,
        minimum_custom_format_score: row.minimum_custom_format_score,
        tags: row.tags.into_iter().map(TagId::new).collect(),
    }
}

fn model_to_row(p: &DelayProfile) -> DelayProfileRow {
    DelayProfileRow {
        id: p.id.get(),
        enable_usenet: p.enable_usenet,
        enable_torrent: p.enable_torrent,
        preferred_protocol: p.preferred_protocol.as_i32(),
        usenet_delay: p.usenet_delay,
        torrent_delay: p.torrent_delay,
        order: p.order,
        bypass_if_highest_quality: p.bypass_if_highest_quality,
        bypass_if_above_custom_format_score: p.bypass_if_above_custom_format_score,
        minimum_custom_format_score: p.minimum_custom_format_score,
        tags: p.tags.iter().map(|t| t.get()).collect(),
    }
}

/// Upstream `DelayProfileService`.
#[derive(Debug, Clone)]
pub struct DelayProfileService {
    ctx: AppContext,
    repo: DelayProfileRepository,
}

impl DelayProfileService {
    /// Id of the global (default) delay profile.
    pub const DEFAULT_ID: DelayProfileId = DelayProfileId::new(DEFAULT_DELAY_PROFILE_ID);

    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: DelayProfileRepository::new(ctx.main_db().pool()),
        }
    }

    /// Every profile, ordered by id (upstream `All`).
    pub async fn all(&self) -> SettingsResult<Vec<DelayProfile>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(row_to_model)
            .collect())
    }

    /// Upstream `Get`.
    pub async fn get(&self, id: DelayProfileId) -> SettingsResult<DelayProfile> {
        Ok(row_to_model(self.repo.get(id.get()).await?))
    }

    /// Upstream `Add`: appended with `Order` = current count.
    pub async fn add(&self, profile: &DelayProfile) -> SettingsResult<DelayProfile> {
        let mut row = model_to_row(profile);
        row.id = 0;
        row.order = i32::try_from(self.repo.count().await?).unwrap_or(i32::MAX);
        let saved = row_to_model(self.repo.insert(row).await?);
        publish(&self.ctx, "delayprofile", ResourceAction::Created, None);
        Ok(saved)
    }

    /// Upstream `Update`.
    pub async fn update(&self, profile: &DelayProfile) -> SettingsResult<()> {
        self.repo.update(&model_to_row(profile)).await?;
        publish(&self.ctx, "delayprofile", ResourceAction::Updated, None);
        Ok(())
    }

    /// Upstream `Delete`: removes the profile and renumbers the others
    /// `1..` (the default profile keeps its order).
    pub async fn delete(&self, id: DelayProfileId) -> SettingsResult<()> {
        self.repo.delete(id.get()).await?;
        let mut all = self.repo.all_ordered().await?;
        for (i, p) in all.iter_mut().enumerate() {
            if p.id == DEFAULT_DELAY_PROFILE_ID {
                continue;
            }
            p.order = i32::try_from(i + 1).unwrap_or(i32::MAX);
        }
        self.repo.update_many(&all).await?;
        publish(&self.ctx, "delayprofile", ResourceAction::Deleted, None);
        Ok(())
    }

    /// Upstream `AllForTag`.
    pub async fn all_for_tag(&self, tag: TagId) -> SettingsResult<Vec<DelayProfile>> {
        Ok(self
            .all()
            .await?
            .into_iter()
            .filter(|p| p.tags.contains(&tag))
            .collect())
    }

    /// Upstream `BestForTags`.
    pub async fn best_for_tags(&self, tags: &BTreeSet<TagId>) -> SettingsResult<DelayProfile> {
        Ok(best_delay_profile_for_tags(&self.all().await?, tags))
    }

    /// Upstream `Reorder(id, afterId)`: moves `id` right after `after`
    /// (to the front when `None`) and returns every profile.
    pub async fn reorder(
        &self,
        id: DelayProfileId,
        after: Option<DelayProfileId>,
    ) -> SettingsResult<Vec<DelayProfile>> {
        let mut all = self.repo.all_ordered().await?;
        let Some(moving) = all.iter().find(|d| d.id == id.get()).cloned() else {
            return self.all().await;
        };
        let after = after.and_then(|a| all.iter().find(|d| d.id == a.get()).cloned());

        let after_order = match &after {
            None => 0,
            Some(a) if moving.order < a.order => a.order - 1,
            Some(a) => a.order,
        };
        let mut after_count = after_order + 2;
        let moving_order = moving.order;

        for p in &mut all {
            if p.id == DEFAULT_DELAY_PROFILE_ID {
                continue;
            }
            if p.id == id.get() {
                p.order = after_order + 1;
            } else if after.as_ref().is_some_and(|a| a.id == p.id) {
                p.order = after_order;
            } else if p.order > after_order {
                p.order = after_count;
                after_count += 1;
            } else if p.order > moving_order {
                p.order -= 1;
            }
        }
        self.repo.update_many(&all).await?;
        publish(&self.ctx, "delayprofile", ResourceAction::Sync, None);
        self.all().await
    }

    /// Makes sure the global profile (id 1) exists; the baseline seeds it,
    /// but a database whose row was removed by hand gets it back.
    pub async fn ensure_default(&self) -> SettingsResult<()> {
        if self.repo.find(DEFAULT_DELAY_PROFILE_ID).await?.is_some() {
            return Ok(());
        }
        let mut row = model_to_row(&DelayProfile {
            bypass_if_highest_quality: true,
            ..default_delay_profile()
        });
        row.id = DEFAULT_DELAY_PROFILE_ID;
        sqlx::query(
            "INSERT INTO \"DelayProfiles\" (\"Id\", \"EnableUsenet\", \"EnableTorrent\", \
             \"PreferredProtocol\", \"UsenetDelay\", \"TorrentDelay\", \"Order\", \
             \"BypassIfHighestQuality\", \"BypassIfAboveCustomFormatScore\", \
             \"MinimumCustomFormatScore\", \"Tags\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '[]')",
        )
        .bind(row.id)
        .bind(row.enable_usenet)
        .bind(row.enable_torrent)
        .bind(row.preferred_protocol)
        .bind(row.usenet_delay)
        .bind(row.torrent_delay)
        .bind(row.order)
        .bind(row.bypass_if_highest_quality)
        .bind(row.bypass_if_above_custom_format_score)
        .bind(row.minimum_custom_format_score)
        .execute(self.ctx.main_db().pool())
        .await?;
        Ok(())
    }
}
