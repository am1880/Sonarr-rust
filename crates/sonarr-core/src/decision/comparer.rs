//! Ranking of approved releases: upstream `DownloadDecisionComparer.cs` and
//! `DownloadDecisionPriorizationService.cs`.

use std::cmp::Ordering;

use chrono::{DateTime, Utc};

use super::format::{megabytes, megabytes_f64, round_to};
use super::settings::best_delay_profile_for_tags;
use super::specifications::profile_quality_item;
use super::types::{DownloadDecision, ProperDownloadTypes};
use crate::models::{DelayProfile, DownloadProtocol, QualityProfile, RemoteEpisode, SeriesType};

/// What the comparer reads besides the decisions.
#[derive(Debug, Clone, Copy)]
pub struct PrioritizationContext<'a> {
    /// Config `DownloadPropersAndRepacks`.
    pub download_propers_and_repacks: ProperDownloadTypes,
    /// All delay profiles (for the preferred protocol).
    pub delay_profiles: &'a [DelayProfile],
    /// Quality profiles, looked up by `series.quality_profile_id`.
    pub quality_profiles: &'a [QualityProfile],
    /// Upstream `DateTime.UtcNow`, for release ages.
    pub now: DateTime<Utc>,
}

/// Upstream `DownloadDecisionComparer`: `Greater` means `x` is preferred.
#[derive(Debug, Clone, Copy)]
pub struct DownloadDecisionComparer<'a> {
    ctx: PrioritizationContext<'a>,
}

fn float_cmp(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
}

/// .NET `Math.Round(Math.Log10(value))` (banker's rounding) for a positive
/// count, `0` otherwise.
fn log_bucket(value: Option<i32>) -> f64 {
    match value {
        Some(v) if v > 0 => f64::from(v).log10().round_ties_even(),
        _ => 0.0,
    }
}

impl<'a> DownloadDecisionComparer<'a> {
    pub fn new(ctx: PrioritizationContext<'a>) -> Self {
        Self { ctx }
    }

    /// Upstream `Compare`: the first comparer that differs wins.
    pub fn compare(&self, x: &DownloadDecision, y: &DownloadDecision) -> Ordering {
        let (x, y) = (&x.remote_episode, &y.remote_episode);
        self.compare_quality(x, y)
            .then_with(|| self.compare_custom_format_score(x, y))
            .then_with(|| self.compare_protocol(x, y))
            .then_with(|| self.compare_episode_count(x, y))
            .then_with(|| self.compare_episode_number(x, y))
            .then_with(|| self.compare_indexer_priority(x, y))
            .then_with(|| self.compare_peers_if_torrent(x, y))
            .then_with(|| self.compare_age_if_usenet(x, y))
            .then_with(|| self.compare_size(x, y))
    }

