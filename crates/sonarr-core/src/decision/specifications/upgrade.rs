//! Comparisons with what is already on disk, grabbed or queued:
//! `UpgradeAllowedSpecification`, `UpgradeDiskSpecification`,
//! `RepackSpecification`, `AnimeVersionUpgradeSpecification`,
//! `AlreadyImportedSpecification`, `QueueSpecification`,
//! `SameEpisodesSpecification` / `SameEpisodesGrabSpecification`.

use std::collections::HashSet;

use async_trait::async_trait;
use tracing::debug;

use super::{accept, reject, SpecResult};
use crate::decision::format::{custom_format_score, profile_item_display};
use crate::decision::ports::{DecisionPorts, EpisodeHistoryEventType, TrackedDownloadState};
use crate::decision::specification::{DecisionError, DownloadSpecification, SpecContext};
use crate::decision::types::{
    DownloadRejectionReason, ProperDownloadTypes, SeasonPackUpgradeType, UpgradeableRejectReason,
};
use crate::decision::upgradable::UpgradableSpecification;
use crate::models::{DownloadProtocol, Episode, EpisodeFile, SeriesType};

/// Upstream `UpgradeAllowedSpecification`: profiles with upgrades disabled
/// only accept revision upgrades over existing files.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpgradeAllowedSpecification;

#[async_trait]
impl DownloadSpecification for UpgradeAllowedSpecification {
    fn name(&self) -> &'static str {
        "UpgradeAllowedSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        let profile = ctx.quality_profile;
        let upgradable = ctx.upgradable();

        for (_, file) in ctx.existing_files() {
            let Some(file) = file else {
                debug!("File is no longer available, skipping this file.");
                continue;
            };

            let file_custom_formats = ctx.ports.custom_formats.for_episode_file(file, ctx.series);

            debug!(
                "Comparing file quality with report. Existing file is {}",
                file.quality
            );

            if !upgradable.is_upgrade_allowed(
                profile,
                &file.quality,
                &file_custom_formats,
                &subject.parsed_episode_info.quality,
                &subject.custom_formats,
            ) {
                debug!("Upgrading is not allowed by the quality profile");
                return reject(
                    DownloadRejectionReason::QualityUpgradesDisabled,
                    "Existing file and the Quality profile does not allow upgrades",
                );
            }
        }

        accept()
    }
}

/// Upstream `UpgradeDiskSpecification`: the release must improve on the
/// files on disk (for season packs: enough of them).
#[derive(Debug, Clone, Copy, Default)]
pub struct UpgradeDiskSpecification;

