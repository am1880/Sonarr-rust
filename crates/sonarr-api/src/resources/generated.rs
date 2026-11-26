//! Resource types (DTOs) for every schema in upstream
//! `src/Sonarr.Api.V3/openapi.json`.
//!
//! Generated from the openapi document (field names, nullability, enum
//! strings) plus upstream C# sources (enum integer values, `RestResource`
//! id handling); `hand:` comments mark deliberate additions.
//!
//! Serialisation follows upstream `STJson`: `null` members are omitted
//! (`Option::None`), `RestResource.Id` is omitted when 0, dates are
//! `yyyy-MM-ddTHH:mm:ssZ`, enums are camelCase strings.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::json::TimeSpan;

/// Upstream `AddSeriesOptions` (openapi `#/components/schemas/AddSeriesOptions`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AddSeriesOptions {
    #[serde(rename = "ignoreEpisodesWithFiles")]
    pub ignore_episodes_with_files: bool,
    #[serde(rename = "ignoreEpisodesWithoutFiles")]
    pub ignore_episodes_without_files: bool,
    #[serde(rename = "monitor")]
    pub monitor: MonitorTypes,
    #[serde(rename = "searchForMissingEpisodes")]
    pub search_for_missing_episodes: bool,
    #[serde(rename = "searchForCutoffUnmetEpisodes")]
    pub search_for_cutoff_unmet_episodes: bool,
}

/// Upstream `AlternateTitleResource` (openapi `#/components/schemas/AlternateTitleResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AlternateTitleResource {
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "seasonNumber", skip_serializing_if = "Option::is_none")]
    pub season_number: Option<i32>,
    #[serde(rename = "sceneSeasonNumber", skip_serializing_if = "Option::is_none")]
    pub scene_season_number: Option<i32>,
    #[serde(rename = "sceneOrigin", skip_serializing_if = "Option::is_none")]
    pub scene_origin: Option<String>,
    #[serde(rename = "comment", skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Upstream `ApiInfoResource` (openapi `#/components/schemas/ApiInfoResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiInfoResource {
    #[serde(rename = "current", skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(rename = "deprecated", skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<Vec<String>>,
}

api_enum! {
    /// Upstream `ApplyTags` (openapi `#/components/schemas/ApplyTags`).
    pub enum ApplyTags {
        Add = ("add", 0),
        Remove = ("remove", 1),
        Replace = ("replace", 2),
    }
}

api_enum! {
    /// Upstream `AuthenticationRequiredType` (openapi `#/components/schemas/AuthenticationRequiredType`).
    pub enum AuthenticationRequiredType {
        Enabled = ("enabled", 0),
        DisabledForLocalAddresses = ("disabledForLocalAddresses", 1),
        DisabledForLocalhost = ("disabledForLocalhost", 2),
    }
}

api_enum! {
    /// Upstream `AuthenticationType` (openapi `#/components/schemas/AuthenticationType`).
    pub enum AuthenticationType {
        None = ("none", 0),
        Basic = ("basic", 1),
        Forms = ("forms", 2),
        External = ("external", 3),
        Oidc = ("oidc", 4),
    }
}

/// Upstream `AutoTaggingResource` (openapi `#/components/schemas/AutoTaggingResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoTaggingResource {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "removeTagsAutomatically")]
    pub remove_tags_automatically: bool,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "specifications", skip_serializing_if = "Option::is_none")]
    pub specifications: Option<Vec<AutoTaggingSpecificationSchema>>,
}

/// Upstream `AutoTaggingSpecificationSchema` (openapi `#/components/schemas/AutoTaggingSpecificationSchema`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoTaggingSpecificationSchema {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "negate")]
    pub negate: bool,
    #[serde(rename = "required")]
    pub required: bool,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
}

/// Upstream `BackupResource` (openapi `#/components/schemas/BackupResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "type")]
    pub r#type: BackupType,
    #[serde(rename = "size")]
    pub size: i64,
    #[serde(rename = "time", with = "crate::json::utc")]
    pub time: DateTime<Utc>,
}

api_enum! {
    /// Upstream `BackupType` (openapi `#/components/schemas/BackupType`).
    pub enum BackupType {
        Scheduled = ("scheduled", 0),
        Manual = ("manual", 1),
        Update = ("update", 2),
    }
}

/// Upstream `BlocklistBulkResource` (openapi `#/components/schemas/BlocklistBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlocklistBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
}

/// Upstream `BlocklistResource` (openapi `#/components/schemas/BlocklistResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlocklistResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "seriesId")]
    pub series_id: i32,
    #[serde(rename = "episodeIds", skip_serializing_if = "Option::is_none")]
    pub episode_ids: Option<Vec<i32>>,
    #[serde(rename = "sourceTitle", skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "date", with = "crate::json::utc")]
    pub date: DateTime<Utc>,
    #[serde(rename = "protocol")]
    pub protocol: DownloadProtocol,
    #[serde(rename = "indexer", skip_serializing_if = "Option::is_none")]
    pub indexer: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesResource>,
}

api_enum! {
    /// Upstream `CertificateValidationType` (openapi `#/components/schemas/CertificateValidationType`).
    pub enum CertificateValidationType {
        Enabled = ("enabled", 0),
        DisabledForLocalAddresses = ("disabledForLocalAddresses", 1),
        Disabled = ("disabled", 2),
    }
}

/// Upstream `Command` (openapi `#/components/schemas/Command`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Command {
    #[serde(rename = "sendUpdatesToClient")]
    pub send_updates_to_client: bool,
    #[serde(rename = "updateScheduledTask")]
    pub update_scheduled_task: bool,
    #[serde(rename = "completionMessage", skip_serializing_if = "Option::is_none")]
    pub completion_message: Option<String>,
    #[serde(rename = "requiresDiskAccess")]
    pub requires_disk_access: bool,
    #[serde(rename = "isExclusive")]
    pub is_exclusive: bool,
    #[serde(rename = "isLongRunning")]
    pub is_long_running: bool,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        rename = "lastExecutionTime",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub last_execution_time: Option<DateTime<Utc>>,
    #[serde(
        rename = "lastStartTime",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub last_start_time: Option<DateTime<Utc>>,
    #[serde(rename = "trigger")]
    pub trigger: CommandTrigger,
    #[serde(rename = "suppressMessages")]
    pub suppress_messages: bool,
    #[serde(rename = "clientUserAgent", skip_serializing_if = "Option::is_none")]
    pub client_user_agent: Option<String>,
}

api_enum! {
    /// Upstream `CommandPriority` (openapi `#/components/schemas/CommandPriority`).
    pub enum CommandPriority {
        Normal = ("normal", 0),
        High = ("high", 1),
        Low = ("low", -1),
    }
}

/// Upstream `CommandResource` (openapi `#/components/schemas/CommandResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "commandName", skip_serializing_if = "Option::is_none")]
    pub command_name: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "body", skip_serializing_if = "Option::is_none")]
    pub body: Option<Command>,
    #[serde(rename = "priority")]
    pub priority: CommandPriority,
    #[serde(rename = "status")]
    pub status: CommandStatus,
    #[serde(rename = "result")]
    pub result: CommandResult,
    #[serde(rename = "queued", with = "crate::json::utc")]
    pub queued: DateTime<Utc>,
    #[serde(
        rename = "started",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub started: Option<DateTime<Utc>>,
    #[serde(
        rename = "ended",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub ended: Option<DateTime<Utc>>,
    #[serde(rename = "duration", skip_serializing_if = "Option::is_none")]
    pub duration: Option<TimeSpan>,
    #[serde(rename = "exception", skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
    #[serde(rename = "trigger")]
    pub trigger: CommandTrigger,
    #[serde(rename = "clientUserAgent", skip_serializing_if = "Option::is_none")]
    pub client_user_agent: Option<String>,
    #[serde(
        rename = "stateChangeTime",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub state_change_time: Option<DateTime<Utc>>,
    #[serde(rename = "sendUpdatesToClient")]
    pub send_updates_to_client: bool,
    #[serde(rename = "updateScheduledTask")]
    pub update_scheduled_task: bool,
    #[serde(
        rename = "lastExecutionTime",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub last_execution_time: Option<DateTime<Utc>>,
}

api_enum! {
    /// Upstream `CommandResult` (openapi `#/components/schemas/CommandResult`).
    pub enum CommandResult {
        Unknown = ("unknown", 0),
        Successful = ("successful", 1),
        Unsuccessful = ("unsuccessful", 2),
        Indeterminate = ("indeterminate", 3),
    }
}

api_enum! {
    /// Upstream `CommandStatus` (openapi `#/components/schemas/CommandStatus`).
    pub enum CommandStatus {
        Queued = ("queued", 0),
        Started = ("started", 1),
        Completed = ("completed", 2),
        Failed = ("failed", 3),
        Aborted = ("aborted", 4),
        Cancelled = ("cancelled", 5),
        Orphaned = ("orphaned", 6),
    }
}

api_enum! {
    /// Upstream `CommandTrigger` (openapi `#/components/schemas/CommandTrigger`).
    pub enum CommandTrigger {
        Unspecified = ("unspecified", 0),
        Manual = ("manual", 1),
        Scheduled = ("scheduled", 2),
    }
}

/// Upstream `CustomFilterResource` (openapi `#/components/schemas/CustomFilterResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomFilterResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(rename = "label", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "filters", skip_serializing_if = "Option::is_none")]
    pub filters: Option<Vec<serde_json::Map<String, serde_json::Value>>>,
}

/// Upstream `CustomFormatBulkResource` (openapi `#/components/schemas/CustomFormatBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomFormatBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
    #[serde(
        rename = "includeCustomFormatWhenRenaming",
        skip_serializing_if = "Option::is_none"
    )]
    pub include_custom_format_when_renaming: Option<bool>,
}

/// Upstream `CustomFormatResource` (openapi `#/components/schemas/CustomFormatResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomFormatResource {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        rename = "includeCustomFormatWhenRenaming",
        skip_serializing_if = "Option::is_none"
    )]
    pub include_custom_format_when_renaming: Option<bool>,
    #[serde(rename = "specifications", skip_serializing_if = "Option::is_none")]
    pub specifications: Option<Vec<CustomFormatSpecificationSchema>>,
}

/// Upstream `CustomFormatSpecificationSchema` (openapi `#/components/schemas/CustomFormatSpecificationSchema`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomFormatSpecificationSchema {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(rename = "negate")]
    pub negate: bool,
    #[serde(rename = "required")]
    pub required: bool,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
    #[serde(rename = "presets", skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<CustomFormatSpecificationSchema>>,
}

api_enum! {
    /// Upstream `DatabaseType` (openapi `#/components/schemas/DatabaseType`).
    pub enum DatabaseType {
        SQLite = ("sqLite", 0),
        PostgreSQL = ("postgreSQL", 1),
    }
}

/// Upstream `DelayProfileResource` (openapi `#/components/schemas/DelayProfileResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DelayProfileResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "enableUsenet")]
    pub enable_usenet: bool,
    #[serde(rename = "enableTorrent")]
    pub enable_torrent: bool,
    #[serde(rename = "preferredProtocol")]
    pub preferred_protocol: DownloadProtocol,
    #[serde(rename = "usenetDelay")]
    pub usenet_delay: i32,
    #[serde(rename = "torrentDelay")]
    pub torrent_delay: i32,
    #[serde(rename = "bypassIfHighestQuality")]
    pub bypass_if_highest_quality: bool,
    #[serde(rename = "bypassIfAboveCustomFormatScore")]
    pub bypass_if_above_custom_format_score: bool,
    #[serde(rename = "minimumCustomFormatScore")]
    pub minimum_custom_format_score: i32,
    #[serde(rename = "order")]
    pub order: i32,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
}

