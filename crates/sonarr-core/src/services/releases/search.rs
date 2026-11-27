//! Upstream `IndexerSearch/ReleaseSearchService.cs` (`NzbSearchService`):
//! builds episode, season, daily, anime and special search criteria from
//! the series, its episodes and the scene mappings, dispatches them to the
//! search-enabled indexers concurrently and decides on the results.

use std::collections::HashSet;

use chrono::{Datelike, Utc};
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow};
use tracing::{debug, error};

use super::convert::{air_date, criteria_to_indexer};
use super::decisions::Decider;
use super::error::{ReleaseError, ReleaseResult};
use super::fetch::run_on_indexers;
use super::progress::Progress;
use crate::app::AppContext;
use crate::decision::{DownloadDecision, SearchCriteria, SearchKind};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{Episode, SceneMapping, SearchMode, Series, SeriesType};
use crate::parsing::scene_mapping::{find_by_tvdb_id, get_scene_names};
use crate::services::activity::lookup::load_scene_mappings;
use crate::services::episodes::EpisodeService;
use crate::services::providers::indexers::IndexerUse;
use crate::services::providers::IndexerService;

/// Upstream `SceneEpisodeMapping` (equal by season, episode and search
/// mode).
#[derive(Debug, Clone)]
struct SceneEpisodeMapping {
    episode: Episode,
    search_mode: SearchMode,
    scene_titles: Vec<String>,
    season_number: i32,
    episode_number: i32,
}

/// Upstream `SceneSeasonMapping` (equal by season and search mode).
#[derive(Debug, Clone)]
struct SceneSeasonMapping {
    episodes: Vec<Episode>,
    episode_mapping: SceneEpisodeMapping,
    search_mode: SearchMode,
    scene_titles: Vec<String>,
    season_number: i32,
}

fn dedup_ignore_case(titles: &mut Vec<String>) {
    let mut seen = HashSet::new();
    titles.retain(|t| seen.insert(t.to_lowercase()));
}

fn non_negative(v: Option<i32>) -> Option<i32> {
    v.filter(|v| *v >= 0)
}

/// Upstream `GetSceneEpisodeMappings(series, episode, sceneMappings)`.
fn scene_episode_mappings(
    series: &Series,
    episode: &Episode,
    scene_mappings: &[&SceneMapping],
) -> Vec<SceneEpisodeMapping> {
    let mut out = Vec::new();
    let mut include_global = true;

    for mapping in scene_mappings {
        let origin = mapping.scene_origin.as_deref();
        let ignore_scene_numbering = origin == Some("tvdb") || origin == Some("unknown:tvdb");
        let mapping_scene_season = non_negative(mapping.scene_season_number);
        let mapping_season = non_negative(mapping.season_number);

        let mapped_season_number = if ignore_scene_numbering {
            episode.season_number
        } else {
            episode.scene_season_number.unwrap_or(episode.season_number)
        };
        let release_season_number = mapping_scene_season.unwrap_or(mapped_season_number);

        if mapping_scene_season.is_some() {
            let mapped_alt = mapping_season
                .or(mapping_scene_season)
                .unwrap_or(mapped_season_number);
            if mapped_alt != mapped_season_number {
                continue;
            }
        } else if mapping_season.is_some_and(|s| s != episode.season_number) {
            continue;
        }

        let search_term = mapping.search_term.clone().unwrap_or_default();
        if search_term == series.title
            && mapping
                .filter_regex
                .as_deref()
                .is_none_or(|r| r.trim().is_empty())
        {
            include_global = false;
        }

        let search_mode = mapping.search_mode.unwrap_or_else(|| {
            if mapping_scene_season.is_some()
                && series.clean_title != sonarr_parser::title::clean_series_title(&search_term)
            {
                SearchMode::SearchTitle
            } else {
                SearchMode::Default
            }
        });

        let episode_number = if ignore_scene_numbering {
            episode.episode_number
        } else {
            episode
                .scene_episode_number
                .unwrap_or(episode.episode_number)
        };

        out.push(SceneEpisodeMapping {
            episode: episode.clone(),
            search_mode,
            scene_titles: vec![search_term],
            season_number: release_season_number,
            episode_number,
        });
    }

    if include_global {
        out.push(SceneEpisodeMapping {
            episode: episode.clone(),
            search_mode: SearchMode::Default,
            scene_titles: vec![series.title.clone()],
            season_number: episode.scene_season_number.unwrap_or(episode.season_number),
            episode_number: episode
                .scene_episode_number
                .unwrap_or(episode.episode_number),
        });
    }

    out
}

