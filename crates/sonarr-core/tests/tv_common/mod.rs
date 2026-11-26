//! Shared builders for the `tv_*` tests (in place of upstream's NBuilder /
//! Moq setup).

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::{Episode, Season, Series};
use sonarr_core::tv::memory::{
    FixedAutoTagger, MemoryEpisodeStore, MemorySeriesStore, RecordingCommandQueue,
    RecordingEventSink, StaticRootFolders,
};
use sonarr_core::tv::path_builder::SeriesPathBuilder;
use sonarr_core::tv::ports::SeriesFolderNamer;
use sonarr_core::tv::series_service::SeriesService;
use sonarr_metadata::{
    MetadataError, RemoteEpisode, RemoteSeason, RemoteSeries, SeriesInfo, SeriesMetadataSource,
};

pub fn now() -> DateTime<Utc> {
    Utc::now()
}

pub fn fixed_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 6, 15, 12, 0, 0)
        .single()
        .unwrap_or_default()
}

/// NBuilder-style episode `i` (1-based): sequential numbers and titles.
pub fn episode(i: i32) -> Episode {
    Episode {
        id: EpisodeId::new(i),
        series_id: SeriesId::new(1),
        tvdb_id: i,
        season_number: i,
        episode_number: i,
        absolute_episode_number: Some(i),
        title: format!("Title{i}"),
        air_date: Some(format!("AirDate{i}")),
        air_date_utc: Some(now() + Duration::days(i64::from(i))),
        runtime: i,
        ..Default::default()
    }
}

/// NBuilder-style `CreateListOfSize(n)`.
pub fn episodes(n: i32) -> Vec<Episode> {
    (1..=n).map(episode).collect()
}

pub fn season(number: i32, monitored: bool) -> Season {
    Season {
        season_number: number,
        monitored,
        ..Default::default()
    }
}

/// NBuilder-style `Builder<Series>.CreateNew()`.
pub fn series() -> Series {
    Series {
        id: SeriesId::new(1),
        tvdb_id: 1,
        tv_rage_id: 1,
        tv_maze_id: 1,
        tmdb_id: 1,
        title: "Title1".into(),
        clean_title: "title1".into(),
        sort_title: "title1".into(),
        runtime: 30,
        path: "/C/Test/TV/Title1".into(),
        title_slug: "title1".into(),
        ..Default::default()
    }
}

/// A Game of Thrones–like series: 8 seasons of aired episodes (offline
/// stand-in for upstream's live SkyHook fixture, specials removed).
pub fn got_series() -> Series {
    Series {
        id: SeriesId::new(1),
        tvdb_id: 121361,
        title: "Game of Thrones".into(),
        runtime: 60,
        seasons: (1..=8).map(|n| season(n, true)).collect(),
        status: sonarr_core::models::SeriesStatus::Ended,
        first_aired: Utc.with_ymd_and_hms(2011, 4, 17, 0, 0, 0).single(),
        ..Default::default()
    }
}

pub fn got_episodes() -> Vec<Episode> {
    let counts = [10, 10, 10, 10, 10, 10, 7, 6];
    let mut out = Vec::new();
    let mut day = Utc
        .with_ymd_and_hms(2011, 4, 18, 1, 0, 0)
        .single()
        .unwrap_or_default();
    let mut tvdb = 1000;
    for (s, count) in counts.iter().enumerate() {
        for e in 1..=*count {
            tvdb += 1;
            out.push(Episode {
                series_id: SeriesId::new(1),
                tvdb_id: tvdb,
                season_number: i32::try_from(s).unwrap_or(0) + 1,
                episode_number: e,
                title: format!("Episode {tvdb}"),
                air_date: Some(day.format("%Y-%m-%d").to_string()),
                air_date_utc: Some(day),
                runtime: 60,
                ..Default::default()
            });
            day += Duration::days(7);
        }
        day += Duration::days(300);
    }
    out
}

pub fn remote_series(tvdb_id: i32, title: &str, seasons: &[i32]) -> RemoteSeries {
    RemoteSeries {
        tvdb_id,
        tv_rage_id: 0,
        tv_maze_id: 0,
        tmdb_id: 0,
        imdb_id: None,
        mal_ids: Vec::new(),
        ani_list_ids: Vec::new(),
        title: title.into(),
        original_title: None,
        original_language: None,
        first_aired: None,
        year: 0,
        last_aired: None,
        overview: None,
        runtime: 0,
        network: None,
        air_time: None,
        title_slug: Some(title.to_lowercase().replace(' ', "-")),
        status: sonarr_metadata::SeriesStatus::Continuing,
        ratings: sonarr_metadata::Ratings::default(),
        genres: Vec::new(),
        original_country: None,
        certification: None,
        series_type: sonarr_metadata::SeriesType::Standard,
        actors: Vec::new(),
        seasons: seasons
            .iter()
            .map(|n| RemoteSeason {
                season_number: *n,
                title: None,
                images: Vec::new(),
                monitored: *n != 0,
            })
            .collect(),
        images: Vec::new(),
        monitored: true,
        season_types: Vec::new(),
        translations: Vec::new(),
    }
}