/// Upstream `DiskSpaceResource` (openapi `#/components/schemas/DiskSpaceResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskSpaceResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "label", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "freeSpace")]
    pub free_space: i64,
    #[serde(rename = "totalSpace")]
    pub total_space: i64,
}

/// Upstream `DownloadClientBulkResource` (openapi `#/components/schemas/DownloadClientBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadClientBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "applyTags")]
    pub apply_tags: ApplyTags,
    #[serde(rename = "enable", skip_serializing_if = "Option::is_none")]
    pub enable: Option<bool>,
    #[serde(rename = "priority", skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    #[serde(
        rename = "removeCompletedDownloads",
        skip_serializing_if = "Option::is_none"
    )]
    pub remove_completed_downloads: Option<bool>,
    #[serde(
        rename = "removeFailedDownloads",
        skip_serializing_if = "Option::is_none"
    )]
    pub remove_failed_downloads: Option<bool>,
}

/// Upstream `DownloadClientConfigResource` (openapi `#/components/schemas/DownloadClientConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadClientConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(
        rename = "downloadClientWorkingFolders",
        skip_serializing_if = "Option::is_none"
    )]
    pub download_client_working_folders: Option<String>,
    #[serde(rename = "enableCompletedDownloadHandling")]
    pub enable_completed_download_handling: bool,
    #[serde(rename = "autoRedownloadFailed")]
    pub auto_redownload_failed: bool,
    #[serde(rename = "autoRedownloadFailedFromInteractiveSearch")]
    pub auto_redownload_failed_from_interactive_search: bool,
}

/// Upstream `DownloadClientResource` (openapi `#/components/schemas/DownloadClientResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadClientResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "configContract", skip_serializing_if = "Option::is_none")]
    pub config_contract: Option<String>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<ProviderMessage>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "presets", skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<DownloadClientResource>>,
    #[serde(rename = "enable")]
    pub enable: bool,
    #[serde(rename = "protocol")]
    pub protocol: DownloadProtocol,
    #[serde(rename = "priority")]
    pub priority: i32,
    #[serde(rename = "removeCompletedDownloads")]
    pub remove_completed_downloads: bool,
    #[serde(rename = "removeFailedDownloads")]
    pub remove_failed_downloads: bool,
}

api_enum! {
    /// Upstream `DownloadProtocol` (openapi `#/components/schemas/DownloadProtocol`).
    pub enum DownloadProtocol {
        Unknown = ("unknown", 0),
        Usenet = ("usenet", 1),
        Torrent = ("torrent", 2),
    }
}

/// Upstream `EpisodeFileListResource` (openapi `#/components/schemas/EpisodeFileListResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeFileListResource {
    #[serde(rename = "episodeFileIds", skip_serializing_if = "Option::is_none")]
    pub episode_file_ids: Option<Vec<i32>>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "sceneName", skip_serializing_if = "Option::is_none")]
    pub scene_name: Option<String>,
    #[serde(rename = "releaseGroup", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
}

/// Upstream `EpisodeFileResource` (openapi `#/components/schemas/EpisodeFileResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeFileResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "seriesId")]
    pub series_id: i32,
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "relativePath", skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "size")]
    pub size: i64,
    #[serde(rename = "dateAdded", with = "crate::json::utc")]
    pub date_added: DateTime<Utc>,
    #[serde(rename = "sceneName", skip_serializing_if = "Option::is_none")]
    pub scene_name: Option<String>,
    #[serde(rename = "releaseGroup", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
    #[serde(rename = "indexerFlags", skip_serializing_if = "Option::is_none")]
    pub indexer_flags: Option<i32>,
    #[serde(rename = "releaseType")]
    pub release_type: ReleaseType,
    #[serde(rename = "mediaInfo", skip_serializing_if = "Option::is_none")]
    pub media_info: Option<MediaInfoResource>,
    #[serde(rename = "qualityCutoffNotMet")]
    pub quality_cutoff_not_met: bool,
}

api_enum! {
    /// Upstream `EpisodeHistoryEventType` (openapi `#/components/schemas/EpisodeHistoryEventType`).
    pub enum EpisodeHistoryEventType {
        Unknown = ("unknown", 0),
        Grabbed = ("grabbed", 1),
        SeriesFolderImported = ("seriesFolderImported", 2),
        DownloadFolderImported = ("downloadFolderImported", 3),
        DownloadFailed = ("downloadFailed", 4),
        EpisodeFileDeleted = ("episodeFileDeleted", 5),
        EpisodeFileRenamed = ("episodeFileRenamed", 6),
        DownloadIgnored = ("downloadIgnored", 7),
    }
}

/// Upstream `EpisodeResource` (openapi `#/components/schemas/EpisodeResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "seriesId")]
    pub series_id: i32,
    #[serde(rename = "tvdbId")]
    pub tvdb_id: i32,
    #[serde(rename = "episodeFileId")]
    pub episode_file_id: i32,
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "episodeNumber")]
    pub episode_number: i32,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "airDate", skip_serializing_if = "Option::is_none")]
    pub air_date: Option<String>,
    #[serde(
        rename = "airDateUtc",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub air_date_utc: Option<DateTime<Utc>>,
    #[serde(
        rename = "lastSearchTime",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub last_search_time: Option<DateTime<Utc>>,
    #[serde(rename = "runtime")]
    pub runtime: i32,
    #[serde(rename = "finaleType", skip_serializing_if = "Option::is_none")]
    pub finale_type: Option<String>,
    #[serde(rename = "overview", skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(rename = "episodeFile", skip_serializing_if = "Option::is_none")]
    pub episode_file: Option<EpisodeFileResource>,
    #[serde(rename = "hasFile")]
    pub has_file: bool,
    #[serde(rename = "monitored")]
    pub monitored: bool,
    #[serde(
        rename = "absoluteEpisodeNumber",
        skip_serializing_if = "Option::is_none"
    )]
    pub absolute_episode_number: Option<i32>,
    #[serde(
        rename = "sceneAbsoluteEpisodeNumber",
        skip_serializing_if = "Option::is_none"
    )]
    pub scene_absolute_episode_number: Option<i32>,
    #[serde(rename = "sceneEpisodeNumber", skip_serializing_if = "Option::is_none")]
    pub scene_episode_number: Option<i32>,
    #[serde(rename = "sceneSeasonNumber", skip_serializing_if = "Option::is_none")]
    pub scene_season_number: Option<i32>,
    #[serde(rename = "unverifiedSceneNumbering")]
    pub unverified_scene_numbering: bool,
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesResource>,
    #[serde(rename = "images", skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<MediaCover>>,
    /// hand: `[JsonIgnore(Condition = WhenWritingDefault)]`, `[SwaggerIgnore]` upstream.
    #[serde(rename = "grabbed", skip_serializing_if = "crate::json::is_false")]
    pub grabbed: bool,
}

api_enum! {
    /// Upstream `EpisodeTitleRequiredType` (openapi `#/components/schemas/EpisodeTitleRequiredType`).
    pub enum EpisodeTitleRequiredType {
        Always = ("always", 0),
        BulkSeasonReleases = ("bulkSeasonReleases", 1),
        Never = ("never", 2),
    }
}

/// Upstream `EpisodesMonitoredResource` (openapi `#/components/schemas/EpisodesMonitoredResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodesMonitoredResource {
    #[serde(rename = "episodeIds", skip_serializing_if = "Option::is_none")]
    pub episode_ids: Option<Vec<i32>>,
    #[serde(rename = "monitored")]
    pub monitored: bool,
}

/// Upstream `Field` (openapi `#/components/schemas/Field`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    #[serde(rename = "order")]
    pub order: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "label", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "unit", skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(rename = "helpText", skip_serializing_if = "Option::is_none")]
    pub help_text: Option<String>,
    #[serde(rename = "helpTextWarning", skip_serializing_if = "Option::is_none")]
    pub help_text_warning: Option<String>,
    #[serde(rename = "helpLink", skip_serializing_if = "Option::is_none")]
    pub help_link: Option<String>,
    #[serde(rename = "value", skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(rename = "advanced")]
    pub advanced: bool,
    #[serde(rename = "selectOptions", skip_serializing_if = "Option::is_none")]
    pub select_options: Option<Vec<SelectOption>>,
    #[serde(
        rename = "selectOptionsProviderAction",
        skip_serializing_if = "Option::is_none"
    )]
    pub select_options_provider_action: Option<String>,
    #[serde(rename = "section", skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(rename = "hidden", skip_serializing_if = "Option::is_none")]
    pub hidden: Option<String>,
    #[serde(rename = "privacy")]
    pub privacy: PrivacyLevel,
    #[serde(rename = "placeholder", skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(rename = "isFloat")]
    pub is_float: bool,
}

api_enum! {
    /// Upstream `FileDateType` (openapi `#/components/schemas/FileDateType`).
    pub enum FileDateType {
        None = ("none", 0),
        LocalAirDate = ("localAirDate", 1),
        UtcAirDate = ("utcAirDate", 2),
    }
}

api_enum! {
    /// Upstream `HealthCheckResult` (openapi `#/components/schemas/HealthCheckResult`).
    pub enum HealthCheckResult {
        Ok = ("ok", 0),
        Notice = ("notice", 1),
        Warning = ("warning", 2),
        Error = ("error", 3),
    }
}

/// Upstream `HealthResource` (openapi `#/components/schemas/HealthResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HealthResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "source", skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(rename = "type")]
    pub r#type: HealthCheckResult,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "wikiUrl", skip_serializing_if = "Option::is_none")]
    pub wiki_url: Option<String>,
}

/// Upstream `HistoryResource` (openapi `#/components/schemas/HistoryResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "episodeId")]
    pub episode_id: i32,
    #[serde(rename = "seriesId")]
    pub series_id: i32,
    #[serde(rename = "sourceTitle", skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
    #[serde(rename = "qualityCutoffNotMet")]
    pub quality_cutoff_not_met: bool,
    #[serde(rename = "date", with = "crate::json::utc")]
    pub date: DateTime<Utc>,
    #[serde(rename = "downloadId", skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(rename = "eventType")]
    pub event_type: EpisodeHistoryEventType,
    #[serde(rename = "data", skip_serializing_if = "Option::is_none")]
    pub data: Option<BTreeMap<String, Option<String>>>,
    #[serde(rename = "episode", skip_serializing_if = "Option::is_none")]
    pub episode: Option<EpisodeResource>,
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesResource>,
}