/// The search services (`ISearchForReleases`), with the decision engine and
/// scene mappings loaded once.
#[derive(Debug, Clone)]
pub struct ReleaseSearchService {
    ctx: AppContext,
    decider: Decider,
    scene_mappings: Vec<SceneMapping>,
    progress: Progress,
}

impl ReleaseSearchService {
    /// Loads the decision engine and the scene mappings.
    pub async fn load(ctx: &AppContext, progress: Progress) -> ReleaseResult<Self> {
        Ok(Self {
            ctx: ctx.clone(),
            decider: Decider::load(ctx).await?,
            scene_mappings: load_scene_mappings(ctx).await?,
            progress,
        })
    }

    pub fn decider(&self) -> &Decider {
        &self.decider
    }

    fn episodes(&self) -> EpisodeService {
        EpisodeService::new(&self.ctx)
    }

    /// `EpisodeSearch(episodeId, ...)`.
    pub async fn episode_search_by_id(
        &self,
        episode_id: EpisodeId,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let episode = self.episodes().get(episode_id).await?;
        self.episode_search(&episode, user_invoked, interactive)
            .await
    }

    /// `EpisodeSearch(episode, ...)`.
    pub async fn episode_search(
        &self,
        episode: &Episode,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let series = self.episodes().series(episode.series_id).await?;

        if series.series_type == SeriesType::Daily {
            if episode
                .air_date
                .as_deref()
                .is_none_or(|d| d.trim().is_empty())
            {
                error!("Daily episode is missing an air date. Try refreshing the series info.");
                return Err(ReleaseError::SearchFailed("Air date is missing".into()));
            }
            return self
                .search_daily(&series, episode, false, user_invoked, interactive)
                .await;
        }

        if series.series_type == SeriesType::Anime {
            if episode.season_number == 0
                && episode.scene_absolute_episode_number.is_none()
                && episode.absolute_episode_number.is_none()
            {
                // Search for special episodes in season 0 that don't have absolute episode numbers
                return self
                    .search_special(
                        &series,
                        std::slice::from_ref(episode),
                        false,
                        user_invoked,
                        interactive,
                    )
                    .await;
            }
            return self
                .search_anime(&series, episode, false, user_invoked, interactive, false)
                .await;
        }

        if episode.season_number == 0 {
            // Search for special episodes in season 0
            return self
                .search_special(
                    &series,
                    std::slice::from_ref(episode),
                    false,
                    user_invoked,
                    interactive,
                )
                .await;
        }

        self.search_single(&series, episode, false, user_invoked, interactive)
            .await
    }

    /// `SeasonSearch(seriesId, seasonNumber, missingOnly, monitoredOnly, ...)`.
    pub async fn season_search(
        &self,
        series_id: SeriesId,
        season_number: i32,
        missing_only: bool,
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let mut episodes = self.episodes().by_season(series_id, season_number).await?;
        if missing_only {
            episodes.retain(|e| !e.has_file());
        }
        self.season_search_episodes(
            series_id,
            season_number,
            episodes,
            monitored_only,
            user_invoked,
            interactive,
        )
        .await
    }

