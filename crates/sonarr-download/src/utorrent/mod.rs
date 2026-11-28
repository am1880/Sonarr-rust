//! uTorrent download client (Web UI API), ported from upstream
//! `NzbDrone.Core/Download/Clients/uTorrent`.

mod proxy;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use self::proxy::UTorrentProxy;
pub use self::proxy::{torrent_status, UTorrentTorrent};
use crate::common::net::{is_localhost, non_blank};
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, ValidationFailure,
};

/// Implementation name.
pub const NAME: &str = "uTorrent";

/// Minimum supported build (uTorrent 3.0).
const MIN_BUILD: i64 = 25406;

/// How long the differential torrent list cache is kept.
const CACHE_TTL: Duration = Duration::from_secs(15 * 60);

/// Queue priority on add (`UTorrentPriority.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum UTorrentPriority {
    Last = 0,
    First = 1,
}

/// Initial state of an added torrent (`UtorrentState.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum UTorrentState {
    Start = 0,
    ForceStart = 1,
    Pause = 2,
    Stop = 3,
}

impl UTorrentState {
    /// Maps a stored integer; unknown values fall back to `Start`.
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::ForceStart,
            2 => Self::Pause,
            3 => Self::Stop,
            _ => Self::Start,
        }
    }

    /// The Web UI action name (upstream `state.ToString().ToLowerInvariant()`).
    pub fn action(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::ForceStart => "forcestart",
            Self::Pause => "pause",
            Self::Stop => "stop",
        }
    }
}

/// uTorrent settings (`UTorrentSettings.cs`). Field names match upstream's
/// stored JSON (camelCase, including upstream's `intialState` spelling).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UTorrentSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tv_category: Option<String>,
    pub tv_imported_category: Option<String>,
    /// [`UTorrentPriority`] as an integer.
    pub recent_tv_priority: i32,
    /// [`UTorrentPriority`] as an integer.
    pub older_tv_priority: i32,
    /// [`UTorrentState`] as an integer.
    #[serde(rename = "intialState")]
    pub initial_state: i32,
}

impl Default for UTorrentSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 8080,
            use_ssl: false,
            url_base: None,
            username: None,
            password: None,
            tv_category: Some("tv-sonarr".to_string()),
            tv_imported_category: None,
            recent_tv_priority: UTorrentPriority::Last as i32,
            older_tv_priority: UTorrentPriority::Last as i32,
            initial_state: UTorrentState::Start as i32,
        }
    }
}

/// The differential torrent list (`UTorrentTorrentCache.cs`).
#[derive(Debug, Clone)]
struct TorrentCache {
    cache_id: Option<String>,
    torrents: Vec<UTorrentTorrent>,
    expires: Instant,
}

/// The uTorrent client (`UTorrent.cs`).
pub struct UTorrent {
    definition: DownloadClientDefinition,
    settings: UTorrentSettings,
    proxy: UTorrentProxy,
    base: TorrentClientBase,
    torrent_cache: Mutex<Option<TorrentCache>>,
}

impl UTorrent {
    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: UTorrentSettings) -> Result<Self, DownloadClientError> {
        Self::from_definition(
            DownloadClientDefinition::default(),
            settings,
            crate::common::http_client()?,
            ClientPorts::default(),
        )
    }

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)).
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: UTorrentSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        let proxy = UTorrentProxy::new(&settings, http);
        Ok(Self {
            definition,
            settings,
            proxy,
            base: TorrentClientBase::new("UTorrent", &ports)?,
            torrent_cache: Mutex::new(None),
        })
    }

    pub fn settings(&self) -> &UTorrentSettings {
        &self.settings
    }

    async fn after_add(
        &self,
        release: &RemoteRelease,
        hash: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy
            .set_torrent_seeding_configuration(hash, release.seed_configuration.as_ref())
            .await?;

        if let Some(category) = non_blank(&self.settings.tv_category) {
            self.proxy.set_torrent_label(hash, category).await?;
        }

        let priority = if release.is_recent {
            self.settings.recent_tv_priority
        } else {
            self.settings.older_tv_priority
        };
        if priority == UTorrentPriority::First as i32 {
            self.proxy.move_torrent_to_top_in_queue(hash).await?;
        }

        self.proxy
            .set_state(hash, UTorrentState::from_i32(self.settings.initial_state))
            .await?;

        Ok(Some(hash.to_string()))
    }

    /// Upstream `GetTorrents`: uses the cache id for a differential list.
    async fn get_torrents(&self) -> Result<Vec<UTorrentTorrent>, DownloadClientError> {
        let cache = self
            .torrent_cache
            .lock()
            .ok()
            .and_then(|c| c.clone())
            .filter(|c| c.expires > Instant::now());

        let response = self
            .proxy
            .get_torrents(cache.as_ref().and_then(|c| c.cache_id.as_deref()))
            .await?;

        let torrents = match (cache, response.torrents) {
            (Some(cache), None) => {
                let mut torrents: Vec<UTorrentTorrent> = cache
                    .torrents
                    .into_iter()
                    .filter(|t| {
                        !response.torrents_changed.iter().any(|c| c.hash == t.hash)
                            && !response.torrents_removed.contains(&t.hash)
                    })
                    .collect();
                torrents.extend(response.torrents_changed);
                torrents
            }
            (_, Some(torrents)) => torrents,
            (None, None) => Vec::new(),
        };

        if let Ok(mut c) = self.torrent_cache.lock() {
            *c = Some(TorrentCache {
                cache_id: response.cache_number,
                torrents: torrents.clone(),
                expires: Instant::now() + CACHE_TTL,
            });
        }

        Ok(torrents)
    }

    fn map_torrent(&self, torrent: UTorrentTorrent) -> Option<DownloadClientItem> {
        if torrent.label != self.settings.tv_category.as_deref().unwrap_or_default() {
            return None;
        }

        let remaining_time =
            (torrent.eta != -1).then(|| Duration::from_secs(torrent.eta.max(0) as u64));

        let root = OsPath::from_option(torrent.root_download_path.as_deref());
        let output_path = if root.is_empty() {
            torrent.name.clone()
        } else if root.file_name().as_deref() == Some(torrent.name.as_str()) {
            root.into_string()
        } else {
            root.join_str(&torrent.name).into_string()
        };

        let (status, message) = if torrent.has_status(torrent_status::ERROR) {
            (
                DownloadItemStatus::Warning,
                Some("uTorrent is reporting an error".to_string()),
            )
        } else if torrent.has_status(torrent_status::LOADED)
            && torrent.has_status(torrent_status::CHECKED)
            && torrent.remaining == 0
            && torrent.progress == 1.0
        {
            (DownloadItemStatus::Completed, None)
        } else if torrent.has_status(torrent_status::PAUSED) {
            (DownloadItemStatus::Paused, None)
        } else if torrent.has_status(torrent_status::STARTED) {
            (DownloadItemStatus::Downloading, None)
        } else {
            (DownloadItemStatus::Queued, None)
        };

        // 'Started' without 'Queued' is when the torrent is 'forced seeding'.
        let can_remove = self.definition.remove_completed_downloads
            && !torrent.has_status(torrent_status::QUEUED)
            && !torrent.has_status(torrent_status::STARTED);

        Some(DownloadClientItem {
            client_info: self.definition.client_info(
                DownloadProtocol::Torrent,
                NAME,
                non_blank(&self.settings.tv_imported_category).is_some(),
            ),
            download_id: torrent.hash,
            category: Some(torrent.label),
            title: torrent.name,
            total_size: torrent.size,
            remaining_size: torrent.remaining,
            remaining_time,
            seed_ratio: Some(torrent.ratio),
            output_path: Some(output_path),
            message,
            status,
            is_encrypted: false,
            can_move_files: can_remove,
            can_be_removed: can_remove,
        })
    }
}

