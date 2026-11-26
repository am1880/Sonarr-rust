//! Upstream `Tv/RefreshSeriesService.cs`: refreshes series metadata, merges
//! seasons, refreshes episodes, updates tags and triggers rescans.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use sonarr_metadata::SeriesMetadataSource;
use sonarr_parser::Language;

use super::commands::{CommandTrigger, RefreshSeriesCommand};
use super::error::{TvError, TvResult};
use super::events::{SeriesScanSkippedReason, TvEvent};
use super::mapping::{
    map_metadata_error, map_series_info, metadata_language_code, IncomingEpisode,
};
use super::ports::{EpisodeStore, SeriesScanner, SeriesTranslationStore};
use super::refresh_episodes::{refresh_episode_info, EpisodeRefreshChanges};
use super::series_service::{translation_changes, SeriesService};
use super::should_refresh::should_refresh_series;
use crate::disk::path_ext::get_actual_casing;
use crate::ids::SeriesId;
use crate::models::{NewItemMonitorType, Season, Series, SeriesStatus};

/// Upstream `RescanAfterRefreshType` (config `RescanAfterRefresh`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RescanAfterRefresh {
    #[default]
    Always,
    AfterManual,
    Never,
}

/// Upstream `RefreshSeriesInfo`'s field copy: what the metadata overwrites.
/// Everything else (id, path, monitoring, profile, tags, season types
/// selection, add options, added date, ...) is preserved.
pub fn apply_series_info(series: &mut Series, info: &Series, now: DateTime<Utc>) {
    if series.tvdb_id != info.tvdb_id {
        tracing::warn!(
            "Series '{}' (tvdbid {}) was replaced with '{}' (tvdbid {}), because the original was a duplicate.",
            series.title,
            series.tvdb_id,
            info.title,
            info.tvdb_id
        );
        series.tvdb_id = info.tvdb_id;
    }

    series.title.clone_from(&info.title);
    series.year = info.year;
    series.title_slug.clone_from(&info.title_slug);
    series.tv_rage_id = info.tv_rage_id;
    series.tv_maze_id = info.tv_maze_id;
    series.tmdb_id = info.tmdb_id;
    series.imdb_id.clone_from(&info.imdb_id);
    series.mal_ids.clone_from(&info.mal_ids);
    series.ani_list_ids.clone_from(&info.ani_list_ids);
    series.air_time.clone_from(&info.air_time);
    series.overview.clone_from(&info.overview);
    series.original_language = info.original_language;
    series.status = info.status;
    series.clean_title.clone_from(&info.clean_title);
    series.sort_title.clone_from(&info.sort_title);
    series.last_info_sync = Some(now);
    series.runtime = info.runtime;
    series.images.clone_from(&info.images);
    series.network.clone_from(&info.network);
    series.first_aired = info.first_aired;
    series.last_aired = info.last_aired;
    series.ratings = info.ratings;
    series.actors.clone_from(&info.actors);
    series.genres.clone_from(&info.genres);
    series.certification.clone_from(&info.certification);
    series.original_country.clone_from(&info.original_country);
    series.original_title.clone_from(&info.original_title);
    series
        .clean_original_title
        .clone_from(&info.clean_original_title);
    series.season_types.clone_from(&info.season_types);

    if !series.path.trim().is_empty() {
        series.path = get_actual_casing(&series.path);
    }

    series.seasons = update_seasons(series, &info.seasons);
}

/// Upstream `UpdateSeasons`: the metadata's seasons (distinct by number),
/// keeping the monitored flag of known seasons; new seasons follow
/// `MonitorNewItems`, new specials are unmonitored.
pub fn update_seasons(series: &Series, info_seasons: &[Season]) -> Vec<Season> {
    let mut seen = BTreeSet::new();
    info_seasons
        .iter()
        .filter(|s| seen.insert(s.season_number))
        .map(|season| {
            let mut season = season.clone();
            match series
                .seasons
                .iter()
                .find(|s| s.season_number == season.season_number)
            {
                Some(existing) => season.monitored = existing.monitored,
                None if season.season_number == 0 => {
                    tracing::debug!(
                        "Ignoring season 0 for series [{}] {} by default",
                        series.tvdb_id,
                        series.title
                    );
                    season.monitored = false;
                }
                None => {
                    season.monitored = series.monitor_new_items == NewItemMonitorType::All;
                }
            }
            season
        })
        .collect()
}

/// Upstream `RescanSeries`' decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RescanDecision {
    Scan,
    Skip(SeriesScanSkippedReason),
}

