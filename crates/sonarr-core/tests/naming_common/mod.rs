//! Shared fixtures for the naming tests, mirroring upstream's NBuilder
//! defaults (`Builder<T>.CreateNew()` fills ints with 1 and strings with
//! `"<Property>1"`).

#![allow(dead_code)]

use sonarr_core::models::{CustomFormat, Episode, EpisodeFile, NamingConfig, Series, SeriesType};
use sonarr_core::naming::FileNameBuilder;
use sonarr_core::{Quality, QualityModel};

/// `Builder<Series>.CreateNew().With(s => s.Title = title).Build()`.
pub fn nb_series(title: &str) -> Series {
    Series {
        id: 1.into(),
        tvdb_id: 1,
        tv_rage_id: 1,
        tv_maze_id: 1,
        imdb_id: Some("ImdbId1".into()),
        tmdb_id: 1,
        title: title.into(),
        clean_title: "CleanTitle1".into(),
        sort_title: "SortTitle1".into(),
        overview: Some("Overview1".into()),
        air_time: Some("AirTime1".into()),
        runtime: 1,
        network: Some("Network1".into()),
        title_slug: "TitleSlug1".into(),
        path: "Path1".into(),
        year: 1,
        series_type: SeriesType::Standard,
        ..Default::default()
    }
}

/// `new Series { Title = title }`.
pub fn plain_series(title: &str) -> Series {
    Series {
        title: title.into(),
        ..Default::default()
    }
}

/// `Builder<Episode>.CreateNew()` with title and numbers set.
pub fn nb_episode(title: &str, season: i32, episode: i32, absolute: Option<i32>) -> Episode {
    Episode {
        id: 1.into(),
        series_id: 1.into(),
        tvdb_id: 1,
        episode_file_id: 1.into(),
        season_number: season,
        episode_number: episode,
        title: title.into(),
        air_date: Some("AirDate1".into()),
        overview: Some("Overview1".into()),
        absolute_episode_number: absolute,
        ..Default::default()
    }
}

/// `new EpisodeFile { Quality = new QualityModel(Quality.HDTV720p), ReleaseGroup = "SonarrTest" }`.
pub fn hdtv720_file() -> EpisodeFile {
    EpisodeFile {
        quality: QualityModel::from(Quality::HDTV_720P),
        release_group: Some("SonarrTest".into()),
        ..Default::default()
    }
}

/// `NamingConfig.Default` with `RenameEpisodes = true`.
pub fn renaming_config() -> NamingConfig {
    NamingConfig {
        rename_episodes: true,
        ..Default::default()
    }
}

/// `Subject.BuildFileName(episodes, series, episodeFile)`.
pub fn build(
    config: &NamingConfig,
    episodes: &[Episode],
    series: &Series,
    file: &EpisodeFile,
) -> String {
    build_full(config, episodes, series, file, "", &[])
}

/// `Subject.BuildFileName(...)` with extension and custom formats.
pub fn build_full(
    config: &NamingConfig,
    episodes: &[Episode],
    series: &Series,
    file: &EpisodeFile,
    extension: &str,
    custom_formats: &[CustomFormat],
) -> String {
    FileNameBuilder::new(config)
        .build_file_name(episodes, series, file, extension, custom_formats)
        .expect("file name builds")
}