/// .NET `{0:0.##}`.
fn format_percentage(value: f64) -> String {
    let formatted = format!("{value:.2}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

impl UpgradeDiskSpecification {
    fn check_file(ctx: &SpecContext<'_>, file: &EpisodeFile) -> Option<SpecResult> {
        let subject = ctx.remote_episode;
        let profile = ctx.quality_profile;
        let upgradable = ctx.upgradable();
        let new_quality = &subject.parsed_episode_info.quality;

        debug!(
            "Comparing file quality with report. Existing file is {}.",
            file.quality
        );

        let custom_formats = ctx.ports.custom_formats.for_episode_file(file, ctx.series);

        if !upgradable.cutoff_not_met(profile, &file.quality, &custom_formats, Some(new_quality)) {
            debug!("Cutoff already met, rejecting.");
            let cutoff = UpgradableSpecification::effective_cutoff(profile);
            return Some(reject(
                DownloadRejectionReason::DiskCutoffMet,
                format!(
                    "Existing file meets cutoff: {}",
                    profile_item_display(profile, cutoff)
                ),
            ));
        }

        let result = match upgradable.is_upgradable(
            profile,
            &file.quality,
            &custom_formats,
            new_quality,
            &subject.custom_formats,
        ) {
            UpgradeableRejectReason::None => return None,
            UpgradeableRejectReason::BetterQuality => reject(
                DownloadRejectionReason::DiskHigherPreference,
                format!("Existing file on disk is of equal or higher preference: {}", file.quality),
            ),
            UpgradeableRejectReason::BetterRevision => reject(
                DownloadRejectionReason::DiskHigherRevision,
                format!("Existing file on disk is of equal or higher revision: {}", file.quality.revision),
            ),
            UpgradeableRejectReason::QualityCutoff => reject(
                DownloadRejectionReason::DiskCutoffMet,
                format!(
                    "Existing file on disk meets quality cutoff: {}",
                    profile_item_display(profile, profile.cutoff)
                ),
            ),
            UpgradeableRejectReason::CustomFormatCutoff => reject(
                DownloadRejectionReason::DiskCustomFormatCutoffMet,
                format!(
                    "Existing file on disk meets Custom Format cutoff: {}",
                    profile.cutoff_format_score
                ),
            ),
            UpgradeableRejectReason::CustomFormatScore => reject(
                DownloadRejectionReason::DiskCustomFormatScore,
                format!(
                    "Existing file on disk has a equal or higher Custom Format score: {}",
                    custom_format_score(profile, &custom_formats)
                ),
            ),
            UpgradeableRejectReason::MinCustomFormatScore => reject(
                DownloadRejectionReason::DiskCustomFormatScoreIncrement,
                format!(
                    "Existing file on disk has Custom Format score within Custom Format score increment: {}",
                    profile.min_upgrade_format_score
                ),
            ),
            UpgradeableRejectReason::UpgradesNotAllowed => reject(
                DownloadRejectionReason::DiskUpgradesNotAllowed,
                format!(
                    "Existing file on disk and Quality Profile '{}' does not allow upgrades",
                    profile.name
                ),
            ),
        };

        Some(result)
    }

    fn check_season_pack(ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        let profile = ctx.quality_profile;
        let upgradable = ctx.upgradable();
        let config = &ctx.settings.config;
        let new_quality = &subject.parsed_episode_info.quality;

        let total_episodes_in_pack = subject.episodes.len();

        if total_episodes_in_pack == 0 {
            // Should not happen, but good to guard against it.
            return accept();
        }

        // Count missing episodes as upgradable
        let missing_episodes_count = subject
            .episodes
            .iter()
            .filter(|e| e.episode_file_id.get() == 0)
            .count();
        let mut upgraded_count = missing_episodes_count;
        debug!(
            "{} episodes are missing from disk and are considered upgradable.",
            upgraded_count
        );

        // Filter for episodes that already exist on disk to check for quality upgrades
        let existing_episode_files = ctx.existing_files();

        // If all episodes in the pack are missing, accept it immediately.
        if existing_episode_files.is_empty() {
            debug!("All episodes in season pack are missing, accepting.");
            return accept();
        }

        // Check if any of the existing files can also be upgraded
        for file in existing_episode_files.into_iter().filter_map(|(_, f)| f) {
            debug!(
                "Comparing file quality with report. Existing file is {}.",
                file.quality
            );

            let custom_formats = ctx.ports.custom_formats.for_episode_file(file, ctx.series);

            if !upgradable.cutoff_not_met(
                profile,
                &file.quality,
                &custom_formats,
                Some(new_quality),
            ) {
                debug!("Cutoff already met for existing file, not an upgrade.");
                continue;
            }

            if upgradable.is_upgradable(
                profile,
                &file.quality,
                &custom_formats,
                new_quality,
                &subject.custom_formats,
            ) == UpgradeableRejectReason::None
            {
                debug!("Existing episode is upgradable.");
                upgraded_count += 1;
            }
        }

        let season_pack_upgrade = config.season_pack_upgrade;
        let threshold_setting = config.season_pack_upgrade_threshold;
        debug!(
            "Total upgradable episodes: {} out of {}. Season import setting: {}, Threshold: {}%",
            upgraded_count, total_episodes_in_pack, season_pack_upgrade, threshold_setting
        );
        let upgradable_percentage = upgraded_count as f64 / total_episodes_in_pack as f64 * 100.0;

        if season_pack_upgrade == SeasonPackUpgradeType::Any {
            if upgraded_count > 0 {
                return accept();
            }
        } else {
            let threshold = if season_pack_upgrade == SeasonPackUpgradeType::All {
                100.0
            } else {
                threshold_setting
            };
            if upgradable_percentage >= threshold {
                return accept();
            }
        }

        reject(
            DownloadRejectionReason::DiskNotUpgrade,
            format!(
                "Season pack does not meet the upgrade criteria. Upgradable: {}/{} ({}%), Mode: {}, Threshold: {}%",
                upgraded_count,
                total_episodes_in_pack,
                format_percentage(upgradable_percentage),
                season_pack_upgrade,
                threshold_setting
            ),
        )
    }
}

#[async_trait]
impl DownloadSpecification for UpgradeDiskSpecification {
    fn name(&self) -> &'static str {
        "UpgradeDiskSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx.remote_episode.parsed_episode_info.full_season {
            return Self::check_season_pack(ctx);
        }

        for (_, file) in ctx.existing_files() {
            let Some(file) = file else {
                debug!("File is no longer available, skipping this file.");
                continue;
            };
            if let Some(decision) = Self::check_file(ctx, file) {
                return decision;
            }
        }

        accept()
    }
}

