//! Webhook wire payloads (upstream `Notifications/Webhook/Webhook*.cs`) and
//! the builder that creates them from notification messages
//! (`WebhookBase.cs`).
//!
//! Serialisation follows upstream's Newtonsoft settings: camelCase names,
//! `null` values omitted, enums as camelCase strings (except
//! [`WebhookEventType`], which keeps its PascalCase names), and derived-type
//! properties before base-type properties.

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::dotnet::{self, path_combine};
use crate::messages::*;

/// `WebhookEventType` (serialised with its PascalCase names).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum WebhookEventType {
    Test,
    Grab,
    Download,
    Rename,
    SeriesAdd,
    SeriesDelete,
    EpisodeFileDelete,
    Health,
    ApplicationUpdate,
    HealthRestored,
    ManualInteractionRequired,
}

/// Properties of upstream's `WebhookPayload` base class, serialised after
/// the derived payload's own properties.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookPayloadBase {
    pub event_type: WebhookEventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application_url: Option<String>,
}

/// `Language` as upstream serialises it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebhookLanguage {
    pub id: i32,
    pub name: String,
}

impl WebhookLanguage {
    pub fn from_name(name: &str) -> Self {
        Self {
            id: dotnet::language_id(name),
            name: name.to_string(),
        }
    }
}

fn languages(names: &[String]) -> Vec<WebhookLanguage> {
    names
        .iter()
        .map(|n| WebhookLanguage::from_name(n))
        .collect()
}

/// `WebhookImage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookImage {
    pub cover_type: ImageType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
}

/// `WebhookSeries`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookSeries {
    pub id: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub tvdb_id: i32,
    pub tv_maze_id: i32,
    pub tmdb_id: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imdb_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mal_ids: Option<Vec<i32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ani_list_ids: Option<Vec<i32>>,
    #[serde(rename = "type")]
    pub series_type: SeriesType,
    pub year: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<WebhookImage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_language: Option<WebhookLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_country: Option<String>,
}

impl From<&SeriesInfo> for WebhookSeries {
    fn from(series: &SeriesInfo) -> Self {
        let mut tags: Vec<String> = series
            .tags
            .iter()
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .collect();
        tags.sort();

        Self {
            id: series.id,
            title: Some(series.title.clone()),
            title_slug: Some(series.title_slug.clone()),
            path: Some(series.path.clone()),
            tvdb_id: series.tvdb_id,
            tv_maze_id: series.tv_maze_id,
            tmdb_id: series.tmdb_id,
            imdb_id: series.imdb_id.clone(),
            mal_ids: Some(series.mal_ids.clone()),
            ani_list_ids: Some(series.ani_list_ids.clone()),
            series_type: series.series_type,
            year: series.year,
            genres: Some(series.genres.clone()),
            images: Some(
                series
                    .images
                    .iter()
                    .map(|i| WebhookImage {
                        cover_type: i.cover_type,
                        url: i.url.clone(),
                        remote_url: i.remote_url.clone(),
                    })
                    .collect(),
            ),
            tags: Some(tags),
            original_language: series
                .original_language
                .as_deref()
                .map(WebhookLanguage::from_name),
            original_country: series.original_country.clone(),
        }
    }
}

/// `WebhookEpisode`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookEpisode {
    pub id: i32,
    pub episode_number: i32,
    pub season_number: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air_date: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "dotnet::serialize_opt_date"
    )]
    pub air_date_utc: Option<DateTime<Utc>>,
    pub series_id: i32,
    pub tvdb_id: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finale_type: Option<String>,
}

impl From<&EpisodeInfo> for WebhookEpisode {
    fn from(e: &EpisodeInfo) -> Self {
        Self {
            id: e.id,
            episode_number: e.episode_number,
            season_number: e.season_number,
            title: Some(e.title.clone()),
            overview: e.overview.clone(),
            air_date: e.air_date.clone(),
            air_date_utc: e.air_date_utc,
            series_id: e.series_id,
            tvdb_id: e.tvdb_id,
            finale_type: e.finale_type.clone(),
        }
    }
}

fn episodes(list: &[EpisodeInfo]) -> Vec<WebhookEpisode> {
    list.iter().map(WebhookEpisode::from).collect()
}

/// `WebhookEpisodeFileMediaInfo`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookEpisodeFileMediaInfo {
    pub audio_channels: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_languages: Option<Vec<String>>,
    pub height: i32,
    pub width: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_dynamic_range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_dynamic_range_type: Option<String>,
}