/// Upstream `HostConfigResource` (openapi `#/components/schemas/HostConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "bindAddress", skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>,
    #[serde(rename = "port")]
    pub port: i32,
    #[serde(rename = "sslPort")]
    pub ssl_port: i32,
    #[serde(rename = "enableSsl")]
    pub enable_ssl: bool,
    #[serde(rename = "launchBrowser")]
    pub launch_browser: bool,
    #[serde(rename = "authenticationMethod")]
    pub authentication_method: AuthenticationType,
    #[serde(rename = "authenticationRequired")]
    pub authentication_required: AuthenticationRequiredType,
    #[serde(rename = "allowedHosts", skip_serializing_if = "Option::is_none")]
    pub allowed_hosts: Option<String>,
    #[serde(rename = "analyticsEnabled")]
    pub analytics_enabled: bool,
    #[serde(rename = "username", skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(rename = "password", skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(
        rename = "passwordConfirmation",
        skip_serializing_if = "Option::is_none"
    )]
    pub password_confirmation: Option<String>,
    #[serde(rename = "oidcAuthority", skip_serializing_if = "Option::is_none")]
    pub oidc_authority: Option<String>,
    #[serde(rename = "oidcClientId", skip_serializing_if = "Option::is_none")]
    pub oidc_client_id: Option<String>,
    #[serde(rename = "oidcClientSecret", skip_serializing_if = "Option::is_none")]
    pub oidc_client_secret: Option<String>,
    #[serde(rename = "oidcUserIdentifier", skip_serializing_if = "Option::is_none")]
    pub oidc_user_identifier: Option<String>,
    #[serde(rename = "oidcScopes", skip_serializing_if = "Option::is_none")]
    pub oidc_scopes: Option<String>,
    #[serde(rename = "logLevel", skip_serializing_if = "Option::is_none")]
    pub log_level: Option<String>,
    #[serde(rename = "logSizeLimit")]
    pub log_size_limit: i32,
    #[serde(rename = "consoleLogLevel", skip_serializing_if = "Option::is_none")]
    pub console_log_level: Option<String>,
    #[serde(rename = "branch", skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(rename = "apiKey", skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(rename = "sslCertPath", skip_serializing_if = "Option::is_none")]
    pub ssl_cert_path: Option<String>,
    #[serde(rename = "sslKeyPath", skip_serializing_if = "Option::is_none")]
    pub ssl_key_path: Option<String>,
    #[serde(rename = "sslCertPassword", skip_serializing_if = "Option::is_none")]
    pub ssl_cert_password: Option<String>,
    #[serde(rename = "urlBase", skip_serializing_if = "Option::is_none")]
    pub url_base: Option<String>,
    #[serde(rename = "trustedNetworks", skip_serializing_if = "Option::is_none")]
    pub trusted_networks: Option<String>,
    #[serde(rename = "instanceName", skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
    #[serde(rename = "applicationUrl", skip_serializing_if = "Option::is_none")]
    pub application_url: Option<String>,
    #[serde(rename = "updateAutomatically")]
    pub update_automatically: bool,
    #[serde(rename = "updateMechanism")]
    pub update_mechanism: UpdateMechanism,
    #[serde(rename = "updateScriptPath", skip_serializing_if = "Option::is_none")]
    pub update_script_path: Option<String>,
    #[serde(rename = "proxyEnabled")]
    pub proxy_enabled: bool,
    #[serde(rename = "proxyType")]
    pub proxy_type: ProxyType,
    #[serde(rename = "proxyHostname", skip_serializing_if = "Option::is_none")]
    pub proxy_hostname: Option<String>,
    #[serde(rename = "proxyPort")]
    pub proxy_port: i32,
    #[serde(rename = "proxyUsername", skip_serializing_if = "Option::is_none")]
    pub proxy_username: Option<String>,
    #[serde(rename = "proxyPassword", skip_serializing_if = "Option::is_none")]
    pub proxy_password: Option<String>,
    #[serde(rename = "proxyBypassFilter", skip_serializing_if = "Option::is_none")]
    pub proxy_bypass_filter: Option<String>,
    #[serde(rename = "proxyBypassLocalAddresses")]
    pub proxy_bypass_local_addresses: bool,
    #[serde(rename = "certificateValidation")]
    pub certificate_validation: CertificateValidationType,
    #[serde(rename = "backupFolder", skip_serializing_if = "Option::is_none")]
    pub backup_folder: Option<String>,
    #[serde(rename = "backupInterval")]
    pub backup_interval: i32,
    #[serde(rename = "backupRetention")]
    pub backup_retention: i32,
    #[serde(rename = "trustCgnatIpAddresses")]
    pub trust_cgnat_ip_addresses: bool,
}

/// Upstream `ImportListBulkResource` (openapi `#/components/schemas/ImportListBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportListBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "applyTags")]
    pub apply_tags: ApplyTags,
    #[serde(rename = "enableAutomaticAdd", skip_serializing_if = "Option::is_none")]
    pub enable_automatic_add: Option<bool>,
    #[serde(rename = "rootFolderPath", skip_serializing_if = "Option::is_none")]
    pub root_folder_path: Option<String>,
    #[serde(rename = "qualityProfileId", skip_serializing_if = "Option::is_none")]
    pub quality_profile_id: Option<i32>,
    #[serde(rename = "tagExisting")]
    pub tag_existing: TagExistingType,
}

/// Upstream `ImportListConfigResource` (openapi `#/components/schemas/ImportListConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportListConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "listSyncLevel")]
    pub list_sync_level: ListSyncLevelType,
    #[serde(rename = "listSyncTag")]
    pub list_sync_tag: i32,
}

/// Upstream `ImportListExclusionBulkResource` (openapi `#/components/schemas/ImportListExclusionBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportListExclusionBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
}

/// Upstream `ImportListExclusionResource` (openapi `#/components/schemas/ImportListExclusionResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportListExclusionResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "tvdbId")]
    pub tvdb_id: i32,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Upstream `ImportListResource` (openapi `#/components/schemas/ImportListResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportListResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "configContract", skip_serializing_if = "Option::is_none")]
    pub config_contract: Option<String>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<ProviderMessage>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "presets", skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<ImportListResource>>,
    #[serde(rename = "enableAutomaticAdd")]
    pub enable_automatic_add: bool,
    #[serde(rename = "searchForMissingEpisodes")]
    pub search_for_missing_episodes: bool,
    #[serde(rename = "shouldMonitor")]
    pub should_monitor: MonitorTypes,
    #[serde(rename = "monitorNewItems")]
    pub monitor_new_items: NewItemMonitorTypes,
    #[serde(rename = "rootFolderPath", skip_serializing_if = "Option::is_none")]
    pub root_folder_path: Option<String>,
    #[serde(rename = "qualityProfileId")]
    pub quality_profile_id: i32,
    #[serde(rename = "seriesType")]
    pub series_type: SeriesTypes,
    #[serde(rename = "language", skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(rename = "seasonFolder")]
    pub season_folder: bool,
    #[serde(rename = "listType")]
    pub list_type: ImportListType,
    #[serde(rename = "listOrder")]
    pub list_order: i32,
    #[serde(rename = "minRefreshInterval")]
    pub min_refresh_interval: TimeSpan,
    #[serde(rename = "tagExisting")]
    pub tag_existing: TagExistingType,
}

api_enum! {
    /// Upstream `ImportListType` (openapi `#/components/schemas/ImportListType`).
    pub enum ImportListType {
        Program = ("program", 0),
        Plex = ("plex", 1),
        Trakt = ("trakt", 2),
        Simkl = ("simkl", 3),
        Tmdb = ("tmdb", 4),
        Other = ("other", 5),
        Advanced = ("advanced", 6),
    }
}

/// Upstream `ImportRejectionResource` (openapi `#/components/schemas/ImportRejectionResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportRejectionResource {
    #[serde(rename = "reason", skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(rename = "type")]
    pub r#type: RejectionType,
}

/// Upstream `IndexerBulkResource` (openapi `#/components/schemas/IndexerBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexerBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "applyTags")]
    pub apply_tags: ApplyTags,
    #[serde(rename = "enableRss", skip_serializing_if = "Option::is_none")]
    pub enable_rss: Option<bool>,
    #[serde(
        rename = "enableAutomaticSearch",
        skip_serializing_if = "Option::is_none"
    )]
    pub enable_automatic_search: Option<bool>,
    #[serde(
        rename = "enableInteractiveSearch",
        skip_serializing_if = "Option::is_none"
    )]
    pub enable_interactive_search: Option<bool>,
    #[serde(rename = "priority", skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    #[serde(
        rename = "seasonSearchMaximumSingleEpisodeAge",
        skip_serializing_if = "Option::is_none"
    )]
    pub season_search_maximum_single_episode_age: Option<i32>,
}

/// Upstream `IndexerConfigResource` (openapi `#/components/schemas/IndexerConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexerConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "minimumAge")]
    pub minimum_age: i32,
    #[serde(rename = "retention")]
    pub retention: i32,
    #[serde(rename = "maximumSize")]
    pub maximum_size: i32,
    #[serde(rename = "rssSyncInterval")]
    pub rss_sync_interval: i32,
}

/// Upstream `IndexerFlagResource` (openapi `#/components/schemas/IndexerFlagResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexerFlagResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "nameLower", skip_serializing_if = "Option::is_none")]
    pub name_lower: Option<String>,
}

/// Upstream `IndexerResource` (openapi `#/components/schemas/IndexerResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexerResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "configContract", skip_serializing_if = "Option::is_none")]
    pub config_contract: Option<String>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<ProviderMessage>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "presets", skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<IndexerResource>>,
    #[serde(rename = "enableRss")]
    pub enable_rss: bool,
    #[serde(rename = "enableAutomaticSearch")]
    pub enable_automatic_search: bool,
    #[serde(rename = "enableInteractiveSearch")]
    pub enable_interactive_search: bool,
    #[serde(rename = "supportsRss")]
    pub supports_rss: bool,
    #[serde(rename = "supportsSearch")]
    pub supports_search: bool,
    #[serde(rename = "protocol")]
    pub protocol: DownloadProtocol,
    #[serde(rename = "priority")]
    pub priority: i32,
    #[serde(rename = "seasonSearchMaximumSingleEpisodeAge")]
    pub season_search_maximum_single_episode_age: i32,
    #[serde(rename = "downloadClientId")]
    pub download_client_id: i32,
}

/// Upstream `Language` (openapi `#/components/schemas/Language`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Language {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Upstream `LanguageProfileItemResource` (openapi `#/components/schemas/LanguageProfileItemResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageProfileItemResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "language", skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(rename = "allowed")]
    pub allowed: bool,
}

/// Upstream `LanguageProfileResource` (openapi `#/components/schemas/LanguageProfileResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageProfileResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "upgradeAllowed")]
    pub upgrade_allowed: bool,
    #[serde(rename = "cutoff", skip_serializing_if = "Option::is_none")]
    pub cutoff: Option<Language>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<LanguageProfileItemResource>>,
}

/// Upstream `LanguageResource` (openapi `#/components/schemas/LanguageResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageResource {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "nameLower", skip_serializing_if = "Option::is_none")]
    pub name_lower: Option<String>,
}

api_enum! {
    /// Upstream `ListSyncLevelType` (openapi `#/components/schemas/ListSyncLevelType`).
    pub enum ListSyncLevelType {
        Disabled = ("disabled", 0),
        LogOnly = ("logOnly", 1),
        KeepAndUnmonitor = ("keepAndUnmonitor", 2),
        KeepAndTag = ("keepAndTag", 3),
    }
}

/// Upstream `LocalizationLanguageResource` (openapi `#/components/schemas/LocalizationLanguageResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalizationLanguageResource {
    #[serde(rename = "identifier", skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
}

/// Upstream `LocalizationResource` (openapi `#/components/schemas/LocalizationResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalizationResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "strings", skip_serializing_if = "Option::is_none")]
    pub strings: Option<BTreeMap<String, Option<String>>>,
}

/// Upstream `LogFileResource` (openapi `#/components/schemas/LogFileResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LogFileResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "filename", skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(rename = "lastWriteTime", with = "crate::json::utc")]
    pub last_write_time: DateTime<Utc>,
    #[serde(rename = "contentsUrl", skip_serializing_if = "Option::is_none")]
    pub contents_url: Option<String>,
    #[serde(rename = "downloadUrl", skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
}

