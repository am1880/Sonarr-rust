//! Recording fakes for the parsing ports (in place of upstream's Moq mocks)
//! and NBuilder-like default entities.
//!
//! Every fake method returns its handler's result (default: empty / none,
//! like a loose Moq mock) and records the call.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Local;
use sonarr_core::decision::search_criteria::SearchCriteria;
use sonarr_core::ids::{EpisodeId, IndexerId, SeriesId};
use sonarr_core::models::{Episode, SceneMapping, Series};
use sonarr_core::parsing::ports::{
    EpisodeFinder, IndexerLanguageSettings, IndexerSettingsLookup, PortResult, SceneMappingSource,
    SeriesFinder,
};
use sonarr_core::parsing::ParsingService;

type Callback<A, R> = Box<dyn Fn(A) -> R + Send + Sync>;

/// A configurable return value for one port method.
pub struct Handler<A, R>(Mutex<Option<Callback<A, R>>>);

impl<A, R> Default for Handler<A, R> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<A, R: Default> Handler<A, R> {
    pub fn set(&self, f: impl Fn(A) -> R + Send + Sync + 'static) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = Some(Box::new(f));
        }
    }

    fn call(&self, args: A) -> R {
        match self.0.lock() {
            Ok(guard) => guard.as_ref().map(|f| f(args)).unwrap_or_default(),
            Err(_) => R::default(),
        }
    }
}

/// A call log.
pub struct Calls<C>(Mutex<Vec<C>>);

impl<C> Default for Calls<C> {
    fn default() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

impl<C: Clone> Calls<C> {
    fn push(&self, call: C) {
        if let Ok(mut calls) = self.0.lock() {
            calls.push(call);
        }
    }

    pub fn all(&self) -> Vec<C> {
        self.0.lock().map(|c| c.clone()).unwrap_or_default()
    }