fn distinct(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for item in list {
        if !out.contains(item) {
            out.push(item.clone());
        }
    }
    out
}

impl From<&MediaInfoSummary> for WebhookEpisodeFileMediaInfo {
    fn from(m: &MediaInfoSummary) -> Self {
        Self {
            audio_channels: m.audio_channels,
            audio_codec: Some(m.audio_codec.clone().unwrap_or_default()),
            audio_languages: Some(distinct(&m.audio_languages)),
            height: m.height,
            width: m.width,
            subtitles: Some(distinct(&m.subtitles)),
            video_codec: Some(m.video_codec.clone().unwrap_or_default()),
            video_dynamic_range: Some(m.video_dynamic_range.clone().unwrap_or_default()),
            video_dynamic_range_type: Some(m.video_dynamic_range_type.clone().unwrap_or_default()),
        }
    }
}

/// `WebhookEpisodeFile`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookEpisodeFile {
    pub id: i32,
    pub relative_path: String,
    pub path: String,
    pub quality: String,
    pub quality_version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene_name: Option<String>,
    pub size: i64,
    #[serde(serialize_with = "dotnet::serialize_date_or_min")]
    pub date_added: Option<DateTime<Utc>>,
    pub languages: Vec<WebhookLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_info: Option<WebhookEpisodeFileMediaInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recycle_bin_path: Option<String>,
}

impl WebhookEpisodeFile {
    /// Builds the file summary; `path` is `series_path` joined with the
    /// relative path, falling back to the file's own path.
    pub fn new(file: &EpisodeFileInfo, series_path: &str) -> Self {
        let path = if !series_path.is_empty() && !file.relative_path.is_empty() {
            path_combine(series_path, &file.relative_path)
        } else if !file.path.is_empty() {
            file.path.clone()
        } else {
            path_combine(series_path, &file.relative_path)
        };

        Self {
            id: file.id,
            relative_path: file.relative_path.clone(),
            path,
            quality: file.quality.name.clone(),
            quality_version: file.quality.version,
            release_group: file.release_group.clone(),
            scene_name: file.scene_name.clone(),
            size: file.size,
            date_added: file.date_added,
            languages: languages(&file.languages),
            media_info: file
                .media_info
                .as_ref()
                .map(WebhookEpisodeFileMediaInfo::from),
            source_path: None,
            recycle_bin_path: None,
        }
    }
}

/// `WebhookRenamedEpisodeFile`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookRenamedEpisodeFile {
    pub previous_relative_path: String,
    pub previous_path: String,
    #[serde(flatten)]
    pub file: WebhookEpisodeFile,
}

/// `WebhookCustomFormat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebhookCustomFormat {
    pub id: i32,
    pub name: String,
}

/// `WebhookCustomFormatInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookCustomFormatInfo {
    pub custom_formats: Vec<WebhookCustomFormat>,
    pub custom_format_score: i32,
}

impl WebhookCustomFormatInfo {
    pub fn new(formats: &[CustomFormatInfo], score: i32) -> Self {
        Self {
            custom_formats: formats
                .iter()
                .map(|c| WebhookCustomFormat {
                    id: c.id,
                    name: c.name.clone(),
                })
                .collect(),
            custom_format_score: score,
        }
    }
}

/// `WebhookRelease` (grab).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookRelease {
    pub quality: String,
    pub quality_version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    pub release_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexer: Option<String>,
    pub size: i64,
    pub custom_format_score: i32,
    pub custom_formats: Vec<String>,
    pub languages: Vec<WebhookLanguage>,
    pub indexer_flags: Vec<String>,
}

impl WebhookRelease {
    pub fn new(quality: &QualityInfo, release: &ReleaseSummary) -> Self {
        Self {
            quality: quality.name.clone(),
            quality_version: quality.version,
            release_group: release.release_group.clone(),
            release_title: release.release_title.clone(),
            indexer: Some(release.indexer.clone()),
            size: release.size,
            custom_format_score: release.custom_format_score,
            custom_formats: release
                .custom_formats
                .iter()
                .map(|c| c.name.clone())
                .collect(),
            languages: languages(&release.languages),
            indexer_flags: ordered_flags(&release.indexer_flags),
        }
    }
}

