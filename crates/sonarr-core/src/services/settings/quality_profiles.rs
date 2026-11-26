//! `Profiles/Qualities/QualityProfileService.cs` and
//! `QualityProfileRankService.cs` over `QualityProfiles` and
//! `QualityProfileQualityRanks`.

use std::collections::BTreeSet;

use async_trait::async_trait;
use sonarr_db::repositories::profiles::{
    CustomFormatRepository, ProfileFormatItemRow, QualityProfileQualityRankRow,
    QualityProfileRankRepository, QualityProfileRepository, QualityProfileRow,
};
use sonarr_parser::quality::DEFAULT_QUALITY_DEFINITIONS;
use sonarr_parser::Quality;

use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::decision::ports::{PortResult, QualityProfileLookup};
use crate::ids::{CustomFormatId, QualityProfileId};
use crate::models::{ProfileFormatItem, QualityProfile, QualityProfileQualityItem};

/// Upstream `QualityProfileSizeLimit`: sizes to apply to one quality in
/// every profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QualityProfileSizeLimit {
    pub quality: Quality,
    pub min_size: Option<f64>,
    pub max_size: Option<f64>,
    pub preferred_size: Option<f64>,
}

impl QualityProfileSizeLimit {
    /// Whether any size is set (upstream only applies those).
    pub fn has_any(&self) -> bool {
        self.min_size.is_some() || self.max_size.is_some() || self.preferred_size.is_some()
    }
}

pub(super) fn row_to_model(row: QualityProfileRow) -> SettingsResult<QualityProfile> {
    let items = row
        .items
        .into_iter()
        .map(serde_json::from_value::<QualityProfileQualityItem>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| SettingsError::Db(json_error("QualityProfiles.Items", e)))?;
    Ok(QualityProfile {
        id: QualityProfileId::new(row.id),
        name: row.name,
        upgrade_allowed: row.upgrade_allowed,
        cutoff: row.cutoff,
        min_format_score: row.min_format_score,
        cutoff_format_score: row.cutoff_format_score,
        min_upgrade_format_score: row.min_upgrade_format_score,
        format_items: row
            .format_items
            .into_iter()
            .map(|f| ProfileFormatItem {
                format: CustomFormatId::new(f.format),
                score: f.score,
            })
            .collect(),
        items,
    })
}

pub(super) fn model_to_row(p: &QualityProfile) -> SettingsResult<QualityProfileRow> {
    let items = p
        .items
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| SettingsError::Db(json_error("QualityProfiles.Items", e)))?;
    Ok(QualityProfileRow {
        id: p.id.get(),
        name: p.name.clone(),
        upgrade_allowed: p.upgrade_allowed,
        cutoff: p.cutoff,
        min_format_score: p.min_format_score,
        cutoff_format_score: p.cutoff_format_score,
        min_upgrade_format_score: p.min_upgrade_format_score,
        format_items: p
            .format_items
            .iter()
            .map(|f| ProfileFormatItemRow {
                format: f.format.get(),
                score: f.score,
            })
            .collect(),
        items,
    })
}

fn json_error(column: &'static str, source: serde_json::Error) -> sonarr_db::DbError {
    sonarr_db::DbError::Json { column, source }
}

/// Upstream `QualityProfileRankService.ComputeRanks`: each top-level item's
/// position normalised to 0.0–1.0, shared by a group's members.
pub fn compute_ranks(profile: &QualityProfile) -> Vec<QualityProfileQualityRankRow> {
    let count = profile.items.len();
    let denominator = count.saturating_sub(1).max(1) as f64;
    let mut ranks = Vec::new();
    for (i, item) in profile.items.iter().enumerate() {
        let score = if count == 1 {
            1.0
        } else {
            i as f64 / denominator
        };
        let qualities: Vec<Quality> = match item.quality {
            Some(q) => vec![q],
            None => item.items.iter().filter_map(|m| m.quality).collect(),
        };
        for q in qualities {
            ranks.push(QualityProfileQualityRankRow {
                id: 0,
                profile_id: profile.id.get(),
                quality_id: q.id,
                score,
            });
        }
    }
    ranks
}

