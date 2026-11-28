//! Scene mappings and TheXEM scene numbering, ported from upstream
//! `DataAugmentation/Scene/SceneMappingService.cs` (`UpdateMappings` and
//! its event handlers) and `DataAugmentation/Xem/XemService.cs`.
//!
//! The `SceneMappings` table feeds release / file parsing (alias titles
//! such as "Shingeki no Kyojin"), search terms and the series'
//! `alternateTitles`; TheXEM numbering fills the episodes'
//! `Scene*Number` columns and `Series.UseSceneNumbering`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sonarr_db::repositories::media::{
    EpisodeRepository, EpisodeRow, SceneMappingRepository, SceneMappingRow, SeriesRepository,
};
use sonarr_metadata::{
    SceneMapping as RemoteSceneMapping, SceneMappingProxy, SceneMappingSource, XemProxy,
    XemSceneTvdbMapping, XemSource, XemValues,
};

use crate::app::AppContext;
use crate::models::Series;
use crate::services::commands::{CommandError, HandlerRegistry};

/// Provider type names, as upstream stores them in `SceneMappings.Type`
/// (`sceneMappingProvider.GetType().Name`).
const SERVICES_PROVIDER: &str = "ServicesProvider";
const XEM_PROVIDER: &str = "XemService";

/// Process-wide state upstream keeps in its singleton services.
#[derive(Default)]
struct State {
    /// `_updatedAfterStartup` and the time of the last `RefreshCache`.
    last_mapping_update: Mutex<Option<Instant>>,
    /// The XEM series id cache and when it was last (attempted to be)
    /// refreshed.
    xem: Mutex<Option<(Instant, Arc<HashSet<i32>>)>>,
    /// Serialises `UpdateMappings` runs.
    updating: tokio::sync::Mutex<()>,
}

