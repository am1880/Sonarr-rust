//! Upstream `Tv/EpisodeMonitoredService.cs` and the monitor-type rules of
//! `EpisodeRepository.SetMonitored(seriesId, monitor, firstSeason,
//! lastSeason)`, as pure functions plus a thin async service.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};

use super::error::TvResult;
use super::ports::EpisodeStore;
use super::series_service::SeriesService;
use crate::ids::EpisodeId;
use crate::models::{AddSeriesOptions, Episode, MonitorType, Series, SeriesStatus};

/// Upstream `MonitoringOptions` (the base of `AddSeriesOptions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MonitoringOptions {
    pub ignore_episodes_with_files: bool,
    pub ignore_episodes_without_files: bool,
    pub monitor: MonitorType,
}

impl MonitoringOptions {
    /// Options with just a monitor type.
    pub fn new(monitor: MonitorType) -> Self {
        Self {
            monitor,
            ..Default::default()
        }
    }
}

impl From<AddSeriesOptions> for MonitoringOptions {
    fn from(options: AddSeriesOptions) -> Self {
        Self {
            ignore_episodes_with_files: options.ignore_episodes_with_files,
            ignore_episodes_without_files: options.ignore_episodes_without_files,
            monitor: options.monitor,
        }
    }
}

/// Upstream's `firstSeason` (lowest season > 0, 0 when none) and
/// `lastSeason` (highest season, 0 when none).
pub fn first_and_last_season(series: &Series) -> (i32, i32) {
    let first = series
        .seasons
        .iter()
        .map(|s| s.season_number)
        .filter(|n| *n > 0)
        .min()
        .unwrap_or(0);
    let last = series
        .seasons
        .iter()
        .map(|s| s.season_number)
        .max()
        .unwrap_or(0);
    (first, last)
}

/// Upstream `EpisodeRepository.SetMonitored(seriesId, monitor, firstSeason,
/// lastSeason)`: sets every episode's monitored flag for the monitor type
/// and returns the distinct season numbers that have monitored episodes
/// afterwards (ascending).
pub fn apply_monitor_type(
    episodes: &mut [Episode],
    monitor: MonitorType,
    first_season: i32,
    last_season: i32,
    now: DateTime<Utc>,
) -> Vec<i32> {
    match monitor {
        MonitorType::MonitorSpecials | MonitorType::UnmonitorSpecials => {
            let monitored = monitor == MonitorType::MonitorSpecials;
            for e in episodes.iter_mut().filter(|e| e.season_number == 0) {
                e.monitored = monitored;
            }
            return seasons_with_monitored_episodes(episodes);
        }
        MonitorType::None => {
            for e in episodes.iter_mut() {
                e.monitored = false;
            }
            return Vec::new();
        }
        _ => {}
    }

    let recent_cutoff = now - Duration::days(90);
    let predicate: Box<dyn Fn(&Episode) -> bool> = match monitor {
        MonitorType::All => Box::new(|e| e.season_number > 0),
        MonitorType::Future => {
            Box::new(move |e| e.season_number > 0 && e.air_date_utc.is_none_or(|a| a >= now))
        }
        MonitorType::Missing => Box::new(|e| e.season_number > 0 && !e.has_file()),
        MonitorType::Existing => Box::new(|e| e.season_number > 0 && e.has_file()),
        MonitorType::Pilot => Box::new(move |e| {
            e.season_number > 0 && e.season_number == first_season && e.episode_number == 1
        }),
        MonitorType::FirstSeason => {
            Box::new(move |e| e.season_number > 0 && e.season_number == first_season)
        }
        MonitorType::LastSeason | MonitorType::LatestSeason => {
            Box::new(move |e| e.season_number > 0 && e.season_number == last_season)
        }
        MonitorType::Recent => Box::new(move |e| {
            e.season_number > 0 && e.air_date_utc.is_none_or(|a| a >= recent_cutoff)
        }),
        // Unknown and Skip change nothing.
        _ => return seasons_with_monitored_episodes(episodes),
    };

    for e in episodes.iter_mut() {
        e.monitored = predicate(e);
    }

    seasons_with_monitored_episodes(episodes)
}

