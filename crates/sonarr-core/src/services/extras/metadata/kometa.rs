//! Upstream `Consumers/Kometa/KometaMetadata.cs` (v4): deprecated, writes
//! nothing, but still recognises the files Kometa (Plex Meta Manager)
//! users have (`poster.jpg`, `Season##.jpg`, `S##E##.jpg`) so they are
//! tracked, renamed with their episode file and cleaned up.

use std::sync::LazyLock;

use regex::Regex;

use super::{
    ConsumerContext, ImageFileResult, MetadataConsumer, MetadataFileResult, SeriesMetadataReason,
};
use crate::disk::path_ext::{combine, get_file_name, get_relative_path};
use crate::disk::DiskProvider;
use crate::models::{EpisodeFile, Season, Series};
use crate::services::extras::files::{MetadataFile, MetadataType};
use crate::services::extras::FileWithEpisodes;

static SERIES_IMAGES: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^(?P<type>poster)\.(?:png|jpg)").ok());
static SEASON_IMAGES: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^Season(?P<season>\d{2,})\.(?:png|jpg)").ok());
static EPISODE_IMAGE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^S(?P<season>\d{2,})E(?P<episode>\d{2,})\.(?:png|jpg)").ok());

fn matches(re: &LazyLock<Option<Regex>>, name: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(name))
}

/// The Kometa consumer (its only setting, `deprecated`, is hidden).
#[derive(Debug, Clone, Copy, Default)]
pub struct KometaMetadata;

impl KometaMetadata {
    /// `S{season:00}E{first episode:00}.jpg` in the series folder.
    fn episode_image_filename(
        series: &Series,
        episode_file: &EpisodeFile,
        episode_number: Option<i32>,
    ) -> String {
        let episode = episode_number
            .map(|n| format!("{n:02}"))
            .unwrap_or_default();
        combine(
            &series.path,
            &format!("S{:02}E{episode}.jpg", episode_file.season_number),
        )
    }
}

impl MetadataConsumer for KometaMetadata {
    fn implementation(&self) -> &'static str {
        "KometaMetadata"
    }

    fn filename_after_move(
        &self,
        series: &Series,
        episode_file: &EpisodeFile,
        metadata_file: &MetadataFile,
    ) -> String {
        if metadata_file.metadata_type == MetadataType::EpisodeImage {
            return Self::episode_image_filename(series, episode_file, None);
        }
        tracing::debug!(
            "Unknown episode file metadata: {}",
            metadata_file.relative_path
        );
        combine(&series.path, &metadata_file.relative_path)
    }

    fn filename_after_move_with_episodes(
        &self,
        series: &Series,
        file: &FileWithEpisodes,
        metadata_file: &MetadataFile,
    ) -> String {
        if metadata_file.metadata_type == MetadataType::EpisodeImage {
            let first = file.episodes.first().map(|e| e.episode_number);
            return Self::episode_image_filename(series, &file.file, first);
        }
        self.filename_after_move(series, &file.file, metadata_file)
    }

    fn find_metadata_file(
        &self,
        _disk: &dyn DiskProvider,
        series: &Series,
        path: &str,
    ) -> Option<MetadataFile> {
        let filename = get_file_name(path);
        if filename.is_empty() {
            return None;
        }
        let mut metadata = MetadataFile {
            series_id: series.id,
            consumer: self.implementation().to_string(),
            relative_path: get_relative_path(&series.path, path).ok()?,
            ..Default::default()
        };

        if matches(&SERIES_IMAGES, filename) {
            metadata.metadata_type = MetadataType::SeriesImage;
            return Some(metadata);
        }

        if let Some(caps) = SEASON_IMAGES.as_ref().and_then(|r| r.captures(filename)) {
            metadata.metadata_type = MetadataType::SeasonImage;
            metadata.season_number = Some(caps["season"].parse().ok()?);
            return Some(metadata);
        }

        if matches(&EPISODE_IMAGE, filename) {
            metadata.metadata_type = MetadataType::EpisodeImage;
            return Some(metadata);
        }

        None
    }

    fn series_metadata(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        _reason: SeriesMetadataReason,
    ) -> Option<MetadataFileResult> {
        None
    }

    fn episode_metadata(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        _file: &FileWithEpisodes,
    ) -> Option<MetadataFileResult> {
        None
    }

    fn series_images(&self, _cx: &ConsumerContext, _series: &Series) -> Vec<ImageFileResult> {
        Vec::new()
    }

    fn season_images(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        _season: &Season,
    ) -> Vec<ImageFileResult> {
        Vec::new()
    }

    fn episode_images(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        _file: &FileWithEpisodes,
    ) -> Vec<ImageFileResult> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::LocalDiskProvider;
    use crate::models::Episode;

    fn series() -> Series {
        Series {
            path: "/tv/The Series".into(),
            ..Default::default()
        }
    }

    fn find(name: &str) -> Option<MetadataFile> {
        let disk = LocalDiskProvider::new();
        KometaMetadata.find_metadata_file(&disk, &series(), &format!("/tv/The Series/{name}"))
    }

    #[test]
    fn recognises_kometa_files() {
        let poster = find("poster.jpg").unwrap();
        assert_eq!(poster.metadata_type, MetadataType::SeriesImage);
        assert_eq!(poster.consumer, "KometaMetadata");
        assert_eq!(poster.relative_path, "poster.jpg");
        assert_eq!(
            find("POSTER.png").unwrap().metadata_type,
            MetadataType::SeriesImage
        );

        let season = find("Season01.jpg").unwrap();
        assert_eq!(season.metadata_type, MetadataType::SeasonImage);
        assert_eq!(season.season_number, Some(1));
        assert_eq!(find("Season2024.png").unwrap().season_number, Some(2024));
        assert!(find("Season1.jpg").is_none());

        let episode = find("S01E02.jpg").unwrap();
        assert_eq!(episode.metadata_type, MetadataType::EpisodeImage);
        assert!(find("fanart.jpg").is_none());
        assert!(find("S01E02.nfo").is_none());
    }

    #[test]
    fn episode_images_move_to_the_first_episode_name() {
        let file = FileWithEpisodes {
            file: EpisodeFile {
                season_number: 3,
                relative_path: "Season 3/x.mkv".into(),
                ..Default::default()
            },
            episodes: vec![
                Episode {
                    episode_number: 7,
                    ..Default::default()
                },
                Episode {
                    episode_number: 8,
                    ..Default::default()
                },
            ],
        };
        let image = MetadataFile {
            metadata_type: MetadataType::EpisodeImage,
            relative_path: "S03E06.jpg".into(),
            ..Default::default()
        };
        assert_eq!(
            KometaMetadata.filename_after_move_with_episodes(&series(), &file, &image),
            "/tv/The Series/S03E07.jpg"
        );
        let other = MetadataFile {
            metadata_type: MetadataType::SeriesImage,
            relative_path: "poster.jpg".into(),
            ..Default::default()
        };
        assert_eq!(
            KometaMetadata.filename_after_move_with_episodes(&series(), &file, &other),
            "/tv/The Series/poster.jpg"
        );
    }
}
