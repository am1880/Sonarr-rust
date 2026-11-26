//! Snapshot data the specifications read: the config values upstream reads
//! from `IConfigService`, plus the delay and release profiles (upstream
//! `IDelayProfileService.BestForTags` / `IReleaseProfileService.EnabledForTags`,
//! both pure filters over the full profile lists, ported here) and the
//! current time.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};

use super::types::{ProperDownloadTypes, SeasonPackUpgradeType};
use crate::ids::{IndexerId, TagId};
use crate::models::{DelayProfile, DownloadProtocol, ReleaseProfile};

/// The `IConfigService` values the decision engine reads. [`Default`] is
/// upstream's defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionConfig {
    /// `DownloadPropersAndRepacks`.
    pub download_propers_and_repacks: ProperDownloadTypes,
    /// `EnableCompletedDownloadHandling`.
    pub enable_completed_download_handling: bool,
    /// `MinimumAge`, minutes.
    pub minimum_age: i32,
    /// `Retention`, days (0 = unlimited).
    pub retention: i32,
    /// `MaximumSize`, MB (0 = unlimited).
    pub maximum_size: i32,
    /// `SkipFreeSpaceCheckWhenGrabbing`.
    pub skip_free_space_check_when_grabbing: bool,
    /// `MinimumFreeSpaceWhenImporting`, MB.
    pub minimum_free_space_when_importing: i32,
    /// `AutoUnmonitorPreviouslyDownloadedEpisodes`.
    pub auto_unmonitor_previously_downloaded_episodes: bool,
    /// `SeasonPackUpgrade`.
    pub season_pack_upgrade: SeasonPackUpgradeType,
    /// `SeasonPackUpgradeThreshold`, percent.
    pub season_pack_upgrade_threshold: f64,
}

impl Default for DecisionConfig {
    fn default() -> Self {
        Self {
            download_propers_and_repacks: ProperDownloadTypes::PreferAndUpgrade,
            enable_completed_download_handling: true,
            minimum_age: 0,
            retention: 0,
            maximum_size: 0,
            skip_free_space_check_when_grabbing: false,
            minimum_free_space_when_importing: 100,
            auto_unmonitor_previously_downloaded_episodes: false,
            season_pack_upgrade: SeasonPackUpgradeType::All,
            season_pack_upgrade_threshold: 100.0,
        }
    }
}

/// Everything a decision run reads that is not a port call.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionSettings {
    pub config: DecisionConfig,
    /// All delay profiles.
    pub delay_profiles: Vec<DelayProfile>,
    /// All release profiles.
    pub release_profiles: Vec<ReleaseProfile>,
    /// The time decisions are made at (upstream `DateTime.UtcNow`).
    pub now: DateTime<Utc>,
}

impl Default for DecisionSettings {
    fn default() -> Self {
        Self {
            config: DecisionConfig::default(),
            delay_profiles: Vec::new(),
            release_profiles: Vec::new(),
            now: Utc::now(),
        }
    }
}

impl DecisionSettings {
    /// Upstream `DelayProfileService.BestForTags`.
    pub fn best_delay_profile(&self, tags: &BTreeSet<TagId>) -> DelayProfile {
        best_delay_profile_for_tags(&self.delay_profiles, tags)
    }

    /// Upstream `ReleaseProfileService.EnabledForTags`.
    pub fn enabled_release_profiles(
        &self,
        tags: &BTreeSet<TagId>,
        indexer_id: IndexerId,
    ) -> Vec<&ReleaseProfile> {
        enabled_release_profiles_for_tags(&self.release_profiles, tags, indexer_id)
    }
}

/// Upstream's default delay profile (the always-present, tagless profile
/// with `Order = int.MaxValue`), used when no profile is configured.
pub fn default_delay_profile() -> DelayProfile {
    DelayProfile {
        enable_usenet: true,
        enable_torrent: true,
        preferred_protocol: DownloadProtocol::Usenet,
        usenet_delay: 0,
        torrent_delay: 0,
        order: i32::MAX,
        ..Default::default()
    }
}

/// Upstream `DelayProfileService.FetchBestForTags`: the lowest-`order`
/// profile that shares a tag with `tags` or has no tags. Upstream always has
/// a default profile; [`default_delay_profile`] stands in when none match.
pub fn best_delay_profile_for_tags(
    profiles: &[DelayProfile],
    tags: &BTreeSet<TagId>,
) -> DelayProfile {
    profiles
        .iter()
        .filter(|p| p.tags.is_empty() || p.tags.intersection(tags).next().is_some())
        .min_by_key(|p| p.order)
        .cloned()
        .unwrap_or_else(default_delay_profile)
}

/// Upstream `ReleaseProfileService.AllForTags`.
pub fn release_profiles_for_tags<'a>(
    profiles: &'a [ReleaseProfile],
    tags: &BTreeSet<TagId>,
) -> Vec<&'a ReleaseProfile> {
    profiles
        .iter()
        .filter(|r| {
            (r.tags.is_empty() || r.tags.intersection(tags).next().is_some())
                && r.excluded_tags.intersection(tags).next().is_none()
        })
        .collect()
}

/// Upstream `ReleaseProfileService.EnabledForTags`.
pub fn enabled_release_profiles_for_tags<'a>(
    profiles: &'a [ReleaseProfile],
    tags: &BTreeSet<TagId>,
    indexer_id: IndexerId,
) -> Vec<&'a ReleaseProfile> {
    release_profiles_for_tags(profiles, tags)
        .into_iter()
        .filter(|r| r.enabled)
        .filter(|r| r.indexer_ids.is_empty() || r.indexer_ids.contains(&indexer_id))
        .collect()
}
