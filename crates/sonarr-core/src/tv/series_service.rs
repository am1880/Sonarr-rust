//! Upstream `Tv/SeriesService.cs` (the logic beyond plain repository
//! calls) and `SeriesTranslationService.UpdateTranslations`.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::commands::{
    series_ids_with_pending_move, BulkMoveSeries, BulkMoveSeriesCommand, CommandTrigger,
    MoveSeriesCommand, TvCommand,
};
use super::error::TvResult;
use super::events::TvEvent;
use super::path_builder::SeriesPathBuilder;
use super::ports::{
    AutoTagger, EpisodeStore, SeriesStore, TagChanges, TvCommandQueue, TvEventSink,
};
use crate::ids::SeriesId;
use crate::models::{Series, SeriesTranslation};
use sonarr_parser::title::clean_series_title;

/// Upstream `UpdateAutoTaggingTags` tag arithmetic: removes then adds, and
/// reports whether anything changed.
pub fn apply_tag_changes(series: &mut Series, changes: &TagChanges) -> bool {
    let mut changed = false;
    for tag in &changes.tags_to_remove {
        changed |= series.tags.remove(tag);
    }
    for tag in &changes.tags_to_add {
        changed |= series.tags.insert(*tag);
    }
    changed
}

/// Seasons whose monitored flag differs from the stored series: upstream
/// `UpdateSeries` then sets every episode of that season to match.
pub fn season_monitoring_changes(stored: &Series, updated: &Series) -> Vec<(i32, bool)> {
    updated
        .seasons
        .iter()
        .filter_map(|season| {
            let stored_season = stored
                .seasons
                .iter()
                .find(|s| s.season_number == season.season_number)?;
            (stored_season.monitored != season.monitored)
                .then_some((season.season_number, season.monitored))
        })
        .collect()
}

/// Whether a path or root folder changed between two versions of a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PathChanges {
    pub path_changed: bool,
    pub root_folder_changed: bool,
}

/// Path / root folder change detection between the stored and edited
/// series (the API compares these to decide whether to move files).
pub fn path_changes(stored: &Series, updated: &Series) -> PathChanges {
    use crate::disk::path_ext::path_equals;

    let root = |s: &Series| s.root_folder_path.clone().unwrap_or_default();
    PathChanges {
        path_changed: !path_equals(&stored.path, &updated.path),
        root_folder_changed: !root(updated).trim().is_empty()
            && !path_equals(&root(stored), &root(updated)),
    }
}

/// Upstream `SeriesService.FindByTitleInexact`, given the candidates the
/// repository found (series whose clean title or clean original title is
/// contained in the release's clean title). Picks the leftmost, then
/// longest, match; `None` when two series tie.
pub fn find_by_title_inexact<'a>(candidates: &'a [Series], title: &str) -> Option<&'a Series> {
    let clean_title = clean_series_title(title);

    match candidates {
        [] => return None,
        [only] => return Some(only),
        _ => {}
    }

    let mut matches: Vec<(usize, usize, usize)> = Vec::new(); // (position, length, index)
    for (index, series) in candidates.iter().enumerate() {
        for t in [
            Some(series.clean_title.as_str()),
            series.clean_original_title.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|t| !t.trim().is_empty())
        {
            if let Some(position) = clean_title.find(t) {
                matches.push((position, t.len(), index));
            }
        }
    }

    // Stable: ties keep candidate order.
    matches.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let &(position, length, index) = matches.first()?;

    if matches
        .iter()
        .skip(1)
        .any(|m| m.0 == position && m.1 == length && m.2 != index)
    {
        tracing::debug!("Multiple series equally match title {title}, unable to select one");
        return None;
    }

    Some(&candidates[index])
}

/// Upstream `ClearStalePendingPaths`: series with a pending path that no
/// queued or started move backs.
pub fn stale_pending_paths(series: &[Series], pending_moves: &BTreeSet<SeriesId>) -> Vec<SeriesId> {
    series
        .iter()
        .filter(|s| {
            s.pending_path
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty())
        })
        .filter(|s| !pending_moves.contains(&s.id))
        .map(|s| s.id)
        .collect()
}

/// Inserts, updates and deletes for a series' translations.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TranslationChanges {
    pub to_add: Vec<SeriesTranslation>,
    pub to_update: Vec<SeriesTranslation>,
    pub to_delete: Vec<SeriesTranslation>,
}

