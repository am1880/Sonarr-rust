//! Ports: the narrow service interfaces [`super::ParsingService`] calls
//! where upstream injects `ISeriesService`, `IEpisodeService`,
//! `ISceneMappingService` and `IIndexerFactory`. Callers implement them over
//! the database (or the in-memory caches upstream keeps).
//!
//! [`super::InMemorySceneMappings`] implements [`SceneMappingSource`] over a
//! loaded list of mappings with upstream's lookup rules.

use std::collections::BTreeMap;

use async_trait::async_trait;

use crate::ids::{EpisodeId, IndexerId, SeriesId};
use crate::models::{Episode, SceneMapping, Series};

/// An error from a port implementation (same shape as
/// [`crate::decision::ports::PortError`]).
pub type PortError = Box<dyn std::error::Error + Send + Sync>;

/// Result of a port call.
pub type PortResult<T> = Result<T, PortError>;

/// Series queries (upstream `ISeriesService`).
#[async_trait]
pub trait SeriesFinder: Send + Sync {
    /// `FindAllByTitle(title)`: series whose clean title or clean original
    /// title equals `title.CleanSeriesTitle()` (cleaning is the
    /// implementation's job, as upstream).
    async fn find_all_by_title(&self, title: &str) -> PortResult<Vec<Series>>;

    /// `FindAllByTitle(title, year)`.
    async fn find_all_by_title_and_year(&self, title: &str, year: i32) -> PortResult<Vec<Series>>;

    /// `FindByTitleInexact(title)`.
    async fn find_by_title_inexact(&self, title: &str) -> PortResult<Option<Series>>;

    /// `FindByTvdbId`.
    async fn find_by_tvdb_id(&self, tvdb_id: i32) -> PortResult<Option<Series>>;

    /// `FindByTvRageId`.
    async fn find_by_tv_rage_id(&self, tv_rage_id: i32) -> PortResult<Vec<Series>>;

    /// `FindByImdbId`.
    async fn find_by_imdb_id(&self, imdb_id: &str) -> PortResult<Vec<Series>>;

    /// `GetSeries(id)`.
    async fn get_series(&self, id: SeriesId) -> PortResult<Option<Series>>;
}

/// Episode queries (upstream `IEpisodeService`). Upstream overloads
/// `FindEpisode` / `FindEpisodesBySceneNumbering`; each overload has its own
/// method here.
#[async_trait]
pub trait EpisodeFinder: Send + Sync {
    /// `FindEpisode(seriesId, seasonNumber, episodeNumber)`.
    async fn find_episode(
        &self,
        series_id: SeriesId,
        season_number: i32,
        episode_number: i32,
    ) -> PortResult<Option<Episode>>;

    /// `FindEpisode(seriesId, absoluteEpisodeNumber)`.
    async fn find_episode_by_absolute(
        &self,
        series_id: SeriesId,
        absolute_episode_number: i32,
    ) -> PortResult<Option<Episode>>;

    /// `FindEpisode(seriesId, date, part)`: `air_date` is `yyyy-MM-dd`.
    /// Upstream picks among several episodes on one date by `part`.
    async fn find_episode_by_air_date(
        &self,
        series_id: SeriesId,
        air_date: &str,
        part: Option<i32>,
    ) -> PortResult<Option<Episode>>;

    /// `FindEpisodesBySceneNumbering(seriesId, seasonNumber, episodeNumber)`.
    async fn find_episodes_by_scene_numbering(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
        scene_episode_number: i32,
    ) -> PortResult<Vec<Episode>>;

    /// `FindEpisodesBySceneNumbering(seriesId, sceneAbsoluteEpisodeNumber)`.
    async fn find_episodes_by_scene_absolute(
        &self,
        series_id: SeriesId,
        scene_absolute_episode_number: i32,
    ) -> PortResult<Vec<Episode>>;

