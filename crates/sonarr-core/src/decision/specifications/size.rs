//! Size checks: `AcceptableSizeSpecification`, `MaximumSizeSpecification`,
//! `FreeSpaceSpecification`, `NotSampleSpecification`.

use async_trait::async_trait;
use chrono::Duration;
use tracing::debug;

use super::{accept, profile_quality_item, reject, SpecResult};
use crate::decision::format::{megabytes, megabytes_f64, size_suffix};
use crate::decision::specification::{DecisionError, DownloadSpecification, SpecContext};
use crate::decision::types::{DownloadRejectionReason, SpecificationPriority};

/// Upstream `AcceptableSizeSpecification`: the release size must fit the
/// quality's per-minute size limits for the episodes' runtime.
#[derive(Debug, Clone, Copy, Default)]
pub struct AcceptableSizeSpecification;

#[async_trait]
impl DownloadSpecification for AcceptableSizeSpecification {
    fn name(&self) -> &'static str {
        "AcceptableSizeSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        let series = ctx.series;
        debug!("Beginning size check for: {}", subject);

        let quality = subject.parsed_episode_info.quality.quality;

        if subject.parsed_episode_info.special {
            debug!("Special release found, skipping size check.");
            return accept();
        }

        if subject.release.size == 0 {
            debug!("Release has unknown size, skipping size check");
            return accept();
        }

        let mut series_runtime = series.runtime;

        if series_runtime == 0 {
            let first_season_number = series
                .seasons
                .iter()
                .filter(|s| s.season_number > 0)
                .map(|s| s.season_number)
                .min()
                .ok_or_else(|| DecisionError::InvalidData("Series has no seasons".to_string()))?;
            let season_episodes = ctx
                .ports
                .episodes
                .episodes_by_season(series.id, first_season_number)
                .await?;
            let pilot_episode = season_episodes.first().ok_or_else(|| {
                DecisionError::InvalidData(format!("Season {first_season_number} has no episodes"))
            })?;
            let first_episode = subject
                .episodes
                .first()
                .ok_or_else(|| DecisionError::InvalidData("Release has no episodes".to_string()))?;

            if first_episode.season_number == pilot_episode.season_number {
                // If the first episode has an air date use it, otherwise use the release's publish date because like runtime it may not have updated yet.
                let grace_period_end = pilot_episode
                    .air_date_utc
                    .unwrap_or(subject.release.publish_date)
                    + Duration::hours(24);

                // If episodes don't have an air date that is okay, otherwise make sure it's within 24 hours of the first episode airing.
                if subject
                    .episodes
                    .iter()
                    .all(|e| e.air_date_utc.is_none_or(|aired| aired < grace_period_end))
                {
                    debug!("Series runtime is 0, but all episodes in release aired within 24 hours of first episode in season, defaulting runtime to 45 minutes");
                    series_runtime = 45;
                }
            }
        }

        // For each episode use the runtime of the episode or fallback to the series runtime
        // (which in turn might have fallen back to a default runtime of 45)
        let runtime: i64 = subject
            .episodes
            .iter()
            .map(|e| {
                i64::from(if e.runtime > 0 {
                    e.runtime
                } else {
                    series_runtime
                })
            })
            .sum();

        if runtime == 0 {
            debug!("Runtime of all episodes is 0, unable to validate size until it is available, rejecting");
            return reject(
                DownloadRejectionReason::UnknownRuntime,
                "Runtime of all episodes is 0, unable to validate size until it is available",
            );
        }

        let item = profile_quality_item(ctx.quality_profile, quality)?;
        let runtime_message = if subject.episodes.len() == 1 {
            format!("{runtime}min")
        } else {
            format!("{} episodes totalling {runtime}min", subject.episodes.len())
        };

        if let Some(min_size) = item.min_size {
            // Multiply minSize by runtime of all episodes
            let min_size = megabytes_f64(min_size).saturating_mul(runtime);

            // If the parsed size is smaller than minSize we don't want it
            if subject.release.size < min_size {
                debug!(
                    "Item: {}, Size: {} is smaller than minimum allowed size ({} bytes for {}), rejecting.",
                    subject, subject.release.size, min_size, runtime_message
                );
                return reject(
                    DownloadRejectionReason::BelowMinimumSize,
                    format!(
                        "{} is smaller than minimum allowed {} (for {})",
                        size_suffix(subject.release.size),
                        size_suffix(min_size),
                        runtime_message
                    ),
                );
            }
        }

