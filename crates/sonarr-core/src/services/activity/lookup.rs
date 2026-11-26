//! Database-backed series and episode lookups for the parsing service
//! (upstream `SeriesService` / `EpisodeService` finders), plus a
//! [`ParsingService`] built on them with the stored scene mappings.
//!
//! A private copy until the series and episode services expose theirs.

use std::sync::Arc;

use async_trait::async_trait;
use sonarr_db::repositories::media::{
    EpisodeRepository, EpisodeRow, SceneMappingRepository, SeriesRepository,
};
use sonarr_db::DbError;
use sonarr_parser::title::{clean_series_title, normalize_episode_title};

use super::mapping::{episode_from_row, series_from_row};
use crate::app::AppContext;
use crate::ids::{EpisodeId, SceneMappingId, SeriesId};
use crate::models::{Episode, SceneMapping, SearchMode, Series};
use crate::parsing::ports::{EpisodeFinder, PortResult, SeriesFinder};
use crate::parsing::{InMemorySceneMappings, ParsingService};

fn port(e: DbError) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(e)
}

/// [`SeriesFinder`] over the `Series` table.
#[derive(Debug, Clone)]
pub struct DbSeriesFinder {
    repo: SeriesRepository,
}

impl DbSeriesFinder {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: SeriesRepository::new(ctx.main_db().pool()),
        }
    }

    /// `GetSeries(ids)`, missing ids skipped.
    pub async fn series_by_ids(&self, ids: &[i32]) -> Result<Vec<Series>, DbError> {
        Ok(self
            .repo
            .find_many(ids)
            .await?
            .iter()
            .map(series_from_row)
            .collect())
    }
}

#[async_trait]
impl SeriesFinder for DbSeriesFinder {
    async fn find_all_by_title(&self, title: &str) -> PortResult<Vec<Series>> {
        let rows = self
            .repo
            .find_all_by_title(&clean_series_title(title))
            .await
            .map_err(port)?;
        Ok(rows.iter().map(series_from_row).collect())
    }

    async fn find_all_by_title_and_year(&self, title: &str, year: i32) -> PortResult<Vec<Series>> {
        let rows = self
            .repo
            .find_all_by_title_and_year(&clean_series_title(title), year)
            .await
            .map_err(port)?;
        Ok(rows.iter().map(series_from_row).collect())
    }

    async fn find_by_title_inexact(&self, title: &str) -> PortResult<Option<Series>> {
        let clean = clean_series_title(title);
        let rows = self
            .repo
            .find_by_title_inexact(&clean)
            .await
            .map_err(port)?;
        if rows.len() <= 1 {
            return Ok(rows.first().map(series_from_row));
        }
        // Leftmost, then longest clean title.
        let best = rows
            .iter()
            .filter_map(|r| {
                clean
                    .find(&r.clean_title)
                    .map(|pos| (pos, r.clean_title.len(), r))
            })
            .min_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        Ok(best.map(|(_, _, r)| series_from_row(r)))
    }

    async fn find_by_tvdb_id(&self, tvdb_id: i32) -> PortResult<Option<Series>> {
        Ok(self
            .repo
            .find_by_tvdb_id(tvdb_id)
            .await
            .map_err(port)?
            .as_ref()
            .map(series_from_row))
    }

    async fn find_by_tv_rage_id(&self, tv_rage_id: i32) -> PortResult<Vec<Series>> {
        let rows = self
            .repo
            .find_by_tv_rage_id(tv_rage_id)
            .await
            .map_err(port)?;
        Ok(rows.iter().map(series_from_row).collect())
    }

    async fn find_by_imdb_id(&self, imdb_id: &str) -> PortResult<Vec<Series>> {
        let rows = self.repo.find_by_imdb_id(imdb_id).await.map_err(port)?;
        Ok(rows.iter().map(series_from_row).collect())
    }

    async fn get_series(&self, id: SeriesId) -> PortResult<Option<Series>> {
        Ok(self
            .repo
            .find(id.get())
            .await
            .map_err(port)?
            .as_ref()
            .map(series_from_row))
    }
}

/// [`EpisodeFinder`] over the `Episodes` table.
#[derive(Debug, Clone)]
pub struct DbEpisodeFinder {
    repo: EpisodeRepository,
}

impl DbEpisodeFinder {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: EpisodeRepository::new(ctx.main_db().pool()),
        }
    }
}

fn map_rows(rows: Vec<EpisodeRow>) -> Vec<Episode> {
    rows.iter().map(episode_from_row).collect()
}

#[async_trait]
impl EpisodeFinder for DbEpisodeFinder {
    async fn find_episode(
        &self,
        series_id: SeriesId,
        season_number: i32,
        episode_number: i32,
    ) -> PortResult<Option<Episode>> {
        Ok(self
            .repo
            .find_by_number(series_id.get(), season_number, episode_number)
            .await
            .map_err(port)?
            .as_ref()
            .map(episode_from_row))
    }