    /// `FindEpisodeByTitle(seriesId, seasonNumber, releaseTitle)`: the
    /// episode of the season whose (normalised) title appears earliest in
    /// the release title.
    async fn find_episode_by_title(
        &self,
        series_id: SeriesId,
        season_number: i32,
        release_title: &str,
    ) -> PortResult<Option<Episode>>;

    /// `GetEpisodesBySeason`.
    async fn episodes_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> PortResult<Vec<Episode>>;

    /// `GetEpisodesBySceneSeason`.
    async fn episodes_by_scene_season(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
    ) -> PortResult<Vec<Episode>>;

    /// `GetEpisodeBySeries`.
    async fn episodes_by_series(&self, series_id: SeriesId) -> PortResult<Vec<Episode>>;

    /// `GetEpisodes(ids)`.
    async fn episodes_by_ids(&self, ids: &[EpisodeId]) -> PortResult<Vec<Episode>>;
}

/// Scene-mapping lookups (upstream `ISceneMappingService`). `release_title`
/// is empty when upstream passes `null`.
///
/// [`super::InMemorySceneMappings`] implements this with upstream's rules;
/// the provided methods derive from [`SceneMappingSource::find_scene_mapping`]
/// exactly as upstream does.
#[async_trait]
pub trait SceneMappingSource: Send + Sync {
    /// `FindSceneMapping(seriesTitle, releaseTitle, sceneSeasonNumber)`;
    /// `-1` means "no season". Errors when the title maps to several
    /// series (upstream `InvalidSceneMappingException`).
    async fn find_scene_mapping(
        &self,
        series_title: &str,
        release_title: &str,
        scene_season_number: i32,
    ) -> PortResult<Option<SceneMapping>>;

    /// `FindSceneMappings(seriesTitle, releaseTitle, tvdbId, sceneSeasonNumbers)`:
    /// the mapping for each scene season, keyed by scene season number.
    async fn find_scene_mappings(
        &self,
        series_title: &str,
        release_title: &str,
        tvdb_id: i32,
        scene_season_numbers: &[i32],
    ) -> PortResult<BTreeMap<i32, SceneMapping>>;

    /// `FindTvdbId(seriesTitle, releaseTitle, sceneSeasonNumber)`.
    async fn find_tvdb_id(
        &self,
        series_title: &str,
        release_title: &str,
        scene_season_number: i32,
    ) -> PortResult<Option<i32>> {
        Ok(self
            .find_scene_mapping(series_title, release_title, scene_season_number)
            .await?
            .map(|m| m.tvdb_id))
    }

    /// `GetSceneSeasonNumber(seriesTitle, releaseTitle)`.
    async fn get_scene_season_number(
        &self,
        series_title: &str,
        release_title: &str,
    ) -> PortResult<Option<i32>> {
        Ok(self
            .find_scene_mapping(series_title, release_title, -1)
            .await?
            .and_then(|m| m.scene_season_number))
    }
}

/// The part of an upstream `IndexerDefinition` the language aggregator
/// reads: `IIndexerSettings.MultiLanguages` (language ids; `-2` is
/// `Original`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexerLanguageSettings {
    pub multi_languages: Vec<i32>,
}

/// Indexer definitions (upstream `IIndexerFactory.Find` / `FindByName`).
#[async_trait]
pub trait IndexerSettingsLookup: Send + Sync {
    /// `Find(id)`; `None` when the indexer does not exist.
    async fn find_indexer(&self, id: IndexerId) -> PortResult<Option<IndexerLanguageSettings>>;

    /// `FindByName(name)`.
    async fn find_indexer_by_name(&self, name: &str)
        -> PortResult<Option<IndexerLanguageSettings>>;
}

/// An [`IndexerSettingsLookup`] that knows no indexers.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoIndexers;

#[async_trait]
impl IndexerSettingsLookup for NoIndexers {
    async fn find_indexer(&self, _: IndexerId) -> PortResult<Option<IndexerLanguageSettings>> {
        Ok(None)
    }

    async fn find_indexer_by_name(&self, _: &str) -> PortResult<Option<IndexerLanguageSettings>> {
        Ok(None)
    }
}