    fn profile(&self, remote: &RemoteEpisode) -> Option<&'a QualityProfile> {
        let series = remote.series.as_ref()?;
        self.ctx
            .quality_profiles
            .iter()
            .find(|p| p.id == series.quality_profile_id)
    }

    fn quality_index(&self, remote: &RemoteEpisode) -> (usize, usize) {
        let index = self
            .profile(remote)
            .map(|p| p.get_index(remote.parsed_episode_info.quality.quality.id, false))
            .unwrap_or_default();
        (index.index, index.group_index)
    }

    fn compare_indexer_priority(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        // Lower priority values are preferred.
        y.release.indexer_priority.cmp(&x.release.indexer_priority)
    }

    fn compare_quality(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        let quality = self.quality_index(x).cmp(&self.quality_index(y));

        if self.ctx.download_propers_and_repacks == ProperDownloadTypes::DoNotPrefer {
            return quality;
        }

        quality.then_with(|| {
            x.parsed_episode_info
                .quality
                .revision
                .cmp(&y.parsed_episode_info.quality.revision)
        })
    }

    fn compare_custom_format_score(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        x.custom_format_score.cmp(&y.custom_format_score)
    }

    fn is_preferred_protocol(&self, remote: &RemoteEpisode) -> bool {
        let tags = remote
            .series
            .as_ref()
            .map(|s| s.tags.clone())
            .unwrap_or_default();
        let delay_profile = best_delay_profile_for_tags(self.ctx.delay_profiles, &tags);
        remote.release.download_protocol == delay_profile.preferred_protocol
    }

    fn compare_protocol(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        self.is_preferred_protocol(x)
            .cmp(&self.is_preferred_protocol(y))
    }

    fn compare_episode_count(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        let season_pack = x
            .parsed_episode_info
            .full_season
            .cmp(&y.parsed_episode_info.full_season);

        if season_pack != Ordering::Equal {
            return season_pack;
        }

        let is_anime = |r: &RemoteEpisode| {
            r.series
                .as_ref()
                .is_some_and(|s| s.series_type == SeriesType::Anime)
        };

        if is_anime(x) && is_anime(y) {
            return x.episodes.len().cmp(&y.episodes.len());
        }

        y.episodes.len().cmp(&x.episodes.len())
    }

    fn compare_episode_number(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        let min_episode = |r: &RemoteEpisode| {
            r.episodes
                .iter()
                .map(|e| e.episode_number)
                .min()
                .unwrap_or_default()
        };
        min_episode(y).cmp(&min_episode(x))
    }

    fn compare_peers_if_torrent(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        // Different protocols should get caught when checking the preferred protocol,
        // since we're dealing with the same series in our comparisons
        if x.release.download_protocol != DownloadProtocol::Torrent
            || y.release.download_protocol != DownloadProtocol::Torrent
        {
            return Ordering::Equal;
        }

        float_cmp(log_bucket(x.release.seeders), log_bucket(y.release.seeders))
            .then_with(|| float_cmp(log_bucket(x.release.peers), log_bucket(y.release.peers)))
    }

    fn age_score(&self, remote: &RemoteEpisode) -> f64 {
        let age_hours = remote.release.age_hours(self.ctx.now);
        let age = remote.release.age_days(self.ctx.now);

        if age_hours < 1.0 {
            return 1000.0;
        }

        if age_hours <= 24.0 {
            return 100.0;
        }

        if age <= 7 {
            return 10.0;
        }

        -(age as f64).log10().round_ties_even()
    }

    fn compare_age_if_usenet(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        if x.release.download_protocol != DownloadProtocol::Usenet
            || y.release.download_protocol != DownloadProtocol::Usenet
        {
            return Ordering::Equal;
        }

        float_cmp(self.age_score(x), self.age_score(y))
    }

    fn size_score(&self, remote: &RemoteEpisode) -> i64 {
        let level = megabytes(200);
        let preferred_size = self.profile(remote).and_then(|profile| {
            profile_quality_item(profile, remote.parsed_episode_info.quality.quality)
                .ok()
                .and_then(|item| item.preferred_size)
        });
        let runtime = runtime(remote);

        match preferred_size {
            // If no value for preferred it means unlimited so fallback to sort largest is best
            Some(preferred) if runtime > 0 => {
                let preferred_release_size = runtime.saturating_mul(megabytes_f64(preferred));

                // Calculate closest to the preferred size
                -round_to(
                    remote.release.size.saturating_sub(preferred_release_size),
                    level,
                )
                .abs()
            }
            _ => round_to(remote.release.size, level),
        }
    }

    fn compare_size(&self, x: &RemoteEpisode, y: &RemoteEpisode) -> Ordering {
        self.size_score(x).cmp(&self.size_score(y))
    }
}

/// Upstream `GetRuntime`: the episodes' runtimes, falling back to the
/// series runtime.
fn runtime(remote: &RemoteEpisode) -> i64 {
    let series_runtime = remote.series.as_ref().map_or(0, |s| s.runtime);

    if remote.episodes.is_empty() {
        return i64::from(series_runtime);
    }

    remote
        .episodes
        .iter()
        .map(|e| {
            i64::from(if e.runtime > 0 {
                e.runtime
            } else {
                series_runtime
            })
        })
        .sum()
}

/// Upstream `DownloadDecisionPriorizationService.PrioritizeDecisions`:
/// decisions grouped by series (in first-seen order), each group sorted
/// best first (stable), followed by the decisions without a series.
pub fn prioritize_decisions(
    decisions: Vec<DownloadDecision>,
    ctx: PrioritizationContext<'_>,
) -> Vec<DownloadDecision> {
    let comparer = DownloadDecisionComparer::new(ctx);
    let mut groups: Vec<(crate::ids::SeriesId, Vec<DownloadDecision>)> = Vec::new();
    let mut without_series = Vec::new();

    for decision in decisions {
        let Some(series_id) = decision.remote_episode.series.as_ref().map(|s| s.id) else {
            without_series.push(decision);
            continue;
        };

        match groups.iter_mut().find(|(id, _)| *id == series_id) {
            Some((_, group)) => group.push(decision),
            None => groups.push((series_id, vec![decision])),
        }
    }

    let mut result = Vec::new();
    for (_, mut group) in groups {
        group.sort_by(|a, b| comparer.compare(b, a));
        result.extend(group);
    }
    result.extend(without_series);
    result
}
