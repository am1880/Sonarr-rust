//! Upstream `Specifications/Search/*`: `EpisodeRequestedSpecification`,
//! `SeasonMatchSpecification`, `SeriesSpecification`,
//! `SingleEpisodeSearchMatchSpecification`.

use std::collections::HashSet;

use async_trait::async_trait;
use tracing::debug;

use super::{accept, reject, SpecResult};
use crate::decision::search_criteria::SearchKind;
use crate::decision::specification::{DownloadSpecification, SpecContext};
use crate::decision::types::DownloadRejectionReason;
use crate::models::RemoteEpisode;

/// Upstream `EpisodeRequestedSpecification`: the release must contain an
/// episode that was searched for.
#[derive(Debug, Clone, Copy, Default)]
pub struct EpisodeRequestedSpecification;

#[async_trait]
impl DownloadSpecification for EpisodeRequestedSpecification {
    fn name(&self) -> &'static str {
        "EpisodeRequestedSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let Some(criteria) = &ctx.information.search_criteria else {
            return accept();
        };

        let remote = ctx.remote_episode;
        let criteria_episodes: HashSet<_> = criteria.episodes.iter().map(|e| e.id).collect();

        if remote
            .episodes
            .iter()
            .any(|e| criteria_episodes.contains(&e.id))
        {
            return accept();
        }

        debug!("Episode wasn't requested: {}", remote);

        let mut episodes: Vec<_> = remote.episodes.iter().collect();
        episodes.sort_by_key(|e| (e.season_number, e.episode_number));

        match (episodes.first(), episodes.last()) {
            (Some(first), Some(last)) if episodes.len() > 1 => reject(
                DownloadRejectionReason::WrongEpisode,
                format!(
                    "Episode wasn't requested: {}x{}-{}",
                    first.season_number, first.episode_number, last.episode_number
                ),
            ),
            (Some(first), _) => reject(
                DownloadRejectionReason::WrongEpisode,
                format!(
                    "Episode wasn't requested: {}x{}",
                    first.season_number, first.episode_number
                ),
            ),
            _ => reject(
                DownloadRejectionReason::WrongEpisode,
                "Episode wasn't requested",
            ),
        }
    }
}

/// Upstream's season match: parsed seasons when present, else the mapped
/// season number.
fn season_matches(remote: &RemoteEpisode, season_number: i32) -> bool {
    let season_numbers = &remote.parsed_episode_info.season_numbers;
    if season_numbers.is_empty() {
        remote.mapped_season_number == Some(season_number)
    } else {
        season_numbers.contains(&season_number)
    }
}

/// Upstream `SeasonMatchSpecification` (season searches).
#[derive(Debug, Clone, Copy, Default)]
pub struct SeasonMatchSpecification;

#[async_trait]
impl DownloadSpecification for SeasonMatchSpecification {
    fn name(&self) -> &'static str {
        "SeasonMatchSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let Some(criteria) = &ctx.information.search_criteria else {
            return accept();
        };

        let SearchKind::Season { season_number } = criteria.kind else {
            return accept();
        };

        if !season_matches(ctx.remote_episode, season_number) {
            debug!("Season number does not match searched season number, skipping.");
            return reject(DownloadRejectionReason::WrongSeason, "Wrong season");
        }

        accept()
    }
}

/// Upstream `Search/SeriesSpecification`: the release must be for the
/// searched series.
#[derive(Debug, Clone, Copy, Default)]
pub struct SeriesSpecification;

#[async_trait]
impl DownloadSpecification for SeriesSpecification {
    fn name(&self) -> &'static str {
        "SeriesSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let Some(criteria) = &ctx.information.search_criteria else {
            return accept();
        };

        debug!("Checking if series matches searched series");

        if ctx.series.id != criteria.series.id {
            debug!("Series {} does not match {}", ctx.series, criteria.series);
            return reject(DownloadRejectionReason::WrongSeries, "Wrong series");
        }

        accept()
    }
}

/// Upstream `SingleEpisodeSearchMatchSpecification`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SingleEpisodeSearchMatchSpecification;

#[async_trait]
impl DownloadSpecification for SingleEpisodeSearchMatchSpecification {
    fn name(&self) -> &'static str {
        "SingleEpisodeSearchMatchSpecification"
    }

    async fn is_satisfied_by(&self, ctx: &SpecContext<'_>) -> SpecResult {
        let Some(criteria) = &ctx.information.search_criteria else {
            return accept();
        };
        let remote = ctx.remote_episode;
        let parsed = &remote.parsed_episode_info;

        match criteria.kind {
            SearchKind::SingleEpisode {
                season_number,
                episode_number,
            } => {
                if !season_matches(remote, season_number) {
                    debug!("Season number does not match searched season number, skipping.");
                    return reject(DownloadRejectionReason::WrongSeason, "Wrong season");
                }

                if parsed.episode_numbers.is_empty() {
                    debug!("Full season result during single episode search, skipping.");
                    return reject(DownloadRejectionReason::FullSeason, "Full season pack");
                }

                if !parsed.episode_numbers.contains(&episode_number) {
                    debug!("Episode number does not match searched episode number, skipping.");
                    return reject(DownloadRejectionReason::WrongEpisode, "Wrong episode");
                }

                accept()
            }
            SearchKind::AnimeEpisode {
                is_season_search, ..
            } => {
                if parsed.full_season && !is_season_search {
                    debug!("Full season result during single episode search, skipping.");
                    return reject(DownloadRejectionReason::FullSeason, "Full season pack");
                }

                accept()
            }
            _ => accept(),
        }
    }
}
