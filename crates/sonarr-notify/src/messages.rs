//! Notification payloads, ported from upstream `Notifications/*Message.cs`
//! and `HealthCheck/HealthCheck.cs`, with self-contained summaries
//! (`SeriesInfo`, `EpisodeInfo`, ...) carrying the union of fields used by
//! upstream's webhook payloads (`Notifications/Webhook/Webhook*.cs`) and the
//! other notifiers.
//!
//! These are internal payloads, not wire formats: each notifier builds its
//! own request body from them. They derive `Serialize` (camelCase) for
//! convenience, e.g. snapshot tests.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Series type (upstream `SeriesTypes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeriesType {
    #[default]
    Standard,
    Daily,
    Anime,
}

/// Image kind (upstream `MediaCoverTypes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImageType {
    #[default]
    Unknown,
    Poster,
    Banner,
    Fanart,
    Screenshot,
    Headshot,
    Clearlogo,
}

/// A series image (`WebhookImage`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImageInfo {
    pub cover_type: ImageType,
    /// Local (Sonarr-served) URL.
    pub url: Option<String>,
    pub remote_url: Option<String>,
}

/// A language (upstream `Language`: id and name, as serialised by
/// webhooks). Build from the upstream id with [`LanguageInfo::from_id`] or
/// from a name with [`LanguageInfo::from_name`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LanguageInfo {
    pub id: i32,
    pub name: String,
}

/// Series ratings (upstream `Ratings`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RatingsInfo {
    pub votes: i32,
    /// Upstream `decimal`.
    pub value: f64,
}

/// Series summary (`WebhookSeries` plus fields other notifiers use).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesInfo {
    pub id: i32,
    pub title: String,
    pub title_slug: String,
    pub path: String,
    pub tvdb_id: i32,
    pub tv_maze_id: i32,
    pub tmdb_id: i32,
    /// Upstream `TvRageId` (Emby / Jellyfin provider id matching).
    pub tv_rage_id: i32,
    pub imdb_id: Option<String>,
    pub mal_ids: Vec<i32>,
    pub ani_list_ids: Vec<i32>,
    pub series_type: SeriesType,
    pub year: i32,
    pub overview: Option<String>,
    pub network: Option<String>,
    pub genres: Vec<String>,
    pub images: Vec<ImageInfo>,
    /// Tag labels (not ids).
    pub tags: Vec<String>,
    pub original_language: Option<LanguageInfo>,
    pub original_country: Option<String>,
    /// Upstream `Ratings` (Discord "Rating" field).
    pub ratings: RatingsInfo,
    /// The root folder the series lives in, as upstream
    /// `RootFolderService.GetBestRootFolderPath(series.Path)` resolves it
    /// (the configured root folder containing the path, falling back to
    /// the parent directory). Used for Plex partial scans; when `None` the
    /// parent directory of [`SeriesInfo::path`] is used.
    pub root_folder_path: Option<String>,
}

/// Episode summary (`WebhookEpisode`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EpisodeInfo {
    pub id: i32,
    pub series_id: i32,
    pub tvdb_id: i32,
    pub season_number: i32,
    pub episode_number: i32,
    pub absolute_episode_number: Option<i32>,
    pub title: String,
    pub overview: Option<String>,
    /// `yyyy-MM-dd`.
    pub air_date: Option<String>,
    pub air_date_utc: Option<DateTime<Utc>>,
    pub finale_type: Option<String>,
}

/// Quality name and revision version.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QualityInfo {
    /// Quality name, e.g. `"WEBDL-1080p"`.
    pub name: String,
    /// Revision version (2 for PROPER/REPACK).
    pub version: i32,
    pub real: i32,
    /// Quality resolution in lines (`Quality.Resolution`, e.g. `1080`;
    /// `0` when unknown).
    pub resolution: i32,
    /// `Quality.Source` (upstream `QualitySource` name, e.g. `"web"`,
    /// `"webRip"`, `"bluray"`, `"television"`).
    pub source: Option<String>,
}

/// Custom format reference (`WebhookCustomFormat`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomFormatInfo {
    pub id: i32,
    pub name: String,
}