#[async_trait]
impl TorrentAdder for UTorrent {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy.add_torrent_from_url(magnet_link).await?;
        self.after_add(release, hash).await
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy
            .add_torrent_from_file(filename, file_content)
            .await?;
        self.after_add(release, hash).await
    }
}

#[async_trait]
impl DownloadClient for UTorrent {
    fn name(&self) -> &str {
        NAME
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Torrent
    }

    fn definition(&self) -> &DownloadClientDefinition {
        &self.definition
    }

    async fn download(
        &self,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError> {
        self.base.download(self, release).await
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        Ok(self
            .get_torrents()
            .await?
            .into_iter()
            .filter_map(|t| self.map_torrent(t))
            .collect())
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.proxy
            .remove_torrent(&item.download_id, delete_data)
            .await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let config = self.proxy.get_config().await?;
        let flag = |key: &str| config.get(key).map(String::as_str) == Some("true");

        let mut dest_dir: Option<String> = None;

        if flag("dir_active_download_flag") {
            dest_dir = config.get("dir_active_download").cloned();
        }

        if flag("dir_completed_download_flag") {
            dest_dir = config.get("dir_completed_download").cloned();

            if flag("dir_add_label") {
                dest_dir = Some(
                    OsPath::from_option(dest_dir.as_deref())
                        .join_str(self.settings.tv_category.as_deref().unwrap_or_default())
                        .into_string(),
                );
            }
        }

        Ok(DownloadClientInfo {
            is_localhost: is_localhost(&self.settings.host),
            output_root_folders: dest_dir
                .filter(|d| !d.trim().is_empty())
                .into_iter()
                .collect(),
            ..Default::default()
        })
    }

    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        // Set post-import category.
        if let Some(imported) = non_blank(&self.settings.tv_imported_category) {
            if Some(imported) != self.settings.tv_category.as_deref() {
                let hash = item.download_id.to_lowercase();
                self.proxy.set_torrent_label(&hash, imported).await?;

                // The old label must be explicitly removed.
                if let Some(category) = non_blank(&self.settings.tv_category) {
                    self.proxy.remove_torrent_label(&hash, category).await?;
                }
            }
        }
        Ok(())
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        match self.proxy.get_version().await {
            Ok(build) if build < MIN_BUILD => {
                return vec![ValidationFailure::error(
                    "",
                    format!("{NAME} version should be at least 3.0. Version reported is {build}"),
                )];
            }
            Ok(_) => {}
            Err(DownloadClientError::Auth(msg)) => {
                tracing::error!("Failed to test uTorrent: {msg}");
                return vec![
                    ValidationFailure::error("Username", "Authentication Failure").detail(format!(
                        "Please verify your credentials. Also verify if the host running Sonarr isn't blocked from accessing {NAME} by WhiteList limitations in the {NAME} configuration."
                    )),
                ];
            }
            Err(e) => {
                tracing::error!("Failed to test uTorrent: {e}");
                return vec![ValidationFailure::error(
                    "Host",
                    format!("Unable to connect to {NAME}"),
                )
                .detail(e.message())];
            }
        }

        match self.proxy.get_torrents(None).await {
            Ok(_) => Vec::new(),
            Err(e) => {
                tracing::error!("Failed to get torrents: {e}");
                vec![ValidationFailure::error(
                    "",
                    format!("Failed to get the list of torrents: {}", e.message()),
                )]
            }
        }
    }
}