/// Whether to rescan a series after refreshing it.
pub fn rescan_decision(
    is_new: bool,
    rescan_after_refresh: RescanAfterRefresh,
    trigger: CommandTrigger,
) -> RescanDecision {
    if is_new {
        return RescanDecision::Scan;
    }

    match rescan_after_refresh {
        RescanAfterRefresh::Never => {
            RescanDecision::Skip(SeriesScanSkippedReason::NeverRescanAfterRefresh)
        }
        RescanAfterRefresh::AfterManual if trigger != CommandTrigger::Manual => {
            RescanDecision::Skip(SeriesScanSkippedReason::RescanAfterManualRefreshOnly)
        }
        _ => RescanDecision::Scan,
    }
}

/// Upstream `SeriesEditedService`: an edit that changes the series type
/// or the episode ordering needs a refresh (upstream also compares
/// `Language`, which the domain model does not carry yet).
pub fn edit_requires_refresh(series: &Series, old_series: &Series) -> bool {
    series.series_type != old_series.series_type || series.season_type != old_series.season_type
}

/// Outcome of one [`RefreshSeriesService::execute`] run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RefreshReport {
    /// Series whose metadata was refreshed.
    pub refreshed: Vec<SeriesId>,
    /// Series skipped by the should-refresh rules.
    pub skipped: Vec<SeriesId>,
    /// Series whose refresh failed (including not found).
    pub failed: Vec<SeriesId>,
    /// Upstream reports `CommandResult.Indeterminate` for a failure in a
    /// targeted refresh.
    pub indeterminate: bool,
}

/// Upstream `RefreshSeriesService` + `RefreshEpisodeService`.
pub struct RefreshSeriesService {
    pub metadata: Arc<dyn SeriesMetadataSource>,
    pub series_service: Arc<SeriesService>,
    pub episodes: Arc<dyn EpisodeStore>,
    pub translations: Arc<dyn SeriesTranslationStore>,
    pub scanner: Arc<dyn SeriesScanner>,
    pub rescan_after_refresh: RescanAfterRefresh,
    /// Metadata language (upstream `Series.Language`, which the domain
    /// model does not carry yet).
    pub language: Language,
}

impl RefreshSeriesService {
    /// Upstream `RefreshEpisodeService.RefreshEpisodeInfo`: diff, store and
    /// publish `EpisodeInfoRefreshed`. Returns the changes, with inserted
    /// episodes carrying their new ids.
    pub async fn refresh_episode_info(
        &self,
        series: &Series,
        remote: Vec<IncomingEpisode>,
        now: DateTime<Utc>,
    ) -> TvResult<EpisodeRefreshChanges> {
        tracing::info!("Starting episode info refresh for: {}", series);
        let existing = self.episodes.by_series(series.id).await?;
        let mut changes = refresh_episode_info(series, existing, remote, now);

        let removed: Vec<_> = changes.removed.iter().map(|e| e.id).collect();
        self.episodes.delete_many(&removed).await?;
        self.episodes.update_many(&changes.updated).await?;
        changes.added = self
            .episodes
            .insert_many(std::mem::take(&mut changes.added))
            .await?;

        self.series_service
            .events
            .publish(TvEvent::EpisodeInfoRefreshed {
                series: series.clone(),
                added: changes.added.clone(),
                updated: changes.updated.clone(),
                removed: changes.removed.clone(),
            });

        tracing::info!("Finished episode refresh for series: {}.", series);
        Ok(changes)
    }

    /// Upstream `RefreshSeriesInfo`.
    pub async fn refresh_series_info(
        &self,
        series_id: SeriesId,
        now: DateTime<Utc>,
    ) -> TvResult<Series> {
        let mut series = self.series_service.get_series(series_id).await?;
        tracing::info!("Updating {}", series.title);

        let season_type = series
            .season_type
            .clone()
            .unwrap_or_else(|| sonarr_metadata::SEASON_TYPE_OFFICIAL.to_string());

        let info = self
            .metadata
            .get_series_info(
                series.tvdb_id,
                metadata_language_code(self.language),
                &season_type,
            )
            .await
            .map_err(map_metadata_error);

        let info = match info {
            Ok(info) => map_series_info(&info),
            Err(TvError::MetadataSeriesNotFound(tvdb_id)) => {
                if series.status != SeriesStatus::Deleted {
                    series.status = SeriesStatus::Deleted;
                    let series = self
                        .series_service
                        .update_series(series, true, false)
                        .await?;
                    tracing::debug!("Series marked as deleted on tvdb for {}", series.title);
                    self.series_service
                        .events
                        .publish(TvEvent::SeriesUpdated(series));
                }
                return Err(TvError::MetadataSeriesNotFound(tvdb_id));
            }
            Err(e) => return Err(e),
        };

        apply_series_info(&mut series, &info.series, now);

        let series = self
            .series_service
            .update_series(series, true, false)
            .await?;

        let existing = self.translations.by_series(series.id).await?;
        let changes = translation_changes(series.id, existing, &info.series.translations);
        self.translations.apply(series.id, &changes).await?;

        self.refresh_episode_info(&series, info.episodes, now)
            .await?;

        tracing::debug!("Finished series refresh for {}", series.title);
        self.series_service
            .events
            .publish(TvEvent::SeriesUpdated(series.clone()));

        Ok(series)
    }