/// Upstream `GetDefaultProfile(name, cutoff, allowed)`: every default
/// quality definition, grouped by weight (groups get ids from 1000), with
/// the definitions' sizes, and a zero-score item for every custom format.
pub fn default_profile(
    name: &str,
    cutoff: Option<Quality>,
    allowed: &[Quality],
    format_ids: &[CustomFormatId],
) -> QualityProfile {
    let mut items = Vec::new();
    let mut group_id = 1000;
    let mut profile_cutoff = cutoff.map_or(Quality::UNKNOWN.id, |q| q.id);

    let mut groups: Vec<Vec<&sonarr_parser::quality::DefaultQualityDefinition>> = Vec::new();
    for def in &DEFAULT_QUALITY_DEFINITIONS {
        match groups.iter_mut().find(|g| g[0].weight == def.weight) {
            Some(group) => group.push(def),
            None => groups.push(vec![def]),
        }
    }

    for group in groups {
        if let [only] = group.as_slice() {
            items.push(QualityProfileQualityItem {
                quality: Some(only.quality),
                allowed: allowed.contains(&only.quality),
                min_size: Some(only.min_size),
                max_size: only.max_size,
                preferred_size: Some(only.preferred_size),
                ..Default::default()
            });
            continue;
        }
        let group_allowed = group.iter().any(|g| allowed.contains(&g.quality));
        items.push(QualityProfileQualityItem {
            id: group_id,
            name: group[0].group_name.map(str::to_owned),
            items: group
                .iter()
                .map(|g| QualityProfileQualityItem {
                    quality: Some(g.quality),
                    allowed: group_allowed,
                    min_size: Some(g.min_size),
                    max_size: g.max_size,
                    preferred_size: Some(g.preferred_size),
                    ..Default::default()
                })
                .collect(),
            allowed: group_allowed,
            ..Default::default()
        });
        if group.iter().any(|g| g.quality.id == profile_cutoff) {
            profile_cutoff = group_id;
        }
        group_id += 1;
    }

    QualityProfile {
        id: QualityProfileId::default(),
        name: name.to_owned(),
        upgrade_allowed: false,
        cutoff: profile_cutoff,
        min_format_score: 0,
        cutoff_format_score: 0,
        min_upgrade_format_score: 1,
        format_items: format_ids
            .iter()
            .map(|id| ProfileFormatItem {
                format: *id,
                score: 0,
            })
            .collect(),
        items,
    }
}

/// The profiles upstream seeds on first start, as `(name, cutoff, allowed)`.
fn default_profile_specs() -> Vec<(&'static str, Quality, Vec<Quality>)> {
    use sonarr_parser::Quality as Q;
    vec![
        (
            "Any",
            Q::SDTV,
            vec![
                Q::SDTV,
                Q::WEBRIP_480P,
                Q::WEBDL_480P,
                Q::DVD,
                Q::BLURAY_480P,
                Q::BLURAY_576P,
                Q::HDTV_720P,
                Q::HDTV_1080P,
                Q::WEBRIP_720P,
                Q::WEBDL_720P,
                Q::WEBRIP_1080P,
                Q::WEBDL_1080P,
                Q::BLURAY_720P,
                Q::BLURAY_1080P,
            ],
        ),
        (
            "SD",
            Q::SDTV,
            vec![
                Q::SDTV,
                Q::WEBRIP_480P,
                Q::WEBDL_480P,
                Q::DVD,
                Q::BLURAY_480P,
                Q::BLURAY_576P,
            ],
        ),
        (
            "HD-720p",
            Q::HDTV_720P,
            vec![Q::HDTV_720P, Q::WEBRIP_720P, Q::WEBDL_720P, Q::BLURAY_720P],
        ),
        (
            "HD-1080p",
            Q::HDTV_1080P,
            vec![
                Q::HDTV_1080P,
                Q::WEBRIP_1080P,
                Q::WEBDL_1080P,
                Q::BLURAY_1080P,
            ],
        ),
        (
            "Ultra-HD",
            Q::HDTV_2160P,
            vec![
                Q::HDTV_2160P,
                Q::WEBRIP_2160P,
                Q::WEBDL_2160P,
                Q::BLURAY_2160P,
            ],
        ),
        (
            "HD - 720p/1080p",
            Q::HDTV_720P,
            vec![
                Q::HDTV_720P,
                Q::HDTV_1080P,
                Q::WEBRIP_720P,
                Q::WEBDL_720P,
                Q::WEBRIP_1080P,
                Q::WEBDL_1080P,
                Q::BLURAY_720P,
                Q::BLURAY_1080P,
            ],
        ),
    ]
}

