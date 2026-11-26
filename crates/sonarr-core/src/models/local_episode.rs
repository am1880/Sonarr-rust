//! `Parser/Model/LocalEpisode.cs`: a file on disk being considered for
//! import, plus `MediaFiles/DeletedEpisodeFile.cs`.

use sonarr_parser::{
    IndexerFlags, Language, ParsedEpisodeInfo, QualityModel, ReleaseType, SubtitleTitleInfo,
};

use super::custom_format::CustomFormat;
use super::episode::Episode;
use super::episode_file::EpisodeFile;
use super::media_info::MediaInfo;
use super::release::GrabbedReleaseInfo;
use super::series::Series;

/// A file replaced by an import (`DeletedEpisodeFile`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeletedEpisodeFile {
    pub episode_file: EpisodeFile,
    pub recycle_bin_path: Option<String>,
}

/// The download-client item a file came from: the fields of upstream
/// `DownloadClientItem` that import logic reads (core does not depend on
/// `sonarr-download`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalDownloadItem {
    pub download_id: String,
    pub title: String,
    pub category: Option<String>,
    /// Local (remote-path-mapped) output path.
    pub output_path: Option<String>,
    pub download_client_name: String,
    pub download_client_type: String,
    pub can_move_files: bool,
    pub can_be_removed: bool,
}

/// A file being imported.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LocalEpisode {
    pub path: String,
    /// Bytes.
    pub size: i64,
    pub file_episode_info: Option<ParsedEpisodeInfo>,
    pub download_client_episode_info: Option<ParsedEpisodeInfo>,
    pub download_item: Option<LocalDownloadItem>,
    pub folder_episode_info: Option<ParsedEpisodeInfo>,
    pub series: Option<Series>,
    pub episodes: Vec<Episode>,
    pub old_files: Vec<DeletedEpisodeFile>,
    pub quality: QualityModel,
    pub languages: Vec<Language>,
    pub indexer_flags: IndexerFlags,
    pub release_type: ReleaseType,
    pub media_info: Option<MediaInfo>,
    pub existing_file: bool,
    pub scene_source: bool,
    pub release_group: Option<String>,
    pub release_hash: Option<String>,
    pub scene_name: Option<String>,
    pub other_video_files: bool,
    pub custom_formats: Vec<CustomFormat>,
    pub custom_format_score: i32,
    pub original_file_name_custom_formats: Vec<CustomFormat>,
    pub original_file_name_custom_format_score: i32,
    pub release: Option<GrabbedReleaseInfo>,
    pub script_imported: bool,
    pub file_name_before_rename: Option<String>,
    pub file_name_used_for_custom_format_calculation: Option<String>,
    pub should_import_extras: bool,
    pub possible_extra_files: Vec<String>,
    pub subtitle_info: Option<SubtitleTitleInfo>,
}

impl LocalEpisode {
    /// Upstream `SeasonNumber`: the single season of the matched episodes,
    /// or `None` when there are none or they span several seasons (upstream
    /// throws in that case).
    pub fn season_number(&self) -> Option<i32> {
        let first = self.episodes.first()?.season_number;
        self.episodes
            .iter()
            .all(|e| e.season_number == first)
            .then_some(first)
    }

    /// Upstream `IsSpecial`.
    pub fn is_special(&self) -> bool {
        self.season_number() == Some(0)
    }
}

impl std::fmt::Display for LocalEpisode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.path)
    }
}