    async fn find_episode_by_absolute(
        &self,
        series_id: SeriesId,
        absolute_episode_number: i32,
    ) -> PortResult<Option<Episode>> {
        Ok(self
            .repo
            .find_by_absolute_number(series_id.get(), absolute_episode_number)
            .await
            .map_err(port)?
            .as_ref()
            .map(episode_from_row))
    }

    async fn find_episode_by_air_date(
        &self,
        series_id: SeriesId,
        air_date: &str,
        part: Option<i32>,
    ) -> PortResult<Option<Episode>> {
        let mut episodes = map_rows(
            self.repo
                .find_by_air_date(series_id.get(), air_date)
                .await
                .map_err(port)?,
        );
        if episodes.len() <= 1 {
            return Ok(episodes.pop());
        }
        episodes.sort_by_key(|e| (e.air_date_utc, e.episode_number));
        Ok(part
            .filter(|p| *p >= 1)
            .and_then(|p| usize::try_from(p - 1).ok())
            .and_then(|i| episodes.get(i).cloned()))
    }

    async fn find_episodes_by_scene_numbering(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
        scene_episode_number: i32,
    ) -> PortResult<Vec<Episode>> {
        Ok(map_rows(
            self.repo
                .find_by_scene_numbering(series_id.get(), scene_season_number, scene_episode_number)
                .await
                .map_err(port)?,
        ))
    }

    async fn find_episodes_by_scene_absolute(
        &self,
        series_id: SeriesId,
        scene_absolute_episode_number: i32,
    ) -> PortResult<Vec<Episode>> {
        Ok(map_rows(
            self.repo
                .find_by_scene_absolute_number(series_id.get(), scene_absolute_episode_number)
                .await
                .map_err(port)?,
        ))
    }

    async fn find_episode_by_title(
        &self,
        series_id: SeriesId,
        season_number: i32,
        release_title: &str,
    ) -> PortResult<Option<Episode>> {
        let normalized = normalize_episode_title(release_title).to_lowercase();
        let clean_normalized = clean_series_title(&normalized);
        let episodes = self.episodes_by_season(series_id, season_number).await?;
        let mut best: Option<(usize, usize, Episode)> = None;
        for episode in episodes {
            if episode.title.is_empty() {
                continue;
            }
            let title = normalize_episode_title(&episode.title).to_lowercase();
            let candidates = [
                normalized.find(&title),
                clean_normalized.find(&clean_series_title(&title)),
            ];
            for pos in candidates.into_iter().flatten() {
                let better = match &best {
                    None => true,
                    Some((p, l, _)) => pos < *p || (pos == *p && title.len() > *l),
                };
                if better {
                    best = Some((pos, title.len(), episode.clone()));
                }
            }
        }
        Ok(best.map(|(_, _, e)| e))
    }

    async fn episodes_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> PortResult<Vec<Episode>> {
        Ok(map_rows(
            self.repo
                .get_episodes_by_season(series_id.get(), season_number)
                .await
                .map_err(port)?,
        ))
    }

    async fn episodes_by_scene_season(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
    ) -> PortResult<Vec<Episode>> {
        Ok(map_rows(
            self.repo
                .get_episodes_by_scene_season(series_id.get(), scene_season_number)
                .await
                .map_err(port)?,
        ))
    }

    async fn episodes_by_series(&self, series_id: SeriesId) -> PortResult<Vec<Episode>> {
        Ok(map_rows(
            self.repo
                .get_episodes(series_id.get())
                .await
                .map_err(port)?,
        ))
    }

    async fn episodes_by_ids(&self, ids: &[EpisodeId]) -> PortResult<Vec<Episode>> {
        let raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
        Ok(map_rows(self.repo.find_many(&raw).await.map_err(port)?))
    }
}

/// The stored scene mappings as domain models.
pub async fn load_scene_mappings(ctx: &AppContext) -> Result<Vec<SceneMapping>, DbError> {
    let rows = SceneMappingRepository::new(ctx.main_db().pool())
        .all()
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| SceneMapping {
            id: SceneMappingId::new(r.id),
            mapping_id: r.mapping_id,
            title: r.title.unwrap_or_default(),
            parse_term: r.parse_term,
            search_term: Some(r.search_term),
            tvdb_id: r.tvdb_id,
            season_number: r.season_number,
            scene_season_number: r.scene_season_number,
            scene_origin: r.scene_origin,
            search_mode: r.search_mode.and_then(SearchMode::from_i32),
            comment: r.comment,
            filter_regex: r.filter_regex,
            kind: r.mapping_type,
        })
        .collect())
}

/// A [`ParsingService`] over the database.
pub async fn parsing_service(ctx: &AppContext) -> Result<ParsingService, DbError> {
    let mappings = load_scene_mappings(ctx).await?;
    Ok(ParsingService::new(
        Arc::new(DbSeriesFinder::new(ctx)),
        Arc::new(DbEpisodeFinder::new(ctx)),
        Arc::new(InMemorySceneMappings::new(mappings)),
    ))
}