/// Upstream `SeriesTranslationService.UpdateTranslations`, matching
/// translations by language.
pub fn translation_changes(
    series_id: SeriesId,
    existing: Vec<SeriesTranslation>,
    translations: &[SeriesTranslation],
) -> TranslationChanges {
    let mut existing = existing;
    let mut changes = TranslationChanges::default();

    for translation in translations {
        let mut translation = translation.clone();
        translation.series_id = series_id;

        match existing
            .iter()
            .position(|e| e.language == translation.language)
        {
            Some(index) => {
                existing.remove(index);
                changes.to_update.push(translation);
            }
            None => changes.to_add.push(translation),
        }
    }

    changes.to_delete = existing;
    changes
}

/// The path decision of upstream `UpdateSeries(series, sourcePath,
/// destinationPath, moveFiles)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathUpdatePlan {
    pub path: String,
    pub pending_path: Option<String>,
    /// Queue a `MoveSeriesCommand` after saving.
    pub queue_move: bool,
}

/// Pure decision for a single-series path update.
pub fn plan_path_update(
    series: &Series,
    source_path: &str,
    destination_path: &str,
    move_files: bool,
    move_pending: bool,
) -> PathUpdatePlan {
    if move_pending {
        tracing::warn!(
            "Series '{}' is already being moved from {} to {}, skipping path update.",
            series.title,
            source_path,
            series.pending_path.as_deref().unwrap_or_default()
        );
        PathUpdatePlan {
            path: source_path.to_string(),
            pending_path: series.pending_path.clone(),
            queue_move: false,
        }
    } else if move_files {
        PathUpdatePlan {
            path: source_path.to_string(),
            pending_path: Some(destination_path.to_string()),
            queue_move: true,
        }
    } else {
        PathUpdatePlan {
            path: destination_path.to_string(),
            pending_path: None,
            queue_move: false,
        }
    }
}

/// Upstream `SeriesService` (the parts beyond plain storage access).
pub struct SeriesService {
    pub series: Arc<dyn SeriesStore>,
    pub episodes: Arc<dyn EpisodeStore>,
    pub tagger: Arc<dyn AutoTagger>,
    pub commands: Arc<dyn TvCommandQueue>,
    pub events: Arc<dyn TvEventSink>,
    pub path_builder: SeriesPathBuilder,
}

impl SeriesService {
    pub async fn get_series(&self, id: SeriesId) -> TvResult<Series> {
        self.series.get(id).await
    }

    /// Upstream `AddSeries(series)`: inserts and publishes `SeriesAdded`.
    pub async fn add_series(&self, series: Series) -> TvResult<Series> {
        let series = self.series.insert(series).await?;
        let stored = self.series.get(series.id).await?;
        self.events.publish(TvEvent::SeriesAdded(stored));
        Ok(series)
    }

    /// Upstream `AddSeries(list)`: inserts and publishes `SeriesImported`.
    pub async fn add_many_series(&self, series: Vec<Series>) -> TvResult<Vec<Series>> {
        let series = self.series.insert_many(series).await?;
        self.events.publish(TvEvent::SeriesImported(
            series.iter().map(|s| s.id).collect(),
        ));
        Ok(series)
    }

    /// Upstream `UpdateAutoTaggingTags`.
    pub async fn update_auto_tagging_tags(&self, series: &mut Series) -> TvResult<bool> {
        let changes = self.tagger.tag_changes(series).await?;
        let changed = apply_tag_changes(series, &changes);
        if changed {
            tracing::debug!("Updated tags for '{}'", series.title);
        } else {
            tracing::debug!("Tags not updated for '{}'", series.title);
        }
        Ok(changed)
    }

    /// Upstream `UpdateSeries(series, updateEpisodesToMatchSeason,
    /// publishUpdatedEvent)`.
    pub async fn update_series(
        &self,
        mut series: Series,
        update_episodes_to_match_season: bool,
        publish_updated_event: bool,
    ) -> TvResult<Series> {
        let stored = self.series.get(series.id).await?;
        let mut episodes_changed = false;

        if update_episodes_to_match_season {
            for (season_number, monitored) in season_monitoring_changes(&stored, &series) {
                self.episodes
                    .set_monitored_by_season(series.id, season_number, monitored)
                    .await?;
                episodes_changed = true;
            }
        }

        // Never update AddOptions here; keep the stored value.
        series.add_options = stored.add_options;
        self.update_auto_tagging_tags(&mut series).await?;

        self.series.update(&series).await?;

        if publish_updated_event {
            self.events.publish(TvEvent::SeriesEdited {
                series: series.clone(),
                old_series: stored,
                episodes_changed,
            });
        }

        Ok(series)
    }