/// The leaf item of `quality` in a profile, as upstream
/// `UpdateAllSizeLimits` finds it (`GetIndex(quality, true)`).
pub(super) fn leaf_mut(
    profile: &mut QualityProfile,
    quality: Quality,
) -> Option<&mut QualityProfileQualityItem> {
    for item in &mut profile.items {
        if item.quality == Some(quality) {
            return Some(item);
        }
        if item.quality.is_none() {
            if let Some(member) = item.items.iter_mut().find(|m| m.quality == Some(quality)) {
                return Some(member);
            }
        }
    }
    None
}

/// Upstream `QualityProfileService`.
#[derive(Debug, Clone)]
pub struct QualityProfileService {
    ctx: AppContext,
    repo: QualityProfileRepository,
    ranks: QualityProfileRankRepository,
    formats: CustomFormatRepository,
}

impl QualityProfileService {
    pub fn new(ctx: &AppContext) -> Self {
        let pool = ctx.main_db().pool();
        Self {
            ctx: ctx.clone(),
            repo: QualityProfileRepository::new(pool),
            ranks: QualityProfileRankRepository::new(pool),
            formats: CustomFormatRepository::new(pool),
        }
    }

    async fn known_formats(&self) -> SettingsResult<BTreeSet<i32>> {
        Ok(self.formats.all_ids().await?.into_iter().collect())
    }

    /// Every profile ordered by id; format items of deleted custom formats
    /// are dropped, as upstream's repository does on load.
    pub async fn all(&self) -> SettingsResult<Vec<QualityProfile>> {
        let known = self.known_formats().await?;
        self.repo
            .all()
            .await?
            .into_iter()
            .map(|mut row| {
                row.retain_known_formats(&known);
                row_to_model(row)
            })
            .collect()
    }

    /// The profile with `id`, or [`SettingsError::NotFound`].
    pub async fn get(&self, id: QualityProfileId) -> SettingsResult<QualityProfile> {
        let known = self.known_formats().await?;
        let mut row = self.repo.get(id.get()).await?;
        row.retain_known_formats(&known);
        row_to_model(row)
    }

    /// Upstream `Exists`.
    pub async fn exists(&self, id: QualityProfileId) -> SettingsResult<bool> {
        Ok(self.repo.exists(id.get()).await?)
    }

    /// Upstream `Add`: insert and compute the quality ranks.
    pub async fn add(&self, profile: &QualityProfile) -> SettingsResult<QualityProfile> {
        let mut profile = profile.clone();
        self.fill_missing_sizes(&mut profile).await?;
        let mut row = model_to_row(&profile)?;
        row.id = 0;
        let row = self.repo.insert(row).await?;
        let saved = row_to_model(row)?;
        self.ranks
            .replace_for_profile(saved.id.get(), compute_ranks(&saved))
            .await?;
        publish(&self.ctx, "qualityprofile", ResourceAction::Created, None);
        Ok(saved)
    }

    /// Upstream `Update`: write the profile and recompute its ranks.
    pub async fn update(&self, profile: &QualityProfile) -> SettingsResult<()> {
        let mut profile = profile.clone();
        self.fill_missing_sizes(&mut profile).await?;
        self.repo.update(&model_to_row(&profile)?).await?;
        self.ranks
            .replace_for_profile(profile.id.get(), compute_ranks(&profile))
            .await?;
        publish(&self.ctx, "qualityprofile", ResourceAction::Updated, None);
        Ok(())
    }

    /// Leaf items without any size get the quality definition's sizes.
    ///
    /// Clients of the v4 API (and its UI) edit sizes on quality definitions
    /// and send profile items without sizes; since schema 241 stores sizes
    /// only in profile items, a save must not wipe them.
    async fn fill_missing_sizes(&self, profile: &mut QualityProfile) -> SettingsResult<()> {
        let missing = |i: &QualityProfileQualityItem| {
            i.quality.is_some()
                && i.min_size.is_none()
                && i.max_size.is_none()
                && i.preferred_size.is_none()
        };
        let any_missing = profile
            .items
            .iter()
            .any(|i| missing(i) || i.items.iter().any(missing));
        if !any_missing {
            return Ok(());
        }
        let definitions = super::QualityDefinitionService::new(&self.ctx)
            .all()
            .await?;
        let fill = |i: &mut QualityProfileQualityItem| {
            if !missing(i) {
                return;
            }
            if let Some(d) = definitions.iter().find(|d| Some(d.quality) == i.quality) {
                i.min_size = d.min_size;
                i.max_size = d.max_size;
                i.preferred_size = d.preferred_size;
            }
        };
        for item in &mut profile.items {
            fill(item);
            for member in &mut item.items {
                fill(member);
            }
        }
        Ok(())
    }

