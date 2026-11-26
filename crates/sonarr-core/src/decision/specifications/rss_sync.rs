//! Upstream `Specifications/RssSync/*`: `DelaySpecification`,
//! `DeletedEpisodeFileSpecification`, `HistorySpecification`,
//! `IndexerTagSpecification`, `MonitoredEpisodeSpecification`,
//! `PendingSpecification`, `ProperSpecification`.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use chrono::Duration;
use tracing::{debug, trace};

use super::{accept, reject, SpecResult};
use crate::decision::format::{custom_format_score, profile_item_display};
use crate::decision::ports::EpisodeHistoryEventType;
use crate::decision::quality_comparer::QualityModelComparer;
use crate::decision::specification::{DownloadSpecification, SpecContext};
use crate::decision::types::{
    DownloadRejectionReason, ProperDownloadTypes, RejectionType, SpecificationPriority,
    UpgradeableRejectReason,
};
use crate::models::ReleaseSourceType;

/// Upstream `DelaySpecification`: holds releases back for the delay
/// profile's protocol delay unless they cannot be beaten.
#[derive(Debug, Clone, Copy, Default)]
pub struct DelaySpecification;

#[async_trait]
impl DownloadSpecification for DelaySpecification {
    fn name(&self) -> &'static str {
        "DelaySpecification"
    }

    fn priority(&self) -> SpecificationPriority {
        SpecificationPriority::DATABASE
    }

    fn rejection_type(&self) -> RejectionType {
        RejectionType::Temporary
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx
            .information
            .search_criteria
            .as_ref()
            .is_some_and(|c| c.user_invoked_search)
        {
            debug!("Ignoring delay for user invoked search");
            return accept();
        }

        let subject = ctx.remote_episode;
        let profile = ctx.quality_profile;
        let now = ctx.settings.now;
        let delay_profile = ctx.settings.best_delay_profile(&ctx.series.tags);
        let protocol = subject.release.download_protocol;
        let delay = delay_profile.protocol_delay(protocol);
        let is_preferred_protocol = protocol == delay_profile.preferred_protocol;
        let prefer_propers = ctx.settings.config.download_propers_and_repacks
            == ProperDownloadTypes::PreferAndUpgrade;

        if delay == 0 {
            debug!(
                "Profile does not require a waiting period before download for {:?}.",
                protocol
            );
            return accept();
        }

        let comparer = QualityModelComparer::new(profile);
        let new_quality = &subject.parsed_episode_info.quality;

        if is_preferred_protocol && prefer_propers {
            for file in ctx.existing_files().into_iter().filter_map(|(_, f)| f) {
                let current_quality = &file.quality;
                let quality_compare =
                    comparer.compare_quality(new_quality.quality, current_quality.quality, false);

                if quality_compare == Ordering::Equal
                    && new_quality.revision.cmp(&current_quality.revision) == Ordering::Greater
                {
                    debug!("New quality is a better revision for existing quality, skipping delay");
                    return accept();
                }
            }
        }

        // If quality meets or exceeds the best allowed quality in the profile accept it immediately
        if delay_profile.bypass_if_highest_quality {
            if let Some(best_quality_in_profile) = profile.last_allowed_quality() {
                let is_best_in_profile =
                    comparer.compare_quality(new_quality.quality, best_quality_in_profile, false)
                        != Ordering::Less;

                if is_best_in_profile && is_preferred_protocol {
                    debug!("Quality is highest in profile for preferred protocol, will not delay");
                    return accept();
                }
            }
        }

        // If quality meets or exceeds the best allowed quality in the profile accept it immediately
        if delay_profile.bypass_if_above_custom_format_score {
            let score = subject.custom_format_score;
            let minimum = delay_profile.minimum_custom_format_score;

            if score >= minimum && is_preferred_protocol {
                debug!(
                    "Custom format score ({}) meets minimum ({}) for preferred protocol, will not delay",
                    score, minimum
                );
                return accept();
            }
        }

        let episode_ids: Vec<_> = subject.episodes.iter().map(|e| e.id).collect();
        let oldest = ctx
            .ports
            .pending
            .oldest_pending_release(ctx.series.id, &episode_ids)
            .await?;
        let delay = f64::from(delay);

        if let Some(oldest) = oldest {
            if oldest.release.age_minutes(now) > delay {
                return accept();
            }
        }

        if subject.release.age_minutes(now) < delay {
            debug!(
                "Waiting for better quality release, There is a {} minute delay on {:?}",
                delay, protocol
            );
            return reject(
                DownloadRejectionReason::MinimumAgeDelay,
                "Waiting for better quality release",
            );
        }

        accept()
    }
}