/// Upstream `RepackSpecification`: repacks only replace files from the
/// same release group.
#[derive(Debug, Clone, Copy, Default)]
pub struct RepackSpecification;

#[async_trait]
impl DownloadSpecification for RepackSpecification {
    fn name(&self) -> &'static str {
        "RepackSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let parsed = &ctx.remote_episode.parsed_episode_info;

        if !parsed.quality.revision.is_repack {
            return accept();
        }

        let propers = ctx.settings.config.download_propers_and_repacks;

        if propers == ProperDownloadTypes::DoNotPrefer {
            debug!("Repacks are not preferred, skipping check");
            return accept();
        }

        let upgradable = ctx.upgradable();

        for file in ctx.existing_files().into_iter().filter_map(|(_, f)| f) {
            if !upgradable.is_revision_upgrade(&file.quality, &parsed.quality) {
                continue;
            }

            if propers == ProperDownloadTypes::DoNotUpgrade {
                debug!("Auto downloading of repacks is disabled");
                return reject(
                    DownloadRejectionReason::RepackDisabled,
                    "Repack downloading is disabled",
                );
            }

            let release_group = parsed
                .release_group
                .as_deref()
                .filter(|g| !g.trim().is_empty());
            let Some(file_release_group) = file
                .release_group
                .as_deref()
                .filter(|g| !g.trim().is_empty())
            else {
                return reject(
                    DownloadRejectionReason::RepackUnknownReleaseGroup,
                    "Unable to determine release group for the existing file",
                );
            };

            let Some(release_group) = release_group else {
                return reject(
                    DownloadRejectionReason::RepackUnknownReleaseGroup,
                    "Unable to determine release group for this release",
                );
            };

            if file_release_group.to_lowercase() != release_group.to_lowercase() {
                debug!(
                    "Release is a repack for a different release group. Release Group: {}. File release group: {}",
                    release_group, file_release_group
                );
                return reject(
                    DownloadRejectionReason::RepackReleaseGroupDoesNotMatch,
                    format!(
                        "Release is a repack for a different release group. Release Group: {release_group}. File release group: {file_release_group}"
                    ),
                );
            }
        }

        accept()
    }
}

/// Upstream `AnimeVersionUpgradeSpecification`: anime version upgrades
/// (v2, v3...) only from the same release group.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimeVersionUpgradeSpecification;

#[async_trait]
impl DownloadSpecification for AnimeVersionUpgradeSpecification {
    fn name(&self) -> &'static str {
        "AnimeVersionUpgradeSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let parsed = &ctx.remote_episode.parsed_episode_info;
        let release_group = parsed.release_group.as_deref();

        if ctx.series.series_type != SeriesType::Anime {
            return accept();
        }

        if ctx.settings.config.download_propers_and_repacks == ProperDownloadTypes::DoNotPrefer {
            debug!("Version upgrades are not preferred, skipping check");
            return accept();
        }

        let upgradable = ctx.upgradable();

        for file in ctx.existing_files().into_iter().filter_map(|(_, f)| f) {
            if !upgradable.is_revision_upgrade(&file.quality, &parsed.quality) {
                continue;
            }

            let Some(file_release_group) = file
                .release_group
                .as_deref()
                .filter(|g| !g.trim().is_empty())
            else {
                debug!("Unable to compare release group, existing file's release group is unknown");
                return reject(
                    DownloadRejectionReason::UnknownReleaseGroup,
                    "Existing release group is unknown",
                );
            };

            let Some(release_group) = release_group.filter(|g| !g.trim().is_empty()) else {
                debug!("Unable to compare release group, release's release group is unknown");
                return reject(
                    DownloadRejectionReason::UnknownReleaseGroup,
                    "Release group is unknown",
                );
            };

            if file_release_group != release_group {
                debug!(
                    "Existing Release group is: {} - release's release group is: {}",
                    file_release_group, release_group
                );
                return reject(
                    DownloadRejectionReason::ReleaseGroupDoesNotMatch,
                    format!("{release_group} does not match existing release group {file_release_group}"),
                );
            }
        }

