//! Sample file and folder names for the naming settings UI: upstream
//! `Organizer/FileNameSampleService.cs` and `SampleResult.cs`.

use sonarr_parser::{Quality, QualityModel, Revision};

use super::builder::FileNameBuilder;
use crate::models::{
    CustomFormat, Episode, EpisodeFile, MediaInfo, MediaInfoAudioStream, MediaInfoSubtitleStream,
    NamingConfig, Season, Series, SeriesType,
};

/// A sample file name with the data it was built from (upstream
/// `SampleResult`).
#[derive(Debug, Clone, PartialEq)]
pub struct SampleResult {
    pub file_name: String,
    pub series: Series,
    pub episodes: Vec<Episode>,
    pub episode_file: EpisodeFile,
}

/// Builds sample names from fixed example data (upstream
/// `FileNameSampleService`).
#[derive(Debug, Clone)]
pub struct FileNameSampleService {
    standard_series: Series,
    daily_series: Series,
    anime_series: Series,
    single_episode: Vec<Episode>,
    multi_episodes: Vec<Episode>,
    single_episode_file: EpisodeFile,
    multi_episode_file: EpisodeFile,
    daily_episode_file: EpisodeFile,
    anime_episode_file: EpisodeFile,
    anime_multi_episode_file: EpisodeFile,
    custom_formats: Vec<CustomFormat>,
}

impl Default for FileNameSampleService {
    fn default() -> Self {
        Self::new()
    }
}