    /// `SeasonSearch(seriesId, seasonNumber, episodes, monitoredOnly, ...)`.
    pub async fn season_search_episodes(
        &self,
        series_id: SeriesId,
        _season_number: i32,
        episodes: Vec<Episode>,
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let series = self.episodes().series(series_id).await?;

        if series.series_type == SeriesType::Anime {
            return self
                .search_anime_season(
                    &series,
                    &episodes,
                    monitored_only,
                    user_invoked,
                    interactive,
                )
                .await;
        }

        if series.series_type == SeriesType::Daily {
            return self
                .search_daily_season(
                    &series,
                    &episodes,
                    monitored_only,
                    user_invoked,
                    interactive,
                )
                .await;
        }

        let mappings = self.scene_season_mappings(&series, &episodes);
        let mut decisions = Vec::new();

        for mapping in mappings {
            if mapping.season_number == 0 {
                // search for special episodes in season 0
                decisions.extend(
                    self.search_special(
                        &series,
                        &mapping.episodes,
                        monitored_only,
                        user_invoked,
                        interactive,
                    )
                    .await?,
                );
                continue;
            }

            let kind = if mapping.episodes.len() == 1 {
                SearchKind::SingleEpisode {
                    season_number: mapping.season_number,
                    episode_number: mapping.episode_mapping.episode_number,
                }
            } else {
                SearchKind::Season {
                    season_number: mapping.season_number,
                }
            };
            let criteria = SearchCriteria {
                series: series.clone(),
                scene_titles: mapping.scene_titles.clone(),
                episodes: mapping.episodes.clone(),
                search_mode: mapping.search_mode,
                monitored_episodes_only: monitored_only,
                user_invoked_search: user_invoked,
                interactive_search: interactive,
                kind,
            };
            decisions.extend(self.dispatch(criteria).await?);
        }

        Ok(dedupe_decisions(decisions))
    }

    fn series_scene_mappings(&self, series: &Series) -> Vec<&SceneMapping> {
        find_by_tvdb_id(&self.scene_mappings, series.tvdb_id)
    }

