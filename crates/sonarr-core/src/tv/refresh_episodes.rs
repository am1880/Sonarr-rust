//! Upstream `Tv/RefreshEpisodeService.cs`: merges the metadata source's
//! episode list into the library's episodes. Pure: takes the current state
//! and returns what to insert, update and delete.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Duration, Utc};

use super::mapping::IncomingEpisode;
use crate::models::{Episode, Season, Series, SeriesStatus, SeriesType};

/// Placeholder title for episodes the metadata source has no title for.
pub const TBA_TITLE: &str = "TBA";

/// Upstream logs a warning when old episodes appear during a refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldEpisodesWarning {
    /// The series already had episodes: only warned, monitored status kept.
    Appeared { count: usize },
    /// First refresh without add options: aired episodes were unmonitored
    /// "to prevent unexpected downloads".
    Unmonitored { count: usize },
}

/// Result of [`refresh_episode_info`] (upstream's `newList`, `updateList`
/// and the left-over `existingEpisodes`, as published in
/// `EpisodeInfoRefreshedEvent`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EpisodeRefreshChanges {
    /// Episodes to insert (id 0).
    pub added: Vec<Episode>,
    /// Existing episodes with refreshed metadata.
    pub updated: Vec<Episode>,
    /// Existing episodes no longer present at the source; delete them.
    pub removed: Vec<Episode>,
    pub warning: Option<OldEpisodesWarning>,
}

/// Upstream `RefreshEpisodeInfo`.
pub fn refresh_episode_info(
    series: &Series,
    existing: Vec<Episode>,
    remote: Vec<IncomingEpisode>,
    now: DateTime<Utc>,
) -> EpisodeRefreshChanges {
    let mut existing = existing;
    let has_existing = !existing.is_empty();
    let is_anime = series.series_type == SeriesType::Anime;

    let mut seen = HashSet::new();
    let mut dupe_free: Vec<IncomingEpisode> = remote
        .into_iter()
        .filter(|e| seen.insert((e.episode.season_number, e.episode.episode_number)))
        .collect();

    if is_anime {
        dupe_free = map_absolute_episode_numbers(dupe_free);
    }

    let ordered = order_episodes(series, dupe_free);

    let mut episodes_per_season: BTreeMap<i32, usize> = BTreeMap::new();
    for e in &ordered {
        *episodes_per_season
            .entry(e.episode.season_number)
            .or_default() += 1;
    }

    let latest_season = series.seasons.iter().map(|s| s.season_number).max();
    let latest_season_has_finale = latest_season.is_some_and(|latest| {
        ordered
            .iter()
            .any(|e| e.episode.season_number == latest && e.episode.finale_type.is_some())
    });

    let mut updated = Vec::new();
    let mut added = Vec::new();

    for incoming in &ordered {
        let remote = &incoming.episode;
        let position = existing.iter().position(|e| {
            e.season_number == remote.season_number && e.episode_number == remote.episode_number
        });

        let (mut target, is_new) = match position {
            Some(index) => {
                let mut target = existing.remove(index);
                // Anime series with a newly added absolute episode number.
                if is_anime
                    && target.absolute_episode_number.is_none()
                    && remote.absolute_episode_number.is_some()
                {
                    target.absolute_episode_number_added = true;
                }
                (target, false)
            }
            None => {
                let target = Episode {
                    monitored: monitored_status(remote, &series.seasons),
                    ..Default::default()
                };
                (target, true)
            }
        };

        target.series_id = series.id;
        target.tvdb_id = remote.tvdb_id;
        target.episode_number = remote.episode_number;
        target.season_number = remote.season_number;
        target.absolute_episode_number = remote.absolute_episode_number;
        target.aired_after_season_number = remote.aired_after_season_number;
        target.aired_before_season_number = remote.aired_before_season_number;
        target.aired_before_episode_number = remote.aired_before_episode_number;
        target.title = if incoming.has_title {
            remote.title.clone()
        } else {
            TBA_TITLE.to_string()
        };
        target.overview.clone_from(&remote.overview);
        target.air_date.clone_from(&remote.air_date);
        target.air_date_utc = remote.air_date_utc;
        target.runtime = remote.runtime;
        target.finale_type.clone_from(&remote.finale_type);
        target.ratings = remote.ratings;
        target.images.clone_from(&remote.images);

        // TheTVDB lacks many series finales; infer one for recently ended
        // series so the UI can show it.
        if let Some(latest) = latest_season {
            if series.status == SeriesStatus::Ended
                && target.finale_type.is_none()
                && target.season_number > 0
                && target.season_number == latest
                && target.episode_number > 1
                && episodes_per_season
                    .get(&target.season_number)
                    .is_some_and(|count| i32::try_from(*count).ok() == Some(target.episode_number))
                && target
                    .air_date_utc
                    .is_some_and(|air| air > now - Duration::days(14))
                && !latest_season_has_finale
            {
                target.finale_type = Some("series".to_string());
            }
        }

        if is_new {
            added.push(target);
        } else {
            updated.push(target);
        }
    }

    let warning = unmonitor_readded_episodes(series, &mut added, has_existing, now);

    adjust_multi_episode_air_time(series, &mut added, &mut updated);
    adjust_direct_to_dvd_air_date(series, &mut added, &mut updated);

    EpisodeRefreshChanges {
        added,
        updated,
        removed: existing,
        warning,
    }
}