/// Upstream `LogResource` (openapi `#/components/schemas/LogResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LogResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "time", with = "crate::json::utc")]
    pub time: DateTime<Utc>,
    #[serde(rename = "exception", skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
    #[serde(rename = "exceptionType", skip_serializing_if = "Option::is_none")]
    pub exception_type: Option<String>,
    #[serde(rename = "level", skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(rename = "logger", skip_serializing_if = "Option::is_none")]
    pub logger: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "method", skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
}

/// Upstream `ManualImportReprocessResource` (openapi `#/components/schemas/ManualImportReprocessResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManualImportReprocessResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "seriesId")]
    pub series_id: i32,
    #[serde(rename = "seasonNumber", skip_serializing_if = "Option::is_none")]
    pub season_number: Option<i32>,
    #[serde(rename = "episodes", skip_serializing_if = "Option::is_none")]
    pub episodes: Option<Vec<EpisodeResource>>,
    #[serde(rename = "episodeIds", skip_serializing_if = "Option::is_none")]
    pub episode_ids: Option<Vec<i32>>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "releaseGroup", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    #[serde(rename = "downloadId", skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
    #[serde(rename = "indexerFlags")]
    pub indexer_flags: i32,
    #[serde(rename = "releaseType")]
    pub release_type: ReleaseType,
    #[serde(rename = "rejections", skip_serializing_if = "Option::is_none")]
    pub rejections: Option<Vec<ImportRejectionResource>>,
}

/// Upstream `ManualImportResource` (openapi `#/components/schemas/ManualImportResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ManualImportResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "relativePath", skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    #[serde(rename = "folderName", skip_serializing_if = "Option::is_none")]
    pub folder_name: Option<String>,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "size")]
    pub size: i64,
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesResource>,
    #[serde(rename = "seasonNumber", skip_serializing_if = "Option::is_none")]
    pub season_number: Option<i32>,
    #[serde(rename = "episodes", skip_serializing_if = "Option::is_none")]
    pub episodes: Option<Vec<EpisodeResource>>,
    #[serde(rename = "episodeFileId", skip_serializing_if = "Option::is_none")]
    pub episode_file_id: Option<i32>,
    #[serde(rename = "releaseGroup", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "qualityWeight")]
    pub quality_weight: i32,
    #[serde(rename = "downloadId", skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
    #[serde(rename = "indexerFlags")]
    pub indexer_flags: i32,
    #[serde(rename = "releaseType")]
    pub release_type: ReleaseType,
    #[serde(rename = "rejections", skip_serializing_if = "Option::is_none")]
    pub rejections: Option<Vec<ImportRejectionResource>>,
}

/// Upstream `MediaCover` (openapi `#/components/schemas/MediaCover`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaCover {
    #[serde(rename = "coverType")]
    pub cover_type: MediaCoverTypes,
    #[serde(rename = "url", skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(rename = "remoteUrl", skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
}

api_enum! {
    /// Upstream `MediaCoverTypes` (openapi `#/components/schemas/MediaCoverTypes`).
    pub enum MediaCoverTypes {
        Unknown = ("unknown", 0),
        Poster = ("poster", 1),
        Banner = ("banner", 2),
        Fanart = ("fanart", 3),
        Screenshot = ("screenshot", 4),
        Headshot = ("headshot", 5),
        Clearlogo = ("clearlogo", 6),
    }
}

/// Upstream `MediaInfoResource` (openapi `#/components/schemas/MediaInfoResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaInfoResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "audioBitrate")]
    pub audio_bitrate: i64,
    #[serde(rename = "audioChannels")]
    pub audio_channels: f64,
    #[serde(rename = "audioCodec", skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(rename = "audioLanguages", skip_serializing_if = "Option::is_none")]
    pub audio_languages: Option<String>,
    #[serde(rename = "audioStreamCount")]
    pub audio_stream_count: i32,
    #[serde(rename = "videoBitDepth")]
    pub video_bit_depth: i32,
    #[serde(rename = "videoBitrate")]
    pub video_bitrate: i64,
    #[serde(rename = "videoCodec", skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(rename = "videoFps")]
    pub video_fps: f64,
    #[serde(rename = "videoDynamicRange", skip_serializing_if = "Option::is_none")]
    pub video_dynamic_range: Option<String>,
    #[serde(
        rename = "videoDynamicRangeType",
        skip_serializing_if = "Option::is_none"
    )]
    pub video_dynamic_range_type: Option<String>,
    #[serde(rename = "resolution", skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(rename = "runTime", skip_serializing_if = "Option::is_none")]
    pub run_time: Option<String>,
    #[serde(rename = "scanType", skip_serializing_if = "Option::is_none")]
    pub scan_type: Option<String>,
    #[serde(rename = "subtitles", skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<String>,
}

/// Upstream `MediaManagementConfigResource` (openapi `#/components/schemas/MediaManagementConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaManagementConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "autoUnmonitorPreviouslyDownloadedEpisodes")]
    pub auto_unmonitor_previously_downloaded_episodes: bool,
    #[serde(rename = "recycleBin", skip_serializing_if = "Option::is_none")]
    pub recycle_bin: Option<String>,
    #[serde(rename = "recycleBinCleanupDays")]
    pub recycle_bin_cleanup_days: i32,
    #[serde(rename = "downloadPropersAndRepacks")]
    pub download_propers_and_repacks: ProperDownloadTypes,
    #[serde(rename = "createEmptySeriesFolders")]
    pub create_empty_series_folders: bool,
    #[serde(rename = "deleteEmptyFolders")]
    pub delete_empty_folders: bool,
    #[serde(rename = "fileDate")]
    pub file_date: FileDateType,
    #[serde(rename = "rescanAfterRefresh")]
    pub rescan_after_refresh: RescanAfterRefreshType,
    #[serde(rename = "setPermissionsLinux")]
    pub set_permissions_linux: bool,
    #[serde(rename = "chmodFolder", skip_serializing_if = "Option::is_none")]
    pub chmod_folder: Option<String>,
    #[serde(rename = "chownGroup", skip_serializing_if = "Option::is_none")]
    pub chown_group: Option<String>,
    #[serde(rename = "episodeTitleRequired")]
    pub episode_title_required: EpisodeTitleRequiredType,
    #[serde(rename = "skipFreeSpaceCheckWhenGrabbing")]
    pub skip_free_space_check_when_grabbing: bool,
    #[serde(rename = "skipFreeSpaceCheckWhenImporting")]
    pub skip_free_space_check_when_importing: bool,
    #[serde(rename = "minimumFreeSpaceWhenImporting")]
    pub minimum_free_space_when_importing: i32,
    #[serde(rename = "copyUsingHardlinks")]
    pub copy_using_hardlinks: bool,
    #[serde(rename = "useScriptImport")]
    pub use_script_import: bool,
    #[serde(rename = "scriptImportPath", skip_serializing_if = "Option::is_none")]
    pub script_import_path: Option<String>,
    #[serde(rename = "importExtraFiles")]
    pub import_extra_files: bool,
    #[serde(
        rename = "extraFileExtensions",
        skip_serializing_if = "Option::is_none"
    )]
    pub extra_file_extensions: Option<String>,
    #[serde(rename = "enableMediaInfo")]
    pub enable_media_info: bool,
    #[serde(
        rename = "userRejectedExtensions",
        skip_serializing_if = "Option::is_none"
    )]
    pub user_rejected_extensions: Option<String>,
    #[serde(rename = "seasonPackUpgrade")]
    pub season_pack_upgrade: SeasonPackUpgradeType,
    #[serde(rename = "seasonPackUpgradeThreshold")]
    pub season_pack_upgrade_threshold: f64,
}

/// Upstream `MetadataResource` (openapi `#/components/schemas/MetadataResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "configContract", skip_serializing_if = "Option::is_none")]
    pub config_contract: Option<String>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<ProviderMessage>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "presets", skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<MetadataResource>>,
    #[serde(rename = "enable")]
    pub enable: bool,
}

api_enum! {
    /// Upstream `MonitorTypes` (openapi `#/components/schemas/MonitorTypes`).
    pub enum MonitorTypes {
        Unknown = ("unknown", 0),
        All = ("all", 1),
        Future = ("future", 2),
        Missing = ("missing", 3),
        Existing = ("existing", 4),
        FirstSeason = ("firstSeason", 5),
        LastSeason = ("lastSeason", 6),
        LatestSeason = ("latestSeason", 7),
        Pilot = ("pilot", 8),
        Recent = ("recent", 9),
        MonitorSpecials = ("monitorSpecials", 10),
        UnmonitorSpecials = ("unmonitorSpecials", 11),
        None = ("none", 12),
        Skip = ("skip", 13),
    }
}

/// Upstream `MonitoringOptions` (openapi `#/components/schemas/MonitoringOptions`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitoringOptions {
    #[serde(rename = "ignoreEpisodesWithFiles")]
    pub ignore_episodes_with_files: bool,
    #[serde(rename = "ignoreEpisodesWithoutFiles")]
    pub ignore_episodes_without_files: bool,
    #[serde(rename = "monitor")]
    pub monitor: MonitorTypes,
}

/// Upstream `NamingConfigResource` (openapi `#/components/schemas/NamingConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NamingConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "renameEpisodes")]
    pub rename_episodes: bool,
    #[serde(rename = "replaceIllegalCharacters")]
    pub replace_illegal_characters: bool,
    #[serde(rename = "colonReplacementFormat")]
    pub colon_replacement_format: i32,
    #[serde(
        rename = "customColonReplacementFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_colon_replacement_format: Option<String>,
    #[serde(rename = "multiEpisodeStyle")]
    pub multi_episode_style: i32,
    #[serde(
        rename = "standardEpisodeFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub standard_episode_format: Option<String>,
    #[serde(rename = "dailyEpisodeFormat", skip_serializing_if = "Option::is_none")]
    pub daily_episode_format: Option<String>,
    #[serde(rename = "animeEpisodeFormat", skip_serializing_if = "Option::is_none")]
    pub anime_episode_format: Option<String>,
    #[serde(rename = "seriesFolderFormat", skip_serializing_if = "Option::is_none")]
    pub series_folder_format: Option<String>,
    #[serde(rename = "seasonFolderFormat", skip_serializing_if = "Option::is_none")]
    pub season_folder_format: Option<String>,
    #[serde(
        rename = "specialsFolderFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub specials_folder_format: Option<String>,
}

api_enum! {
    /// Upstream `NewItemMonitorTypes` (openapi `#/components/schemas/NewItemMonitorTypes`).
    pub enum NewItemMonitorTypes {
        All = ("all", 0),
        None = ("none", 1),
    }
}