fn state(ctx: &AppContext) -> Arc<State> {
    ctx.extensions().get_or_init(State::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Registers `UpdateSceneMapping` and `CleanUpRecycleBin`.
pub fn register_handlers(registry: &mut HandlerRegistry) {
    registry.register_fn("UpdateSceneMapping", |ctx, _| async move {
        update_mappings(&ctx).await;
        Ok(())
    });
    registry.register_fn("CleanUpRecycleBin", |ctx, _| async move {
        clean_up_recycle_bin(&ctx).await
    });
}

/// `RecycleBinProvider.Execute(CleanUpRecycleBinCommand)`.
async fn clean_up_recycle_bin(ctx: &AppContext) -> Result<(), CommandError> {
    let settings = crate::services::episodes::lookups::recycle_bin_settings(ctx.main_db().pool())
        .await
        .map_err(|e| CommandError::Failed(e.to_string()))?;
    tokio::task::spawn_blocking(move || {
        let disk = Arc::new(crate::disk::LocalDiskProvider::new());
        let transfer = Arc::new(crate::disk::transfer::DiskTransferService::new(
            disk.clone(),
        ));
        crate::disk::recycle_bin::RecycleBinProvider::new(disk, transfer).cleanup(&settings)
    })
    .await
    .map_err(|e| CommandError::Failed(e.to_string()))?
    .map_err(|e| CommandError::Failed(e.to_string()))
}

/// Whether `UpdateMappings` ran in this process.
fn updated_after_startup(ctx: &AppContext) -> bool {
    lock(&state(ctx).last_mapping_update).is_some()
}

/// `Handle(SeriesAddedEvent)` / `Handle(SeriesImportedEvent)`.
pub async fn on_series_added(ctx: &AppContext) {
    if !updated_after_startup(ctx) {
        update_mappings(ctx).await;
    }
}

/// `Handle(SeriesRefreshStartingEvent)` of both services.
pub async fn on_series_refresh_starting(ctx: &AppContext, manual_trigger: bool) {
    if !manual_trigger {
        return;
    }
    let stale =
        lock(&state(ctx).last_mapping_update).is_none_or(|t| t.elapsed() > Duration::from_secs(60));
    if stale {
        update_mappings(ctx).await;
    }
    if xem_cache_expired(ctx, Duration::from_secs(60)) {
        update_xem_series_ids(ctx).await;
    }
}

/// `SceneMappingService.UpdateMappings`.
pub async fn update_mappings(ctx: &AppContext) {
    let state = state(ctx);
    let _guard = state.updating.lock().await;
    tracing::info!("Updating Scene mappings");
    *lock(&state.last_mapping_update) = Some(Instant::now());

    let services = SceneMappingProxy::with_client(ctx.http().clone(), ctx.cloud_urls().clone());
    let xem = XemProxy::with_client(ctx.http().clone(), ctx.cloud_urls().clone());
    let fetched = [
        (SERVICES_PROVIDER, services.fetch().await),
        (XEM_PROVIDER, xem.get_scene_tvdb_names().await),
    ];
    let repo = SceneMappingRepository::new(ctx.main_db().pool());
    for (provider, result) in fetched {
        let mappings = match result {
            Ok(m) => m,
            Err(e) => {
                tracing::error!("Failed to Update Scene Mappings: {e}");
                continue;
            }
        };
        if mappings.is_empty() {
            tracing::warn!("Received empty list of mapping. will not update");
            continue;
        }
        let rows = mapping_rows(provider, mappings);
        let result = async {
            repo.delete_by_type(provider).await?;
            repo.insert_many(&rows).await
        }
        .await;
        if let Err(e) = result {
            tracing::error!("Failed to Update Scene Mappings: {e}");
        }
    }
}

/// Drops mappings without a title or search term and fills `ParseTerm` and
/// `Type`, as `UpdateMappings` does before `InsertMany`.
fn mapping_rows(provider: &str, mappings: Vec<RemoteSceneMapping>) -> Vec<SceneMappingRow> {
    mappings
        .into_iter()
        .filter_map(|m| {
            let title = m.title.filter(|t| !t.trim().is_empty());
            let search_term = m.search_term.filter(|t| !t.trim().is_empty());
            let (Some(title), Some(search_term)) = (title, search_term) else {
                tracing::warn!("Invalid scene mapping found for: {}, skipping", m.tvdb_id);
                return None;
            };
            Some(SceneMappingRow {
                id: 0,
                tvdb_id: m.tvdb_id,
                season_number: m.season_number,
                search_term,
                parse_term: sonarr_parser::title::clean_series_title(&title),
                title: Some(title),
                mapping_type: Some(provider.to_string()),
                scene_season_number: m.scene_season_number,
                filter_regex: m.filter_regex,
                scene_origin: m.scene_origin,
                search_mode: m.search_mode.map(|s| s.0),
                comment: m.comment,
                mapping_id: m.mapping_id,
            })
        })
        .collect()
}

fn xem_cache_expired(ctx: &AppContext, max_age: Duration) -> bool {
    lock(&state(ctx).xem)
        .as_ref()
        .is_none_or(|(t, _)| t.elapsed() > max_age)
}

/// `XemService.UpdateXemSeriesIds`. On failure the old list is kept and
/// its age reset (`ExtendTTL`).
async fn update_xem_series_ids(ctx: &AppContext) {
    let xem = XemProxy::with_client(ctx.http().clone(), ctx.cloud_urls().clone());
    let result = xem.get_xem_series_ids().await;
    let state = state(ctx);
    let mut cache = lock(&state.xem);
    let old = cache
        .as_ref()
        .map(|(_, ids)| ids.clone())
        .unwrap_or_default();
    match result {
        Ok(ids) if !ids.is_empty() => {
            *cache = Some((Instant::now(), Arc::new(ids.into_iter().collect())));
        }
        Ok(_) => {
            tracing::warn!("Failed to update Xem series list.");
            *cache = Some((Instant::now(), old));
        }
        Err(e) => {
            tracing::warn!("Failed to update Xem series list. {e}");
            *cache = Some((Instant::now(), old));
        }
    }
}

/// `XemService.Handle(SeriesUpdatedEvent)`.
pub async fn on_series_updated(ctx: &AppContext, series: &Series) {
    if xem_cache_expired(ctx, Duration::from_secs(3 * 60 * 60)) {
        update_xem_series_ids(ctx).await;
    }
    let ids = lock(&state(ctx).xem)
        .as_ref()
        .map(|(_, ids)| ids.clone())
        .unwrap_or_default();
    if ids.is_empty() {
        tracing::debug!("Scene numbering is not available");
        return;
    }
    if !ids.contains(&series.tvdb_id) && !series.use_scene_numbering {
        tracing::debug!(
            "Scene numbering is not available for {} [{}]",
            series.title,
            series.tvdb_id
        );
        return;
    }
    if let Err(e) = perform_update(ctx, series).await {
        tracing::error!("Error updating scene numbering mappings for {series}: {e}");
    }
}

/// `XemService.PerformUpdate`.
async fn perform_update(
    ctx: &AppContext,
    series: &Series,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing::debug!("Updating scene numbering mapping for: {series}");
    let xem = XemProxy::with_client(ctx.http().clone(), ctx.cloud_urls().clone());
    let mappings = valid_mappings(&xem.get_scene_tvdb_mappings(series.tvdb_id).await?);
    if mappings.is_empty() && !series.use_scene_numbering {
        tracing::debug!("Mappings for: {series} are empty, skipping");
        return Ok(());
    }

    let pool = ctx.main_db().pool();
    let episode_repo = EpisodeRepository::new(pool);
    let mut episodes = episode_repo.get_episodes(series.id.get()).await?;
    apply_xem_mappings(&mut episodes, &mappings);
    episode_repo
        .set_fields_many(
            &episodes,
            &[
                "SceneAbsoluteEpisodeNumber",
                "SceneSeasonNumber",
                "SceneEpisodeNumber",
                "UnverifiedSceneNumbering",
            ],
        )
        .await?;

    let series_repo = SeriesRepository::new(pool);
    let mut row = series_repo.get(series.id.get()).await?;
    row.use_scene_numbering = !mappings.is_empty();
    series_repo.set_fields(&row, &["UseSceneNumbering"]).await?;
    tracing::debug!("XEM mapping updated for {series}");
    Ok(())
}

/// One XEM mapping: `(scene, tvdb)`.
type Mapping = (XemValues, XemValues);

fn valid_mappings(mappings: &[XemSceneTvdbMapping]) -> Vec<Mapping> {
    mappings
        .iter()
        .filter_map(|m| Some((m.scene?, m.tvdb?)))
        .collect()
}

/// The episode updates of `PerformUpdate` (everything but the I/O).
fn apply_xem_mappings(episodes: &mut [EpisodeRow], mappings: &[Mapping]) {
    for e in episodes.iter_mut() {
        e.scene_absolute_episode_number = None;
        e.scene_season_number = None;
        e.scene_episode_number = None;
        e.unverified_scene_numbering = false;
    }
    for (scene, tvdb) in mappings {
        let mut matching = episodes
            .iter_mut()
            .filter(|e| e.season_number == tvdb.season && e.episode_number == tvdb.episode);
        let (Some(episode), None) = (matching.next(), matching.next()) else {
            tracing::debug!("Information hasn't been added to TheTVDB yet, skipping");
            continue;
        };
        if scene.absolute == 0 && scene.season == 0 && scene.episode == 0 {
            tracing::debug!(
                "Mapping for S{:02}E{:02} is invalid, skipping",
                tvdb.season,
                tvdb.episode
            );
            continue;
        }
        episode.scene_absolute_episode_number = Some(scene.absolute);
        episode.scene_season_number = Some(scene.season);
        episode.scene_episode_number = Some(scene.episode);
    }
    if episodes
        .iter()
        .any(|e| e.scene_episode_number.is_some() && e.scene_season_number != Some(0))
    {
        extrapolate_mappings(episodes, mappings);
    }
}

/// `XemService.ExtrapolateMappings`.
fn extrapolate_mappings(episodes: &mut [EpisodeRow], mappings: &[Mapping]) {
    let mapped_seasons: HashSet<i32> = episodes
        .iter()
        .filter(|e| e.season_number != 0 && e.scene_episode_number.is_some())
        .map(|e| e.season_number)
        .collect();
    let mut scene_episode_mappings: HashMap<i32, HashSet<i32>> = HashMap::new();
    let mut first_tvdb_episode_by_season: HashMap<i32, i32> = HashMap::new();
    for (scene, tvdb) in mappings {
        scene_episode_mappings
            .entry(scene.season)
            .or_default()
            .insert(scene.episode);
        first_tvdb_episode_by_season
            .entry(tvdb.season)
            .and_modify(|v| *v = (*v).min(tvdb.episode))
            .or_insert(tvdb.episode);
    }
    let (Some(last_scene_season), Some(last_tvdb_season)) = (
        mappings.iter().map(|(s, _)| s.season).max(),
        mappings.iter().map(|(_, t)| t.season).max(),
    ) else {
        return;
    };

    // Mark all episodes not on the xem as unverified.
    for episode in episodes.iter_mut() {
        if episode.season_number == 0 || episode.scene_episode_number.is_some() {
            continue;
        }
        if mapped_seasons.contains(&episode.season_number) {
            // Mark if a mapping exists for an earlier episode in this season.
            if first_tvdb_episode_by_season
                .get(&episode.season_number)
                .is_some_and(|first| *first <= episode.episode_number)
            {
                episode.unverified_scene_numbering = true;
                continue;
            }
            // Mark if a mapping exists with a scene number to this episode.
            if scene_episode_mappings
                .get(&episode.season_number)
                .is_some_and(|eps| eps.contains(&episode.episode_number))
            {
                episode.unverified_scene_numbering = true;
                continue;
            }
        } else if last_scene_season != last_tvdb_season && episode.season_number > last_tvdb_season
        {
            episode.unverified_scene_numbering = true;
        }
    }

    for episode in episodes.iter_mut() {
        if episode.season_number == 0
            || episode.scene_episode_number.is_some()
            || episode.season_number < last_tvdb_season
            || !episode.unverified_scene_numbering
        {
            continue;
        }
        let season_mappings: Vec<&Mapping> = mappings
            .iter()
            .filter(|(_, t)| t.season == episode.season_number)
            .collect();
        if season_mappings
            .iter()
            .any(|(_, t)| t.episode >= episode.episode_number)
        {
            continue;
        }
        // `OrderBy(...).Last()`: the last of the maximal elements.
        let last_episode_mapping =
            season_mappings
                .iter()
                .copied()
                .reduce(|a, b| if b.1.episode >= a.1.episode { b } else { a });
        if let Some((last_scene, last_tvdb)) = last_episode_mapping {
            let last_scene_season_mapping = mappings
                .iter()
                .filter(|(s, _)| s.season == last_scene.season)
                .reduce(|a, b| if b.0.episode >= a.0.episode { b } else { a });
            if last_scene_season_mapping.is_some_and(|(_, t)| t.season == 0) {
                continue;
            }
            let offset = episode.episode_number - last_tvdb.episode;
            episode.scene_season_number = Some(last_scene.season);
            episode.scene_episode_number = Some(last_scene.episode + offset);
            episode.scene_absolute_episode_number = Some(last_scene.absolute + offset);
        } else if last_tvdb_season != last_scene_season {
            let offset = episode.season_number - last_tvdb_season;
            episode.scene_season_number = Some(last_scene_season + offset);
            episode.scene_episode_number = Some(episode.episode_number);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(season: i32, episode: i32) -> EpisodeRow {
        EpisodeRow {
            season_number: season,
            episode_number: episode,
            ..EpisodeRow::default()
        }
    }

    fn v(season: i32, episode: i32, absolute: i32) -> XemValues {
        XemValues {
            season,
            episode,
            absolute,
        }
    }

    fn scene(e: &EpisodeRow) -> (Option<i32>, Option<i32>, Option<i32>, bool) {
        (
            e.scene_season_number,
            e.scene_episode_number,
            e.scene_absolute_episode_number,
            e.unverified_scene_numbering,
        )
    }

    #[test]
    fn invalid_mappings_are_dropped_and_titles_cleaned() {
        let rows = mapping_rows(
            "ServicesProvider",
            vec![
                RemoteSceneMapping {
                    tvdb_id: 1,
                    title: Some("Shingeki no Kyojin".into()),
                    search_term: Some("Shingeki no Kyojin".into()),
                    season_number: Some(-1),
                    ..Default::default()
                },
                RemoteSceneMapping {
                    tvdb_id: 2,
                    title: Some(" ".into()),
                    search_term: Some("x".into()),
                    ..Default::default()
                },
                RemoteSceneMapping {
                    tvdb_id: 3,
                    title: Some("x".into()),
                    search_term: None,
                    ..Default::default()
                },
            ],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].parse_term, "shingekinokyojin");
        assert_eq!(rows[0].mapping_type.as_deref(), Some("ServicesProvider"));
        assert_eq!(rows[0].season_number, Some(-1));
    }

    #[test]
    fn mappings_reset_and_set_scene_numbers() {
        let mut episodes = vec![ep(1, 1), ep(1, 2), ep(2, 1)];
        episodes[2].scene_season_number = Some(9);
        episodes[2].unverified_scene_numbering = true;
        apply_xem_mappings(
            &mut episodes,
            &[(v(1, 1, 1), v(1, 1, 1)), (v(1, 3, 3), v(1, 2, 2))],
        );
        assert_eq!(scene(&episodes[0]), (Some(1), Some(1), Some(1), false));
        assert_eq!(scene(&episodes[1]), (Some(1), Some(3), Some(3), false));
        // Season 2 is past the last mapped TVDB season; the scene and TVDB
        // last seasons agree, so nothing is extrapolated.
        assert_eq!(scene(&episodes[2]), (None, None, None, false));
    }

    #[test]
    fn all_zero_scene_mapping_is_skipped() {
        let mut episodes = vec![ep(1, 1)];
        apply_xem_mappings(&mut episodes, &[(v(0, 0, 0), v(1, 1, 1))]);
        assert_eq!(scene(&episodes[0]), (None, None, None, false));
    }

    /// Episodes after the last mapping of the last mapped season continue
    /// the scene numbering and are marked unverified.
    #[test]
    fn later_episodes_are_extrapolated_and_unverified() {
        let mut episodes = vec![ep(2, 1), ep(2, 2), ep(2, 3), ep(2, 4)];
        apply_xem_mappings(
            &mut episodes,
            &[(v(3, 1, 13), v(2, 1, 13)), (v(3, 2, 14), v(2, 2, 14))],
        );
        assert_eq!(scene(&episodes[1]), (Some(3), Some(2), Some(14), false));
        assert_eq!(scene(&episodes[2]), (Some(3), Some(3), Some(15), true));
        assert_eq!(scene(&episodes[3]), (Some(3), Some(4), Some(16), true));
    }

    /// TVDB has more seasons than the scene: unmapped later seasons are
    /// shifted by the season offset.
    #[test]
    fn unmapped_later_seasons_follow_the_season_offset() {
        let mut episodes = vec![ep(1, 1), ep(2, 1), ep(3, 5)];
        apply_xem_mappings(&mut episodes, &[(v(2, 1, 1), v(1, 1, 1))]);
        assert_eq!(scene(&episodes[0]), (Some(2), Some(1), Some(1), false));
        assert_eq!(scene(&episodes[1]), (Some(3), Some(1), None, true));
        assert_eq!(scene(&episodes[2]), (Some(4), Some(5), None, true));
    }
}