/// Media info summary (`WebhookEpisodeFileMediaInfo`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaInfoSummary {
    pub audio_channels: f64,
    pub audio_codec: Option<String>,
    pub audio_languages: Vec<String>,
    pub height: i32,
    pub width: i32,
    pub subtitles: Vec<String>,
    pub video_codec: Option<String>,
    pub video_dynamic_range: Option<String>,
    pub video_dynamic_range_type: Option<String>,
    /// `MediaInfo.ScanType` (e.g. `"Progressive"`, `"Interlaced"`).
    pub scan_type: Option<String>,
    /// `MediaInfo.VideoHdrFormat` (upstream `HdrFormat` name, e.g.
    /// `"DolbyVisionHdr10"`; `None` / `"None"` for SDR).
    pub video_hdr_format: Option<String>,
}

/// Episode file summary (`WebhookEpisodeFile`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EpisodeFileInfo {
    pub id: i32,
    pub relative_path: String,
    pub path: String,
    pub quality: QualityInfo,
    pub release_group: Option<String>,
    pub scene_name: Option<String>,
    /// Bytes.
    pub size: i64,
    pub date_added: Option<DateTime<Utc>>,
    pub languages: Vec<LanguageInfo>,
    pub media_info: Option<MediaInfoSummary>,
    /// Upstream `EpisodeFile.IndexerFlags` names, e.g. `["Freeleech"]`.
    pub indexer_flags: Vec<String>,
    /// Ids of the episodes in this file (`EpisodeFile.Episodes`), so that
    /// multi-file messages can tell which episode is in which file.
    pub episode_ids: Vec<i32>,
    /// Upstream `EpisodeFile.ReleaseType` name, camelCase
    /// (`"singleEpisode"`, `"multiEpisode"`, `"seasonPack"`; `None` =
    /// `"unknown"`).
    pub release_type: Option<String>,
    /// Path the file was imported from, when known.
    pub source_path: Option<String>,
    /// Where a deleted file went, when the recycle bin is used.
    pub recycle_bin_path: Option<String>,
}

/// Release summary for a grab (`WebhookRelease`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReleaseSummary {
    pub release_title: String,
    pub indexer: String,
    /// Bytes.
    pub size: i64,
    pub quality: QualityInfo,
    pub release_group: Option<String>,
    pub custom_formats: Vec<CustomFormatInfo>,
    pub custom_format_score: i32,
    pub languages: Vec<LanguageInfo>,
    /// Upstream `IndexerFlags` names, e.g. `["Freeleech"]`.
    pub indexer_flags: Vec<String>,
    /// Parsed `ReleaseType` name, camelCase (`"singleEpisode"`,
    /// `"multiEpisode"`, `"seasonPack"`; `None` = `"unknown"`).
    pub release_type: Option<String>,
    pub info_url: Option<String>,
    pub publish_date: Option<DateTime<Utc>>,
    /// Torrent seeders, when known.
    pub seeders: Option<i32>,
    pub peers: Option<i32>,
}

/// The originally grabbed release of an import (`GrabbedReleaseInfo` /
/// `WebhookGrabbedRelease`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GrabbedReleaseSummary {
    pub release_title: String,
    pub indexer: String,
    pub size: Option<i64>,
    pub indexer_flags: Vec<String>,
    /// Upstream `ReleaseType` name (`"singleEpisode"`, `"seasonPack"`, ...).
    pub release_type: Option<String>,
    pub custom_formats: Vec<CustomFormatInfo>,
    pub custom_format_score: i32,
}

/// The download client an event relates to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadClientSummary {
    /// User-given client name.
    pub name: String,
    /// Implementation name, e.g. `"SABnzbd"`.
    pub type_name: String,
}

/// `GrabMessage`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GrabMessage {
    pub message: String,
    pub series: SeriesInfo,
    pub episodes: Vec<EpisodeInfo>,
    pub release: ReleaseSummary,
    pub quality: QualityInfo,
    pub download_client: Option<DownloadClientSummary>,
    pub download_id: Option<String>,
}

/// `DownloadMessage`: one file imported (or upgraded).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadMessage {
    pub message: String,
    pub series: SeriesInfo,
    pub episodes: Vec<EpisodeInfo>,
    pub episode_file: EpisodeFileInfo,
    /// Files replaced by this import (non-empty for upgrades).
    pub old_files: Vec<EpisodeFileInfo>,
    pub source_path: Option<String>,
    pub download_client: Option<DownloadClientSummary>,
    pub download_id: Option<String>,
    pub release: Option<GrabbedReleaseSummary>,
    pub custom_formats: Vec<CustomFormatInfo>,
    pub custom_format_score: i32,
}