/// Upstream `NotificationResource` (openapi `#/components/schemas/NotificationResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "fields", skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
    #[serde(rename = "implementationName", skip_serializing_if = "Option::is_none")]
    pub implementation_name: Option<String>,
    #[serde(rename = "implementation", skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(rename = "configContract", skip_serializing_if = "Option::is_none")]
    pub config_contract: Option<String>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<ProviderMessage>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "presets", skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<NotificationResource>>,
    #[serde(rename = "link", skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(rename = "onGrab")]
    pub on_grab: bool,
    #[serde(rename = "onDownload")]
    pub on_download: bool,
    #[serde(rename = "onUpgrade")]
    pub on_upgrade: bool,
    #[serde(rename = "onImportComplete")]
    pub on_import_complete: bool,
    #[serde(rename = "onRename")]
    pub on_rename: bool,
    #[serde(rename = "onSeriesAdd")]
    pub on_series_add: bool,
    #[serde(rename = "onSeriesDelete")]
    pub on_series_delete: bool,
    #[serde(rename = "onEpisodeFileDelete")]
    pub on_episode_file_delete: bool,
    #[serde(rename = "onEpisodeFileDeleteForUpgrade")]
    pub on_episode_file_delete_for_upgrade: bool,
    #[serde(rename = "onHealthIssue")]
    pub on_health_issue: bool,
    #[serde(rename = "includeHealthWarnings")]
    pub include_health_warnings: bool,
    #[serde(rename = "onHealthRestored")]
    pub on_health_restored: bool,
    #[serde(rename = "onApplicationUpdate")]
    pub on_application_update: bool,
    #[serde(rename = "onManualInteractionRequired")]
    pub on_manual_interaction_required: bool,
    #[serde(rename = "supportsOnGrab")]
    pub supports_on_grab: bool,
    #[serde(rename = "supportsOnDownload")]
    pub supports_on_download: bool,
    #[serde(rename = "supportsOnUpgrade")]
    pub supports_on_upgrade: bool,
    #[serde(rename = "supportsOnImportComplete")]
    pub supports_on_import_complete: bool,
    #[serde(rename = "supportsOnRename")]
    pub supports_on_rename: bool,
    #[serde(rename = "supportsOnSeriesAdd")]
    pub supports_on_series_add: bool,
    #[serde(rename = "supportsOnSeriesDelete")]
    pub supports_on_series_delete: bool,
    #[serde(rename = "supportsOnEpisodeFileDelete")]
    pub supports_on_episode_file_delete: bool,
    #[serde(rename = "supportsOnEpisodeFileDeleteForUpgrade")]
    pub supports_on_episode_file_delete_for_upgrade: bool,
    #[serde(rename = "supportsOnHealthIssue")]
    pub supports_on_health_issue: bool,
    #[serde(rename = "supportsOnHealthRestored")]
    pub supports_on_health_restored: bool,
    #[serde(rename = "supportsOnApplicationUpdate")]
    pub supports_on_application_update: bool,
    #[serde(rename = "supportsOnManualInteractionRequired")]
    pub supports_on_manual_interaction_required: bool,
    #[serde(rename = "testCommand", skip_serializing_if = "Option::is_none")]
    pub test_command: Option<String>,
}

/// Upstream `ParseResource` (openapi `#/components/schemas/ParseResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParseResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "parsedEpisodeInfo", skip_serializing_if = "Option::is_none")]
    pub parsed_episode_info: Option<ParsedEpisodeInfoResource>,
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesResource>,
    #[serde(rename = "episodes", skip_serializing_if = "Option::is_none")]
    pub episodes: Option<Vec<EpisodeResource>>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
}

/// Upstream `ParsedEpisodeInfoResource` (openapi `#/components/schemas/ParsedEpisodeInfoResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParsedEpisodeInfoResource {
    #[serde(rename = "releaseTitle", skip_serializing_if = "Option::is_none")]
    pub release_title: Option<String>,
    #[serde(rename = "seriesTitle", skip_serializing_if = "Option::is_none")]
    pub series_title: Option<String>,
    #[serde(rename = "seriesTitleInfo", skip_serializing_if = "Option::is_none")]
    pub series_title_info: Option<SeriesTitleInfo>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "seasonNumbers", skip_serializing_if = "Option::is_none")]
    pub season_numbers: Option<Vec<i32>>,
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "episodeNumbers", skip_serializing_if = "Option::is_none")]
    pub episode_numbers: Option<Vec<i32>>,
    #[serde(
        rename = "absoluteEpisodeNumbers",
        skip_serializing_if = "Option::is_none"
    )]
    pub absolute_episode_numbers: Option<Vec<i32>>,
    #[serde(
        rename = "specialAbsoluteEpisodeNumbers",
        skip_serializing_if = "Option::is_none"
    )]
    pub special_absolute_episode_numbers: Option<Vec<f64>>,
    #[serde(rename = "airDate", skip_serializing_if = "Option::is_none")]
    pub air_date: Option<String>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "fullSeason")]
    pub full_season: bool,
    #[serde(rename = "isPartialSeason")]
    pub is_partial_season: bool,
    #[serde(rename = "isMultiSeason")]
    pub is_multi_season: bool,
    #[serde(rename = "isSeasonExtra")]
    pub is_season_extra: bool,
    #[serde(rename = "isSplitEpisode")]
    pub is_split_episode: bool,
    #[serde(rename = "isMiniSeries")]
    pub is_mini_series: bool,
    #[serde(rename = "special")]
    pub special: bool,
    #[serde(rename = "releaseGroup", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    #[serde(rename = "releaseHash", skip_serializing_if = "Option::is_none")]
    pub release_hash: Option<String>,
    #[serde(rename = "seasonPart")]
    pub season_part: i32,
    #[serde(rename = "releaseTokens", skip_serializing_if = "Option::is_none")]
    pub release_tokens: Option<String>,
    #[serde(rename = "dailyPart", skip_serializing_if = "Option::is_none")]
    pub daily_part: Option<i32>,
    #[serde(rename = "isDaily")]
    pub is_daily: bool,
    #[serde(rename = "isAbsoluteNumbering")]
    pub is_absolute_numbering: bool,
    #[serde(rename = "isPossibleSpecialEpisode")]
    pub is_possible_special_episode: bool,
    #[serde(rename = "isPossibleSceneSeasonSpecial")]
    pub is_possible_scene_season_special: bool,
    #[serde(rename = "releaseType")]
    pub release_type: ReleaseType,
}

/// Upstream `PingResource` (openapi `#/components/schemas/PingResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PingResource {
    #[serde(rename = "status", skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

api_enum! {
    /// Upstream `PrivacyLevel` (openapi `#/components/schemas/PrivacyLevel`).
    pub enum PrivacyLevel {
        Normal = ("normal", 0),
        Password = ("password", 1),
        ApiKey = ("apiKey", 2),
        UserName = ("userName", 3),
    }
}

/// Upstream `ProblemDetails` (openapi `#/components/schemas/ProblemDetails`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProblemDetails {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "status", skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
    #[serde(rename = "detail", skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(rename = "instance", skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
}

/// Upstream `ProfileFormatItemResource` (openapi `#/components/schemas/ProfileFormatItemResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileFormatItemResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "format")]
    pub format: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "score")]
    pub score: i32,
}

api_enum! {
    /// Upstream `ProperDownloadTypes` (openapi `#/components/schemas/ProperDownloadTypes`).
    pub enum ProperDownloadTypes {
        PreferAndUpgrade = ("preferAndUpgrade", 0),
        DoNotUpgrade = ("doNotUpgrade", 1),
        DoNotPrefer = ("doNotPrefer", 2),
    }
}

/// Upstream `ProviderMessage` (openapi `#/components/schemas/ProviderMessage`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderMessage {
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "type")]
    pub r#type: ProviderMessageType,
}

api_enum! {
    /// Upstream `ProviderMessageType` (openapi `#/components/schemas/ProviderMessageType`).
    pub enum ProviderMessageType {
        Info = ("info", 0),
        Warning = ("warning", 1),
        Error = ("error", 2),
    }
}

api_enum! {
    /// Upstream `ProxyType` (openapi `#/components/schemas/ProxyType`).
    pub enum ProxyType {
        Http = ("http", 0),
        Socks4 = ("socks4", 1),
        Socks5 = ("socks5", 2),
    }
}

/// Upstream `Quality` (openapi `#/components/schemas/Quality`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Quality {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "source")]
    pub source: QualitySource,
    #[serde(rename = "resolution")]
    pub resolution: i32,
}

/// Upstream `QualityDefinitionLimitsResource` (openapi `#/components/schemas/QualityDefinitionLimitsResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityDefinitionLimitsResource {
    #[serde(rename = "min")]
    pub min: i32,
    #[serde(rename = "max")]
    pub max: i32,
}

/// Upstream `QualityDefinitionResource` (openapi `#/components/schemas/QualityDefinitionResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityDefinitionResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "weight")]
    pub weight: i32,
    #[serde(rename = "minSize", skip_serializing_if = "Option::is_none")]
    pub min_size: Option<f64>,
    #[serde(rename = "maxSize", skip_serializing_if = "Option::is_none")]
    pub max_size: Option<f64>,
    #[serde(rename = "preferredSize", skip_serializing_if = "Option::is_none")]
    pub preferred_size: Option<f64>,
}

/// Upstream `QualityModel` (openapi `#/components/schemas/QualityModel`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityModel {
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
    #[serde(rename = "revision", skip_serializing_if = "Option::is_none")]
    pub revision: Option<Revision>,
}

/// Upstream `QualityProfileQualityItemResource` (openapi `#/components/schemas/QualityProfileQualityItemResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityProfileQualityItemResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
    #[serde(rename = "items", skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<QualityProfileQualityItemResource>>,
    #[serde(rename = "allowed")]
    pub allowed: bool,
    #[serde(rename = "minSize", skip_serializing_if = "Option::is_none")]
    pub min_size: Option<f64>,
    #[serde(rename = "maxSize", skip_serializing_if = "Option::is_none")]
    pub max_size: Option<f64>,
    #[serde(rename = "preferredSize", skip_serializing_if = "Option::is_none")]
    pub preferred_size: Option<f64>,
}

/// Upstream `QualityProfileResource` (openapi `#/components/schemas/QualityProfileResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityProfileResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "upgradeAllowed")]
    pub upgrade_allowed: bool,
    #[serde(rename = "cutoff")]
    pub cutoff: i32,
    #[serde(rename = "items", skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<QualityProfileQualityItemResource>>,
    #[serde(rename = "minFormatScore")]
    pub min_format_score: i32,
    #[serde(rename = "cutoffFormatScore")]
    pub cutoff_format_score: i32,
    #[serde(rename = "minUpgradeFormatScore")]
    pub min_upgrade_format_score: i32,
    #[serde(rename = "formatItems", skip_serializing_if = "Option::is_none")]
    pub format_items: Option<Vec<ProfileFormatItemResource>>,
}

api_enum! {
    /// Upstream `QualitySource` (openapi `#/components/schemas/QualitySource`).
    pub enum QualitySource {
        Unknown = ("unknown", 0),
        Television = ("television", 1),
        TelevisionRaw = ("televisionRaw", 2),
        Web = ("web", 3),
        WebRip = ("webRip", 4),
        Dvd = ("dvd", 5),
        Bluray = ("bluray", 6),
        BlurayRaw = ("blurayRaw", 7),
    }
}

/// Upstream `QueueBulkResource` (openapi `#/components/schemas/QueueBulkResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueBulkResource {
    #[serde(rename = "ids", skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<i32>>,
}

