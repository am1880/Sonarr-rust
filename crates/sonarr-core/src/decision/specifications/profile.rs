//! Profile-driven checks: `QualityAllowedByProfileSpecification`,
//! `CustomFormatAllowedByProfileSpecification`,
//! `ReleaseRestrictionsSpecification`, `AirDateSpecification`,
//! `FullSeasonSpecification`.

use async_trait::async_trait;
use chrono::Duration;
use tracing::{debug, trace};

use super::{accept, reject, SpecResult};
use crate::decision::format::{concat_formats, format_date_time};
use crate::decision::specification::{DecisionError, DownloadSpecification, SpecContext};
use crate::decision::term_matcher::TermMatcherService;
use crate::decision::types::DownloadRejectionReason;
use crate::models::ReleaseProfile;

/// Upstream `QualityAllowedByProfileSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct QualityAllowedByProfileSpecification;

#[async_trait]
impl DownloadSpecification for QualityAllowedByProfileSpecification {
    fn name(&self) -> &'static str {
        "QualityAllowedByProfileSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let quality = ctx.remote_episode.parsed_episode_info.quality;
        debug!("Checking if report meets quality requirements. {}", quality);

        let profile = ctx.quality_profile;
        let index = profile.get_index(quality.quality.id, false);
        let quality_or_group = profile.items.get(index.index).ok_or_else(|| {
            DecisionError::InvalidData(format!("Quality profile '{}' has no items", profile.name))
        })?;

        if !quality_or_group.allowed {
            debug!("Quality {} rejected by Series' quality profile", quality);
            return reject(
                DownloadRejectionReason::QualityNotWanted,
                format!("{} is not wanted in profile", quality.quality),
            );
        }

        accept()
    }
}

/// Upstream `CustomFormatAllowedbyProfileSpecification`: the profile's
/// minimum custom format score.
#[derive(Debug, Clone, Copy, Default)]
pub struct CustomFormatAllowedByProfileSpecification;

#[async_trait]
impl DownloadSpecification for CustomFormatAllowedByProfileSpecification {
    fn name(&self) -> &'static str {
        "CustomFormatAllowedbyProfileSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        let min_score = ctx.quality_profile.min_format_score;
        let score = subject.custom_format_score;

        if score < min_score {
            return reject(
                DownloadRejectionReason::CustomFormatMinimumScore,
                format!(
                    "Custom Formats {} have score {} below Series profile minimum {}",
                    concat_formats(&subject.custom_formats),
                    score,
                    min_score
                ),
            );
        }

        trace!(
            "Custom Format Score of {} [{}] above Series profile minimum {}",
            score,
            concat_formats(&subject.custom_formats),
            min_score
        );
        accept()
    }
}

/// Upstream `ReleaseRestrictionsSpecification`: release profiles' required
/// ("must contain") and ignored ("must not contain") terms.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReleaseRestrictionsSpecification;

fn matching_terms<'t>(
    matcher: &TermMatcherService,
    terms: &'t [String],
    title: &str,
) -> Result<Vec<&'t str>, DecisionError> {
    let mut found = Vec::new();
    for term in terms {
        if matcher.is_match(term, title)? {
            found.push(term.as_str());
        }
    }
    Ok(found)
}

#[async_trait]
impl DownloadSpecification for ReleaseRestrictionsSpecification {
    fn name(&self) -> &'static str {
        "ReleaseRestrictionsSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        debug!("Checking if release meets restrictions: {}", subject);

        let title = &subject.release.title;
        let profiles = ctx
            .settings
            .enabled_release_profiles(&ctx.series.tags, subject.release.indexer_id);
        let matcher = &ctx.ports.term_matcher;

        for profile in profiles.iter().filter(|r| !r.required.is_empty()) {
            if matching_terms(matcher, &profile.required, title)?.is_empty() {
                let terms = profile.required.join(", ");
                debug!(
                    "[{}] does not contain one of the required terms: {}",
                    title, terms
                );
                return reject(
                    DownloadRejectionReason::MustContainMissing,
                    format!("Does not contain one of the required terms: {terms}"),
                );
            }
        }