        accept()
    }
}

/// Upstream `AlreadyImportedSpecification`: with completed download
/// handling, do not grab a release again whose grab was imported at a
/// different quality.
#[derive(Debug, Clone, Copy, Default)]
pub struct AlreadyImportedSpecification;

#[async_trait]
impl DownloadSpecification for AlreadyImportedSpecification {
    fn name(&self) -> &'static str {
        "AlreadyImportedSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if !ctx.settings.config.enable_completed_download_handling {
            debug!("Skipping already imported check because CDH is disabled");
            return accept();
        }

        debug!("Performing already imported check on report");
        let release = &ctx.remote_episode.release;

        for episode in &ctx.remote_episode.episodes {
            if !episode.has_file() {
                debug!("Skipping already imported check for episode without file");
                continue;
            }

            let history = ctx.ports.history.find_by_episode_id(episode.id).await?;
            let Some(last_grabbed) = history
                .iter()
                .find(|h| h.event_type == EpisodeHistoryEventType::Grabbed)
            else {
                continue;
            };

            let Some(imported) = history.iter().find(|h| {
                h.event_type == EpisodeHistoryEventType::DownloadFolderImported
                    && h.download_id == last_grabbed.download_id
            }) else {
                continue;
            };

            // This is really only a guard against redownloading the same release over
            // and over when the grabbed and imported qualities do not match, if they do
            // match skip this check.
            if last_grabbed.quality == imported.quality {
                continue;
            }

            if release.download_protocol == DownloadProtocol::Torrent {
                if let (Some(info_hash), Some(download_id)) = (
                    release.info_hash.as_deref(),
                    last_grabbed.download_id.as_deref(),
                ) {
                    if info_hash.to_uppercase() == download_id {
                        debug!("Has same torrent hash as a grabbed and imported release");
                        return reject(
                            DownloadRejectionReason::AlreadyImportedSameHash,
                            "Has same torrent hash as a grabbed and imported release",
                        );
                    }
                }
            }

            // Only based on title because a release with the same title on another indexer/released at
            // a different time very likely has the exact same content and we don't need to also try it.
            if release.title.to_lowercase() == last_grabbed.source_title.to_lowercase() {
                debug!("Has same release name as a grabbed and imported release");
                return reject(
                    DownloadRejectionReason::AlreadyImportedSameName,
                    "Has same release name as a grabbed and imported release",
                );
            }
        }

        accept()
    }
}

/// Upstream `QueueSpecification`: the release must improve on what is
/// already downloading for the same episodes.
#[derive(Debug, Clone, Copy, Default)]
pub struct QueueSpecification;

#[async_trait]
impl DownloadSpecification for QueueSpecification {
    fn name(&self) -> &'static str {
        "QueueSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        let profile = ctx.quality_profile;
        let upgradable = ctx.upgradable();
        let subject_episode_ids: HashSet<_> = subject.episodes.iter().map(|e| e.id).collect();

        let queue = ctx.ports.queue.queue().await?;
        let matching = queue.iter().filter_map(|item| {
            let remote = item.remote_episode.as_ref()?;
            let series = remote.series.as_ref()?;
            (series.id == ctx.series.id
                && remote
                    .episodes
                    .iter()
                    .any(|e| subject_episode_ids.contains(&e.id)))
            .then_some((item, remote))
        });

