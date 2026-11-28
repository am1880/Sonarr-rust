//! Upstream v4 `Consumers/Kometa/KometaMetadata.cs`: deprecated, it writes
//! nothing any more, but still claims existing Kometa files (`poster.jpg`,
//! `Season##.jpg`, `S##E##.jpg`) so they are tracked as metadata instead of
//! being imported as other extra files, and renames episode images with
//! their episode file.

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

fn matches(re: &LazyLock<Option<Regex>>, s: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(s))
}

/// The Kometa consumer (no settings besides a hidden `deprecated` flag).
#[derive(Debug, Clone, Default)]
pub struct KometaMetadata;

impl MetadataConsumer for KometaMetadata {
    fn implementation(&self) -> &'static str {
        "KometaMetadata"
    }

    /// Upstream: `S{season:00}E{firstEpisode:00}.jpg` in the series folder
    /// for episode images. The episode numbers are those in the existing
    /// image's own name: the importer linked it to the file of exactly that
    /// episode, so they are the file's season and first episode.
    fn filename_after_move(
        &self,
        series: &Series,
        episode_file: &EpisodeFile,
        metadata_file: &MetadataFile,
    ) -> String {
        if metadata_file.metadata_type == MetadataType::EpisodeImage {
            let name = get_file_name(&metadata_file.relative_path);
            let episode = EPISODE_IMAGE
                .as_ref()
                .and_then(|r| r.captures(name))
                .and_then(|c| c.name("episode")?.as_str().parse::<i32>().ok());
            if let Some(episode) = episode {
                return combine(
                    &series.path,
                    &format!("S{:02}E{episode:02}.jpg", episode_file.season_number),
                );
            }
        }
        tracing::debug!(
            "Unknown episode file metadata: {}",
            metadata_file.relative_path
        );
        combine(&series.path, &metadata_file.relative_path)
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
            metadata.season_number = Some(caps.name("season")?.as_str().parse().ok()?);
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

    fn series() -> Series {
        Series {
            path: "/tv/Show".into(),
            ..Series::default()
        }
    }

    #[test]
    fn claims_kometa_images_only() {
        let k = KometaMetadata;
        let disk = LocalDiskProvider::new();
        let s = series();
        let find = |p: &str| k.find_metadata_file(&disk, &s, p);
        assert_eq!(
            find("/tv/Show/poster.jpg").unwrap().metadata_type,
            MetadataType::SeriesImage
        );
        let season = find("/tv/Show/Season01.png").unwrap();
        assert_eq!(season.metadata_type, MetadataType::SeasonImage);
        assert_eq!(season.season_number, Some(1));
        assert_eq!(
            find("/tv/Show/S01E02.jpg").unwrap().metadata_type,
            MetadataType::EpisodeImage
        );
        assert!(find("/tv/Show/fanart.jpg").is_none());
        assert!(find("/tv/Show/Season 1/Show - S01E02-thumb.jpg").is_none());
    }

    #[test]
    fn episode_image_follows_its_file_and_writes_nothing() {
        let k = KometaMetadata;
        let s = series();
        let file = EpisodeFile {
            season_number: 2,
            relative_path: "Season 2/Show - S02E05.mkv".into(),
            ..EpisodeFile::default()
        };
        let image = MetadataFile {
            relative_path: "S01E05.jpg".into(),
            metadata_type: MetadataType::EpisodeImage,
            ..Default::default()
        };
        assert_eq!(
            k.filename_after_move(&s, &file, &image),
            "/tv/Show/S02E05.jpg"
        );
        let other = MetadataFile {
            relative_path: "poster.jpg".into(),
            metadata_type: MetadataType::SeriesImage,
            ..Default::default()
        };
        assert_eq!(
            k.filename_after_move(&s, &file, &other),
            "/tv/Show/poster.jpg"
        );
    }
}