        match item.max_size {
            Some(max_size) if max_size != 0.0 => {
                // Multiply maxSize by runtime of all episodes
                let max_size = megabytes_f64(max_size).saturating_mul(runtime);

                // If the parsed size is greater than maxSize we don't want it
                if subject.release.size > max_size {
                    debug!(
                        "Item: {}, Size: {} is greater than maximum allowed size ({} for {}), rejecting",
                        subject, subject.release.size, max_size, runtime_message
                    );
                    return reject(
                        DownloadRejectionReason::AboveMaximumSize,
                        format!(
                            "{} is larger than maximum allowed {} (for {})",
                            size_suffix(subject.release.size),
                            size_suffix(max_size),
                            runtime_message
                        ),
                    );
                }
            }
            _ => debug!("Max size is unlimited, skipping size check"),
        }

        debug!("Item: {}, meets size constraints", subject);
        accept()
    }
}

/// Upstream `MaximumSizeSpecification`: Settings > Indexers > Maximum Size.
#[derive(Debug, Clone, Copy, Default)]
pub struct MaximumSizeSpecification;

#[async_trait]
impl DownloadSpecification for MaximumSizeSpecification {
    fn name(&self) -> &'static str {
        "MaximumSizeSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let size = ctx.remote_episode.release.size;
        let maximum_size = megabytes(i64::from(ctx.settings.config.maximum_size));

        if maximum_size == 0 {
            debug!("Maximum size is not set.");
            return accept();
        }

        if size == 0 {
            debug!("Release has unknown size, skipping size check.");
            return accept();
        }

        debug!(
            "Checking if release meets maximum size requirements. {}",
            size_suffix(size)
        );

        if size > maximum_size {
            let message = format!(
                "{} is too big, maximum size is {} (Settings->Indexers->Maximum Size)",
                size_suffix(size),
                size_suffix(maximum_size)
            );
            debug!("{}", message);
            return reject(DownloadRejectionReason::MaximumSizeExceeded, message);
        }

        accept()
    }
}

/// Upstream `FreeSpaceSpecification`: there must be room to import the
/// release into the series folder.
#[derive(Debug, Clone, Copy, Default)]
pub struct FreeSpaceSpecification;

#[async_trait]
impl DownloadSpecification for FreeSpaceSpecification {
    fn name(&self) -> &'static str {
        "FreeSpaceSpecification"
    }

    fn priority(&self) -> SpecificationPriority {
        SpecificationPriority::Disk
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let config = &ctx.settings.config;

        if config.skip_free_space_check_when_grabbing {
            debug!("Skipping free space check");
            return accept();
        }

        let size = ctx.remote_episode.release.size;
        let path = &ctx.series.path;

        let Some(free_space) = ctx.ports.disk.available_space(path).await? else {
            debug!("Unable to get available space for {}. Skipping", path);
            return accept();
        };

        let minimum_space = megabytes(i64::from(config.minimum_free_space_when_importing));
        let remaining_space = free_space.saturating_sub(size);

        if remaining_space <= 0 {
            let message = "Importing after download will exceed available disk space";
            debug!("{}", message);
            return reject(DownloadRejectionReason::MinimumFreeSpace, message);
        }

        if remaining_space < minimum_space {
            let message = format!(
                "Not enough free space ({}) to import after download: {}. (Settings: Media Management: Minimum Free Space)",
                size_suffix(minimum_space),
                size_suffix(remaining_space)
            );
            debug!("{}", message);
            return reject(DownloadRejectionReason::MinimumFreeSpace, message);
        }

        accept()
    }
}

/// Upstream `NotSampleSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotSampleSpecification;

#[async_trait]
impl DownloadSpecification for NotSampleSpecification {
    fn name(&self) -> &'static str {
        "NotSampleSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let release = &ctx.remote_episode.release;
        if release.title.to_lowercase().contains("sample") && release.size < megabytes(70) {
            debug!("Sample release, rejecting.");
            return reject(DownloadRejectionReason::Sample, "Sample");
        }

        accept()
    }
}