/// Upstream `DeletedEpisodeFileSpecification`: with "unmonitor deleted
/// episodes" on, RSS sync skips episodes whose file disappeared from disk
/// (they are about to be unmonitored).
#[derive(Debug, Clone, Copy, Default)]
pub struct DeletedEpisodeFileSpecification;

#[async_trait]
impl DownloadSpecification for DeletedEpisodeFileSpecification {
    fn name(&self) -> &'static str {
        "DeletedEpisodeFileSpecification"
    }

    fn priority(&self) -> SpecificationPriority {
        SpecificationPriority::Disk
    }

    fn rejection_type(&self) -> RejectionType {
        RejectionType::Temporary
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if !ctx
            .settings
            .config
            .auto_unmonitor_previously_downloaded_episodes
        {
            return accept();
        }

        if ctx.information.search_criteria.is_some() {
            debug!("Skipping deleted episodefile check during search");
            return accept();
        }

        let mut seen = HashSet::new();
        let mut missing = false;

        for file in ctx.existing_files().into_iter().filter_map(|(_, f)| f) {
            if !seen.insert(file.id) {
                continue;
            }

            let full_path = Path::new(&ctx.series.path).join(&file.relative_path);
            if !ctx
                .ports
                .disk
                .file_exists(&full_path.to_string_lossy())
                .await?
            {
                trace!("Episode file {} is missing from disk.", file.relative_path);
                missing = true;
            }
        }

        if missing {
            debug!("Files for this episode exist in the database but not on disk, will be unmonitored on next diskscan. skipping.");
            return reject(
                DownloadRejectionReason::EpisodeNotMonitored,
                "Episode is not monitored",
            );
        }

        accept()
    }
}

/// Upstream `HistorySpecification`: RSS releases must improve on a recent
/// (or, without completed download handling, any) grab.
#[derive(Debug, Clone, Copy, Default)]
pub struct HistorySpecification;

