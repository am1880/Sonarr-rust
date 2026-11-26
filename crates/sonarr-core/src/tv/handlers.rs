//! Upstream `SeriesAddedHandler`, `SeriesScannedHandler`,
//! `SeriesEditedService` and `EpisodeRefreshedService`: decide which
//! follow-up work an event triggers.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};

use super::commands::{CommandTrigger, RefreshSeriesCommand, TvCommand};
use super::error::TvResult;
use super::events::TvEvent;
use super::monitoring::{EpisodeMonitoredService, MonitoringOptions};
use super::ports::{EpisodeStore, TvCommandQueue};
use super::refresh_series::edit_requires_refresh;
use super::series_service::SeriesService;
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{AddSeriesOptions, Episode, Series};

/// Upstream `SeriesAddedHandler` (`SeriesAddedEvent`, `SeriesImportedEvent`):
/// one new-series refresh per series.
pub fn refresh_commands_for_added(series_ids: &[SeriesId]) -> Vec<TvCommand> {
    series_ids
        .iter()
        .map(|id| TvCommand::RefreshSeries(RefreshSeriesCommand::new(vec![*id], true)))
        .collect()
}

/// Upstream `SeriesEditedService`: refresh after an edit that changes the
/// series type or episode ordering.
pub fn refresh_command_for_edit(series: &Series, old_series: &Series) -> Option<TvCommand> {
    edit_requires_refresh(series, old_series)
        .then(|| TvCommand::RefreshSeries(RefreshSeriesCommand::new(vec![series.id], false)))
}

/// What to do after a series scan (or skipped scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanFollowUp {
    /// No add options: search episodes recently added by a refresh
    /// (upstream `EpisodeRefreshedService.Search`).
    SearchRecentlyRefreshed,
    /// The series was just added: apply its monitoring options, queue the
    /// searches, clear the add options and publish `SeriesAddCompleted`.
    PostAdd {
        monitoring: MonitoringOptions,
        searches: Vec<TvCommand>,
    },
}

/// Searches requested by add options. Both options together search the
/// whole series once.
pub fn post_add_searches(series_id: SeriesId, options: &AddSeriesOptions) -> Vec<TvCommand> {
    match (
        options.search_for_missing_episodes,
        options.search_for_cutoff_unmet_episodes,
    ) {
        (true, true) => vec![TvCommand::SeriesSearch { series_id }],
        (missing, cutoff) => {
            let mut searches = Vec::new();
            if missing {
                searches.push(TvCommand::MissingEpisodeSearch { series_id });
            }
            if cutoff {
                searches.push(TvCommand::CutoffUnmetEpisodeSearch { series_id });
            }
            searches
        }
    }
}

/// Upstream `SeriesScannedHandler.HandleScanEvents`' decision.
pub fn scan_follow_up(series: &Series) -> ScanFollowUp {
    match &series.add_options {
        None => ScanFollowUp::SearchRecentlyRefreshed,
        Some(options) => ScanFollowUp::PostAdd {
            monitoring: MonitoringOptions::from(*options),
            searches: post_add_searches(series.id, options),
        },
    }
}

/// Upstream `EpisodeRefreshedService.Handle(EpisodeInfoRefreshedEvent)`:
/// monitored episodes added (or given an absolute number) by a refresh that
/// aired between 14 days ago and tomorrow, for a monitored series without
/// add options.
pub fn episodes_to_search_after_refresh(
    series: &Series,
    added: &[Episode],
    updated: &[Episode],
    now: DateTime<Utc>,
) -> Vec<EpisodeId> {
    if series.add_options.is_some() || !series.monitored {
        return Vec::new();
    }

    let start = now - Duration::days(14);
    let end = now + Duration::days(1);
    let recently_aired =
        |e: &&Episode| e.monitored && e.air_date_utc.is_some_and(|a| a >= start && a <= end);

    let mut ids: Vec<EpisodeId> = Vec::new();
    for e in added.iter().filter(recently_aired).chain(
        updated
            .iter()
            .filter(|e| e.absolute_episode_number_added)
            .filter(recently_aired),
    ) {
        if !ids.contains(&e.id) {
            ids.push(e.id);
        }
    }
    ids
}

/// Upstream `EpisodeRefreshedService`'s per-series cache of episodes to
/// search after the next scan.
#[derive(Debug, Default)]
pub struct RefreshedEpisodeSearchCache {
    pending: Mutex<BTreeMap<SeriesId, Vec<EpisodeId>>>,
}

impl RefreshedEpisodeSearchCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the episodes to search, from an `EpisodeInfoRefreshed` event.
    pub fn on_episode_info_refreshed(&self, event: &TvEvent, now: DateTime<Utc>) {
        if let TvEvent::EpisodeInfoRefreshed {
            series,
            added,
            updated,
            ..
        } = event
        {
            let ids = episodes_to_search_after_refresh(series, added, updated, now);
            if !ids.is_empty() {
                let mut pending = match self.pending.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                pending.insert(series.id, ids);
            }
        }
    }

    /// Takes (and clears) the series' pending episode ids.
    pub fn take(&self, series_id: SeriesId) -> Vec<EpisodeId> {
        let mut pending = match self.pending.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        pending.remove(&series_id).unwrap_or_default()
    }

    /// Upstream `EpisodeRefreshedService.Search`: an episode search for
    /// the pending episodes that still have no file.
    pub async fn search(
        &self,
        series_id: SeriesId,
        episodes: &dyn EpisodeStore,
    ) -> TvResult<Option<TvCommand>> {
        let ids = self.take(series_id);
        if ids.is_empty() {
            return Ok(None);
        }

        let missing: Vec<EpisodeId> = episodes
            .get_many(&ids)
            .await?
            .into_iter()
            .filter(|e| !e.has_file())
            .map(|e| e.id)
            .collect();

        Ok((!missing.is_empty()).then_some(TvCommand::EpisodeSearch {
            episode_ids: missing,
        }))
    }
}

/// Upstream `SeriesScannedHandler`: runs the follow-up for a scanned (or
/// scan-skipped) series.
pub struct SeriesScannedHandler {
    pub series_service: Arc<SeriesService>,
    pub monitored_service: Arc<EpisodeMonitoredService>,
    pub commands: Arc<dyn TvCommandQueue>,
    pub episodes: Arc<dyn EpisodeStore>,
    pub search_cache: Arc<RefreshedEpisodeSearchCache>,
}

impl SeriesScannedHandler {
    /// Handles `SeriesScannedEvent` / `SeriesScanSkippedEvent`.
    pub async fn handle(&self, mut series: Series, now: DateTime<Utc>) -> TvResult<ScanFollowUp> {
        let follow_up = scan_follow_up(&series);

        match &follow_up {
            ScanFollowUp::SearchRecentlyRefreshed => {
                if let Some(command) = self
                    .search_cache
                    .search(series.id, self.episodes.as_ref())
                    .await?
                {
                    self.commands
                        .push(command, CommandTrigger::Unspecified)
                        .await?;
                }
            }
            ScanFollowUp::PostAdd {
                monitoring,
                searches,
            } => {
                tracing::info!(
                    "[{}] was recently added, performing post-add actions",
                    series.title
                );
                self.monitored_service
                    .set_episode_monitored_status(&mut series, Some(*monitoring), now)
                    .await?;

                for search in searches {
                    self.commands
                        .push(search.clone(), CommandTrigger::Unspecified)
                        .await?;
                }

                self.series_service.remove_add_options(&mut series).await?;
                self.series_service
                    .events
                    .publish(TvEvent::SeriesAddCompleted(series));
            }
        }

        Ok(follow_up)
    }
}
