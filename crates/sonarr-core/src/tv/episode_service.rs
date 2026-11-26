//! Upstream `Tv/EpisodeService.cs`: the lookups that are more than a
//! repository query, the episode-file unlink bookkeeping, and monitored
//! toggles that publish events.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use sonarr_parser::title::{clean_series_title, normalize_episode_title};

use super::error::{TvError, TvResult};
use super::events::TvEvent;
use super::ports::{EpisodeStore, TvEventSink};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::Episode;

/// Upstream `FindEpisodeByTitle`, over the episodes of the season: the
/// episode whose normalised title occurs leftmost (then longest) in the
/// normalised release title.
pub fn find_episode_by_title<'a>(
    episodes: &'a [Episode],
    release_title: &str,
) -> Option<&'a Episode> {
    let normalized_release = normalize_episode_title(release_title);
    let clean_normalized_release = clean_series_title(&normalized_release);

    let mut matches: Vec<(usize, usize, usize)> = Vec::new(); // (position, length, index)

    for (index, episode) in episodes.iter().enumerate() {
        if episode.title.is_empty() {
            continue;
        }

        let normalized = normalize_episode_title(&episode.title);
        let length = normalized.chars().count();

        if let Some(position) = char_index_of(&normalized_release, &normalized) {
            matches.push((position, length, index));
        }

        let clean = clean_series_title(&normalized);
        if let Some(position) = char_index_of(&clean_normalized_release, &clean) {
            matches.push((position, length, index));
        }
    }

    matches.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    matches.first().map(|m| &episodes[m.2])
}

/// Case-insensitive `IndexOf` in characters.
fn char_index_of(haystack: &str, needle: &str) -> Option<usize> {
    let haystack = haystack.to_lowercase();
    let needle = needle.to_lowercase();
    haystack
        .find(&needle)
        .map(|byte| haystack[..byte].chars().count())
}

/// Upstream `FindOneByAirDate`, over the episodes airing on `date`. With
/// several, specials are excluded; `part` (1-based) picks among regular
/// episodes ordered by season and episode number.
pub fn find_one_by_air_date<'a>(
    episodes: &'a [Episode],
    date: &str,
    part: Option<i32>,
) -> TvResult<Option<&'a Episode>> {
    match episodes {
        [] => return Ok(None),
        [only] => return Ok(Some(only)),
        _ => {}
    }

    tracing::debug!("Multiple episodes with the same air date were found, will exclude specials");

    let mut regular: Vec<&Episode> = episodes.iter().filter(|e| e.season_number > 0).collect();

    match part {
        None if regular.len() == 1 => Ok(regular.first().copied()),
        Some(part) if part >= 1 && usize::try_from(part).is_ok_and(|p| p <= regular.len()) => {
            regular.sort_by_key(|e| (e.season_number, e.episode_number));
            let index = usize::try_from(part - 1).unwrap_or(0);
            Ok(regular.get(index).copied())
        }
        _ => Err(TvError::MultipleEpisodesForAirDate(date.to_string())),
    }
}

/// Upstream `DeleteMediaFileReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteMediaFileReason {
    MissingFromDisk,
    Manual,
    Upgrade,
    NoLinkedEpisodes,
    ManualOverride,
}

/// An episode to detach from its file (upstream `ClearFileId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClearFileId {
    pub episode_id: EpisodeId,
    /// Also unmonitor the episode.
    pub unmonitor: bool,
}

/// Upstream `EpisodeService`'s file-deleted / file-added / series-scanned
/// handlers: episodes whose file went missing from disk are unmonitored
/// after the next scan unless a new file was linked meanwhile.
#[derive(Debug, Default)]
pub struct MissingFileUnmonitorTracker {
    pending: Mutex<BTreeMap<SeriesId, BTreeSet<EpisodeId>>>,
}

impl MissingFileUnmonitorTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Upstream `Handle(EpisodeFileDeletedEvent)` for the file's episodes.
    pub fn on_file_deleted(
        &self,
        episodes: &[Episode],
        reason: DeleteMediaFileReason,
        auto_unmonitor_previously_downloaded: bool,
    ) -> Vec<ClearFileId> {
        let unmonitor_for_reason = !matches!(
            reason,
            DeleteMediaFileReason::Upgrade
                | DeleteMediaFileReason::ManualOverride
                | DeleteMediaFileReason::MissingFromDisk
        );

        let mut pending = match self.pending.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        episodes
            .iter()
            .map(|episode| {
                if reason == DeleteMediaFileReason::MissingFromDisk
                    && auto_unmonitor_previously_downloaded
                {
                    pending
                        .entry(episode.series_id)
                        .or_default()
                        .insert(episode.id);
                }

                ClearFileId {
                    episode_id: episode.id,
                    unmonitor: unmonitor_for_reason && auto_unmonitor_previously_downloaded,
                }
            })
            .collect()
    }

    /// Upstream `Handle(EpisodeFileAddedEvent)`: a re-linked episode is no
    /// longer pending.
    pub fn on_file_added(&self, episodes: &[Episode]) {
        let mut pending = match self.pending.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        for episode in episodes {
            if let Some(ids) = pending.get_mut(&episode.series_id) {
                ids.remove(&episode.id);
            }
        }
    }

    /// Upstream `HandleAsync(SeriesScannedEvent)`: the episodes to unmonitor
    /// now; the series' pending set is cleared.
    pub fn on_series_scanned(&self, series_id: SeriesId) -> Vec<EpisodeId> {
        let mut pending = match self.pending.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        pending
            .remove(&series_id)
            .map(|ids| ids.into_iter().collect())
            .unwrap_or_default()
    }
}

/// Upstream `SetEpisodeMonitored(id, monitored)`.
pub async fn set_episode_monitored(
    store: &dyn EpisodeStore,
    events: &dyn TvEventSink,
    episode_id: EpisodeId,
    monitored: bool,
) -> TvResult<()> {
    let episode = store.get(episode_id).await?;
    store.set_monitored(&[episode_id], monitored).await?;
    events.publish(TvEvent::SeriesEpisodesMonitoredChanged(vec![
        episode.series_id,
    ]));
    Ok(())
}

/// Upstream `SetMonitored(ids, monitored)`: publishes the distinct series
/// ids affected.
pub async fn set_monitored(
    store: &dyn EpisodeStore,
    events: &dyn TvEventSink,
    episode_ids: &[EpisodeId],
    monitored: bool,
) -> TvResult<()> {
    store.set_monitored(episode_ids, monitored).await?;

    let mut series_ids = Vec::new();
    for e in store.get_many(episode_ids).await? {
        if !series_ids.contains(&e.series_id) {
            series_ids.push(e.series_id);
        }
    }

    events.publish(TvEvent::SeriesEpisodesMonitoredChanged(series_ids));
    Ok(())
}