    /// Upstream `GetSceneSeasonMappings`.
    fn scene_season_mappings(
        &self,
        series: &Series,
        episodes: &[Episode],
    ) -> Vec<SceneSeasonMapping> {
        let scene_mappings = self.series_scene_mappings(series);
        let mut out: Vec<SceneSeasonMapping> = Vec::new();

        // Group the episodes by SceneSeasonNumber/SeasonNumber.
        let mut groups: Vec<(i64, Vec<Episode>)> = Vec::new();
        for e in episodes {
            let key = i64::from(e.scene_season_number.unwrap_or(e.season_number)) * 100_000
                + i64::from(e.season_number);
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, g)) => g.push(e.clone()),
                None => groups.push((key, vec![e.clone()])),
            }
        }

        for (_, group) in groups {
            let Some(first) = group.first() else {
                continue;
            };
            for episode_mapping in scene_episode_mappings(series, first, &scene_mappings) {
                let season_mapping = SceneSeasonMapping {
                    episodes: group.clone(),
                    search_mode: episode_mapping.search_mode,
                    scene_titles: episode_mapping.scene_titles.clone(),
                    season_number: episode_mapping.season_number,
                    episode_mapping,
                };
                match out.iter_mut().find(|m| {
                    m.season_number == season_mapping.season_number
                        && m.search_mode == season_mapping.search_mode
                }) {
                    Some(existing) => {
                        existing.episodes.extend(season_mapping.episodes);
                        existing.scene_titles.extend(season_mapping.scene_titles);
                    }
                    None => out.push(season_mapping),
                }
            }
        }

        for m in &mut out {
            let mut seen = HashSet::new();
            m.episodes.retain(|e| seen.insert(e.id));
            dedup_ignore_case(&mut m.scene_titles);
        }
        out
    }

    /// Upstream `GetSceneEpisodeMappings(series, episode)`.
    fn episode_mappings(&self, series: &Series, episode: &Episode) -> Vec<SceneEpisodeMapping> {
        let scene_mappings = self.series_scene_mappings(series);
        let mut out: Vec<SceneEpisodeMapping> = Vec::new();
        for mapping in scene_episode_mappings(series, episode, &scene_mappings) {
            match out.iter_mut().find(|m| {
                m.season_number == mapping.season_number
                    && m.episode_number == mapping.episode_number
                    && m.search_mode == mapping.search_mode
            }) {
                Some(existing) => existing.scene_titles.extend(mapping.scene_titles),
                None => out.push(mapping),
            }
        }
        for m in &mut out {
            dedup_ignore_case(&mut m.scene_titles);
        }
        out
    }

    /// Upstream `Get<TSpec>(series, episodes, ...)`: scene titles from the
    /// mappings of the episodes' seasons, plus the series title.
    fn criteria_for_episodes(
        &self,
        series: &Series,
        episodes: &[Episode],
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
        kind: SearchKind,
    ) -> SearchCriteria {
        let mut seasons: Vec<i32> = Vec::new();
        let mut scene_seasons: Vec<i32> = Vec::new();
        for e in episodes {
            if !seasons.contains(&e.season_number) {
                seasons.push(e.season_number);
            }
            let scene = e.scene_season_number.unwrap_or(e.season_number);
            if !scene_seasons.contains(&scene) {
                scene_seasons.push(scene);
            }
        }
        let mut scene_titles = get_scene_names(
            &self.scene_mappings,
            series.tvdb_id,
            &seasons,
            &scene_seasons,
        );
        let lowered = series.title.to_lowercase();
        if !scene_titles.iter().any(|t| t.to_lowercase() == lowered) {
            scene_titles.push(series.title.clone());
        }
        SearchCriteria {
            series: series.clone(),
            scene_titles,
            episodes: episodes.to_vec(),
            search_mode: SearchMode::Default,
            monitored_episodes_only: monitored_only,
            user_invoked_search: user_invoked,
            interactive_search: interactive,
            kind,
        }
    }

    async fn search_single(
        &self,
        series: &Series,
        episode: &Episode,
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let mut decisions = Vec::new();
        for mapping in self.episode_mappings(series, episode) {
            let criteria = SearchCriteria {
                series: series.clone(),
                scene_titles: mapping.scene_titles,
                episodes: vec![mapping.episode],
                search_mode: mapping.search_mode,
                monitored_episodes_only: monitored_only,
                user_invoked_search: user_invoked,
                interactive_search: interactive,
                kind: SearchKind::SingleEpisode {
                    season_number: mapping.season_number,
                    episode_number: mapping.episode_number,
                },
            };
            decisions.extend(self.dispatch(criteria).await?);
        }
        Ok(dedupe_decisions(decisions))
    }

    async fn search_daily(
        &self,
        series: &Series,
        episode: &Episode,
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let Some(date) = air_date(episode) else {
            return Err(ReleaseError::SearchFailed("Air date is missing".into()));
        };
        let criteria = self.criteria_for_episodes(
            series,
            std::slice::from_ref(episode),
            monitored_only,
            user_invoked,
            interactive,
            SearchKind::DailyEpisode { air_date: date },
        );
        Ok(dedupe_decisions(self.dispatch(criteria).await?))
    }

    async fn search_anime(
        &self,
        series: &Series,
        episode: &Episode,
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
        is_season_search: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let criteria = self.criteria_for_episodes(
            series,
            std::slice::from_ref(episode),
            monitored_only,
            user_invoked,
            interactive,
            SearchKind::AnimeEpisode {
                absolute_episode_number: episode
                    .scene_absolute_episode_number
                    .or(episode.absolute_episode_number)
                    .unwrap_or(0),
                season_number: episode.scene_season_number.unwrap_or(episode.season_number),
                episode_number: episode
                    .scene_episode_number
                    .unwrap_or(episode.episode_number),
                is_season_search,
            },
        );
        Ok(dedupe_decisions(self.dispatch(criteria).await?))
    }

    async fn search_special(
        &self,
        series: &Series,
        episodes: &[Episode],
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let mut criteria = self.criteria_for_episodes(
            series,
            episodes,
            monitored_only,
            user_invoked,
            interactive,
            SearchKind::SpecialEpisode {
                episode_queries: Vec::new(),
            },
        );

        // build list of queries for each episode in the form: "<series> <episode-title>"
        let clean_titles: Vec<String> = {
            let mut titles: Vec<String> = criteria
                .scene_titles
                .iter()
                .map(|t| sonarr_indexers::clean_scene_title(t))
                .collect();
            let mut seen = HashSet::new();
            titles.retain(|t| seen.insert(t.clone()));
            titles
        };
        let mut queries: Vec<String> = episodes
            .iter()
            .filter(|e| !e.title.trim().is_empty())
            .filter(|e| interactive || !monitored_only || e.monitored)
            .flat_map(|e| {
                let episode_title = sonarr_indexers::clean_scene_title(&e.title);
                clean_titles
                    .iter()
                    .map(move |t| format!("{t} {episode_title}"))
            })
            .collect();
        dedup_ignore_case(&mut queries);
        criteria.kind = SearchKind::SpecialEpisode {
            episode_queries: queries,
        };

        let mut decisions = self.dispatch(criteria).await?;

        // Search for each episode by season/episode number as well
        for episode in episodes {
            // Episode needs to be monitored if it's not an interactive search
            if !interactive && monitored_only && !episode.monitored {
                continue;
            }
            decisions.extend(
                self.search_single(series, episode, monitored_only, user_invoked, interactive)
                    .await?,
            );
        }

        Ok(dedupe_decisions(decisions))
    }

    async fn search_anime_season(
        &self,
        series: &Series,
        episodes: &[Episode],
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let now = Utc::now();
        let mut decisions = Vec::new();

        // Episode needs to be monitored if it's not an interactive search
        // and Ensure episode has an airdate and has already aired
        let to_search: Vec<Episode> = episodes
            .iter()
            .filter(|e| interactive || !monitored_only || e.monitored)
            .filter(|e| e.air_date_utc.is_some_and(|a| a < now))
            .cloned()
            .collect();

        let mut seasons: Vec<SceneSeasonMapping> = Vec::new();
        for mapping in self.scene_season_mappings(series, &to_search) {
            if !seasons
                .iter()
                .any(|s| s.season_number == mapping.season_number)
            {
                seasons.push(mapping);
            }
        }

        let mut criteria = self.criteria_for_episodes(
            series,
            episodes,
            monitored_only,
            user_invoked,
            interactive,
            SearchKind::AnimeSeason { season_number: 0 },
        );
        for season in seasons {
            criteria.kind = SearchKind::AnimeSeason {
                season_number: season.season_number,
            };
            decisions.extend(self.dispatch(criteria.clone()).await?);
        }

        for episode in &to_search {
            decisions.extend(
                self.search_anime(
                    series,
                    episode,
                    monitored_only,
                    user_invoked,
                    interactive,
                    true,
                )
                .await?,
            );
        }

        Ok(dedupe_decisions(decisions))
    }

    async fn search_daily_season(
        &self,
        series: &Series,
        episodes: &[Episode],
        monitored_only: bool,
        user_invoked: bool,
        interactive: bool,
    ) -> ReleaseResult<Vec<DownloadDecision>> {
        let mut decisions = Vec::new();

        // Episode needs to be monitored if it's not an interactive search
        // and Ensure episode has an airdate
        let mut years: Vec<(i32, Vec<Episode>)> = Vec::new();
        for e in episodes
            .iter()
            .filter(|e| interactive || !monitored_only || e.monitored)
        {
            let Some(date) = air_date(e) else {
                continue;
            };
            match years.iter_mut().find(|(y, _)| *y == date.year()) {
                Some((_, g)) => g.push(e.clone()),
                None => years.push((date.year(), vec![e.clone()])),
            }
        }

        for (year, year_episodes) in years {
            if year_episodes.len() > 1 {
                let criteria = self.criteria_for_episodes(
                    series,
                    &year_episodes,
                    monitored_only,
                    user_invoked,
                    interactive,
                    SearchKind::DailySeason { year },
                );
                decisions.extend(self.dispatch(criteria).await?);
            } else if let Some(episode) = year_episodes.first() {
                decisions.extend(
                    self.search_daily(series, episode, monitored_only, user_invoked, interactive)
                        .await?,
                );
            }
        }

        Ok(dedupe_decisions(decisions))
    }

    /// Upstream `Dispatch`: the search-enabled indexers (interactive or
    /// automatic, not blocked, untagged or sharing a tag with the series)
    /// are queried concurrently, the episodes' last search time updated,
    /// and the results decided on.
    async fn dispatch(&self, criteria: SearchCriteria) -> ReleaseResult<Vec<DownloadDecision>> {
        let usage = if criteria.interactive_search {
            IndexerUse::InteractiveSearch
        } else {
            IndexerUse::AutomaticSearch
        };
        let tags = criteria.series.tags.iter().map(|t| t.get()).collect();
        let indexers = IndexerService::new(&self.ctx)
            .enabled_for(usage, true, Some(&tags))
            .await?;

        let indexer_criteria = criteria_to_indexer(&criteria);
        self.progress.info(format!(
            "Searching indexers for {}. {} active indexers",
            indexer_criteria,
            indexers.len()
        ));

        let count = indexers.len();
        let search = std::sync::Arc::new(indexer_criteria.clone());
        let reports = run_on_indexers(
            &self.ctx,
            indexers,
            format!("Error while searching for {indexer_criteria}"),
            move |live| {
                let search = search.clone();
                async move { live.indexer.search(&search).await }
            },
        )
        .await;

        self.progress.debug(format!(
            "Total of {} reports were found for {} from {} indexers",
            reports.len(),
            indexer_criteria,
            count
        ));

        // Update the last search time for all episodes if at least 1 indexer was searched.
        if count > 0 {
            let now = Utc::now();
            debug!("Setting last search time to: {}", now);
            if let Err(e) = update_last_search_time(&self.ctx, &criteria.episodes, now).await {
                error!("Unable to update the last search time: {e}");
            }
        }

        Ok(self
            .decider
            .maker
            .search_decisions(reports, &criteria, &self.decider.settings)
            .await)
    }
}

