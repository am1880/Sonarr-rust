//! Upstream `Specifications/UpgradableSpecification.cs`: whether a new
//! quality / custom-format set improves on an existing one.

use std::cmp::Ordering;

use tracing::debug;

use super::format::{concat_formats, custom_format_score};
use super::quality_comparer::QualityModelComparer;
use super::types::{ProperDownloadTypes, UpgradeableRejectReason};
use crate::models::{CustomFormat, QualityModel, QualityProfile};

/// Upgrade checks (`UpgradableSpecification`). The only config it reads is
/// `DownloadPropersAndRepacks`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpgradableSpecification {
    pub download_propers_and_repacks: ProperDownloadTypes,
}

impl UpgradableSpecification {
    pub fn new(download_propers_and_repacks: ProperDownloadTypes) -> Self {
        Self {
            download_propers_and_repacks,
        }
    }

    /// Upstream `IsUpgradable`.
    pub fn is_upgradable(
        &self,
        profile: &QualityProfile,
        current_quality: &QualityModel,
        current_custom_formats: &[CustomFormat],
        new_quality: &QualityModel,
        new_custom_formats: &[CustomFormat],
    ) -> UpgradeableRejectReason {
        let comparer = QualityModelComparer::new(profile);
        let quality_compare =
            comparer.compare_quality(new_quality.quality, current_quality.quality, false);
        let propers = self.download_propers_and_repacks;

        if quality_compare == Ordering::Greater
            && self.quality_cutoff_not_met(profile, current_quality, Some(new_quality))
        {
            debug!(
                "New item has a better quality. Existing: {}. New: {}",
                current_quality, new_quality
            );
            return UpgradeableRejectReason::None;
        }

        if quality_compare == Ordering::Less {
            debug!(
                "Existing item has better quality, skipping. Existing: {}. New: {}",
                current_quality, new_quality
            );
            return UpgradeableRejectReason::BetterQuality;
        }

        let revision_compare = new_quality.revision.cmp(&current_quality.revision);

        // Accept unless the user doesn't want to prefer propers, optionally they can
        // use preferred words to prefer propers/repacks over non-propers/repacks.
        if propers != ProperDownloadTypes::DoNotPrefer && revision_compare == Ordering::Greater {
            debug!(
                "New item has a better quality revision, skipping. Existing: {}. New: {}",
                current_quality, new_quality
            );
            return UpgradeableRejectReason::None;
        }

        if !profile.upgrade_allowed {
            debug!(
                "Quality profile '{}' does not allow upgrading. Skipping.",
                profile.name
            );
            return UpgradeableRejectReason::UpgradesNotAllowed;
        }

        // Reject unless the user does not prefer propers/repacks and it's a revision downgrade.
        if propers != ProperDownloadTypes::DoNotPrefer && revision_compare == Ordering::Less {
            debug!(
                "Existing item has a better quality revision, skipping. Existing: {}. New: {}",
                current_quality, new_quality
            );
            return UpgradeableRejectReason::BetterRevision;
        }

        if quality_compare == Ordering::Greater {
            debug!(
                "Existing item meets cut-off for quality, skipping. Existing: {}",
                current_quality
            );
            return UpgradeableRejectReason::QualityCutoff;
        }

        let current_score = custom_format_score(profile, current_custom_formats);
        let new_score = custom_format_score(profile, new_custom_formats);

        if new_score <= current_score {
            debug!(
                "New item's custom formats [{}] ({}) do not improve on [{}] ({}), skipping",
                concat_formats(new_custom_formats),
                new_score,
                concat_formats(current_custom_formats),
                current_score
            );
            return UpgradeableRejectReason::CustomFormatScore;
        }

        if current_score >= profile.cutoff_format_score {
            debug!(
                "Existing item meets cut-off for custom formats, skipping. Existing: [{}] ({}). Cutoff score: {}",
                concat_formats(current_custom_formats),
                current_score,
                profile.cutoff_format_score
            );
            return UpgradeableRejectReason::CustomFormatCutoff;
        }

        if new_score < current_score.saturating_add(profile.min_upgrade_format_score) {
            debug!(
                "New item's custom formats [{}] ({}) do not meet minimum custom format score increment of {} required for upgrade, skipping. Existing: [{}] ({}).",
                concat_formats(new_custom_formats),
                new_score,
                profile.min_upgrade_format_score,
                concat_formats(current_custom_formats),
                current_score
            );
            return UpgradeableRejectReason::MinCustomFormatScore;
        }

        debug!(
            "New item's custom formats [{}] ({}) improve on [{}] ({}), accepting",
            concat_formats(new_custom_formats),
            new_score,
            concat_formats(current_custom_formats),
            current_score
        );
        UpgradeableRejectReason::None
    }