/// Indexer flag names in upstream's enum declaration order.
fn ordered_flags(flags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = dotnet::INDEXER_FLAGS
        .iter()
        .filter(|(name, _)| flags.iter().any(|f| f.eq_ignore_ascii_case(name)))
        .map(|(name, _)| (*name).to_string())
        .collect();
    for f in flags {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(f)) {
            out.push(f.clone());
        }
    }
    out
}

/// `WebhookGrabbedRelease`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookGrabbedRelease {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexer_flags: Option<Vec<String>>,
    /// Upstream `ReleaseType`, camelCase (`"unknown"` by default).
    pub release_type: String,
}

impl WebhookGrabbedRelease {
    /// `new WebhookGrabbedRelease(release)`.
    pub fn new(release: Option<&GrabbedReleaseSummary>) -> Self {
        match release {
            Some(r) => Self::from_release(r),
            None => Self {
                release_title: None,
                indexer: None,
                size: None,
                indexer_flags: None,
                release_type: "unknown".to_string(),
            },
        }
    }

    /// `new WebhookGrabbedRelease(release, indexerFlags, releaseType)`:
    /// without a release, the (file's) flags and release type are used.
    pub fn with_fallback(
        release: Option<&GrabbedReleaseSummary>,
        indexer_flags: &[String],
        release_type: Option<&str>,
    ) -> Self {
        match release {
            Some(r) => Self::from_release(r),
            None => Self {
                release_title: None,
                indexer: None,
                size: None,
                indexer_flags: Some(ordered_flags(indexer_flags)),
                release_type: release_type.unwrap_or("unknown").to_string(),
            },
        }
    }

    fn from_release(r: &GrabbedReleaseSummary) -> Self {
        Self {
            release_title: Some(r.release_title.clone()),
            indexer: Some(r.indexer.clone()),
            size: r.size,
            indexer_flags: Some(ordered_flags(&r.indexer_flags)),
            release_type: r
                .release_type
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
        }
    }
}

/// `WebhookDownloadClientItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDownloadClientItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    pub quality_version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexer: Option<String>,
    pub size: i64,
}

/// `WebhookDownloadStatusMessage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebhookDownloadStatusMessage {
    pub title: String,
    pub messages: Vec<String>,
}