    /// Upstream `Delete`: refused while a series or import list uses it.
    pub async fn delete(&self, id: QualityProfileId) -> SettingsResult<()> {
        if self.repo.is_in_use(id.get()).await? {
            let profile = self.repo.get(id.get()).await?;
            return Err(SettingsError::QualityProfileInUse(profile.name));
        }
        self.repo.delete(id.get()).await?;
        self.ranks.delete_for_profile(id.get()).await?;
        publish(&self.ctx, "qualityprofile", ResourceAction::Deleted, None);
        Ok(())
    }

    /// Upstream `GetDefaultProfile(name, cutoff, allowed)` with the current
    /// custom formats (the `/qualityprofile/schema` body uses an empty name).
    pub async fn default_profile(
        &self,
        name: &str,
        cutoff: Option<Quality>,
        allowed: &[Quality],
    ) -> SettingsResult<QualityProfile> {
        let ids: Vec<CustomFormatId> = self
            .formats
            .all_ids()
            .await?
            .into_iter()
            .map(CustomFormatId::new)
            .collect();
        Ok(default_profile(name, cutoff, allowed, &ids))
    }

    /// Upstream `Handle(ApplicationStartedEvent)`: seed ranks for existing
    /// profiles, or the six default profiles when there are none.
    pub async fn seed_defaults(&self) -> SettingsResult<()> {
        let profiles = self.all().await?;
        if !profiles.is_empty() {
            let seeded = self.ranks.profile_ids_with_ranks().await?;
            for profile in profiles.iter().filter(|p| !seeded.contains(&p.id.get())) {
                self.ranks
                    .replace_for_profile(profile.id.get(), compute_ranks(profile))
                    .await?;
            }
            return Ok(());
        }
        tracing::info!("Setting up default quality profiles");
        for (name, cutoff, allowed) in default_profile_specs() {
            let profile = self.default_profile(name, Some(cutoff), &allowed).await?;
            self.add(&profile).await?;
        }
        Ok(())
    }

    /// Upstream `UpdateAllSizeLimits`: set the sizes of these qualities in
    /// every profile.
    pub async fn update_all_size_limits(
        &self,
        limits: &[QualityProfileSizeLimit],
    ) -> SettingsResult<()> {
        let mut all = self.all().await?;
        for profile in &mut all {
            for limit in limits {
                if let Some(item) = leaf_mut(profile, limit.quality) {
                    item.min_size = limit.min_size;
                    item.max_size = limit.max_size;
                    item.preferred_size = limit.preferred_size;
                }
            }
        }
        let rows = all
            .iter()
            .map(model_to_row)
            .collect::<SettingsResult<Vec<_>>>()?;
        self.repo.update_many(&rows).await?;
        Ok(())
    }

    /// Upstream `Handle(CustomFormatAddedEvent)`: a zero-score item for the
    /// new format at the start of every profile.
    pub async fn on_custom_format_added(&self, format: CustomFormatId) -> SettingsResult<()> {
        for mut profile in self.all().await? {
            profile
                .format_items
                .insert(0, ProfileFormatItem { format, score: 0 });
            self.update(&profile).await?;
        }
        Ok(())
    }

    /// Upstream `Handle(CustomFormatDeletedEvent)`: remove the format from
    /// every profile, resetting the score thresholds when none remain.
    pub async fn on_custom_format_deleted(&self, format: CustomFormatId) -> SettingsResult<()> {
        // Read raw rows: the format may already be gone from `CustomFormats`.
        for row in self.repo.all().await? {
            let mut profile = row_to_model(row)?;
            profile.format_items.retain(|f| f.format != format);
            if profile.format_items.is_empty() {
                profile.min_format_score = 0;
                profile.cutoff_format_score = 0;
                profile.min_upgrade_format_score = 1;
            }
            self.update(&profile).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl QualityProfileLookup for QualityProfileService {
    async fn quality_profile(&self, id: QualityProfileId) -> PortResult<Option<QualityProfile>> {
        match self.get(id).await {
            Ok(p) => Ok(Some(p)),
            Err(SettingsError::NotFound { .. }) => Ok(None),
            Err(e) => Err(Box::new(e)),
        }
    }
}