/// Upstream `QueueResource` (openapi `#/components/schemas/QueueResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "seriesId", skip_serializing_if = "Option::is_none")]
    pub series_id: Option<i32>,
    #[serde(rename = "episodeId", skip_serializing_if = "Option::is_none")]
    pub episode_id: Option<i32>,
    #[serde(rename = "seasonNumber", skip_serializing_if = "Option::is_none")]
    pub season_number: Option<i32>,
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesResource>,
    #[serde(rename = "episode", skip_serializing_if = "Option::is_none")]
    pub episode: Option<EpisodeResource>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
    #[serde(rename = "size")]
    pub size: f64,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        rename = "estimatedCompletionTime",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub estimated_completion_time: Option<DateTime<Utc>>,
    #[serde(
        rename = "added",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub added: Option<DateTime<Utc>>,
    #[serde(rename = "status")]
    pub status: QueueStatus,
    #[serde(rename = "trackedDownloadStatus")]
    pub tracked_download_status: TrackedDownloadStatus,
    #[serde(rename = "trackedDownloadState")]
    pub tracked_download_state: TrackedDownloadState,
    #[serde(rename = "statusMessages", skip_serializing_if = "Option::is_none")]
    pub status_messages: Option<Vec<TrackedDownloadStatusMessage>>,
    #[serde(rename = "errorMessage", skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(rename = "downloadId", skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
    #[serde(rename = "protocol")]
    pub protocol: DownloadProtocol,
    #[serde(rename = "downloadClient", skip_serializing_if = "Option::is_none")]
    pub download_client: Option<String>,
    #[serde(rename = "downloadClientHasPostImportCategory")]
    pub download_client_has_post_import_category: bool,
    #[serde(rename = "indexer", skip_serializing_if = "Option::is_none")]
    pub indexer: Option<String>,
    #[serde(rename = "outputPath", skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    #[serde(rename = "episodeHasFile")]
    pub episode_has_file: bool,
    /// Deprecated upstream.
    #[serde(rename = "sizeleft")]
    pub sizeleft: f64,
    /// Deprecated upstream.
    #[serde(rename = "timeleft", skip_serializing_if = "Option::is_none")]
    pub timeleft: Option<TimeSpan>,
}

api_enum! {
    /// Upstream `QueueStatus` (openapi `#/components/schemas/QueueStatus`).
    pub enum QueueStatus {
        Unknown = ("unknown", 0),
        Queued = ("queued", 1),
        Paused = ("paused", 2),
        Downloading = ("downloading", 3),
        Completed = ("completed", 4),
        Failed = ("failed", 5),
        Warning = ("warning", 6),
        Delay = ("delay", 7),
        DownloadClientUnavailable = ("downloadClientUnavailable", 8),
        Fallback = ("fallback", 9),
    }
}

/// Upstream `QueueStatusResource` (openapi `#/components/schemas/QueueStatusResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueStatusResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "totalCount")]
    pub total_count: i32,
    #[serde(rename = "count")]
    pub count: i32,
    #[serde(rename = "unknownCount")]
    pub unknown_count: i32,
    #[serde(rename = "errors")]
    pub errors: bool,
    #[serde(rename = "warnings")]
    pub warnings: bool,
    #[serde(rename = "unknownErrors")]
    pub unknown_errors: bool,
    #[serde(rename = "unknownWarnings")]
    pub unknown_warnings: bool,
}

/// Upstream `Ratings` (openapi `#/components/schemas/Ratings`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ratings {
    #[serde(rename = "votes")]
    pub votes: i32,
    #[serde(rename = "value")]
    pub value: f64,
}

api_enum! {
    /// Upstream `RejectionType` (openapi `#/components/schemas/RejectionType`).
    pub enum RejectionType {
        Permanent = ("permanent", 0),
        Temporary = ("temporary", 1),
    }
}

/// Upstream `ReleaseEpisodeResource` (openapi `#/components/schemas/ReleaseEpisodeResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseEpisodeResource {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "episodeNumber")]
    pub episode_number: i32,
    #[serde(
        rename = "absoluteEpisodeNumber",
        skip_serializing_if = "Option::is_none"
    )]
    pub absolute_episode_number: Option<i32>,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Upstream `ReleaseProfileResource` (openapi `#/components/schemas/ReleaseProfileResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseProfileResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "enabled")]
    pub enabled: bool,
    #[serde(rename = "required", skip_serializing_if = "Option::is_none")]
    pub required: Option<serde_json::Value>,
    #[serde(rename = "ignored", skip_serializing_if = "Option::is_none")]
    pub ignored: Option<serde_json::Value>,
    #[serde(rename = "airDateRestriction")]
    pub air_date_restriction: bool,
    #[serde(rename = "airDateGracePeriod")]
    pub air_date_grace_period: i32,
    #[serde(rename = "allowSeasonPackWithoutAllEpisodesAired")]
    pub allow_season_pack_without_all_episodes_aired: bool,
    #[serde(rename = "indexerId")]
    pub indexer_id: i32,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "excludedTags", skip_serializing_if = "Option::is_none")]
    pub excluded_tags: Option<Vec<i32>>,
}

/// Upstream `ReleaseResource` (openapi `#/components/schemas/ReleaseResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "guid", skip_serializing_if = "Option::is_none")]
    pub guid: Option<String>,
    #[serde(rename = "quality", skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityModel>,
    #[serde(rename = "qualityWeight")]
    pub quality_weight: i32,
    #[serde(rename = "age")]
    pub age: i32,
    #[serde(rename = "ageHours")]
    pub age_hours: f64,
    #[serde(rename = "ageMinutes")]
    pub age_minutes: f64,
    #[serde(rename = "size")]
    pub size: i64,
    #[serde(rename = "indexerId")]
    pub indexer_id: i32,
    #[serde(rename = "indexer", skip_serializing_if = "Option::is_none")]
    pub indexer: Option<String>,
    #[serde(rename = "releaseGroup", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    #[serde(rename = "subGroup", skip_serializing_if = "Option::is_none")]
    pub sub_group: Option<String>,
    #[serde(rename = "releaseHash", skip_serializing_if = "Option::is_none")]
    pub release_hash: Option<String>,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "fullSeason")]
    pub full_season: bool,
    #[serde(rename = "sceneSource")]
    pub scene_source: bool,
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "seasonNumbers", skip_serializing_if = "Option::is_none")]
    pub season_numbers: Option<Vec<i32>>,
    #[serde(rename = "languages", skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<Language>>,
    #[serde(rename = "languageWeight")]
    pub language_weight: i32,
    #[serde(rename = "airDate", skip_serializing_if = "Option::is_none")]
    pub air_date: Option<String>,
    #[serde(rename = "seriesTitle", skip_serializing_if = "Option::is_none")]
    pub series_title: Option<String>,
    #[serde(rename = "episodeNumbers", skip_serializing_if = "Option::is_none")]
    pub episode_numbers: Option<Vec<i32>>,
    #[serde(
        rename = "absoluteEpisodeNumbers",
        skip_serializing_if = "Option::is_none"
    )]
    pub absolute_episode_numbers: Option<Vec<i32>>,
    #[serde(rename = "mappedSeasonNumber", skip_serializing_if = "Option::is_none")]
    pub mapped_season_number: Option<i32>,
    #[serde(
        rename = "mappedEpisodeNumbers",
        skip_serializing_if = "Option::is_none"
    )]
    pub mapped_episode_numbers: Option<Vec<i32>>,
    #[serde(
        rename = "mappedAbsoluteEpisodeNumbers",
        skip_serializing_if = "Option::is_none"
    )]
    pub mapped_absolute_episode_numbers: Option<Vec<i32>>,
    #[serde(rename = "mappedSeriesId", skip_serializing_if = "Option::is_none")]
    pub mapped_series_id: Option<i32>,
    #[serde(rename = "mappedEpisodeInfo", skip_serializing_if = "Option::is_none")]
    pub mapped_episode_info: Option<Vec<ReleaseEpisodeResource>>,
    #[serde(rename = "approved")]
    pub approved: bool,
    #[serde(rename = "temporarilyRejected")]
    pub temporarily_rejected: bool,
    #[serde(rename = "rejected")]
    pub rejected: bool,
    #[serde(rename = "tvdbId")]
    pub tvdb_id: i32,
    #[serde(rename = "tvRageId")]
    pub tv_rage_id: i32,
    #[serde(rename = "imdbId", skip_serializing_if = "Option::is_none")]
    pub imdb_id: Option<String>,
    #[serde(rename = "rejections", skip_serializing_if = "Option::is_none")]
    pub rejections: Option<Vec<String>>,
    #[serde(rename = "publishDate", with = "crate::json::utc")]
    pub publish_date: DateTime<Utc>,
    #[serde(rename = "commentUrl", skip_serializing_if = "Option::is_none")]
    pub comment_url: Option<String>,
    #[serde(rename = "downloadUrl", skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(rename = "infoUrl", skip_serializing_if = "Option::is_none")]
    pub info_url: Option<String>,
    #[serde(rename = "episodeRequested")]
    pub episode_requested: bool,
    #[serde(rename = "downloadAllowed")]
    pub download_allowed: bool,
    #[serde(rename = "releaseWeight")]
    pub release_weight: i32,
    #[serde(rename = "customFormats", skip_serializing_if = "Option::is_none")]
    pub custom_formats: Option<Vec<CustomFormatResource>>,
    #[serde(rename = "customFormatScore")]
    pub custom_format_score: i32,
    #[serde(rename = "sceneMapping", skip_serializing_if = "Option::is_none")]
    pub scene_mapping: Option<AlternateTitleResource>,
    #[serde(rename = "magnetUrl", skip_serializing_if = "Option::is_none")]
    pub magnet_url: Option<String>,
    #[serde(rename = "infoHash", skip_serializing_if = "Option::is_none")]
    pub info_hash: Option<String>,
    #[serde(rename = "seeders", skip_serializing_if = "Option::is_none")]
    pub seeders: Option<i32>,
    #[serde(rename = "leechers", skip_serializing_if = "Option::is_none")]
    pub leechers: Option<i32>,
    #[serde(rename = "protocol")]
    pub protocol: DownloadProtocol,
    #[serde(rename = "indexerFlags")]
    pub indexer_flags: i32,
    #[serde(rename = "isDaily")]
    pub is_daily: bool,
    #[serde(rename = "isAbsoluteNumbering")]
    pub is_absolute_numbering: bool,
    #[serde(rename = "isPossibleSpecialEpisode")]
    pub is_possible_special_episode: bool,
    #[serde(rename = "special")]
    pub special: bool,
    #[serde(rename = "seriesId", skip_serializing_if = "Option::is_none")]
    pub series_id: Option<i32>,
    #[serde(rename = "episodeId", skip_serializing_if = "Option::is_none")]
    pub episode_id: Option<i32>,
    #[serde(rename = "episodeIds", skip_serializing_if = "Option::is_none")]
    pub episode_ids: Option<Vec<i32>>,
    #[serde(rename = "downloadClientId", skip_serializing_if = "Option::is_none")]
    pub download_client_id: Option<i32>,
    #[serde(rename = "downloadClient", skip_serializing_if = "Option::is_none")]
    pub download_client: Option<String>,
    #[serde(rename = "shouldOverride", skip_serializing_if = "Option::is_none")]
    pub should_override: Option<bool>,
}

api_enum! {
    /// Upstream `ReleaseType` (openapi `#/components/schemas/ReleaseType`).
    pub enum ReleaseType {
        Unknown = ("unknown", 0),
        SingleEpisode = ("singleEpisode", 1),
        MultiEpisode = ("multiEpisode", 2),
        SeasonPack = ("seasonPack", 3),
        MultiSeasonPack = ("multiSeasonPack", 4),
    }
}

/// Upstream `RemotePathMappingResource` (openapi `#/components/schemas/RemotePathMappingResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RemotePathMappingResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "host", skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(rename = "remotePath", skip_serializing_if = "Option::is_none")]
    pub remote_path: Option<String>,
    #[serde(rename = "localPath", skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