impl DownloadMessage {
    /// Whether this import replaced existing files.
    pub fn is_upgrade(&self) -> bool {
        !self.old_files.is_empty()
    }
}

/// `ImportCompleteMessage`: all files of a download imported.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportCompleteMessage {
    pub message: String,
    pub series: SeriesInfo,
    pub episodes: Vec<EpisodeInfo>,
    pub episode_files: Vec<EpisodeFileInfo>,
    pub source_path: Option<String>,
    pub source_title: Option<String>,
    pub destination_path: Option<String>,
    pub download_client: Option<DownloadClientSummary>,
    pub download_id: Option<String>,
    pub release: Option<GrabbedReleaseSummary>,
    pub release_group: Option<String>,
    pub release_quality: Option<QualityInfo>,
}

/// A renamed file (`RenamedEpisodeFile`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RenamedEpisodeFileInfo {
    pub episode_file: EpisodeFileInfo,
    pub previous_path: String,
    pub previous_relative_path: String,
}

/// Rename event (upstream `OnRename(Series, List<RenamedEpisodeFile>)`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RenameMessage {
    pub series: SeriesInfo,
    pub renamed_files: Vec<RenamedEpisodeFileInfo>,
}

/// Why an episode file was deleted (upstream `DeleteMediaFileReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeleteMediaFileReason {
    #[default]
    MissingFromDisk,
    Manual,
    Upgrade,
    NoLinkedEpisodes,
    ManualOverride,
}

/// `EpisodeDeleteMessage`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EpisodeDeleteMessage {
    pub message: String,
    pub series: SeriesInfo,
    pub episodes: Vec<EpisodeInfo>,
    pub episode_file: EpisodeFileInfo,
    pub reason: DeleteMediaFileReason,
}

/// `SeriesAddMessage`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesAddMessage {
    pub message: String,
    pub series: SeriesInfo,
}

/// `SeriesDeleteMessage`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesDeleteMessage {
    pub message: String,
    pub series: SeriesInfo,
    pub deleted_files: bool,
    pub deleted_files_message: String,
}

/// Health check severity (upstream `HealthCheckResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HealthCheckResult {
    #[default]
    Ok,
    Notice,
    Warning,
    Error,
}

/// A health check result (upstream `HealthCheck`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HealthCheck {
    /// Name of the check that produced this (upstream `Source` type name,
    /// e.g. `"IndexerStatusCheck"`).
    pub source: String,
    #[serde(rename = "type")]
    pub kind: HealthCheckResult,
    pub message: String,
    pub wiki_url: Option<String>,
}

/// `ApplicationUpdateMessage`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApplicationUpdateMessage {
    pub message: String,
    pub previous_version: String,
    pub new_version: String,
}

/// A tracked-download status message (`WebhookDownloadStatusMessage`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadStatusMessage {
    pub title: String,
    pub messages: Vec<String>,
}

/// `ManualInteractionRequiredMessage`: a completed download could not be
/// imported automatically.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ManualInteractionRequiredMessage {
    pub message: String,
    /// `None` when the download could not be matched to a series.
    pub series: Option<SeriesInfo>,
    pub episodes: Vec<EpisodeInfo>,
    pub quality: Option<QualityInfo>,
    pub download_client: Option<DownloadClientSummary>,
    pub download_id: Option<String>,
    /// Title of the item in the download client.
    pub download_title: String,
    /// Size of the item in the download client, in bytes.
    pub download_size: i64,
    pub indexer: Option<String>,
    /// Release group parsed from the download title
    /// (`RemoteEpisode.ParsedEpisodeInfo.ReleaseGroup`).
    pub release_group: Option<String>,
    /// Tracked download status (upstream `TrackedDownloadStatus`) as its
    /// camelCase name: `"ok"`, `"warning"` or `"error"`. Providers that
    /// print it (webhook, Discord, custom script) convert it to upstream's
    /// PascalCase `ToString()` themselves.
    pub download_status: String,
    pub download_status_messages: Vec<DownloadStatusMessage>,
    pub custom_formats: Vec<CustomFormatInfo>,
    pub custom_format_score: i32,
    pub release: Option<GrabbedReleaseSummary>,
}