/// `WebhookGrabPayload` (also used for the test payload).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookGrabPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<WebhookSeries>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episodes: Option<Vec<WebhookEpisode>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<WebhookRelease>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_format_info: Option<WebhookCustomFormatInfo>,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookImportPayload` (single file imported / upgraded).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookImportPayload {
    pub series: WebhookSeries,
    pub episodes: Vec<WebhookEpisode>,
    pub episode_file: WebhookEpisodeFile,
    pub is_upgrade: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_files: Option<Vec<WebhookEpisodeFile>>,
    pub custom_format_info: WebhookCustomFormatInfo,
    pub release: WebhookGrabbedRelease,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookImportCompletePayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookImportCompletePayload {
    pub series: WebhookSeries,
    pub episodes: Vec<WebhookEpisode>,
    pub episode_files: Vec<WebhookEpisodeFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    pub release: WebhookGrabbedRelease,
    pub file_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_path: Option<String>,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookRenamePayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookRenamePayload {
    pub series: WebhookSeries,
    pub renamed_episode_files: Vec<WebhookRenamedEpisodeFile>,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookEpisodeDeletePayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookEpisodeDeletePayload {
    pub series: WebhookSeries,
    pub episodes: Vec<WebhookEpisode>,
    pub episode_file: WebhookEpisodeFile,
    pub delete_reason: DeleteMediaFileReason,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookSeriesAddPayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookSeriesAddPayload {
    pub series: WebhookSeries,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookSeriesDeletePayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookSeriesDeletePayload {
    pub series: WebhookSeries,
    pub deleted_files: bool,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookHealthPayload` (health issue and health restored).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookHealthPayload {
    pub level: HealthCheckResult,
    pub message: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wiki_url: Option<String>,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookApplicationUpdatePayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookApplicationUpdatePayload {
    pub message: String,
    pub previous_version: String,
    pub new_version: String,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// `WebhookManualInteractionPayload`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookManualInteractionPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<WebhookSeries>,
    pub episodes: Vec<WebhookEpisode>,
    pub download_info: WebhookDownloadClientItem,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_client_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    pub download_status: String,
    pub download_status_messages: Vec<WebhookDownloadStatusMessage>,
    pub custom_format_info: WebhookCustomFormatInfo,
    pub release: WebhookGrabbedRelease,
    #[serde(flatten)]
    pub base: WebhookPayloadBase,
}

/// Builds webhook payloads (upstream `WebhookBase.Build*`). Also usable by
/// other notifiers that post webhook-shaped payloads (Notifiarr).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebhookPayloadBuilder {
    /// Upstream `ConfigFileProvider.InstanceName`.
    pub instance_name: String,
    /// Upstream `ConfigService.ApplicationUrl` (may be empty).
    pub application_url: String,
}

impl WebhookPayloadBuilder {
    pub fn new(instance_name: impl Into<String>, application_url: impl Into<String>) -> Self {
        Self {
            instance_name: instance_name.into(),
            application_url: application_url.into(),
        }
    }

    fn base(&self, event_type: WebhookEventType) -> WebhookPayloadBase {
        WebhookPayloadBase {
            event_type,
            instance_name: Some(self.instance_name.clone()),
            application_url: Some(self.application_url.clone()),
        }
    }

    fn base_without_url(&self, event_type: WebhookEventType) -> WebhookPayloadBase {
        WebhookPayloadBase {
            event_type,
            instance_name: Some(self.instance_name.clone()),
            application_url: None,
        }
    }

    pub fn grab(&self, message: &GrabMessage) -> WebhookGrabPayload {
        WebhookGrabPayload {
            series: Some(WebhookSeries::from(&message.series)),
            episodes: Some(episodes(&message.episodes)),
            release: Some(WebhookRelease::new(&message.quality, &message.release)),
            download_client: message.download_client.as_ref().map(|c| c.name.clone()),
            download_client_type: message
                .download_client
                .as_ref()
                .map(|c| c.type_name.clone()),
            download_id: message.download_id.clone(),
            custom_format_info: Some(WebhookCustomFormatInfo::new(
                &message.release.custom_formats,
                message.release.custom_format_score,
            )),
            base: self.base(WebhookEventType::Grab),
        }
    }

    pub fn download(&self, message: &DownloadMessage) -> WebhookImportPayload {
        let series_path = message.series.path.as_str();
        let mut episode_file = WebhookEpisodeFile::new(&message.episode_file, series_path);
        episode_file.source_path = message.source_path.clone();

        let deleted_files = message.is_upgrade().then(|| {
            message
                .old_files
                .iter()
                .map(|f| {
                    let mut file = WebhookEpisodeFile::new(f, series_path);
                    file.path = path_combine(series_path, &f.relative_path);
                    file.recycle_bin_path = f.recycle_bin_path.clone();
                    file
                })
                .collect()
        });

        WebhookImportPayload {
            series: WebhookSeries::from(&message.series),
            episodes: episodes(&message.episodes),
            episode_file,
            is_upgrade: message.is_upgrade(),
            download_client: message.download_client.as_ref().map(|c| c.name.clone()),
            download_client_type: message
                .download_client
                .as_ref()
                .map(|c| c.type_name.clone()),
            download_id: message.download_id.clone(),
            deleted_files,
            custom_format_info: WebhookCustomFormatInfo::new(
                &message.custom_formats,
                message.custom_format_score,
            ),
            // Upstream falls back to the file's indexer flags / release
            // type, which `EpisodeFileInfo` does not carry.
            release: WebhookGrabbedRelease::with_fallback(message.release.as_ref(), &[], None),
            base: self.base(WebhookEventType::Download),
        }
    }

    pub fn import_complete(&self, message: &ImportCompleteMessage) -> WebhookImportCompletePayload {
        let series_path = message.series.path.as_str();
        let episode_files: Vec<WebhookEpisodeFile> = message
            .episode_files
            .iter()
            .map(|f| WebhookEpisodeFile::new(f, series_path))
            .collect();

        WebhookImportCompletePayload {
            series: WebhookSeries::from(&message.series),
            episodes: episodes(&message.episodes),
            file_count: episode_files.len(),
            episode_files,
            download_client: message.download_client.as_ref().map(|c| c.name.clone()),
            download_client_type: message
                .download_client
                .as_ref()
                .map(|c| c.type_name.clone()),
            download_id: message.download_id.clone(),
            release: WebhookGrabbedRelease::with_fallback(message.release.as_ref(), &[], None),
            source_path: message.source_path.clone(),
            destination_path: message.destination_path.clone(),
            base: self.base(WebhookEventType::Download),
        }
    }

    pub fn episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> WebhookEpisodeDeletePayload {
        WebhookEpisodeDeletePayload {
            series: WebhookSeries::from(&message.series),
            episodes: episodes(&message.episodes),
            episode_file: WebhookEpisodeFile::new(&message.episode_file, &message.series.path),
            delete_reason: message.reason,
            base: self.base(WebhookEventType::EpisodeFileDelete),
        }
    }

    pub fn series_add(&self, message: &SeriesAddMessage) -> WebhookSeriesAddPayload {
        WebhookSeriesAddPayload {
            series: WebhookSeries::from(&message.series),
            base: self.base(WebhookEventType::SeriesAdd),
        }
    }

    pub fn series_delete(&self, message: &SeriesDeleteMessage) -> WebhookSeriesDeletePayload {
        WebhookSeriesDeletePayload {
            series: WebhookSeries::from(&message.series),
            deleted_files: message.deleted_files,
            base: self.base(WebhookEventType::SeriesDelete),
        }
    }

    pub fn rename(&self, message: &RenameMessage) -> WebhookRenamePayload {
        WebhookRenamePayload {
            series: WebhookSeries::from(&message.series),
            renamed_episode_files: message
                .renamed_files
                .iter()
                .map(|r| WebhookRenamedEpisodeFile {
                    previous_relative_path: r.previous_relative_path.clone(),
                    previous_path: r.previous_path.clone(),
                    file: WebhookEpisodeFile::new(&r.episode_file, &message.series.path),
                })
                .collect(),
            base: self.base(WebhookEventType::Rename),
        }
    }

    fn health_payload(&self, check: &HealthCheck, event: WebhookEventType) -> WebhookHealthPayload {
        WebhookHealthPayload {
            level: check.kind,
            message: check.message.clone(),
            kind: check.source.clone(),
            wiki_url: check.wiki_url.clone(),
            base: self.base_without_url(event),
        }
    }

    pub fn health(&self, check: &HealthCheck) -> WebhookHealthPayload {
        self.health_payload(check, WebhookEventType::Health)
    }

    pub fn health_restored(&self, previous_check: &HealthCheck) -> WebhookHealthPayload {
        self.health_payload(previous_check, WebhookEventType::HealthRestored)
    }

    pub fn application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> WebhookApplicationUpdatePayload {
        WebhookApplicationUpdatePayload {
            message: message.message.clone(),
            previous_version: message.previous_version.clone(),
            new_version: message.new_version.clone(),
            base: self.base_without_url(WebhookEventType::ApplicationUpdate),
        }
    }

    pub fn manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> WebhookManualInteractionPayload {
        WebhookManualInteractionPayload {
            series: message.series.as_ref().map(WebhookSeries::from),
            episodes: episodes(&message.episodes),
            download_info: WebhookDownloadClientItem {
                quality: message.quality.as_ref().map(|q| q.name.clone()),
                quality_version: message.quality.as_ref().map_or(0, |q| q.version),
                title: Some(message.download_title.clone()),
                indexer: None,
                size: message.download_size,
            },
            download_client: message.download_client.as_ref().map(|c| c.name.clone()),
            download_client_type: message
                .download_client
                .as_ref()
                .map(|c| c.type_name.clone()),
            download_id: message.download_id.clone(),
            download_status: dotnet::pascal_case(&message.download_status),
            download_status_messages: message
                .download_status_messages
                .iter()
                .map(|m| WebhookDownloadStatusMessage {
                    title: m.title.clone(),
                    messages: m.messages.clone(),
                })
                .collect(),
            custom_format_info: WebhookCustomFormatInfo::new(
                &message.custom_formats,
                message.custom_format_score,
            ),
            release: WebhookGrabbedRelease::new(message.release.as_ref()),
            base: self.base(WebhookEventType::ManualInteractionRequired),
        }
    }

    /// The test payload (`BuildTestPayload`).
    pub fn test(&self) -> WebhookGrabPayload {
        WebhookGrabPayload {
            series: Some(WebhookSeries {
                id: 1,
                title: Some("Test Title".to_string()),
                path: Some("C:\\testpath".to_string()),
                tvdb_id: 1234,
                tags: Some(vec!["test-tag".to_string()]),
                ..WebhookSeries::default()
            }),
            episodes: Some(vec![WebhookEpisode {
                id: 123,
                episode_number: 1,
                season_number: 1,
                title: Some("Test title".to_string()),
                ..WebhookEpisode::default()
            }]),
            release: None,
            download_client: None,
            download_client_type: None,
            download_id: None,
            custom_format_info: None,
            base: self.base(WebhookEventType::Test),
        }
    }
}