fn sample_series(series_type: SeriesType) -> Series {
    Series {
        series_type,
        title: "The Series Title's!".into(),
        year: 2010,
        imdb_id: Some("tt12345".into()),
        tvdb_id: 12345,
        tv_maze_id: 54321,
        tmdb_id: 11223,
        seasons: vec![Season {
            season_number: 1,
            title: Some("Part 1".into()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn sample_episode(number: i32, air_date: Option<&str>) -> Episode {
    Episode {
        season_number: 1,
        episode_number: number,
        title: format!("Episode Title ({number})"),
        air_date: air_date.map(str::to_string),
        absolute_episode_number: Some(number),
        ..Default::default()
    }
}

fn sample_media_info(colour_primaries: &str, language: &str, subtitles: &[&str]) -> MediaInfo {
    MediaInfo {
        video_format: Some("AVC".into()),
        video_bit_depth: 10,
        video_colour_primaries: Some(colour_primaries.into()),
        video_transfer_characteristics: Some("HLG".into()),
        audio_streams: vec![MediaInfoAudioStream {
            language: Some(language.into()),
            format: Some("dts".into()),
            channels: 6,
            channel_positions: Some("5.1".into()),
            ..Default::default()
        }],
        subtitle_streams: subtitles
            .iter()
            .map(|l| MediaInfoSubtitleStream {
                language: Some((*l).into()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn sample_file(relative_path: &str, media_info: &MediaInfo) -> EpisodeFile {
    EpisodeFile {
        quality: QualityModel::new(Quality::WEBDL_1080P, Revision::new(2, 0, false)),
        relative_path: relative_path.into(),
        scene_name: Some(
            relative_path
                .strip_suffix(".mkv")
                .unwrap_or(relative_path)
                .to_string(),
        ),
        release_group: Some("RlsGrp".into()),
        media_info: Some(media_info.clone()),
        ..Default::default()
    }
}

impl FileNameSampleService {
    /// The sample data upstream uses.
    pub fn new() -> Self {
        let episode1 = sample_episode(1, Some("2013-10-30"));
        let episode2 = sample_episode(2, None);
        let episode3 = sample_episode(3, None);

        let media_info = sample_media_info("bt2020", "ger", &["eng", "ger"]);
        let media_info_anime = sample_media_info("BT.2020", "jpn", &["jpn", "eng"]);

        Self {
            standard_series: sample_series(SeriesType::Standard),
            daily_series: sample_series(SeriesType::Daily),
            anime_series: sample_series(SeriesType::Anime),
            single_episode: vec![episode1.clone()],
            multi_episodes: vec![episode1, episode2, episode3],
            single_episode_file: sample_file(
                "The.Series.Title's!.S01E01.1080p.WEBDL.x264-EVOLVE.mkv",
                &media_info,
            ),
            multi_episode_file: sample_file(
                "The.Series.Title's!.S01E01-E03.1080p.WEBDL.x264-EVOLVE.mkv",
                &media_info,
            ),
            daily_episode_file: sample_file(
                "The.Series.Title's!.2013.10.30.1080p.WEBDL.x264-EVOLVE.mkv",
                &media_info,
            ),
            anime_episode_file: sample_file(
                "[RlsGroup] The Series Title's! - 001 [1080P].mkv",
                &media_info_anime,
            ),
            anime_multi_episode_file: sample_file(
                "[RlsGroup] The Series Title's! - 001 - 103 [1080p].mkv",
                &media_info_anime,
            ),
            custom_formats: vec![
                CustomFormat {
                    name: "Surround Sound".into(),
                    include_custom_format_when_renaming: true,
                    ..Default::default()
                },
                CustomFormat {
                    name: "x264".into(),
                    include_custom_format_when_renaming: true,
                    ..Default::default()
                },
            ],
        }
    }

    fn sample(
        &self,
        config: &NamingConfig,
        episodes: &[Episode],
        series: &Series,
        episode_file: &EpisodeFile,
    ) -> SampleResult {
        let file_name = FileNameBuilder::new(config)
            .build_file_name(episodes, series, episode_file, "", &self.custom_formats)
            .unwrap_or_default();

        SampleResult {
            file_name,
            series: series.clone(),
            episodes: episodes.to_vec(),
            episode_file: episode_file.clone(),
        }
    }

    /// Upstream `GetStandardSample`.
    pub fn standard_sample(&self, config: &NamingConfig) -> SampleResult {
        self.sample(
            config,
            &self.single_episode,
            &self.standard_series,
            &self.single_episode_file,
        )
    }

    /// Upstream `GetMultiEpisodeSample`.
    pub fn multi_episode_sample(&self, config: &NamingConfig) -> SampleResult {
        self.sample(
            config,
            &self.multi_episodes,
            &self.standard_series,
            &self.multi_episode_file,
        )
    }

    /// Upstream `GetDailySample`.
    pub fn daily_sample(&self, config: &NamingConfig) -> SampleResult {
        self.sample(
            config,
            &self.single_episode,
            &self.daily_series,
            &self.daily_episode_file,
        )
    }

    /// Upstream `GetAnimeSample`.
    pub fn anime_sample(&self, config: &NamingConfig) -> SampleResult {
        self.sample(
            config,
            &self.single_episode,
            &self.anime_series,
            &self.anime_episode_file,
        )
    }

    /// Upstream `GetAnimeMultiEpisodeSample`.
    pub fn anime_multi_episode_sample(&self, config: &NamingConfig) -> SampleResult {
        self.sample(
            config,
            &self.multi_episodes,
            &self.anime_series,
            &self.anime_multi_episode_file,
        )
    }

    /// Upstream `GetSeriesFolderSample`.
    pub fn series_folder_sample(&self, config: &NamingConfig) -> String {
        FileNameBuilder::new(config).get_series_folder(&self.standard_series)
    }

    /// Upstream `GetSeasonFolderSample`.
    pub fn season_folder_sample(&self, config: &NamingConfig) -> String {
        let season = self.single_episode.first().map_or(1, |e| e.season_number);
        FileNameBuilder::new(config).get_season_folder(&self.standard_series, season)
    }

    /// Upstream `GetSpecialsFolderSample`.
    pub fn specials_folder_sample(&self, config: &NamingConfig) -> String {
        FileNameBuilder::new(config).get_season_folder(&self.standard_series, 0)
    }
}