/// Upstream `RenameEpisodeResource` (openapi `#/components/schemas/RenameEpisodeResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameEpisodeResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "seriesId")]
    pub series_id: i32,
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "episodeNumbers", skip_serializing_if = "Option::is_none")]
    pub episode_numbers: Option<Vec<i32>>,
    #[serde(rename = "episodeFileId")]
    pub episode_file_id: i32,
    #[serde(rename = "existingPath", skip_serializing_if = "Option::is_none")]
    pub existing_path: Option<String>,
    #[serde(rename = "newPath", skip_serializing_if = "Option::is_none")]
    pub new_path: Option<String>,
}

api_enum! {
    /// Upstream `RescanAfterRefreshType` (openapi `#/components/schemas/RescanAfterRefreshType`).
    pub enum RescanAfterRefreshType {
        Always = ("always", 0),
        AfterManual = ("afterManual", 1),
        Never = ("never", 2),
    }
}

/// Upstream `Revision` (openapi `#/components/schemas/Revision`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Revision {
    #[serde(rename = "version")]
    pub version: i32,
    #[serde(rename = "real")]
    pub real: i32,
    #[serde(rename = "isRepack")]
    pub is_repack: bool,
}

/// Upstream `RootFolderResource` (openapi `#/components/schemas/RootFolderResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RootFolderResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "accessible")]
    pub accessible: bool,
    #[serde(rename = "freeSpace", skip_serializing_if = "Option::is_none")]
    pub free_space: Option<i64>,
    #[serde(rename = "totalSpace", skip_serializing_if = "Option::is_none")]
    pub total_space: Option<i64>,
    #[serde(rename = "unmappedFolders", skip_serializing_if = "Option::is_none")]
    pub unmapped_folders: Option<Vec<UnmappedFolder>>,
}

api_enum! {
    /// Upstream `RuntimeMode` (openapi `#/components/schemas/RuntimeMode`).
    pub enum RuntimeMode {
        Console = ("console", 0),
        Service = ("service", 1),
        Tray = ("tray", 2),
    }
}

api_enum! {
    /// Upstream `SeasonPackUpgradeType` (openapi `#/components/schemas/SeasonPackUpgradeType`).
    pub enum SeasonPackUpgradeType {
        All = ("all", 0),
        Threshold = ("threshold", 1),
        Any = ("any", 2),
    }
}

/// Upstream `SeasonPassResource` (openapi `#/components/schemas/SeasonPassResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeasonPassResource {
    #[serde(rename = "series", skip_serializing_if = "Option::is_none")]
    pub series: Option<Vec<SeasonPassSeriesResource>>,
    #[serde(rename = "monitoringOptions", skip_serializing_if = "Option::is_none")]
    pub monitoring_options: Option<MonitoringOptions>,
}

/// Upstream `SeasonPassSeriesResource` (openapi `#/components/schemas/SeasonPassSeriesResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeasonPassSeriesResource {
    #[serde(rename = "id")]
    pub id: i32,
    #[serde(rename = "monitored", skip_serializing_if = "Option::is_none")]
    pub monitored: Option<bool>,
    #[serde(rename = "seasons", skip_serializing_if = "Option::is_none")]
    pub seasons: Option<Vec<SeasonResource>>,
}

/// Upstream `SeasonResource` (openapi `#/components/schemas/SeasonResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeasonResource {
    #[serde(rename = "seasonNumber")]
    pub season_number: i32,
    #[serde(rename = "monitored")]
    pub monitored: bool,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "statistics", skip_serializing_if = "Option::is_none")]
    pub statistics: Option<SeasonStatisticsResource>,
    #[serde(rename = "images", skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<MediaCover>>,
}

/// Upstream `SeasonStatisticsResource` (openapi `#/components/schemas/SeasonStatisticsResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeasonStatisticsResource {
    #[serde(
        rename = "nextAiring",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub next_airing: Option<DateTime<Utc>>,
    #[serde(
        rename = "previousAiring",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub previous_airing: Option<DateTime<Utc>>,
    #[serde(rename = "episodeFileCount")]
    pub episode_file_count: i32,
    #[serde(rename = "episodeCount")]
    pub episode_count: i32,
    #[serde(rename = "totalEpisodeCount")]
    pub total_episode_count: i32,
    #[serde(rename = "sizeOnDisk")]
    pub size_on_disk: i64,
    #[serde(rename = "releaseGroups", skip_serializing_if = "Option::is_none")]
    pub release_groups: Option<Vec<String>>,
    #[serde(rename = "percentOfEpisodes")]
    pub percent_of_episodes: f64,
}

/// Upstream `SeasonTypeResource` (openapi `#/components/schemas/SeasonTypeResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeasonTypeResource {
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(rename = "seasonNumbers", skip_serializing_if = "Option::is_none")]
    pub season_numbers: Option<Vec<i32>>,
    #[serde(rename = "episodeCount")]
    pub episode_count: i32,
}

/// Upstream `SelectOption` (openapi `#/components/schemas/SelectOption`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectOption {
    #[serde(rename = "value")]
    pub value: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "order")]
    pub order: i32,
    #[serde(rename = "hint", skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Upstream `SeriesEditorResource` (openapi `#/components/schemas/SeriesEditorResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesEditorResource {
    #[serde(rename = "seriesIds", skip_serializing_if = "Option::is_none")]
    pub series_ids: Option<Vec<i32>>,
    #[serde(rename = "monitored", skip_serializing_if = "Option::is_none")]
    pub monitored: Option<bool>,
    #[serde(rename = "monitorNewItems")]
    pub monitor_new_items: NewItemMonitorTypes,
    #[serde(rename = "qualityProfileId", skip_serializing_if = "Option::is_none")]
    pub quality_profile_id: Option<i32>,
    #[serde(rename = "language", skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(rename = "seriesType")]
    pub series_type: SeriesTypes,
    #[serde(rename = "seasonFolder", skip_serializing_if = "Option::is_none")]
    pub season_folder: Option<bool>,
    #[serde(rename = "rootFolderPath", skip_serializing_if = "Option::is_none")]
    pub root_folder_path: Option<String>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "applyTags")]
    pub apply_tags: ApplyTags,
    #[serde(rename = "moveFiles")]
    pub move_files: bool,
    #[serde(rename = "deleteFiles")]
    pub delete_files: bool,
    #[serde(rename = "addImportListExclusion")]
    pub add_import_list_exclusion: bool,
}

/// Upstream `SeriesFolderResource` (openapi `#/components/schemas/SeriesFolderResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesFolderResource {
    #[serde(rename = "language", skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(rename = "folder", skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// Upstream `SeriesResource` (openapi `#/components/schemas/SeriesResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "alternateTitles", skip_serializing_if = "Option::is_none")]
    pub alternate_titles: Option<Vec<AlternateTitleResource>>,
    #[serde(rename = "sortTitle", skip_serializing_if = "Option::is_none")]
    pub sort_title: Option<String>,
    #[serde(rename = "status")]
    pub status: SeriesStatusType,
    #[serde(rename = "ended")]
    pub ended: bool,
    #[serde(rename = "profileName", skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    #[serde(rename = "overview", skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(
        rename = "nextAiring",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub next_airing: Option<DateTime<Utc>>,
    #[serde(
        rename = "previousAiring",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub previous_airing: Option<DateTime<Utc>>,
    #[serde(rename = "network", skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(rename = "airTime", skip_serializing_if = "Option::is_none")]
    pub air_time: Option<String>,
    #[serde(rename = "images", skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<MediaCover>>,
    #[serde(rename = "language", skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(rename = "originalLanguage", skip_serializing_if = "Option::is_none")]
    pub original_language: Option<Language>,
    #[serde(rename = "remotePoster", skip_serializing_if = "Option::is_none")]
    pub remote_poster: Option<String>,
    #[serde(rename = "seasonType", skip_serializing_if = "Option::is_none")]
    pub season_type: Option<String>,
    #[serde(rename = "seasons", skip_serializing_if = "Option::is_none")]
    pub seasons: Option<Vec<SeasonResource>>,
    #[serde(rename = "seasonTypes", skip_serializing_if = "Option::is_none")]
    pub season_types: Option<Vec<SeasonTypeResource>>,
    #[serde(rename = "translations", skip_serializing_if = "Option::is_none")]
    pub translations: Option<Vec<SeriesTranslationResource>>,
    #[serde(rename = "year")]
    pub year: i32,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "pendingPath", skip_serializing_if = "Option::is_none")]
    pub pending_path: Option<String>,
    #[serde(rename = "qualityProfileId")]
    pub quality_profile_id: i32,
    #[serde(rename = "seasonFolder")]
    pub season_folder: bool,
    #[serde(rename = "monitored")]
    pub monitored: bool,
    #[serde(rename = "monitorNewItems")]
    pub monitor_new_items: NewItemMonitorTypes,
    #[serde(rename = "useSceneNumbering")]
    pub use_scene_numbering: bool,
    #[serde(rename = "runtime")]
    pub runtime: i32,
    #[serde(rename = "tvdbId")]
    pub tvdb_id: i32,
    #[serde(rename = "tvRageId")]
    pub tv_rage_id: i32,
    #[serde(rename = "tvMazeId")]
    pub tv_maze_id: i32,
    #[serde(rename = "tmdbId")]
    pub tmdb_id: i32,
    #[serde(
        rename = "firstAired",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub first_aired: Option<DateTime<Utc>>,
    #[serde(
        rename = "lastAired",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub last_aired: Option<DateTime<Utc>>,
    #[serde(rename = "seriesType")]
    pub series_type: SeriesTypes,
    #[serde(rename = "cleanTitle", skip_serializing_if = "Option::is_none")]
    pub clean_title: Option<String>,
    #[serde(rename = "originalTitle", skip_serializing_if = "Option::is_none")]
    pub original_title: Option<String>,
    #[serde(rename = "cleanOriginalTitle", skip_serializing_if = "Option::is_none")]
    pub clean_original_title: Option<String>,
    #[serde(rename = "imdbId", skip_serializing_if = "Option::is_none")]
    pub imdb_id: Option<String>,
    #[serde(rename = "titleSlug", skip_serializing_if = "Option::is_none")]
    pub title_slug: Option<String>,
    #[serde(rename = "rootFolderPath", skip_serializing_if = "Option::is_none")]
    pub root_folder_path: Option<String>,
    #[serde(rename = "folder", skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(rename = "folders", skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<SeriesFolderResource>>,
    #[serde(rename = "certification", skip_serializing_if = "Option::is_none")]
    pub certification: Option<String>,
    #[serde(rename = "genres", skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
    #[serde(rename = "tags", skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<i32>>,
    #[serde(rename = "added", with = "crate::json::utc")]
    pub added: DateTime<Utc>,
    #[serde(rename = "addOptions", skip_serializing_if = "Option::is_none")]
    pub add_options: Option<AddSeriesOptions>,
    #[serde(rename = "ratings", skip_serializing_if = "Option::is_none")]
    pub ratings: Option<Ratings>,
    #[serde(rename = "statistics", skip_serializing_if = "Option::is_none")]
    pub statistics: Option<SeriesStatisticsResource>,
    #[serde(rename = "episodesChanged", skip_serializing_if = "Option::is_none")]
    pub episodes_changed: Option<bool>,
    /// Deprecated upstream.
    #[serde(rename = "languageProfileId")]
    pub language_profile_id: i32,
}

