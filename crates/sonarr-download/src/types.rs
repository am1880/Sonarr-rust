use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Download protocol (upstream `Indexers/DownloadProtocol.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i32)]
pub enum DownloadProtocol {
    #[default]
    Unknown = 0,
    Usenet = 1,
    Torrent = 2,
}

/// State of an item in a download client (`DownloadItemStatus.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i32)]
pub enum DownloadItemStatus {
    #[default]
    Queued = 0,
    Paused = 1,
    Downloading = 2,
    Completed = 3,
    Failed = 4,
    Warning = 5,
}

/// Which client an item came from (`DownloadClientItemClientInfo`).
///
/// Implementations fill `protocol` and `type_name`; `sonarr-core` fills `id`,
/// `name` and `remove_completed_downloads` from the stored client definition.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DownloadClientItemClientInfo {
    pub protocol: DownloadProtocol,
    /// Implementation name (upstream `Type`, e.g. `"SABnzbd"`).
    pub type_name: String,
    /// Download client definition id (0 until set by core).
    pub id: i32,
    /// User-given client name (empty until set by core).
    pub name: String,
    pub remove_completed_downloads: bool,
    /// Whether the client has a post-import category configured.
    pub has_post_import_category: bool,
}

/// An item (job / torrent) in a download client (`DownloadClientItem.cs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DownloadClientItem {
    pub client_info: DownloadClientItemClientInfo,
    /// Client's id for the item; for torrents the upper-case info hash.
    pub download_id: String,
    pub category: Option<String>,
    pub title: String,
    /// Bytes.
    pub total_size: i64,
    /// Bytes.
    pub remaining_size: i64,
    pub remaining_time: Option<Duration>,
    pub seed_ratio: Option<f64>,
    /// Output path as reported by the client, in the client's own OS path
    /// form (upstream `OsPath`); remote path mapping happens in core.
    pub output_path: Option<String>,
    pub message: Option<String>,
    pub status: DownloadItemStatus,
    pub is_encrypted: bool,
    pub can_move_files: bool,
    pub can_be_removed: bool,
}

/// Client-wide status (`DownloadClientInfo.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DownloadClientInfo {
    pub is_localhost: bool,
    /// Client-side sorting mode, when the client sorts downloads itself
    /// (e.g. SABnzbd's TV sorting); upstream `SortingMode`.
    pub sorting_mode: Option<String>,
    /// Whether the client removes completed downloads by itself.
    pub removes_completed_downloads: bool,
    /// Root output folders, in the client's own OS path form.
    pub output_root_folders: Vec<String>,
}

/// Seeding goals for a torrent (`TorrentSeedConfiguration.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TorrentSeedConfiguration {
    pub ratio: Option<f64>,
    pub seed_time: Option<Duration>,
}

/// Series fields some clients use (labels/tags, blackhole naming, Flood
/// additional tags).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReleaseSeriesInfo {
    pub id: i32,
    pub tvdb_id: i32,
    pub title: String,
    pub title_slug: String,
    pub year: i32,
    pub network: Option<String>,
    /// Tag labels (not ids).
    pub tags: Vec<String>,
}

/// A release to send to a download client: the subset of upstream
/// `RemoteEpisode` that the client implementations read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RemoteRelease {
    /// Release title (used as NZB name / job name / blackhole file name).
    pub title: String,
    pub protocol: DownloadProtocol,
    /// URL of the `.nzb` / `.torrent` (may itself redirect to a magnet).
    pub download_url: Option<String>,
    pub magnet_url: Option<String>,
    /// Upper-case hex info hash, when the indexer supplied one.
    pub info_hash: Option<String>,
    pub indexer: String,
    pub indexer_id: i32,
    pub indexer_priority: i32,
    /// The `.nzb` / `.torrent` contents, when the caller already fetched
    /// them. When `None`, the client fetches `download_url` itself.
    pub file_content: Option<Vec<u8>>,
    /// Any episode aired in the last 14 days (upstream `IsRecentEpisode`):
    /// selects the "recent" vs "older" priority.
    pub is_recent: bool,
    /// Season pack (upstream `ParsedEpisodeInfo.FullSeason`).
    pub full_season: bool,
    /// Mapped season number, when known.
    pub season_number: Option<i32>,
    pub quality: Option<String>,
    pub release_group: Option<String>,
    /// Language names.
    pub languages: Vec<String>,
    pub series: Option<ReleaseSeriesInfo>,
    /// Seeding goals from the indexer settings (torrents only).
    pub seed_configuration: Option<TorrentSeedConfiguration>,
}