        for (queue_item, remote_episode) in matching {
            // To avoid a race make sure it's not FailedPending (failed awaiting removal/search).
            // Failed items (already searching for a replacement) won't be part of the queue since
            // it's a copy, of the tracked download, not a reference.
            if queue_item.tracked_download_state == Some(TrackedDownloadState::FailedPending) {
                continue;
            }

            let queued_quality = &remote_episode.parsed_episode_info.quality;
            let queued_custom_formats = ctx
                .ports
                .custom_formats
                .for_remote_episode(remote_episode, queue_item.size as i64);

            debug!(
                "Checking if existing release in queue meets cutoff. Queued: {}",
                queued_quality
            );

            if !upgradable.cutoff_not_met(
                profile,
                queued_quality,
                &queued_custom_formats,
                Some(&subject.parsed_episode_info.quality),
            ) {
                return reject(
                    DownloadRejectionReason::QueueCutoffMet,
                    format!("Release in queue already meets cutoff: {queued_quality}"),
                );
            }

            debug!(
                "Checking if release is higher quality than queued release. Queued: {}",
                queued_quality
            );

            let rejection = match upgradable.is_upgradable(
                profile,
                queued_quality,
                &queued_custom_formats,
                &subject.parsed_episode_info.quality,
                &subject.custom_formats,
            ) {
                UpgradeableRejectReason::None => None,
                UpgradeableRejectReason::BetterQuality => Some((
                    DownloadRejectionReason::QueueHigherPreference,
                    format!("Release in queue is of equal or higher preference: {queued_quality}"),
                )),
                UpgradeableRejectReason::BetterRevision => Some((
                    DownloadRejectionReason::QueueHigherRevision,
                    format!("Release in queue is of equal or higher revision: {}", queued_quality.revision),
                )),
                UpgradeableRejectReason::QualityCutoff => Some((
                    DownloadRejectionReason::QueueCutoffMet,
                    format!(
                        "Release in queue meets quality cutoff: {}",
                        profile_item_display(profile, profile.cutoff)
                    ),
                )),
                UpgradeableRejectReason::CustomFormatCutoff => Some((
                    DownloadRejectionReason::QueueCustomFormatCutoffMet,
                    format!("Release in queue meets Custom Format cutoff: {}", profile.cutoff_format_score),
                )),
                UpgradeableRejectReason::CustomFormatScore => Some((
                    DownloadRejectionReason::QueueCustomFormatScore,
                    format!(
                        "Release in queue has an equal or higher Custom Format score: {}",
                        custom_format_score(profile, &queued_custom_formats)
                    ),
                )),
                UpgradeableRejectReason::MinCustomFormatScore => Some((
                    DownloadRejectionReason::QueueCustomFormatScoreIncrement,
                    format!(
                        "Release in queue has Custom Format score within Custom Format score increment: {}",
                        profile.min_upgrade_format_score
                    ),
                )),
                UpgradeableRejectReason::UpgradesNotAllowed => Some((
                    DownloadRejectionReason::QueueUpgradesNotAllowed,
                    format!(
                        "Release in queue and Quality Profile '{}' does not allow upgrades",
                        profile.name
                    ),
                )),
            };

            if let Some((reason, message)) = rejection {
                return reject(reason, message);
            }

            if upgradable.is_revision_upgrade(queued_quality, &subject.parsed_episode_info.quality)
                && ctx.settings.config.download_propers_and_repacks
                    == ProperDownloadTypes::DoNotUpgrade
            {
                debug!("Auto downloading of propers is disabled");
                return reject(
                    DownloadRejectionReason::QueuePropersDisabled,
                    "Proper downloading is disabled",
                );
            }
        }

        accept()
    }
}

/// Upstream `SameEpisodesSpecification.IsSatisfiedBy`: `false` when an
/// existing file of these episodes also contains episodes not in the list.
pub async fn same_episodes_satisfied(
    episodes: &[Episode],
    ports: &DecisionPorts,
) -> Result<bool, DecisionError> {
    let episode_ids: HashSet<_> = episodes.iter().map(|e| e.id).collect();
    let mut seen = HashSet::new();

    for file_id in episodes
        .iter()
        .map(|e| e.episode_file_id)
        .filter(|id| id.get() != 0)
    {
        if !seen.insert(file_id) {
            continue;
        }

        let episodes_in_file = ports.episodes.episodes_by_file_id(file_id).await?;
        if episodes_in_file
            .iter()
            .any(|e| !episode_ids.contains(&e.id))
        {
            return Ok(false);
        }
    }

    Ok(true)
}

/// Upstream `SameEpisodesGrabSpecification`: do not replace a multi-episode
/// file with a release covering fewer episodes.
#[derive(Debug, Clone, Copy, Default)]
pub struct SameEpisodesGrabSpecification;

#[async_trait]
impl DownloadSpecification for SameEpisodesGrabSpecification {
    fn name(&self) -> &'static str {
        "SameEpisodesGrabSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if same_episodes_satisfied(&ctx.remote_episode.episodes, ctx.ports).await? {
            return accept();
        }

        debug!("Episode file on disk contains more episodes than this release contains");
        reject(
            DownloadRejectionReason::ExistingFileHasMoreEpisodes,
            "Episode file on disk contains more episodes than this release contains",
        )
    }
}