pub fn remote_episode(season: i32, episode: i32) -> RemoteEpisode {
    RemoteEpisode {
        tvdb_id: season * 100 + episode,
        season_number: season,
        episode_number: episode,
        absolute_episode_number: None,
        aired_after_season_number: None,
        aired_before_season_number: None,
        aired_before_episode_number: None,
        title: Some(format!("S{season}E{episode}")),
        overview: None,
        air_date: None,
        air_date_utc: None,
        runtime: 30,
        finale_type: None,
        ratings: sonarr_metadata::Ratings::default(),
        images: Vec::new(),
    }
}

/// What the fake metadata source answers.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum MetadataAnswer {
    Info(SeriesInfo),
    NotFound,
    Unavailable,
}

/// Fake `SeriesMetadataSource` recording its calls.
#[derive(Debug)]
pub struct FakeMetadata {
    pub answer: Mutex<MetadataAnswer>,
    pub calls: Mutex<Vec<(i32, String, String)>>,
}

impl FakeMetadata {
    pub fn new(answer: MetadataAnswer) -> Self {
        Self {
            answer: Mutex::new(answer),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<(i32, String, String)> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl SeriesMetadataSource for FakeMetadata {
    async fn get_series_info(
        &self,
        tvdb_id: i32,
        language: &str,
        season_type: &str,
    ) -> sonarr_metadata::Result<SeriesInfo> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push((tvdb_id, language.to_string(), season_type.to_string()));
        }
        let answer = self
            .answer
            .lock()
            .map(|a| a.clone())
            .unwrap_or(MetadataAnswer::Unavailable);
        match answer {
            MetadataAnswer::Info(info) => Ok(info),
            MetadataAnswer::NotFound => Err(MetadataError::SeriesNotFound { tvdb_id }),
            MetadataAnswer::Unavailable => Err(MetadataError::Unavailable("io".into())),
        }
    }

    async fn search_for_new_series(
        &self,
        _term: &str,
        _language: &str,
    ) -> sonarr_metadata::Result<Vec<RemoteSeries>> {
        Ok(Vec::new())
    }
}

/// A folder namer using the series title.
pub fn title_namer() -> Arc<dyn SeriesFolderNamer> {
    Arc::new(|s: &Series| s.title.clone())
}

/// All the in-memory ports wired into a `SeriesService`.
pub struct Harness {
    pub series: Arc<MemorySeriesStore>,
    pub episodes: Arc<MemoryEpisodeStore>,
    pub tagger: Arc<FixedAutoTagger>,
    pub commands: Arc<RecordingCommandQueue>,
    pub events: Arc<RecordingEventSink>,
    pub roots: Arc<StaticRootFolders>,
    pub service: Arc<SeriesService>,
}

impl Harness {
    pub fn new(series: Vec<Series>, episodes: Vec<Episode>) -> Self {
        Self::with_commands(series, episodes, RecordingCommandQueue::new())
    }

    pub fn with_commands(
        series: Vec<Series>,
        episodes: Vec<Episode>,
        commands: RecordingCommandQueue,
    ) -> Self {
        Self::build(series, episodes, commands, StaticRootFolders::default())
    }

    pub fn build(
        series: Vec<Series>,
        episodes: Vec<Episode>,
        commands: RecordingCommandQueue,
        roots: StaticRootFolders,
    ) -> Self {
        let series = Arc::new(MemorySeriesStore::with(series));
        let episodes = Arc::new(MemoryEpisodeStore::with(episodes));
        let tagger = Arc::new(FixedAutoTagger::new());
        let commands = Arc::new(commands);
        let events = Arc::new(RecordingEventSink::new());
        let roots = Arc::new(roots);
        let service = Arc::new(SeriesService {
            series: series.clone(),
            episodes: episodes.clone(),
            tagger: tagger.clone(),
            commands: commands.clone(),
            events: events.clone(),
            path_builder: SeriesPathBuilder::new(title_namer(), roots.clone()),
        });
        Self {
            series,
            episodes,
            tagger,
            commands,
            events,
            roots,
            service,
        }
    }
}