/// Upstream `EpisodeService.UpdateLastSearchTime`.
async fn update_last_search_time(
    ctx: &AppContext,
    episodes: &[Episode],
    now: chrono::DateTime<Utc>,
) -> ReleaseResult<()> {
    if episodes.is_empty() {
        return Ok(());
    }
    let rows: Vec<EpisodeRow> = episodes
        .iter()
        .map(|e| EpisodeRow {
            id: e.id.get(),
            last_search_time: Some(now),
            ..Default::default()
        })
        .collect();
    EpisodeRepository::new(ctx.main_db().pool())
        .set_fields_many(&rows, &["LastSearchTime"])
        .await?;
    Ok(())
}

/// Upstream `DeDupeDecisions`: one decision per guid, the one with the
/// fewest rejections, then the best (lowest) indexer priority.
pub fn dedupe_decisions(decisions: Vec<DownloadDecision>) -> Vec<DownloadDecision> {
    let mut groups: Vec<(String, Vec<DownloadDecision>)> = Vec::new();
    for d in decisions {
        let guid = d.remote_episode.release.guid.clone();
        match groups.iter_mut().find(|(g, _)| *g == guid) {
            Some((_, group)) => group.push(d),
            None => groups.push((guid, vec![d])),
        }
    }
    groups
        .into_iter()
        .filter_map(|(_, group)| {
            group.into_iter().min_by_key(|d| {
                (
                    d.rejections.len(),
                    d.remote_episode.release.indexer_priority,
                )
            })
        })
        .collect()
}
