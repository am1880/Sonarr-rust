//! Checks on the release itself: `MinimumAgeSpecification`,
//! `RetentionSpecification`, `RawDiskSpecification`,
//! `MultiSeasonSpecification`, `SplitEpisodeSpecification`,
//! `SceneMappingSpecification`, `SeasonPackOnlySpecification`,
//! `ProtocolSpecification`, `BlockedIndexerSpecification`,
//! `BlocklistSpecification`, `TorrentSeedingSpecification`.

use std::sync::LazyLock;

use async_trait::async_trait;
use chrono::Duration;
use regex::{Regex, RegexBuilder};
use tracing::debug;

use super::{accept, reject, SpecResult};
use crate::decision::format::format_date_time;
use crate::decision::specification::{DownloadSpecification, SpecContext};
use crate::decision::types::{DownloadRejectionReason, RejectionType};
use crate::models::{DownloadProtocol, SeriesType};

/// Upstream `MinimumAgeSpecification` (Usenet only).
#[derive(Debug, Clone, Copy, Default)]
pub struct MinimumAgeSpecification;

#[async_trait]
impl DownloadSpecification for MinimumAgeSpecification {
    fn name(&self) -> &'static str {
        "MinimumAgeSpecification"
    }

    fn rejection_type(&self) -> RejectionType {
        RejectionType::Temporary
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        if release.download_protocol != DownloadProtocol::Usenet {
            debug!("Not checking minimum age requirement for non-usenet report");
            return accept();
        }

        let age = release.age_minutes(ctx.settings.now);
        let minimum_age = ctx.settings.config.minimum_age;
        let age_rounded = (age * 10.0).round_ties_even() / 10.0;

        if minimum_age == 0 {
            debug!("Minimum age is not set.");
            return accept();
        }

        debug!(
            "Checking if report meets minimum age requirements. {}",
            age_rounded
        );

        if age < f64::from(minimum_age) {
            debug!(
                "Only {} minutes old, minimum age is {} minutes",
                age_rounded, minimum_age
            );
            return reject(
                DownloadRejectionReason::MinimumAge,
                format!("Only {age_rounded} minutes old, minimum age is {minimum_age} minutes"),
            );
        }

        debug!(
            "Release is {} minutes old, greater than minimum age of {} minutes",
            age_rounded, minimum_age
        );
        accept()
    }
}

/// Upstream `RetentionSpecification` (Usenet only).
#[derive(Debug, Clone, Copy, Default)]
pub struct RetentionSpecification;

#[async_trait]
impl DownloadSpecification for RetentionSpecification {
    fn name(&self) -> &'static str {
        "RetentionSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        if release.download_protocol != DownloadProtocol::Usenet {
            debug!("Not checking retention requirement for non-usenet report");
            return accept();
        }

        let age = release.age_days(ctx.settings.now);
        let retention = i64::from(ctx.settings.config.retention);

        debug!("Checking if report meets retention requirements. {}", age);
        if retention > 0 && age > retention {
            debug!("Report age: {} rejected by user's retention limit", age);
            return reject(
                DownloadRejectionReason::MaximumAge,
                "Older than configured retention",
            );
        }

        accept()
    }
}

static DISC_REGEX: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?:dis[ck])(?:[-_. ]\d+[-_. ])(?:(?:(?:480|720|1080|2160)[ip]|)[-_. ])?(?:Blu\-?ray)",
        r"(?:(?:480|720|1080|2160)[ip]|)[-_. ](?:full)[-_. ](?:Blu\-?ray)",
        r"(?:\d?x?M?DVD-?[R59])(?:[ ._]|$)",
    ]
    .iter()
    .filter_map(|p| RegexBuilder::new(p).case_insensitive(true).build().ok())
    .collect()
});

const DVD_CONTAINER_TYPES: [&str; 2] = ["vob", "iso"];
const BLURAY_CONTAINER_TYPES: [&str; 1] = ["m2ts"];

/// Upstream `RawDiskSpecification`: rejects raw Blu-ray/DVD releases.
#[derive(Debug, Clone, Copy, Default)]
pub struct RawDiskSpecification;

#[async_trait]
impl DownloadSpecification for RawDiskSpecification {
    fn name(&self) -> &'static str {
        "RawDiskSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;

        if DISC_REGEX.iter().any(|r| r.is_match(&release.title)) {
            debug!("Release contains raw Bluray/DVD, rejecting.");
            return reject(DownloadRejectionReason::Raw, "Raw Bluray/DVD release");
        }

