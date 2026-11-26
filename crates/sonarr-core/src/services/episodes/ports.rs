//! The episode port traits of the pure modules, backed by the database:
//! [`crate::tv::ports::EpisodeStore`], [`crate::parsing::ports::EpisodeFinder`],
//! [`crate::decision::ports::EpisodeLookup`] and
//! [`crate::decision::ports::EpisodeFileLookup`].

use async_trait::async_trait;

use super::error::EpisodeError;
use super::files::EpisodeFileService;
use super::service::EpisodeService;
use crate::app::AppContext;
use crate::decision::ports::{
    EpisodeFileLookup, EpisodeLookup, PortError, PortResult as DecisionResult,
};
use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};
use crate::models::{Episode, EpisodeFile};
use crate::parsing::ports::{EpisodeFinder, PortResult as ParsingResult};
use crate::tv::ports::EpisodeStore;
use crate::tv::{TvError, TvResult};

/// Database-backed episode ports. Cheap to clone.
#[derive(Debug, Clone)]
pub struct DbEpisodes {
    episodes: EpisodeService,
    files: EpisodeFileService,
}

impl DbEpisodes {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            episodes: EpisodeService::new(ctx),
            files: EpisodeFileService::new(ctx),
        }
    }
}

fn tv_err(e: EpisodeError) -> TvError {
    match e {
        EpisodeError::NotFound {
            entity: "Episode",
            id,
        } => TvError::EpisodeNotFound(id),
        EpisodeError::NotFound {
            entity: "Series",
            id,
        } => TvError::SeriesNotFound(id),
        other => TvError::Port(other.to_string()),
    }
}

fn port_err(e: EpisodeError) -> PortError {
    Box::new(e)
}

#[async_trait]
impl EpisodeStore for DbEpisodes {
    async fn get(&self, id: EpisodeId) -> TvResult<Episode> {
        self.episodes.get(id).await.map_err(tv_err)
    }

    async fn get_many(&self, ids: &[EpisodeId]) -> TvResult<Vec<Episode>> {
        self.episodes.get_many(ids).await.map_err(tv_err)
    }

    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<Episode>> {
        self.episodes.by_series(series_id).await.map_err(tv_err)
    }

    async fn insert_many(&self, episodes: Vec<Episode>) -> TvResult<Vec<Episode>> {
        self.episodes.insert_many(&episodes).await.map_err(tv_err)
    }

    async fn update_many(&self, episodes: &[Episode]) -> TvResult<()> {
        self.episodes.update_many(episodes).await.map_err(tv_err)
    }

    async fn delete_many(&self, ids: &[EpisodeId]) -> TvResult<()> {
        self.episodes.delete_many(ids).await.map_err(tv_err)
    }

    async fn set_monitored_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
        monitored: bool,
    ) -> TvResult<()> {
        self.episodes
            .set_monitored_by_season(series_id, season_number, monitored)
            .await
            .map_err(tv_err)
    }

    async fn set_monitored(&self, ids: &[EpisodeId], monitored: bool) -> TvResult<()> {
        self.episodes
            .set_monitored(ids, monitored)
            .await
            .map_err(tv_err)
    }
}

#[async_trait]
impl EpisodeFinder for DbEpisodes {
    async fn find_episode(
        &self,
        series_id: SeriesId,
        season_number: i32,
        episode_number: i32,
    ) -> ParsingResult<Option<Episode>> {
        self.episodes
            .find_by_number(series_id, season_number, episode_number)
            .await
            .map_err(port_err)
    }

    async fn find_episode_by_absolute(
        &self,
        series_id: SeriesId,
        absolute_episode_number: i32,
    ) -> ParsingResult<Option<Episode>> {
        self.episodes
            .find_by_absolute(series_id, absolute_episode_number)
            .await
            .map_err(port_err)
    }

    async fn find_episode_by_air_date(
        &self,
        series_id: SeriesId,
        air_date: &str,
        part: Option<i32>,
    ) -> ParsingResult<Option<Episode>> {
        self.episodes
            .find_by_air_date(series_id, air_date, part)
            .await
            .map_err(port_err)
    }

    async fn find_episodes_by_scene_numbering(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
        scene_episode_number: i32,
    ) -> ParsingResult<Vec<Episode>> {
        self.episodes
            .find_by_scene_numbering(series_id, scene_season_number, scene_episode_number)
            .await
            .map_err(port_err)
    }

    async fn find_episodes_by_scene_absolute(
        &self,
        series_id: SeriesId,
        scene_absolute_episode_number: i32,
    ) -> ParsingResult<Vec<Episode>> {
        self.episodes
            .find_by_scene_absolute(series_id, scene_absolute_episode_number)
            .await
            .map_err(port_err)
    }

    async fn find_episode_by_title(
        &self,
        series_id: SeriesId,
        season_number: i32,
        release_title: &str,
    ) -> ParsingResult<Option<Episode>> {
        self.episodes
            .find_by_title(series_id, season_number, release_title)
            .await
            .map_err(port_err)
    }

    async fn episodes_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> ParsingResult<Vec<Episode>> {
        self.episodes
            .by_season(series_id, season_number)
            .await
            .map_err(port_err)
    }

    async fn episodes_by_scene_season(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
    ) -> ParsingResult<Vec<Episode>> {
        self.episodes
            .by_scene_season(series_id, scene_season_number)
            .await
            .map_err(port_err)
    }

    async fn episodes_by_series(&self, series_id: SeriesId) -> ParsingResult<Vec<Episode>> {
        self.episodes.by_series(series_id).await.map_err(port_err)
    }

    async fn episodes_by_ids(&self, ids: &[EpisodeId]) -> ParsingResult<Vec<Episode>> {
        self.episodes.get_many(ids).await.map_err(port_err)
    }
}

#[async_trait]
impl EpisodeLookup for DbEpisodes {
    async fn episodes_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> DecisionResult<Vec<Episode>> {
        self.episodes
            .by_season(series_id, season_number)
            .await
            .map_err(port_err)
    }

    async fn episodes_by_file_id(
        &self,
        episode_file_id: EpisodeFileId,
    ) -> DecisionResult<Vec<Episode>> {
        self.episodes
            .by_file_id(episode_file_id)
            .await
            .map_err(port_err)
    }
}

#[async_trait]
impl EpisodeFileLookup for DbEpisodes {
    async fn episode_file(&self, id: EpisodeFileId) -> DecisionResult<Option<EpisodeFile>> {
        self.files.find(id).await.map_err(port_err)
    }
}