fn seasons_with_monitored_episodes(episodes: &[Episode]) -> Vec<i32> {
    episodes
        .iter()
        .filter(|e| e.monitored)
        .map(|e| e.season_number)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The season loop of upstream `SetEpisodeMonitoredStatus`: recalculates
/// each season's monitored flag from the monitor type and the seasons that
/// now have monitored episodes.
pub fn recalculate_season_monitoring(
    series: &mut Series,
    monitor: MonitorType,
    monitored_seasons: &[i32],
) {
    let (first_season, last_season) = first_and_last_season(series);
    let status = series.status;

    for season in &mut series.seasons {
        let number = season.season_number;

        season.monitored = if number > 0
            && number == last_season
            && (monitor == MonitorType::All
                || (monitor == MonitorType::Future
                    && matches!(status, SeriesStatus::Continuing | SeriesStatus::Upcoming)))
        {
            true
        } else if number == first_season && monitor == MonitorType::Pilot {
            // Don't monitor season 1 if only the pilot episode is monitored.
            false
        } else {
            monitored_seasons.contains(&number)
        };
    }
}

/// Upstream `LegacySetEpisodeMonitoredStatus` (the v2 API fallback used
/// when the monitor type is `Unknown`).
pub fn legacy_set_episode_monitored(
    series: &mut Series,
    episodes: &mut [Episode],
    options: &MonitoringOptions,
    now: DateTime<Utc>,
) {
    for e in episodes.iter_mut().filter(|e| e.has_file()) {
        e.monitored = !options.ignore_episodes_with_files;
    }

    for e in episodes
        .iter_mut()
        .filter(|e| !e.has_file() && e.air_date_utc.is_some_and(|a| a < now))
    {
        e.monitored = !options.ignore_episodes_without_files;
    }

    let last_season = series
        .seasons
        .iter()
        .map(|s| s.season_number)
        .max()
        .unwrap_or(0);

    for season in &mut series.seasons {
        let number = season.season_number;

        // An unmonitored season unmonitors all of its episodes.
        if !season.monitored {
            for e in episodes.iter_mut().filter(|e| e.season_number == number) {
                e.monitored = false;
            }
        }

        // A season before the latest whose episodes are all unmonitored is
        // unmonitored.
        if number < last_season
            && episodes
                .iter()
                .filter(|e| e.season_number == number)
                .all(|e| !e.monitored)
        {
            season.monitored = false;
        }
    }
}

/// What [`EpisodeMonitoredService::set_episode_monitored_status`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitoringOutcome {
    /// Options were `None`: the series was saved, episodes untouched.
    SeriesOnly,
    /// `Skip`: nothing changed.
    Skipped,
    /// Episodes and seasons were updated for a monitor type.
    Applied,
    /// The legacy (`Unknown`) rules were applied.
    Legacy,
}

/// Upstream `EpisodeMonitoredService`.
pub struct EpisodeMonitoredService {
    pub series_service: Arc<SeriesService>,
    pub episodes: Arc<dyn EpisodeStore>,
}

impl EpisodeMonitoredService {
    pub fn new(series_service: Arc<SeriesService>, episodes: Arc<dyn EpisodeStore>) -> Self {
        Self {
            series_service,
            episodes,
        }
    }

    /// Upstream `SetEpisodeMonitoredStatus`. Updates `series` in place
    /// (season monitored flags) and saves it.
    pub async fn set_episode_monitored_status(
        &self,
        series: &mut Series,
        options: Option<MonitoringOptions>,
        now: DateTime<Utc>,
    ) -> TvResult<MonitoringOutcome> {
        let Some(options) = options else {
            *series = self
                .series_service
                .update_series(series.clone(), false, true)
                .await?;
            return Ok(MonitoringOutcome::SeriesOnly);
        };

        if options.monitor == MonitorType::Unknown {
            let mut episodes = self.episodes.by_series(series.id).await?;
            legacy_set_episode_monitored(series, &mut episodes, &options, now);
            self.episodes.update_many(&episodes).await?;
            *series = self
                .series_service
                .update_series(series.clone(), false, true)
                .await?;
            return Ok(MonitoringOutcome::Legacy);
        }

        if options.monitor == MonitorType::Skip {
            return Ok(MonitoringOutcome::Skipped);
        }

        let (first_season, last_season) = first_and_last_season(series);
        tracing::debug!(
            "[{}] Setting episode monitored status to {:?}",
            series.title,
            options.monitor
        );

        let mut episodes = self.episodes.by_series(series.id).await?;
        let before: Vec<bool> = episodes.iter().map(|e| e.monitored).collect();
        let monitored_seasons = apply_monitor_type(
            &mut episodes,
            options.monitor,
            first_season,
            last_season,
            now,
        );

        let mut to_monitor: Vec<EpisodeId> = Vec::new();
        let mut to_unmonitor: Vec<EpisodeId> = Vec::new();
        for (e, was) in episodes.iter().zip(before) {
            if e.monitored != was {
                if e.monitored {
                    to_monitor.push(e.id);
                } else {
                    to_unmonitor.push(e.id);
                }
            }
        }
        if !to_monitor.is_empty() {
            self.episodes.set_monitored(&to_monitor, true).await?;
        }
        if !to_unmonitor.is_empty() {
            self.episodes.set_monitored(&to_unmonitor, false).await?;
        }

        recalculate_season_monitoring(series, options.monitor, &monitored_seasons);

        *series = self
            .series_service
            .update_series(series.clone(), false, true)
            .await?;
        Ok(MonitoringOutcome::Applied)
    }
}