/// Upstream `GetMonitoredStatus` for a newly added episode.
pub fn monitored_status(episode: &Episode, seasons: &[Season]) -> bool {
    if episode.episode_number == 0 && episode.season_number != 1 {
        return false;
    }

    seasons
        .iter()
        .find(|s| s.season_number == episode.season_number)
        .is_none_or(|s| s.monitored)
}

fn unmonitor_readded_episodes(
    series: &Series,
    episodes: &mut [Episode],
    has_existing: bool,
    now: DateTime<Utc>,
) -> Option<OldEpisodesWarning> {
    if series.add_options.is_some() {
        return None;
    }

    let threshold = now - Duration::days(14);
    let old_count = episodes
        .iter()
        .filter(|e| e.air_date_utc.is_some_and(|a| a < threshold))
        .count();

    if old_count == 0 {
        return None;
    }

    if has_existing {
        tracing::warn!(
            "Show {} ({}) had {} old episodes appear, please check monitored status.",
            series.tvdb_id,
            series.title,
            old_count
        );
        return Some(OldEpisodesWarning::Appeared { count: old_count });
    }

    let threshold = now - Duration::days(1);
    for episode in episodes.iter_mut() {
        if episode.air_date_utc.is_some_and(|a| a < threshold) {
            episode.monitored = false;
        }
    }

    tracing::warn!(
        "Show {} ({}) had {} old episodes appear, unmonitored aired episodes to prevent unexpected downloads.",
        series.tvdb_id,
        series.title,
        old_count
    );
    Some(OldEpisodesWarning::Unmonitored { count: old_count })
}

/// Upstream `AdjustMultiEpisodeAirTime`: episodes of a season airing on the
/// same day are spaced by the series runtime (at most 3, except specials).
fn adjust_multi_episode_air_time(series: &Series, added: &mut [Episode], updated: &mut [Episode]) {
    let mut all: Vec<&mut Episode> = added.iter_mut().chain(updated.iter_mut()).collect();

    let mut groups: BTreeMap<(i32, Option<String>), Vec<usize>> = BTreeMap::new();
    for (index, episode) in all.iter().enumerate() {
        if episode.air_date_utc.is_some() {
            groups
                .entry((episode.season_number, episode.air_date.clone()))
                .or_default()
                .push(index);
        }
    }

    for ((season_number, _), mut indices) in groups {
        if indices.len() < 2 {
            continue;
        }

        if season_number != 0 && indices.len() > 3 {
            tracing::debug!(
                "Not adjusting multi-episode air times for series {} season {} since more than 3 episodes 'aired' on the same day",
                series.title,
                season_number
            );
            continue;
        }

        indices.sort_by_key(|i| (all[*i].season_number, all[*i].episode_number));

        for (count, index) in indices.into_iter().enumerate() {
            let offset = i64::from(series.runtime) * i64::try_from(count).unwrap_or(0);
            if let Some(air) = all[index].air_date_utc {
                all[index].air_date_utc = Some(air + Duration::minutes(offset));
            }
        }
    }
}

/// Upstream `AdjustDirectToDvdAirDate`: ended series without any air dates
/// use the series' first-aired date.
fn adjust_direct_to_dvd_air_date(series: &Series, added: &mut [Episode], updated: &mut [Episode]) {
    let Some(first_aired) = series.first_aired else {
        return;
    };

    if series.status != SeriesStatus::Ended
        || added
            .iter()
            .chain(updated.iter())
            .any(|e| e.air_date_utc.is_some())
    {
        return;
    }

    for episode in added.iter_mut().chain(updated.iter_mut()) {
        episode.air_date_utc = Some(first_aired);
        episode.air_date = Some(first_aired.format(Episode::AIR_DATE_FORMAT).to_string());
    }
}

/// Upstream `MapAbsoluteEpisodeNumbers`: distinct by absolute number
/// (preferring the highest season), plus every episode without one.
pub fn map_absolute_episode_numbers(episodes: Vec<IncomingEpisode>) -> Vec<IncomingEpisode> {
    let (mut with_abs, without_abs): (Vec<_>, Vec<_>) = episodes
        .into_iter()
        .partition(|e| e.episode.absolute_episode_number.is_some());

    // Stable sort, descending season.
    with_abs.sort_by_key(|e| std::cmp::Reverse(e.episode.season_number));

    let mut seen = HashSet::new();
    with_abs
        .into_iter()
        .filter(|e| seen.insert(e.episode.absolute_episode_number))
        .chain(without_abs)
        .collect()
}

fn order_episodes(series: &Series, episodes: Vec<IncomingEpisode>) -> Vec<IncomingEpisode> {
    if series.series_type == SeriesType::Anime {
        let (mut with_abs, mut without_abs): (Vec<_>, Vec<_>) = episodes
            .into_iter()
            .partition(|e| e.episode.absolute_episode_number.is_some());
        with_abs.sort_by_key(|e| e.episode.absolute_episode_number);
        without_abs.sort_by_key(|e| (e.episode.season_number, e.episode.episode_number));
        with_abs.extend(without_abs);
        return with_abs;
    }

    let mut episodes = episodes;
    episodes.sort_by_key(|e| (e.episode.season_number, e.episode.episode_number));
    episodes
}