#[async_trait]
impl DownloadSpecification for HistorySpecification {
    fn name(&self) -> &'static str {
        "HistorySpecification"
    }

    fn priority(&self) -> SpecificationPriority {
        SpecificationPriority::DATABASE
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx.information.search_criteria.is_some() {
            debug!("Skipping history check during search");
            return accept();
        }

        let subject = ctx.remote_episode;
        let profile = ctx.quality_profile;
        let upgradable = ctx.upgradable();
        let cdh_enabled = ctx.settings.config.enable_completed_download_handling;
        let recent_threshold = ctx.settings.now - Duration::hours(12);

        debug!("Performing history status check on report");
        for episode in &subject.episodes {
            debug!(
                "Checking current status of episode [{}] in history",
                episode.id
            );
            let Some(most_recent) = ctx
                .ports
                .history
                .most_recent_for_episode(episode.id)
                .await?
            else {
                continue;
            };

            if most_recent.event_type != EpisodeHistoryEventType::Grabbed {
                continue;
            }

            let recent = most_recent.date > recent_threshold;

            if !recent && cdh_enabled {
                continue;
            }

            let custom_formats = ctx
                .ports
                .custom_formats
                .for_history(&most_recent, ctx.series);

            // The series will be the same as the one in history since it's the same episode.
            // Instead of fetching the series from the DB reuse the known series.
            let cutoff_unmet = upgradable.cutoff_not_met(
                profile,
                &most_recent.quality,
                &custom_formats,
                Some(&subject.parsed_episode_info.quality),
            );

            let upgradeable_reject_reason = upgradable.is_upgradable(
                profile,
                &most_recent.quality,
                &custom_formats,
                &subject.parsed_episode_info.quality,
                &subject.custom_formats,
            );

            if !cutoff_unmet {
                if recent {
                    return reject(
                        DownloadRejectionReason::HistoryRecentCutoffMet,
                        format!(
                            "Recent grab event in history already meets cutoff: {}",
                            most_recent.quality
                        ),
                    );
                }

                return reject(
                    DownloadRejectionReason::HistoryCdhDisabledCutoffMet,
                    format!(
                        "CDH is disabled and grab event in history already meets cutoff: {}",
                        most_recent.quality
                    ),
                );
            }

            let rejection_subject = if recent {
                "Recent"
            } else {
                "CDH is disabled and"
            };

            let (reason, message) = match upgradeable_reject_reason {
                UpgradeableRejectReason::None => continue,
                UpgradeableRejectReason::BetterQuality => (
                    DownloadRejectionReason::HistoryHigherPreference,
                    format!(
                        "{rejection_subject} grab event in history is of equal or higher preference: {}",
                        most_recent.quality
                    ),
                ),
                UpgradeableRejectReason::BetterRevision => (
                    DownloadRejectionReason::HistoryHigherRevision,
                    format!(
                        "{rejection_subject} grab event in history is of equal or higher revision: {}",
                        most_recent.quality.revision
                    ),
                ),
                UpgradeableRejectReason::QualityCutoff => (
                    DownloadRejectionReason::HistoryCutoffMet,
                    format!(
                        "{rejection_subject} grab event in history meets quality cutoff: {}",
                        profile_item_display(profile, profile.cutoff)
                    ),
                ),
                UpgradeableRejectReason::CustomFormatCutoff => (
                    DownloadRejectionReason::HistoryCustomFormatCutoffMet,
                    format!(
                        "{rejection_subject} grab event in history meets Custom Format cutoff: {}",
                        profile.cutoff_format_score
                    ),
                ),
                UpgradeableRejectReason::CustomFormatScore => (
                    DownloadRejectionReason::HistoryCustomFormatScore,
                    format!(
                        "{rejection_subject} grab event in history has an equal or higher Custom Format score: {}",
                        custom_format_score(profile, &custom_formats)
                    ),
                ),
                UpgradeableRejectReason::MinCustomFormatScore => (
                    DownloadRejectionReason::HistoryCustomFormatScoreIncrement,
                    format!(
                        "{rejection_subject} grab event in history has Custom Format score within Custom Format score increment: {}",
                        profile.min_upgrade_format_score
                    ),
                ),
                UpgradeableRejectReason::UpgradesNotAllowed => (
                    DownloadRejectionReason::HistoryUpgradesNotAllowed,
                    format!(
                        "{rejection_subject} grab event in history and Quality Profile '{}' does not allow upgrades",
                        profile.name
                    ),
                ),
            };

            return reject(reason, message);
        }

        accept()
    }
}

/// Upstream `IndexerTagSpecification`: an indexer with tags only serves
/// series sharing one of them.
#[derive(Debug, Clone, Copy, Default)]
pub struct IndexerTagSpecification;

#[async_trait]
impl DownloadSpecification for IndexerTagSpecification {
    fn name(&self) -> &'static str {
        "IndexerTagSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        if release.indexer_id.get() == 0 {
            return accept();
        }

        let Some(indexer) = ctx.ports.indexers.indexer(release.indexer_id).await? else {
            debug!(
                "Indexer with id {} does not exist, skipping indexer tags check",
                release.indexer_id
            );
            return accept();
        };

        // If indexer has tags, check that at least one of them is present on the series
        if !indexer.tags.is_empty() && indexer.tags.intersection(&ctx.series.tags).next().is_none()
        {
            debug!(
                "Indexer {} has tags. None of these are present on series {}. Rejecting",
                indexer.name, ctx.series
            );
            return reject(
                DownloadRejectionReason::NoMatchingTag,
                "Series tags do not match any of the indexer tags",
            );
        }

        accept()
    }
}

/// Upstream `MonitoredEpisodeSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MonitoredEpisodeSpecification;

#[async_trait]
impl DownloadSpecification for MonitoredEpisodeSpecification {
    fn name(&self) -> &'static str {
        "MonitoredEpisodeSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx
            .information
            .search_criteria
            .as_ref()
            .is_some_and(|c| !c.monitored_episodes_only)
        {
            debug!("Skipping monitored check during search");
            return accept();
        }