    async fn pending_move_ids(&self) -> TvResult<BTreeSet<SeriesId>> {
        let active = self.commands.active().await?;
        Ok(series_ids_with_pending_move(active.iter()))
    }

    /// Upstream `UpdateSeries(list, moveFiles)` (bulk edit).
    pub async fn update_many_series(
        &self,
        mut series: Vec<Series>,
        move_files: bool,
    ) -> TvResult<Vec<Series>> {
        let pending = self.pending_move_ids().await?;
        let mut move_queue = Vec::new();
        let mut destination_root_folder = None;

        for s in &mut series {
            let root = s.root_folder_path.clone().unwrap_or_default();
            if !root.trim().is_empty() {
                if pending.contains(&s.id) {
                    tracing::warn!(
                        "Series '{}' is already being moved from {} to {}, skipping path update.",
                        s.title,
                        s.path,
                        s.pending_path.as_deref().unwrap_or_default()
                    );
                } else {
                    let updated_path = self.path_builder.build_path(s, !move_files).await?;

                    if move_files {
                        s.pending_path = Some(updated_path);
                        move_queue.push(BulkMoveSeries {
                            series_id: s.id,
                            source_path: s.path.clone(),
                        });
                        destination_root_folder = Some(root);
                    } else {
                        s.path = updated_path;
                        s.pending_path = None;
                    }
                }
            }

            self.update_auto_tagging_tags(s).await?;
        }

        self.series.update_many(&series).await?;
        self.events
            .publish(TvEvent::SeriesBulkEdited(series.clone()));

        if !move_queue.is_empty() {
            self.commands
                .push(
                    TvCommand::BulkMoveSeries(BulkMoveSeriesCommand {
                        series: move_queue,
                        destination_root_folder: destination_root_folder.unwrap_or_default(),
                    }),
                    CommandTrigger::Unspecified,
                )
                .await?;
        }

        Ok(series)
    }

    /// Upstream `UpdateSeries(series, sourcePath, destinationPath,
    /// moveFiles)`.
    pub async fn update_series_path(
        &self,
        mut series: Series,
        source_path: &str,
        destination_path: &str,
        move_files: bool,
    ) -> TvResult<Series> {
        let pending = self.pending_move_ids().await?;
        let plan = plan_path_update(
            &series,
            source_path,
            destination_path,
            move_files,
            pending.contains(&series.id),
        );

        series.path = plan.path;
        series.pending_path = plan.pending_path;
        let id = series.id;

        let updated = self.update_series(series, true, true).await?;

        if plan.queue_move {
            self.commands
                .push(
                    TvCommand::MoveSeries(MoveSeriesCommand {
                        series_id: id,
                        source_path: source_path.to_string(),
                        destination_path: destination_path.to_string(),
                    }),
                    CommandTrigger::Manual,
                )
                .await?;
        }

        Ok(updated)
    }

    /// Upstream `ClearStalePendingPaths` (run on application start).
    /// Returns the series whose pending path was cleared.
    pub async fn clear_stale_pending_paths(&self) -> TvResult<Vec<SeriesId>> {
        let all = self.series.all().await?;
        if !all.iter().any(|s| s.pending_path.is_some()) {
            return Ok(Vec::new());
        }

        let pending = self.pending_move_ids().await?;
        let stale = stale_pending_paths(&all, &pending);
        if stale.is_empty() {
            return Ok(stale);
        }

        for s in all.iter().filter(|s| stale.contains(&s.id)) {
            tracing::warn!(
                "Series '{}' has a stale PendingPath ({}) left over from an interrupted move, clearing it.",
                s.title,
                s.pending_path.as_deref().unwrap_or_default()
            );
        }

        let fields: Vec<(SeriesId, Option<String>)> = stale.iter().map(|id| (*id, None)).collect();
        self.series.set_pending_paths(&fields).await?;
        Ok(stale)
    }

    /// Upstream `RemoveAddOptions`.
    pub async fn remove_add_options(&self, series: &mut Series) -> TvResult<()> {
        series.add_options = None;
        self.series.set_add_options(series.id, None).await
    }
}
