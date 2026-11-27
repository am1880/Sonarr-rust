//! Upstream `Consumers/Roksbox/RoksboxMetadata.cs`: `<episode>.xml`,
//! `<Series Folder>.jpg`, `<Season Folder>.jpg` and `<episode>.jpg`.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::xml::Element;
use super::{
    change_extension, setting, ConsumerContext, ImageFileResult, MetadataConsumer,
    MetadataFileResult, SeriesMetadataReason,
};
use crate::disk::path_ext::{
    combine, get_extension, get_file_name, get_file_name_without_extension, get_parent_name,
    get_relative_path,
};
use crate::disk::DiskProvider;
use crate::models::{MediaCover, MediaCoverType, Season, Series};
use crate::services::extras::files::{MetadataFile, MetadataType};
use crate::services::extras::FileWithEpisodes;

/// Upstream's season folder pattern (Roksbox and WDTV).
pub(crate) static SEASON_FOLDER: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^(season (?P<season>\d+))|(?P<specials>specials)").ok());

const VALID_CERTIFICATION: &[&str] = &[
    "G", "NC-17", "PG", "PG-13", "R", "UR", "UNRATED", "NR", "TV-Y", "TV-Y7", "TV-Y7-FV", "TV-G",
    "TV-PG", "TV-14", "TV-MA",
];

/// The four checkboxes Roksbox and WDTV share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimpleSettings {
    pub episode_metadata: bool,
    pub series_images: bool,
    pub season_images: bool,
    pub episode_images: bool,
}

impl SimpleSettings {
    pub(crate) fn from_settings(v: &Value) -> Self {
        Self {
            episode_metadata: setting(v, "episodeMetadata", true),
            series_images: setting(v, "seriesImages", true),
            season_images: setting(v, "seasonImages", true),
            episode_images: setting(v, "episodeImages", true),
        }
    }
}

/// The Roksbox consumer.
#[derive(Debug, Clone)]
pub struct RoksboxMetadata {
    pub settings: SimpleSettings,
}

impl RoksboxMetadata {
    pub fn from_settings(v: &Value) -> Self {
        Self {
            settings: SimpleSettings::from_settings(v),
        }
    }

    /// The episode `.xml` contents.
    pub fn episode_xml(series: &Series, file: &FileWithEpisodes) -> String {
        let mut parts = Vec::new();
        for episode in &file.episodes {
            let mut details = Element::new("video");
            details.add(
                "title",
                format!(
                    "{} - {}x{} - {}",
                    series.title, episode.season_number, episode.episode_number, episode.title
                ),
            );
            details.add("year", episode.air_date.clone());
            details.add("genre", series.genres.join(" / "));
            let actors: Vec<String> = series
                .actors
                .iter()
                .take(3)
                .map(|c| format!("{} - {}", c.name, c.character.as_deref().unwrap_or("")))
                .collect();
            details.add("actors", actors.join(" , "));
            details.add("description", episode.overview.clone());
            details.add("length", series.runtime);
            match series
                .certification
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .map(str::to_uppercase)
                .filter(|c| VALID_CERTIFICATION.contains(&c.as_str()))
            {
                Some(c) => details.add("mpaa", c),
                None => details.add("mpaa", "UNRATED"),
            }
            parts.push(details.to_xml());
        }
        parts.join("\n").trim_matches('\n').to_string()
    }
}

/// `SingleOrDefault(poster) ?? FirstOrDefault()`.
pub(crate) fn poster_or_first(images: &[MediaCover]) -> Option<&MediaCover> {
    let posters: Vec<_> = images
        .iter()
        .filter(|c| c.cover_type == MediaCoverType::Poster)
        .collect();
    match posters.as_slice() {
        [one] => Some(*one),
        _ => images.first(),
    }
}

/// The single screenshot of the file's first episode.
pub(crate) fn screenshot(file: &FileWithEpisodes) -> Option<String> {
    let first = file.episodes.first()?;
    let shots: Vec<_> = first
        .images
        .iter()
        .filter(|i| i.cover_type == MediaCoverType::Screenshot)
        .collect();
    match shots.as_slice() {
        [one] => one.remote_url.clone(),
        _ => None,
    }
}

/// Upstream `GetSeasonFolders`: season number → folder (absolute). As
/// upstream, a `Specials` folder is never mapped.
pub(crate) fn season_folders(disk: &dyn DiskProvider, series: &Series) -> BTreeMap<i32, String> {
    let mut map = BTreeMap::new();
    let Ok(folders) = disk.get_directories(&series.path) else {
        return map;
    };
    for folder in folders {
        let name = get_file_name(&folder).to_string();
        let Some(caps) = SEASON_FOLDER.as_ref().and_then(|r| r.captures(&name)) else {
            tracing::debug!("Rejecting folder {folder} for series {}.", series.title);
            continue;
        };
        let season = caps.name("season").map_or("", |m| m.as_str());
        if season.contains("specials") {
            map.insert(0, folder.clone());
        } else if let Ok(n) = season.parse::<i32>() {
            map.insert(n, folder.clone());
        } else {
            tracing::debug!(
                "Failed to parse season number from {folder} for series {}.",
                series.title
            );
        }
    }
    map
}

/// The season image of a folder-image consumer: `(season match, number)`.
pub(crate) fn season_of_folder(folder_name: &str) -> Option<i32> {
    let caps = SEASON_FOLDER.as_ref()?.captures(folder_name)?;
    if caps.name("specials").is_some() {
        Some(0)
    } else {
        caps.name("season").and_then(|m| m.as_str().parse().ok())
    }
}

fn episode_metadata_filename(path: &str) -> String {
    change_extension(path, "xml")
}

fn episode_image_filename(path: &str) -> String {
    change_extension(path, "jpg")
}

impl MetadataConsumer for RoksboxMetadata {
    fn implementation(&self) -> &'static str {
        "RoksboxMetadata"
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
        let parent = get_parent_name(path).unwrap_or_default();
        let mut metadata = MetadataFile {
            series_id: series.id,
            consumer: self.implementation().to_string(),
            relative_path: get_relative_path(&series.path, path).ok()?,
            ..Default::default()
        };

        // Series and season images are both named folder.jpg, only season ones sit in season folders
        if get_file_name_without_extension(filename).eq_ignore_ascii_case(&parent) {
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
            ".jpg"
                if !get_file_name_without_extension(filename).ends_with("-thumb")
                    && !parent.eq_ignore_ascii_case("metadata") =>
            {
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
            file.file.relative_path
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
        let Some(image) = poster_or_first(&series.images) else {
            tracing::trace!(
                "Failed to find suitable Series image for series {}.",
                series.title
            );
            return Vec::new();
        };
        let source = cx.cover_path(series, image.cover_type);
        let destination = format!("{}{}", get_file_name(&series.path), get_extension(&source));
        vec![ImageFileResult {
            relative_path: destination,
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
        let Some(season_folder) = folders.get(&season.season_number) else {
            tracing::trace!(
                "Failed to find season folder for series {}, season {}.",
                series.title,
                season.season_number
            );
            return Vec::new();
        };
        // Roksbox only supports one season image, so first of all try for poster otherwise just use whatever is first in the collection
        let Some(url) = poster_or_first(&season.images).and_then(|i| i.remote_url.clone()) else {
            tracing::trace!(
                "Failed to find suitable season image for series {}, season {}.",
                series.title,
                season.season_number
            );
            return Vec::new();
        };
        let filename = format!("{}.jpg", get_file_name(season_folder));
        let Ok(path) = get_relative_path(&series.path, &combine(season_folder, &filename)) else {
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