        let subject = ctx.remote_episode;

        if !ctx.series.monitored {
            debug!(
                "{} is present in the DB but not tracked. Rejecting",
                ctx.series
            );
            return reject(
                DownloadRejectionReason::SeriesNotMonitored,
                "Series is not monitored",
            );
        }

        let monitored_count = subject.episodes.iter().filter(|e| e.monitored).count();
        if monitored_count == subject.episodes.len() {
            return accept();
        }

        if subject.episodes.len() == 1 {
            debug!("Episode is not monitored. Rejecting");
            return reject(
                DownloadRejectionReason::EpisodeNotMonitored,
                "Episode is not monitored",
            );
        }

        if monitored_count == 0 {
            debug!("No episodes in the release are monitored. Rejecting");
        } else {
            debug!(
                "Only {}/{} episodes in the release are monitored. Rejecting",
                monitored_count,
                subject.episodes.len()
            );
        }

        reject(
            DownloadRejectionReason::EpisodeNotMonitored,
            "One or more episodes is not monitored",
        )
    }
}

/// Upstream `PendingSpecification`: pushed / searched releases wait while a
/// release for the same episodes is pending.
#[derive(Debug, Clone, Copy, Default)]
pub struct PendingSpecification;

#[async_trait]
impl DownloadSpecification for PendingSpecification {
    fn name(&self) -> &'static str {
        "PendingSpecification"
    }

    fn priority(&self) -> SpecificationPriority {
        SpecificationPriority::DATABASE
    }

    fn rejection_type(&self) -> RejectionType {
        RejectionType::Temporary
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;

        // Skip this check for RSS sync and interactive searches,
        if subject.release_source == ReleaseSourceType::Rss {
            return accept();
        }

        if ctx
            .information
            .search_criteria
            .as_ref()
            .is_some_and(|c| c.user_invoked_search)
        {
            return accept();
        }

        let subject_episode_ids: HashSet<_> = subject.episodes.iter().map(|e| e.id).collect();
        let pending = ctx.ports.pending.pending_queue().await?;
        let matching = pending.iter().any(|remote| {
            remote
                .series
                .as_ref()
                .is_some_and(|s| s.id == ctx.series.id)
                && remote
                    .episodes
                    .iter()
                    .any(|e| subject_episode_ids.contains(&e.id))
        });

        if matching {
            debug!("Release containing at least one matching episode is already pending. Delaying pushed release");
            return reject(
                DownloadRejectionReason::MinimumAgeDelayPushed,
                "Release containing at least one matching episode is already pending, delaying pushed release",
            );
        }

        accept()
    }
}

/// Upstream `ProperSpecification`: RSS propers only for recent files, and
/// only when propers are upgraded.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProperSpecification;

#[async_trait]
impl DownloadSpecification for ProperSpecification {
    fn name(&self) -> &'static str {
        "ProperSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx.information.search_criteria.is_some() {
            return accept();
        }

        let propers = ctx.settings.config.download_propers_and_repacks;

        if propers == ProperDownloadTypes::DoNotPrefer {
            debug!("Propers are not preferred, skipping check");
            return accept();
        }

        let upgradable = ctx.upgradable();
        let new_quality = &ctx.remote_episode.parsed_episode_info.quality;
        // Upstream `DateTime.Today.AddDays(-7)`.
        let today = ctx
            .settings
            .now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|d| d.and_utc())
            .unwrap_or(ctx.settings.now);
        let old_file_threshold = today - Duration::days(7);

        for file in ctx.existing_files().into_iter().filter_map(|(_, f)| f) {
            if upgradable.is_revision_upgrade(&file.quality, new_quality) {
                if propers == ProperDownloadTypes::DoNotUpgrade {
                    debug!("Auto downloading of propers is disabled");
                    return reject(
                        DownloadRejectionReason::PropersDisabled,
                        "Proper downloading is disabled",
                    );
                }

                if file.date_added < old_file_threshold {
                    debug!("Proper for old file, rejecting: {}", ctx.remote_episode);
                    return reject(
                        DownloadRejectionReason::ProperForOldFile,
                        "Proper for old file",
                    );
                }
            }
        }

        accept()
    }
}
