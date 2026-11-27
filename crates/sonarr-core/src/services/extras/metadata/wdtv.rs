//! Upstream `Consumers/Wdtv/WdtvMetadata.cs`: `<episode>.xml`,
//! `folder.jpg` (series and season folders) and `<episode>.metathumb`.

use serde_json::Value;

use super::roksbox::{
    poster_or_first, screenshot, season_folders, season_of_folder, SimpleSettings, SEASON_FOLDER,
};
use super::xml::Element;
use super::{
    change_extension, ConsumerContext, ImageFileResult, MetadataConsumer, MetadataFileResult,
    SeriesMetadataReason,
};
use crate::disk::path_ext::{
    combine, get_extension, get_file_name, get_parent_name, get_relative_path,
};
use crate::disk::DiskProvider;
use crate::models::{Season, Series};
use crate::services::extras::files::{MetadataFile, MetadataType};
use crate::services::extras::FileWithEpisodes;

/// The WDTV consumer.
#[derive(Debug, Clone)]
pub struct WdtvMetadata {
    pub settings: SimpleSettings,
}

impl WdtvMetadata {
    pub fn from_settings(v: &Value) -> Self {
        Self {
            settings: SimpleSettings::from_settings(v),
        }
    }

    /// The episode `.xml` contents.
    pub fn episode_xml(series: &Series, file: &FileWithEpisodes) -> String {
        let mut parts = Vec::new();
        for episode in &file.episodes {
            let mut details = Element::new("details");
            details.add("id", series.id.get());
            details.add(
                "title",
                format!(
                    "{} - {}x{:02} - {}",
                    series.title, episode.season_number, episode.episode_number, episode.title
                ),
            );
            details.add("series_name", series.title.as_str());
            details.add("episode_name", episode.title.as_str());
            details.add("season_number", format!("{:02}", episode.season_number));
            details.add("episode_number", format!("{:02}", episode.episode_number));
            details.add("firstaired", episode.air_date.clone());
            details.add("genre", series.genres.join(" / "));
            let actors: Vec<String> = series
                .actors
                .iter()
                .map(|c| format!("{} - {}", c.name, c.character.as_deref().unwrap_or("")))
                .collect();
            details.add("actor", actors.join(" / "));
            details.add("overview", episode.overview.clone());
            parts.push(details.to_xml());
        }
        parts.join("\n").trim_matches('\n').to_string()
    }
}

fn episode_metadata_filename(path: &str) -> String {
    change_extension(path, "xml")
}

fn episode_image_filename(path: &str) -> String {
    change_extension(path, "metathumb")
}

impl MetadataConsumer for WdtvMetadata {
    fn implementation(&self) -> &'static str {
        "WdtvMetadata"
    }

    fn filename_after_move(
        &self,
        series: &Series,
        episode_file: &crate::models::EpisodeFile,
        metadata_file: &MetadataFile,
    ) -> String {
        let episode_file_path = combine(&series.path, &episode_file.relative_path);
        match metadata_file.metadata_type {
            MetadataType::EpisodeImage => episode_image_filename(&episode_file_path),
            MetadataType::EpisodeMetadata => episode_metadata_filename(&episode_file_path),
            _ => {
                tracing::debug!(
                    "Unknown episode file metadata: {}",
                    metadata_file.relative_path
                );
                combine(&series.path, &metadata_file.relative_path)
            }
        }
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

        // Series and season images are both named folder.jpg, only season ones sit in season folders
        if filename.eq_ignore_ascii_case("folder.jpg") {
            let parent = get_parent_name(path).unwrap_or_default();
            if SEASON_FOLDER.as_ref().is_some_and(|r| r.is_match(&parent)) {
                metadata.metadata_type = MetadataType::SeasonImage;
                metadata.season_number = Some(season_of_folder(&parent)?);
                return Some(metadata);
            }
            metadata.metadata_type = MetadataType::SeriesImage;
            return Some(metadata);
        }

        let parsed = sonarr_parser::title::parse_title(filename)?;
        if parsed.full_season {
            return None;
        }
        match get_extension(filename).to_lowercase().as_str() {
            ".xml" => {
                metadata.metadata_type = MetadataType::EpisodeMetadata;
                Some(metadata)
            }
            ".metathumb" => {
                metadata.metadata_type = MetadataType::EpisodeImage;
                Some(metadata)
            }
            _ => None,
        }
    }

    fn series_metadata(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        _reason: SeriesMetadataReason,
    ) -> Option<MetadataFileResult> {
        // Series metadata is not supported
        None
    }

    fn episode_metadata(
        &self,
        _cx: &ConsumerContext,
        series: &Series,
        file: &FileWithEpisodes,
    ) -> Option<MetadataFileResult> {
        if !self.settings.episode_metadata {
            return None;
        }
        tracing::debug!(
            "Generating Episode Metadata for: {}",
            combine(&series.path, &file.file.relative_path)
        );
        Some(MetadataFileResult {
            relative_path: episode_metadata_filename(&file.file.relative_path),
            contents: Self::episode_xml(series, file),
        })
    }

    fn series_images(&self, cx: &ConsumerContext, series: &Series) -> Vec<ImageFileResult> {
        if !self.settings.series_images {
            return Vec::new();
        }
        // Because we only support one image, attempt to get the Poster type, then if that fails grab the first
        let Some(image) = poster_or_first(&series.images) else {
            tracing::trace!(
                "Failed to find suitable Series image for series {}.",
                series.title
            );
            return Vec::new();
        };
        let source = cx.cover_path(series, image.cover_type);
        vec![ImageFileResult {
            relative_path: format!("folder{}", get_extension(&source)),
            url: source,
        }]
    }

    fn season_images(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        season: &Season,
    ) -> Vec<ImageFileResult> {
        if !self.settings.season_images {
            return Vec::new();
        }
        let folders = season_folders(cx.disk.as_ref(), series);
        // Work out the path to this season - if we don't have a matching path then skip this season.
        let Some(season_folder) = folders.get(&season.season_number) else {
            tracing::trace!(
                "Failed to find season folder for series {}, season {}.",
                series.title,
                season.season_number
            );
            return Vec::new();
        };
        // WDTV only supports one season image, so first of all try for poster otherwise just use whatever is first in the collection
        let Some(url) = poster_or_first(&season.images).and_then(|i| i.remote_url.clone()) else {
            tracing::trace!(
                "Failed to find suitable season image for series {}, season {}.",
                series.title,
                season.season_number
            );
            return Vec::new();
        };
        // Upstream stores this absolute; it is kept relative to the series
        // folder like every other metadata path.
        let Ok(path) = get_relative_path(&series.path, &combine(season_folder, "folder.jpg"))
        else {
            return Vec::new();
        };
        vec![ImageFileResult {
            relative_path: path,
            url,
        }]
    }

    fn episode_images(
        &self,
        _cx: &ConsumerContext,
        _series: &Series,
        file: &FileWithEpisodes,
    ) -> Vec<ImageFileResult> {
        if !self.settings.episode_images {
            return Vec::new();
        }
        let Some(url) = screenshot(file) else {
            tracing::trace!("Episode screenshot not available");
            return Vec::new();
        };
        vec![ImageFileResult {
            relative_path: episode_image_filename(&file.file.relative_path),
            url,
        }]
    }
}