/// Upstream `SeriesStatisticsResource` (openapi `#/components/schemas/SeriesStatisticsResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesStatisticsResource {
    #[serde(rename = "seasonCount")]
    pub season_count: i32,
    #[serde(rename = "episodeFileCount")]
    pub episode_file_count: i32,
    #[serde(rename = "episodeCount")]
    pub episode_count: i32,
    #[serde(rename = "totalEpisodeCount")]
    pub total_episode_count: i32,
    #[serde(rename = "sizeOnDisk")]
    pub size_on_disk: i64,
    #[serde(rename = "releaseGroups", skip_serializing_if = "Option::is_none")]
    pub release_groups: Option<Vec<String>>,
    #[serde(rename = "percentOfEpisodes")]
    pub percent_of_episodes: f64,
}

api_enum! {
    /// Upstream `SeriesStatusType` (openapi `#/components/schemas/SeriesStatusType`).
    pub enum SeriesStatusType {
        Continuing = ("continuing", 0),
        Ended = ("ended", 1),
        Upcoming = ("upcoming", 2),
        Deleted = ("deleted", -1),
    }
}

/// Upstream `SeriesTitleInfo` (openapi `#/components/schemas/SeriesTitleInfo`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesTitleInfo {
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "titleWithoutYear", skip_serializing_if = "Option::is_none")]
    pub title_without_year: Option<String>,
    #[serde(rename = "year")]
    pub year: i32,
    #[serde(rename = "allTitles", skip_serializing_if = "Option::is_none")]
    pub all_titles: Option<Vec<String>>,
}

/// Upstream `SeriesTranslationResource` (openapi `#/components/schemas/SeriesTranslationResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesTranslationResource {
    #[serde(rename = "language", skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "overview", skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
}

api_enum! {
    /// Upstream `SeriesTypes` (openapi `#/components/schemas/SeriesTypes`).
    pub enum SeriesTypes {
        Standard = ("standard", 0),
        Daily = ("daily", 1),
        Anime = ("anime", 2),
    }
}

api_enum! {
    /// Upstream `SortDirection` (openapi `#/components/schemas/SortDirection`).
    pub enum SortDirection {
        Default = ("default", 0),
        Ascending = ("ascending", 1),
        Descending = ("descending", 2),
    }
}

/// Upstream `SystemResource` (openapi `#/components/schemas/SystemResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemResource {
    #[serde(rename = "appName", skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(rename = "instanceName", skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
    #[serde(rename = "version", skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(rename = "buildTime", with = "crate::json::utc")]
    pub build_time: DateTime<Utc>,
    #[serde(rename = "isDebug")]
    pub is_debug: bool,
    #[serde(rename = "isProduction")]
    pub is_production: bool,
    #[serde(rename = "isAdmin")]
    pub is_admin: bool,
    #[serde(rename = "isUserInteractive")]
    pub is_user_interactive: bool,
    #[serde(rename = "startupPath", skip_serializing_if = "Option::is_none")]
    pub startup_path: Option<String>,
    #[serde(rename = "appData", skip_serializing_if = "Option::is_none")]
    pub app_data: Option<String>,
    #[serde(rename = "osName", skip_serializing_if = "Option::is_none")]
    pub os_name: Option<String>,
    #[serde(rename = "osVersion", skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(rename = "isNetCore")]
    pub is_net_core: bool,
    #[serde(rename = "isLinux")]
    pub is_linux: bool,
    #[serde(rename = "isOsx")]
    pub is_osx: bool,
    #[serde(rename = "isWindows")]
    pub is_windows: bool,
    #[serde(rename = "isDocker")]
    pub is_docker: bool,
    #[serde(rename = "isContainerized")]
    pub is_containerized: bool,
    #[serde(rename = "mode")]
    pub mode: RuntimeMode,
    #[serde(rename = "branch", skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(rename = "authentication")]
    pub authentication: AuthenticationType,
    #[serde(rename = "sqliteVersion", skip_serializing_if = "Option::is_none")]
    pub sqlite_version: Option<String>,
    #[serde(rename = "migrationVersion")]
    pub migration_version: i32,
    #[serde(rename = "urlBase", skip_serializing_if = "Option::is_none")]
    pub url_base: Option<String>,
    #[serde(rename = "runtimeVersion", skip_serializing_if = "Option::is_none")]
    pub runtime_version: Option<String>,
    #[serde(rename = "runtimeName", skip_serializing_if = "Option::is_none")]
    pub runtime_name: Option<String>,
    #[serde(rename = "startTime", with = "crate::json::utc")]
    pub start_time: DateTime<Utc>,
    #[serde(rename = "packageVersion", skip_serializing_if = "Option::is_none")]
    pub package_version: Option<String>,
    #[serde(rename = "packageAuthor", skip_serializing_if = "Option::is_none")]
    pub package_author: Option<String>,
    #[serde(rename = "packageUpdateMechanism")]
    pub package_update_mechanism: UpdateMechanism,
    #[serde(
        rename = "packageUpdateMechanismMessage",
        skip_serializing_if = "Option::is_none"
    )]
    pub package_update_mechanism_message: Option<String>,
    #[serde(rename = "databaseVersion", skip_serializing_if = "Option::is_none")]
    pub database_version: Option<String>,
    #[serde(rename = "databaseType")]
    pub database_type: DatabaseType,
}

/// Upstream `TagDetailsResource` (openapi `#/components/schemas/TagDetailsResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TagDetailsResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "label", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "delayProfileIds", skip_serializing_if = "Option::is_none")]
    pub delay_profile_ids: Option<Vec<i32>>,
    #[serde(rename = "importListIds", skip_serializing_if = "Option::is_none")]
    pub import_list_ids: Option<Vec<i32>>,
    #[serde(rename = "notificationIds", skip_serializing_if = "Option::is_none")]
    pub notification_ids: Option<Vec<i32>>,
    #[serde(rename = "restrictionIds", skip_serializing_if = "Option::is_none")]
    pub restriction_ids: Option<Vec<i32>>,
    #[serde(
        rename = "excludedReleaseProfileIds",
        skip_serializing_if = "Option::is_none"
    )]
    pub excluded_release_profile_ids: Option<Vec<i32>>,
    #[serde(rename = "indexerIds", skip_serializing_if = "Option::is_none")]
    pub indexer_ids: Option<Vec<i32>>,
    #[serde(rename = "downloadClientIds", skip_serializing_if = "Option::is_none")]
    pub download_client_ids: Option<Vec<i32>>,
    #[serde(rename = "autoTagIds", skip_serializing_if = "Option::is_none")]
    pub auto_tag_ids: Option<Vec<i32>>,
    #[serde(rename = "seriesIds", skip_serializing_if = "Option::is_none")]
    pub series_ids: Option<Vec<i32>>,
}

api_enum! {
    /// Upstream `TagExistingType` (openapi `#/components/schemas/TagExistingType`).
    pub enum TagExistingType {
        None = ("none", 0),
        Add = ("add", 1),
        Sync = ("sync", 2),
    }
}

/// Upstream `TagResource` (openapi `#/components/schemas/TagResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TagResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "label", skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Upstream `TaskResource` (openapi `#/components/schemas/TaskResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "taskName", skip_serializing_if = "Option::is_none")]
    pub task_name: Option<String>,
    #[serde(rename = "interval")]
    pub interval: i32,
    #[serde(rename = "lastExecution", with = "crate::json::utc")]
    pub last_execution: DateTime<Utc>,
    #[serde(rename = "lastStartTime", with = "crate::json::utc")]
    pub last_start_time: DateTime<Utc>,
    #[serde(rename = "nextExecution", with = "crate::json::utc")]
    pub next_execution: DateTime<Utc>,
    #[serde(rename = "lastDuration")]
    pub last_duration: TimeSpan,
}

api_enum! {
    /// Upstream `TrackedDownloadState` (openapi `#/components/schemas/TrackedDownloadState`).
    pub enum TrackedDownloadState {
        Downloading = ("downloading", 0),
        ImportBlocked = ("importBlocked", 1),
        ImportPending = ("importPending", 2),
        Importing = ("importing", 3),
        Imported = ("imported", 4),
        FailedPending = ("failedPending", 5),
        Failed = ("failed", 6),
        Ignored = ("ignored", 7),
    }
}

api_enum! {
    /// Upstream `TrackedDownloadStatus` (openapi `#/components/schemas/TrackedDownloadStatus`).
    pub enum TrackedDownloadStatus {
        Ok = ("ok", 0),
        Warning = ("warning", 1),
        Error = ("error", 2),
    }
}

/// Upstream `TrackedDownloadStatusMessage` (openapi `#/components/schemas/TrackedDownloadStatusMessage`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackedDownloadStatusMessage {
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "messages", skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<String>>,
}

/// Upstream `UiConfigResource` (openapi `#/components/schemas/UiConfigResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfigResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "firstDayOfWeek")]
    pub first_day_of_week: i32,
    #[serde(
        rename = "calendarWeekColumnHeader",
        skip_serializing_if = "Option::is_none"
    )]
    pub calendar_week_column_header: Option<String>,
    #[serde(rename = "shortDateFormat", skip_serializing_if = "Option::is_none")]
    pub short_date_format: Option<String>,
    #[serde(rename = "longDateFormat", skip_serializing_if = "Option::is_none")]
    pub long_date_format: Option<String>,
    #[serde(rename = "timeFormat", skip_serializing_if = "Option::is_none")]
    pub time_format: Option<String>,
    #[serde(rename = "timeZone", skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    #[serde(rename = "showRelativeDates")]
    pub show_relative_dates: bool,
    #[serde(rename = "enableColorImpairedMode")]
    pub enable_color_impaired_mode: bool,
    #[serde(rename = "theme", skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(rename = "uiLanguage")]
    pub ui_language: i32,
}

/// Upstream `UnmappedFolder` (openapi `#/components/schemas/UnmappedFolder`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UnmappedFolder {
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "path", skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(rename = "relativePath", skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
}

/// Upstream `UpdateChanges` (openapi `#/components/schemas/UpdateChanges`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateChanges {
    #[serde(rename = "new", skip_serializing_if = "Option::is_none")]
    pub new: Option<Vec<String>>,
    #[serde(rename = "fixed", skip_serializing_if = "Option::is_none")]
    pub fixed: Option<Vec<String>>,
}

api_enum! {
    /// Upstream `UpdateMechanism` (openapi `#/components/schemas/UpdateMechanism`).
    pub enum UpdateMechanism {
        BuiltIn = ("builtIn", 0),
        Script = ("script", 1),
        External = ("external", 10),
        Apt = ("apt", 11),
        Docker = ("docker", 12),
    }
}

/// Upstream `UpdateResource` (openapi `#/components/schemas/UpdateResource`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateResource {
    #[serde(rename = "id", skip_serializing_if = "crate::json::is_zero")]
    pub id: i32,
    #[serde(rename = "version", skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(rename = "branch", skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(rename = "releaseDate", with = "crate::json::utc")]
    pub release_date: DateTime<Utc>,
    #[serde(rename = "fileName", skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(rename = "url", skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(rename = "installed")]
    pub installed: bool,
    #[serde(
        rename = "installedOn",
        skip_serializing_if = "Option::is_none",
        with = "crate::json::utc_opt"
    )]
    pub installed_on: Option<DateTime<Utc>>,
    #[serde(rename = "installable")]
    pub installable: bool,
    #[serde(rename = "latest")]
    pub latest: bool,
    #[serde(rename = "changes", skip_serializing_if = "Option::is_none")]
    pub changes: Option<UpdateChanges>,
    #[serde(rename = "hash", skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}