    async fn update_tags(&self, series: &mut Series) -> TvResult<()> {
        if self.series_service.update_auto_tagging_tags(series).await? {
            *series = self
                .series_service
                .update_series(series.clone(), true, true)
                .await?;
        }
        Ok(())
    }

    async fn rescan(&self, series: &Series, is_new: bool, trigger: CommandTrigger) {
        match rescan_decision(is_new, self.rescan_after_refresh, trigger) {
            RescanDecision::Skip(reason) => {
                tracing::trace!("Skipping rescan of {}. Reason: {:?}", series, reason);
                self.series_service
                    .events
                    .publish(TvEvent::SeriesScanSkipped {
                        series: series.clone(),
                        reason,
                    });
            }
            RescanDecision::Scan => {
                if let Err(e) = self.scanner.scan(series).await {
                    tracing::error!("Couldn't rescan series {}: {}", series, e);
                }
            }
        }
    }

    /// Upstream `Execute(RefreshSeriesCommand)`.
    pub async fn execute(
        &self,
        command: &RefreshSeriesCommand,
        trigger: CommandTrigger,
        now: DateTime<Utc>,
    ) -> TvResult<RefreshReport> {
        let events = &self.series_service.events;
        events.publish(TvEvent::SeriesRefreshStarting {
            manual_trigger: trigger == CommandTrigger::Manual,
        });

        let mut report = RefreshReport::default();

        if !command.series_ids.is_empty() {
            for &series_id in &command.series_ids {
                let mut series = self.series_service.get_series(series_id).await?;

                match self.refresh_series_info(series_id, now).await {
                    Ok(refreshed) => {
                        series = refreshed;
                        self.log_port_error(self.update_tags(&mut series).await);
                        self.rescan(&series, command.is_new_series, trigger).await;
                        report.refreshed.push(series_id);
                    }
                    Err(TvError::MetadataSeriesNotFound(_)) => {
                        tracing::error!(
                            "Series '{}' (tvdbid {}) was not found, it may have been removed from TheTVDB.",
                            series.title,
                            series.tvdb_id
                        );
                        report.failed.push(series_id);
                        report.indeterminate = true;
                    }
                    Err(e) => {
                        tracing::error!("Couldn't refresh info for {}: {}", series, e);
                        self.log_port_error(self.update_tags(&mut series).await);
                        self.rescan(&series, command.is_new_series, trigger).await;
                        report.failed.push(series_id);
                        report.indeterminate = true;
                    }
                }
            }
        } else {
            let mut all = self.series_service.series.all().await?;
            all.sort_by(|a, b| a.sort_title.cmp(&b.sort_title));

            for mut series in all {
                let refresh = trigger == CommandTrigger::Manual
                    || {
                        match self.episodes.by_series(series.id).await {
                            Ok(episodes) => should_refresh_series(&series, &episodes, now),
                            Err(e) => {
                                tracing::error!(
                                "Unable to determine if series should refresh, will try to refresh: {}",
                                e
                            );
                                true
                            }
                        }
                    };

                if refresh {
                    match self.refresh_series_info(series.id, now).await {
                        Ok(refreshed) => {
                            series = refreshed;
                            report.refreshed.push(series.id);
                        }
                        Err(TvError::MetadataSeriesNotFound(_)) => {
                            tracing::error!(
                                "Series '{}' (tvdbid {}) was not found, it may have been removed from TheTVDB.",
                                series.title,
                                series.tvdb_id
                            );
                            report.failed.push(series.id);
                            continue;
                        }
                        Err(e) => {
                            tracing::error!("Couldn't refresh info for {}: {}", series, e);
                            report.failed.push(series.id);
                        }
                    }
                } else {
                    tracing::info!("Skipping refresh of series: {}", series.title);
                    report.skipped.push(series.id);
                }

                self.log_port_error(self.update_tags(&mut series).await);
                self.rescan(&series, false, trigger).await;
            }
        }

        events.publish(TvEvent::SeriesRefreshComplete);
        Ok(report)
    }

    fn log_port_error(&self, result: TvResult<()>) {
        if let Err(e) = result {
            tracing::error!("Couldn't update tags: {}", e);
        }
    }
}