    pub fn count(&self, predicate: impl Fn(&C) -> bool) -> usize {
        self.all().iter().filter(|c| predicate(c)).count()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SeriesCall {
    FindAllByTitle(String),
    FindAllByTitleAndYear(String, i32),
    FindByTitleInexact(String),
    FindByTvdbId(i32),
    FindByTvRageId(i32),
    FindByImdbId(String),
    GetSeries(i32),
}

#[derive(Default)]
pub struct FakeSeries {
    pub find_all_by_title: Handler<String, Vec<Series>>,
    pub find_all_by_title_and_year: Handler<(String, i32), Vec<Series>>,
    pub find_by_title_inexact: Handler<String, Option<Series>>,
    pub find_by_tvdb_id: Handler<i32, Option<Series>>,
    pub find_by_tv_rage_id: Handler<i32, Vec<Series>>,
    pub find_by_imdb_id: Handler<String, Vec<Series>>,
    pub get_series: Handler<i32, Option<Series>>,
    pub calls: Calls<SeriesCall>,
}

#[async_trait]
impl SeriesFinder for FakeSeries {
    async fn find_all_by_title(&self, title: &str) -> PortResult<Vec<Series>> {
        self.calls
            .push(SeriesCall::FindAllByTitle(title.to_string()));
        Ok(self.find_all_by_title.call(title.to_string()))
    }

    async fn find_all_by_title_and_year(&self, title: &str, year: i32) -> PortResult<Vec<Series>> {
        self.calls
            .push(SeriesCall::FindAllByTitleAndYear(title.to_string(), year));
        Ok(self
            .find_all_by_title_and_year
            .call((title.to_string(), year)))
    }

    async fn find_by_title_inexact(&self, title: &str) -> PortResult<Option<Series>> {
        self.calls
            .push(SeriesCall::FindByTitleInexact(title.to_string()));
        Ok(self.find_by_title_inexact.call(title.to_string()))
    }

    async fn find_by_tvdb_id(&self, tvdb_id: i32) -> PortResult<Option<Series>> {
        self.calls.push(SeriesCall::FindByTvdbId(tvdb_id));
        Ok(self.find_by_tvdb_id.call(tvdb_id))
    }

    async fn find_by_tv_rage_id(&self, tv_rage_id: i32) -> PortResult<Vec<Series>> {
        self.calls.push(SeriesCall::FindByTvRageId(tv_rage_id));
        Ok(self.find_by_tv_rage_id.call(tv_rage_id))
    }

    async fn find_by_imdb_id(&self, imdb_id: &str) -> PortResult<Vec<Series>> {
        self.calls
            .push(SeriesCall::FindByImdbId(imdb_id.to_string()));
        Ok(self.find_by_imdb_id.call(imdb_id.to_string()))
    }

    async fn get_series(&self, id: SeriesId) -> PortResult<Option<Series>> {
        self.calls.push(SeriesCall::GetSeries(id.get()));
        Ok(self.get_series.call(id.get()))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EpisodeCall {
    FindEpisode(i32, i32, i32),
    FindEpisodeByAbsolute(i32, i32),
    FindEpisodeByAirDate(i32, String, Option<i32>),
    FindEpisodesBySceneNumbering(i32, i32, i32),
    FindEpisodesBySceneAbsolute(i32, i32),
    FindEpisodeByTitle(i32, i32, String),
    EpisodesBySeason(i32, i32),
    EpisodesBySceneSeason(i32, i32),
    EpisodesBySeries(i32),
    EpisodesByIds(Vec<i32>),
}

#[derive(Default)]
pub struct FakeEpisodes {
    pub find_episode: Handler<(i32, i32, i32), Option<Episode>>,
    pub find_episode_by_absolute: Handler<(i32, i32), Option<Episode>>,
    pub find_episode_by_air_date: Handler<(i32, String, Option<i32>), Option<Episode>>,
    pub find_episodes_by_scene_numbering: Handler<(i32, i32, i32), Vec<Episode>>,
    pub find_episodes_by_scene_absolute: Handler<(i32, i32), Vec<Episode>>,
    pub find_episode_by_title: Handler<(i32, i32, String), Option<Episode>>,
    pub episodes_by_season: Handler<(i32, i32), Vec<Episode>>,
    pub episodes_by_scene_season: Handler<(i32, i32), Vec<Episode>>,
    pub episodes_by_series: Handler<i32, Vec<Episode>>,
    pub episodes_by_ids: Handler<Vec<i32>, Vec<Episode>>,
    pub calls: Calls<EpisodeCall>,
}

#[async_trait]
impl EpisodeFinder for FakeEpisodes {
    async fn find_episode(
        &self,
        series_id: SeriesId,
        season_number: i32,
        episode_number: i32,
    ) -> PortResult<Option<Episode>> {
        let args = (series_id.get(), season_number, episode_number);
        self.calls
            .push(EpisodeCall::FindEpisode(args.0, args.1, args.2));
        Ok(self.find_episode.call(args))
    }

    async fn find_episode_by_absolute(
        &self,
        series_id: SeriesId,
        absolute_episode_number: i32,
    ) -> PortResult<Option<Episode>> {
        self.calls.push(EpisodeCall::FindEpisodeByAbsolute(
            series_id.get(),
            absolute_episode_number,
        ));
        Ok(self
            .find_episode_by_absolute
            .call((series_id.get(), absolute_episode_number)))
    }

    async fn find_episode_by_air_date(
        &self,
        series_id: SeriesId,
        air_date: &str,
        part: Option<i32>,
    ) -> PortResult<Option<Episode>> {
        self.calls.push(EpisodeCall::FindEpisodeByAirDate(
            series_id.get(),
            air_date.to_string(),
            part,
        ));
        Ok(self
            .find_episode_by_air_date
            .call((series_id.get(), air_date.to_string(), part)))
    }

    async fn find_episodes_by_scene_numbering(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
        scene_episode_number: i32,
    ) -> PortResult<Vec<Episode>> {
        let args = (series_id.get(), scene_season_number, scene_episode_number);
        self.calls.push(EpisodeCall::FindEpisodesBySceneNumbering(
            args.0, args.1, args.2,
        ));
        Ok(self.find_episodes_by_scene_numbering.call(args))
    }

    async fn find_episodes_by_scene_absolute(
        &self,
        series_id: SeriesId,
        scene_absolute_episode_number: i32,
    ) -> PortResult<Vec<Episode>> {
        self.calls.push(EpisodeCall::FindEpisodesBySceneAbsolute(
            series_id.get(),
            scene_absolute_episode_number,
        ));
        Ok(self
            .find_episodes_by_scene_absolute
            .call((series_id.get(), scene_absolute_episode_number)))
    }

    async fn find_episode_by_title(
        &self,
        series_id: SeriesId,
        season_number: i32,
        release_title: &str,
    ) -> PortResult<Option<Episode>> {
        self.calls.push(EpisodeCall::FindEpisodeByTitle(
            series_id.get(),
            season_number,
            release_title.to_string(),
        ));
        Ok(self.find_episode_by_title.call((
            series_id.get(),
            season_number,
            release_title.to_string(),
        )))
    }

    async fn episodes_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> PortResult<Vec<Episode>> {
        self.calls.push(EpisodeCall::EpisodesBySeason(
            series_id.get(),
            season_number,
        ));
        Ok(self
            .episodes_by_season
            .call((series_id.get(), season_number)))
    }

    async fn episodes_by_scene_season(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
    ) -> PortResult<Vec<Episode>> {
        self.calls.push(EpisodeCall::EpisodesBySceneSeason(
            series_id.get(),
            scene_season_number,
        ));
        Ok(self
            .episodes_by_scene_season
            .call((series_id.get(), scene_season_number)))
    }

    async fn episodes_by_series(&self, series_id: SeriesId) -> PortResult<Vec<Episode>> {
        self.calls
            .push(EpisodeCall::EpisodesBySeries(series_id.get()));
        Ok(self.episodes_by_series.call(series_id.get()))
    }

    async fn episodes_by_ids(&self, ids: &[EpisodeId]) -> PortResult<Vec<Episode>> {
        let ids: Vec<i32> = ids.iter().map(|id| id.get()).collect();
        self.calls.push(EpisodeCall::EpisodesByIds(ids.clone()));
        Ok(self.episodes_by_ids.call(ids))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SceneCall {
    FindSceneMapping(String, String, i32),
    FindSceneMappings(String, String, i32, Vec<i32>),
    FindTvdbId(String, String, i32),
    GetSceneSeasonNumber(String, String),
}

/// `(seriesTitle, releaseTitle, tvdbId, sceneSeasonNumbers)`.
pub type FindSceneMappingsArgs = (String, String, i32, Vec<i32>);

/// A scene-mapping mock: each method is independent (no derived defaults),
/// as with Moq.
#[derive(Default)]
pub struct FakeSceneMappings {
    pub find_scene_mapping: Handler<(String, String, i32), Option<SceneMapping>>,
    pub find_scene_mappings: Handler<FindSceneMappingsArgs, BTreeMap<i32, SceneMapping>>,
    pub find_tvdb_id: Handler<(String, String, i32), Option<i32>>,
    pub get_scene_season_number: Handler<(String, String), Option<i32>>,
    pub calls: Calls<SceneCall>,
}

#[async_trait]
impl SceneMappingSource for FakeSceneMappings {
    async fn find_scene_mapping(
        &self,
        series_title: &str,
        release_title: &str,
        scene_season_number: i32,
    ) -> PortResult<Option<SceneMapping>> {
        let args = (
            series_title.to_string(),
            release_title.to_string(),
            scene_season_number,
        );
        self.calls.push(SceneCall::FindSceneMapping(
            args.0.clone(),
            args.1.clone(),
            args.2,
        ));
        Ok(self.find_scene_mapping.call(args))
    }

    async fn find_scene_mappings(
        &self,
        series_title: &str,
        release_title: &str,
        tvdb_id: i32,
        scene_season_numbers: &[i32],
    ) -> PortResult<BTreeMap<i32, SceneMapping>> {
        let args = (
            series_title.to_string(),
            release_title.to_string(),
            tvdb_id,
            scene_season_numbers.to_vec(),
        );
        self.calls.push(SceneCall::FindSceneMappings(
            args.0.clone(),
            args.1.clone(),
            args.2,
            args.3.clone(),
        ));
        Ok(self.find_scene_mappings.call(args))
    }

    async fn find_tvdb_id(
        &self,
        series_title: &str,
        release_title: &str,
        scene_season_number: i32,
    ) -> PortResult<Option<i32>> {
        let args = (
            series_title.to_string(),
            release_title.to_string(),
            scene_season_number,
        );
        self.calls.push(SceneCall::FindTvdbId(
            args.0.clone(),
            args.1.clone(),
            args.2,
        ));
        Ok(self.find_tvdb_id.call(args))
    }

    async fn get_scene_season_number(
        &self,
        series_title: &str,
        release_title: &str,
    ) -> PortResult<Option<i32>> {
        let args = (series_title.to_string(), release_title.to_string());
        self.calls.push(SceneCall::GetSceneSeasonNumber(
            args.0.clone(),
            args.1.clone(),
        ));
        Ok(self.get_scene_season_number.call(args))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IndexerCall {
    Find(i32),
    FindByName(String),
}

#[derive(Default)]
pub struct FakeIndexers {
    pub find: Handler<i32, Option<IndexerLanguageSettings>>,
    pub find_by_name: Handler<String, Option<IndexerLanguageSettings>>,
    pub calls: Calls<IndexerCall>,
}

#[async_trait]
impl IndexerSettingsLookup for FakeIndexers {
    async fn find_indexer(&self, id: IndexerId) -> PortResult<Option<IndexerLanguageSettings>> {
        self.calls.push(IndexerCall::Find(id.get()));
        Ok(self.find.call(id.get()))
    }

    async fn find_indexer_by_name(
        &self,
        name: &str,
    ) -> PortResult<Option<IndexerLanguageSettings>> {
        self.calls.push(IndexerCall::FindByName(name.to_string()));
        Ok(self.find_by_name.call(name.to_string()))
    }
}

/// The subject plus its mocks.
pub struct Fixture {
    pub series: Arc<FakeSeries>,
    pub episodes: Arc<FakeEpisodes>,
    pub scenes: Arc<FakeSceneMappings>,
    pub subject: ParsingService,
}

impl Fixture {
    pub fn new() -> Self {
        let series = Arc::new(FakeSeries::default());
        let episodes = Arc::new(FakeEpisodes::default());
        let scenes = Arc::new(FakeSceneMappings::default());
        let subject = ParsingService::new(series.clone(), episodes.clone(), scenes.clone());
        Self {
            series,
            episodes,
            scenes,
            subject,
        }
    }
}

/// `Builder<Series>.CreateNew().Build()`: every property gets its
/// sequential default (`1`, `"Title1"`, ...).
pub fn nbuilder_series() -> Series {
    nbuilder_series_n(1)
}

pub fn nbuilder_series_n(n: i32) -> Series {
    Series {
        id: SeriesId::new(n),
        tvdb_id: n,
        tv_rage_id: n,
        tv_maze_id: n,
        tmdb_id: n,
        imdb_id: Some(format!("ImdbId{n}")),
        title: format!("Title{n}"),
        clean_title: format!("CleanTitle{n}"),
        sort_title: format!("SortTitle{n}"),
        year: n,
        path: format!("Path{n}"),
        title_slug: format!("TitleSlug{n}"),
        original_title: Some(format!("OriginalTitle{n}")),
        clean_original_title: Some(format!("CleanOriginalTitle{n}")),
        season_type: Some(format!("SeasonType{n}")),
        ..Default::default()
    }
}

/// `Builder<Episode>` item number `n` (1-based).
pub fn nbuilder_episode(n: i32) -> Episode {
    Episode {
        id: EpisodeId::new(n),
        series_id: SeriesId::new(n),
        tvdb_id: n,
        season_number: n,
        episode_number: n,
        title: format!("Title{n}"),
        air_date: Some(format!("AirDate{n}")),
        absolute_episode_number: Some(n),
        scene_absolute_episode_number: Some(n),
        scene_season_number: Some(n),
        scene_episode_number: Some(n),
        aired_after_season_number: Some(n),
        aired_before_season_number: Some(n),
        aired_before_episode_number: Some(n),
        runtime: n,
        ..Default::default()
    }
}

/// `Builder<Episode>.CreateListOfSize(count).Build()`.
pub fn nbuilder_episodes(count: i32) -> Vec<Episode> {
    (1..=count).map(nbuilder_episode).collect()
}

/// `DateTime.Today.AddDays(days).ToString(Episode.AIR_DATE_FORMAT)`.
pub fn air_date(days: i64) -> String {
    (Local::now().date_naive() + chrono::Duration::days(days))
        .format("%Y-%m-%d")
        .to_string()
}

/// `SingleEpisodeSearchCriteria` for the first episode.
pub fn single_episode_criteria(series: &Series, episodes: &[Episode]) -> SearchCriteria {
    let first = episodes.first().cloned().unwrap_or_default();
    SearchCriteria {
        series: series.clone(),
        episodes: episodes.to_vec(),
        ..SearchCriteria::single_episode(first.season_number, first.episode_number)
    }
}