    /// The cutoff id upstream compares against: the profile cutoff, or the
    /// first allowed quality when upgrades are disabled.
    ///
    /// Upstream throws when upgrades are disabled and no quality is allowed;
    /// this falls back to the profile cutoff instead.
    pub fn effective_cutoff(profile: &QualityProfile) -> i32 {
        if profile.upgrade_allowed {
            profile.cutoff
        } else {
            profile
                .first_allowed_quality()
                .map(|q| q.id)
                .unwrap_or(profile.cutoff)
        }
    }

    /// Upstream `QualityCutoffNotMet`.
    pub fn quality_cutoff_not_met(
        &self,
        profile: &QualityProfile,
        current_quality: &QualityModel,
        new_quality: Option<&QualityModel>,
    ) -> bool {
        let cutoff = Self::effective_cutoff(profile);
        let cutoff_compare = QualityModelComparer::new(profile).compare_ids(
            current_quality.quality.id,
            cutoff,
            false,
        );

        if cutoff_compare == Ordering::Less {
            return true;
        }

        if let Some(new_quality) = new_quality {
            if self.is_revision_upgrade(current_quality, new_quality) {
                return true;
            }
        }

        false
    }

    /// Upstream `CustomFormatCutoffNotMet`.
    fn custom_format_cutoff_not_met(
        profile: &QualityProfile,
        current_formats: &[CustomFormat],
    ) -> bool {
        let score = custom_format_score(profile, current_formats);
        let cutoff = if profile.upgrade_allowed {
            profile.cutoff_format_score
        } else {
            profile.min_format_score
        };
        score < cutoff
    }

    /// Upstream `CutoffNotMet`.
    pub fn cutoff_not_met(
        &self,
        profile: &QualityProfile,
        current_quality: &QualityModel,
        current_formats: &[CustomFormat],
        new_quality: Option<&QualityModel>,
    ) -> bool {
        if self.quality_cutoff_not_met(profile, current_quality, new_quality) {
            return true;
        }

        if Self::custom_format_cutoff_not_met(profile, current_formats) {
            return true;
        }

        debug!(
            "Existing item meets cut-off, skipping. Existing: {} [{}] ({})",
            current_quality,
            concat_formats(current_formats),
            custom_format_score(profile, current_formats)
        );
        false
    }

    /// Upstream `IsRevisionUpgrade`: same quality, better revision.
    pub fn is_revision_upgrade(
        &self,
        current_quality: &QualityModel,
        new_quality: &QualityModel,
    ) -> bool {
        // Comparing the quality directly because we don't want to upgrade to a proper for a webrip from a webdl or vice versa
        if current_quality.quality == new_quality.quality
            && new_quality.revision.cmp(&current_quality.revision) == Ordering::Greater
        {
            debug!(
                "New quality is a better revision for existing quality. Existing: {}. New: {}",
                current_quality, new_quality
            );
            return true;
        }
        false
    }

    /// Upstream `IsUpgradeAllowed`.
    pub fn is_upgrade_allowed(
        &self,
        profile: &QualityProfile,
        current_quality: &QualityModel,
        current_custom_formats: &[CustomFormat],
        new_quality: &QualityModel,
        new_custom_formats: &[CustomFormat],
    ) -> bool {
        let is_quality_upgrade = QualityModelComparer::new(profile)
            .compare(new_quality, current_quality)
            == Ordering::Greater;
        let is_custom_format_upgrade = custom_format_score(profile, new_custom_formats)
            > custom_format_score(profile, current_custom_formats);

        if self.is_revision_upgrade(current_quality, new_quality) {
            debug!(
                "New quality '{}' is a revision upgrade for '{}'",
                new_quality, current_quality
            );
            return true;
        }

        if is_quality_upgrade || is_custom_format_upgrade {
            if profile.upgrade_allowed {
                debug!("Quality profile allows upgrading");
                return true;
            }
            debug!("Quality profile does not allow upgrades, skipping");
            return false;
        }

        true
    }
}