        for profile in profiles.iter().filter(|r| !r.ignored.is_empty()) {
            let found = matching_terms(matcher, &profile.ignored, title)?;
            if !found.is_empty() {
                let terms = found.join(", ");
                debug!("[{}] contains these ignored terms: {}", title, terms);
                return reject(
                    DownloadRejectionReason::MustNotContainPresent,
                    format!("Contains these ignored terms: {terms}"),
                );
            }
        }

        debug!("[{}] No restrictions apply, allowing", subject);
        accept()
    }
}

/// Upstream `AirDateSpecification`: release profiles may forbid grabbing
/// before an episode airs (plus a grace period in hours).
#[derive(Debug, Clone, Copy, Default)]
pub struct AirDateSpecification;

#[async_trait]
impl DownloadSpecification for AirDateSpecification {
    fn name(&self) -> &'static str {
        "AirDateSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;
        debug!(
            "Checking if release meets air date restrictions: {}",
            subject
        );

        let profiles = ctx
            .settings
            .enabled_release_profiles(&ctx.series.tags, subject.release.indexer_id);

        // OrderByDescending(AirDateRestriction).ThenByDescending(AirDateGracePeriod).First()
        let mut best: Option<&ReleaseProfile> = None;
        for profile in profiles {
            let key = (profile.air_date_restriction, profile.air_date_grace_period);
            if best.is_none_or(|b| key > (b.air_date_restriction, b.air_date_grace_period)) {
                best = Some(profile);
            }
        }

        let Some(best) = best else {
            debug!("No Release Profile, accepting");
            return accept();
        };

        if !best.air_date_restriction {
            debug!("Release Profile does not prevent grabbing before release date, accepting");
            return accept();
        }

        let release_date = subject.release.publish_date;
        let grace_period = best.air_date_grace_period;

        for episode in &subject.episodes {
            let Some(air_date) = episode.air_date_utc else {
                debug!("No air date available, rejecting");
                return reject(
                    DownloadRejectionReason::BeforeAirDate,
                    "No air date available",
                );
            };

            let adjusted_air_date = air_date + Duration::hours(i64::from(grace_period));

            if release_date < adjusted_air_date {
                return reject(
                    DownloadRejectionReason::BeforeAirDate,
                    format!(
                        "Release date {} is before adjusted air date of {} (Air Date: {}. Grace period {} hours)",
                        format_date_time(release_date),
                        format_date_time(adjusted_air_date),
                        format_date_time(air_date),
                        grace_period
                    ),
                );
            }
        }

        debug!("All episodes within air date limitations, allowing");
        accept()
    }
}

/// Upstream `FullSeasonSpecification`: season packs only once every
/// episode has aired (within 24 hours), unless a release profile allows it.
#[derive(Debug, Clone, Copy, Default)]
pub struct FullSeasonSpecification;

#[async_trait]
impl DownloadSpecification for FullSeasonSpecification {
    fn name(&self) -> &'static str {
        "FullSeasonSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let subject = ctx.remote_episode;

        if subject.parsed_episode_info.full_season {
            let profiles = ctx
                .settings
                .enabled_release_profiles(&ctx.series.tags, subject.release.indexer_id);

            // If multiple Release Profiles apply, the most restrictive one (i.e. the one that still
            // requires all episodes to have aired) wins.
            let allowed_without_all_aired = !profiles.is_empty()
                && profiles
                    .iter()
                    .all(|p| p.allow_season_pack_without_all_episodes_aired);

            if !allowed_without_all_aired {
                debug!(
                    "Checking if all episodes in full season release have aired. {}",
                    subject.release.title
                );

                let cutoff = ctx.settings.now + Duration::hours(24);
                if subject
                    .episodes
                    .iter()
                    .any(|e| e.air_date_utc.is_none_or(|aired| aired > cutoff))
                {
                    debug!(
                        "Full season release {} rejected. All episodes haven't aired yet.",
                        subject.release.title
                    );
                    return reject(
                        DownloadRejectionReason::FullSeasonNotAired,
                        "Full season release rejected. All episodes haven't aired yet.",
                    );
                }
            }
        }

        accept()
    }
}