        let Some(container) = release
            .container
            .as_deref()
            .filter(|c| !c.trim().is_empty())
        else {
            return accept();
        };
        let container = container.to_lowercase();

        if DVD_CONTAINER_TYPES.contains(&container.as_str()) {
            debug!("Release contains raw DVD, rejecting.");
            return reject(DownloadRejectionReason::Raw, "Raw DVD release");
        }

        if BLURAY_CONTAINER_TYPES.contains(&container.as_str()) {
            debug!("Release contains raw Bluray, rejecting.");
            return reject(DownloadRejectionReason::Raw, "Raw Bluray release");
        }

        accept()
    }
}

/// Upstream `MultiSeasonSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MultiSeasonSpecification;

#[async_trait]
impl DownloadSpecification for MultiSeasonSpecification {
    fn name(&self) -> &'static str {
        "MultiSeasonSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx.remote_episode.parsed_episode_info.is_multi_season() {
            debug!(
                "Multi-season release {} rejected. Not grabbed automatically",
                ctx.remote_episode.release.title
            );
            return reject(
                DownloadRejectionReason::MultiSeason,
                "Multi-season release, not grabbed automatically. Grab it from interactive search to import all seasons",
            );
        }

        accept()
    }
}

/// Upstream `SplitEpisodeSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SplitEpisodeSpecification;

#[async_trait]
impl DownloadSpecification for SplitEpisodeSpecification {
    fn name(&self) -> &'static str {
        "SplitEpisodeSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        if ctx.remote_episode.parsed_episode_info.is_split_episode {
            debug!(
                "Split episode release {} rejected. Not supported",
                ctx.remote_episode.release.title
            );
            return reject(
                DownloadRejectionReason::SplitEpisode,
                "Split episode releases are not supported",
            );
        }

        accept()
    }
}

/// Upstream `SceneMappingSpecification`: rejects (temporarily) scene
/// mappings whose origin is explicitly mixed.
#[derive(Debug, Clone, Copy, Default)]
pub struct SceneMappingSpecification;

#[async_trait]
impl DownloadSpecification for SceneMappingSpecification {
    fn name(&self) -> &'static str {
        "SceneMappingSpecification"
    }

    /// Temporary till there's a mapping.
    fn rejection_type(&self) -> RejectionType {
        RejectionType::Temporary
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let Some(mapping) = &ctx.remote_episode.scene_mapping else {
            debug!("No applicable scene mapping, skipping.");
            return accept();
        };

        let Some(origin) = mapping
            .scene_origin
            .as_deref()
            .filter(|o| !o.trim().is_empty())
        else {
            debug!("No explicit scene origin in scene mapping.");
            return accept();
        };

        let split: Vec<&str> = origin.split(':').collect();
        let comment = mapping.comment.as_deref().filter(|c| !c.trim().is_empty());

        match comment {
            Some(comment) => debug!(
                "SceneMapping has origin {} with comment '{}'.",
                origin, comment
            ),
            None => debug!("SceneMapping has origin {}.", origin),
        }

        if split.first() == Some(&"mixed") {
            debug!("SceneMapping origin is explicitly mixed, this means these were released with multiple unidentifiable numbering schemes.");

            // Upstream passes no format argument, so the placeholder stays.
            return if comment.is_some() {
                reject(
                    DownloadRejectionReason::AmbiguousNumbering,
                    "{0} has ambiguous numbering",
                )
            } else {
                reject(
                    DownloadRejectionReason::AmbiguousNumbering,
                    "Ambiguous numbering",
                )
            };
        }

        if split.first() == Some(&"unknown") {
            let kind = split.get(1).copied().unwrap_or("scene");
            debug!("SceneMapping origin is explicitly unknown, unsure what numbering scheme it uses but '{}' will be assumed. Provide full release title to Sonarr/TheXEM team.", kind);
        }

        accept()
    }
}

/// Upstream `SeasonPackOnlySpecification`: during season searches, single
/// episodes of a long-finished season are rejected in favour of packs.
#[derive(Debug, Clone, Copy, Default)]
pub struct SeasonPackOnlySpecification;

