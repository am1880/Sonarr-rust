//! Upstream `Consumers/Plex/PlexMetadata.cs`: the series' `.plexmatch`.

use serde_json::Value;

use super::{
    setting, ConsumerContext, ImageFileResult, MetadataConsumer, MetadataFileResult,
    SeriesMetadataReason,
};
use crate::disk::path_ext::{get_file_name, get_relative_path};
use crate::disk::DiskProvider;
use crate::models::{Season, Series};
use crate::services::extras::files::{MetadataFile, MetadataType};
use crate::services::extras::FileWithEpisodes;

/// Upstream `PlexMetadataSettings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlexSettings {
    pub series_plex_match_file: bool,
    pub episode_mappings: bool,
}

impl Default for PlexSettings {
    fn default() -> Self {
        Self {
            series_plex_match_file: true,
            episode_mappings: false,
        }
    }
}

/// The Plex consumer.
#[derive(Debug, Clone, Default)]
pub struct PlexMetadata {
    pub settings: PlexSettings,
}

impl PlexMetadata {
    pub fn from_settings(v: &Value) -> Self {
        let d = PlexSettings::default();
        Self {
            settings: PlexSettings {
                series_plex_match_file: setting(v, "seriesPlexMatchFile", d.series_plex_match_file),
                episode_mappings: setting(v, "episodeMappings", d.episode_mappings),
            },
        }
    }

    /// The `.plexmatch` contents.
    pub fn plexmatch(&self, cx: &ConsumerContext, series: &Series) -> String {
        let mut content = String::new();
        let mut line = |s: String| {
            content.push_str(&s);
            content.push('\n');
        };
        line(format!("Title: {}", series.title));
        line(format!("Year: {}", series.year));
        line(format!("TvdbId: {}", series.tvdb_id));
        line(format!(
            "ImdbId: {}",
            series.imdb_id.as_deref().unwrap_or("")
        ));

        if self.settings.episode_mappings {
            for file in &cx.episode_files {
                let in_file: Vec<_> = cx
                    .episodes
                    .iter()
                    .filter(|e| e.episode_file_id == file.id)
                    .collect();
                let format = if file.season_number == 0 {
                    // Upstream's `First()` throws for a file without episodes.
                    let Some(first) = in_file.first() else {
                        continue;
                    };
                    format!("SP{:02}", first.episode_number)
                } else {
                    let numbers: Vec<String> = in_file
                        .iter()
                        .map(|e| format!("E{:02}", e.episode_number))
                        .collect();
                    format!("S{:02}{}", file.season_number, numbers.join("-"))
                };
                line(format!("Episode: {format}: {}", file.relative_path));
            }
        }
        content
    }
}

impl MetadataConsumer for PlexMetadata {
    fn implementation(&self) -> &'static str {
        "PlexMetadata"
    }

    fn find_metadata_file(
        &self,
        _disk: &dyn DiskProvider,
        series: &Series,
        path: &str,
    ) -> Option<MetadataFile> {
        if get_file_name(path).is_empty() {
            return None;
        }
        let relative_path = get_relative_path(&series.path, path).ok()?;
        (relative_path == ".plexmatch").then(|| MetadataFile {
            series_id: series.id,
            consumer: self.implementation().to_string(),
            relative_path,
            metadata_type: MetadataType::SeriesMetadata,
            ..Default::default()
        })
    }

    fn series_metadata(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        _reason: SeriesMetadataReason,
    ) -> Option<MetadataFileResult> {
        if !self.settings.series_plex_match_file {
            return None;
        }
        Some(MetadataFileResult {
            relative_path: ".plexmatch".into(),
            contents: self.plexmatch(cx, series),
        })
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
