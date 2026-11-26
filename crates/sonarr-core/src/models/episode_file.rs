//! `MediaFiles/EpisodeFile.cs` (table `EpisodeFiles`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sonarr_parser::{IndexerFlags, Language, QualityModel, ReleaseType};

use super::media_info::MediaInfo;
use crate::ids::{EpisodeFileId, SeriesId};

/// An episode file on disk. Upstream's lazy-loaded `Series` / `Episodes`
/// navigation properties are not modelled; load them by id.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EpisodeFile {
    pub id: EpisodeFileId,
    pub series_id: SeriesId,
    pub season_number: i32,
    /// Path relative to the series folder.
    pub relative_path: String,
    /// Absolute path; not persisted upstream (derived from series path +
    /// relative path).
    pub path: Option<String>,
    /// Bytes.
    pub size: i64,
    pub date_added: DateTime<Utc>,
    pub original_file_path: Option<String>,
    pub scene_name: Option<String>,
    pub release_group: Option<String>,
    pub release_hash: Option<String>,
    pub quality: QualityModel,
    pub indexer_flags: IndexerFlags,
    pub media_info: Option<MediaInfo>,
    pub languages: Vec<Language>,
    pub release_type: ReleaseType,
}

impl EpisodeFile {
    /// Upstream `GetSceneOrFileName`: the scene name if known, else the
    /// file name without extension.
    pub fn scene_or_file_name(&self) -> String {
        if let Some(scene) = self.scene_name.as_deref().filter(|s| !s.trim().is_empty()) {
            return scene.to_string();
        }
        std::path::Path::new(&self.relative_path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

impl std::fmt::Display for EpisodeFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.id, self.relative_path)
    }
}