#[async_trait]
impl DownloadSpecification for SeasonPackOnlySpecification {
    fn name(&self) -> &'static str {
        "SeasonPackOnlySpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        let Some(criteria) = &ctx.information.search_criteria else {
            return accept();
        };

        if criteria.episodes.len() == 1 {
            return accept();
        }

        let max_age = subject.release.season_search_maximum_single_episode_age;
        if max_age > 0
            && ctx.series.series_type == SeriesType::Standard
            && !subject.parsed_episode_info.full_season
        {
            if let Some(first) = subject.episodes.first() {
                // test against episodes of the same season in the current search, and make sure they have an air date
                let last_aired = criteria
                    .episodes
                    .iter()
                    .filter(|e| e.season_number == first.season_number)
                    .filter_map(|e| e.air_date_utc)
                    .max();

                if let Some(last_aired) = last_aired {
                    if last_aired < ctx.settings.now - Duration::days(i64::from(max_age)) {
                        debug!(
                            "Release {}: last episode in this season aired more than {} days ago, season pack required.",
                            subject.release.title, max_age
                        );
                        return reject(
                            DownloadRejectionReason::NotSeasonPack,
                            format!("Last episode in this season aired more than {max_age} days ago, season pack required."),
                        );
                    }
                }
            }
        }

        accept()
    }
}

/// Upstream `ProtocolSpecification`: the series' delay profile must enable
/// the release's protocol.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProtocolSpecification;

#[async_trait]
impl DownloadSpecification for ProtocolSpecification {
    fn name(&self) -> &'static str {
        "ProtocolSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        let delay_profile = ctx.settings.best_delay_profile(&ctx.series.tags);

        if release.download_protocol == DownloadProtocol::Usenet && !delay_profile.enable_usenet {
            debug!("[{}] Usenet is not enabled for this series", release.title);
            return reject(
                DownloadRejectionReason::ProtocolDisabled,
                "Usenet is not enabled for this series",
            );
        }

        if release.download_protocol == DownloadProtocol::Torrent && !delay_profile.enable_torrent {
            debug!("[{}] Torrent is not enabled for this series", release.title);
            return reject(
                DownloadRejectionReason::ProtocolDisabled,
                "Torrent is not enabled for this series",
            );
        }

        accept()
    }
}

/// Upstream `BlockedIndexerSpecification`: indexers disabled after failures.
#[derive(Debug, Clone, Copy, Default)]
pub struct BlockedIndexerSpecification;

#[async_trait]
impl DownloadSpecification for BlockedIndexerSpecification {
    fn name(&self) -> &'static str {
        "BlockedIndexerSpecification"
    }

    fn rejection_type(&self) -> RejectionType {
        RejectionType::Temporary
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        if let Some(status) = ctx
            .ports
            .indexers
            .blocked_status(release.indexer_id)
            .await?
        {
            let till = status
                .disabled_till
                .map(format_date_time)
                .unwrap_or_default();
            return reject(
                DownloadRejectionReason::IndexerDisabled,
                format!(
                    "Indexer {} is blocked till {} due to failures, cannot grab release.",
                    release.indexer, till
                ),
            );
        }

        accept()
    }
}

/// Upstream `BlocklistSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BlocklistSpecification;

#[async_trait]
impl DownloadSpecification for BlocklistSpecification {
    fn name(&self) -> &'static str {
        "BlocklistSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        if ctx
            .ports
            .blocklist
            .is_blocklisted(ctx.series.id, release)
            .await?
        {
            debug!("{} is blocklisted, rejecting.", release.title);
            return reject(
                DownloadRejectionReason::Blocklisted,
                "Release is blocklisted",
            );
        }

        accept()
    }
}

/// Upstream `TorrentSeedingSpecification`: the indexer's minimum seeders.
///
/// Upstream checks for a `TorrentInfo` release; here a release is a torrent
/// when its protocol is [`DownloadProtocol::Torrent`].
#[derive(Debug, Clone, Copy, Default)]
pub struct TorrentSeedingSpecification;

#[async_trait]
impl DownloadSpecification for TorrentSeedingSpecification {
    fn name(&self) -> &'static str {
        "TorrentSeedingSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;

        if release.download_protocol != DownloadProtocol::Torrent || release.indexer_id.get() == 0 {
            return accept();
        }

        let Some(indexer) = ctx.ports.indexers.indexer(release.indexer_id).await? else {
            debug!(
                "Indexer with id {} does not exist, skipping seeders check",
                release.indexer_id
            );
            return accept();
        };

        if let Some(minimum_seeders) = indexer.minimum_seeders {
            if let Some(seeders) = release.seeders {
                if seeders < minimum_seeders {
                    debug!(
                        "Not enough seeders: {}. Minimum seeders: {}",
                        seeders, minimum_seeders
                    );
                    return reject(
                        DownloadRejectionReason::MinimumSeeders,
                        format!(
                            "Not enough seeders: {seeders}. Minimum seeders: {minimum_seeders}"
                        ),
                    );
                }
            }
        }

        accept()
    }
}
