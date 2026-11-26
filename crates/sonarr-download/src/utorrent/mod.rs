//! uTorrent download client (Web UI API), ported from upstream
//! `NzbDrone.Core/Download/Clients/uTorrent`.

mod proxy;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use self::proxy::UTorrentProxy;
pub use self::proxy::{torrent_status, UTorrentTorrent};
use crate::rtorrent::torrent_base::{
    self, is_localhost, join_os_path, non_blank, os_path_file_name, TorrentAdder,
};
use crate::{
    DownloadClient, DownloadClientError, DownloadClientInfo, DownloadClientItem,
    DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol, RemoteRelease,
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
    settings: UTorrentSettings,
    proxy: UTorrentProxy,
    fetch_http: reqwest::Client,
    torrent_cache: Mutex<Option<TorrentCache>>,
}

impl UTorrent {
    pub fn new(settings: UTorrentSettings) -> Result<Self, DownloadClientError> {
        let proxy = UTorrentProxy::new(&settings)?;
        Ok(Self {
            settings,
            proxy,
            fetch_http: torrent_base::fetch_client()?,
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
    ) -> Result<String, DownloadClientError> {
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

        Ok(hash.to_string())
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

        let root = torrent.root_download_path.as_deref().unwrap_or_default();
        let output_path = if !root.is_empty() && os_path_file_name(root) == torrent.name {
            root.to_string()
        } else {
            join_os_path(root, &torrent.name)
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
        // Core ANDs this with the definition's `remove_completed_downloads`.
        let can_remove = !torrent.has_status(torrent_status::QUEUED)
            && !torrent.has_status(torrent_status::STARTED);

        Some(DownloadClientItem {
            client_info: DownloadClientItemClientInfo {
                protocol: DownloadProtocol::Torrent,
                type_name: NAME.to_string(),
                has_post_import_category: non_blank(&self.settings.tv_imported_category).is_some(),
                ..Default::default()
            },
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
    ) -> Result<String, DownloadClientError> {
        self.proxy.add_torrent_from_url(magnet_link).await?;
        self.after_add(release, hash).await
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: Vec<u8>,
    ) -> Result<String, DownloadClientError> {
        self.proxy
            .add_torrent_from_file(filename, &file_content)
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

    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        torrent_base::download_torrent(self, &self.fetch_http, release).await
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
                dest_dir = Some(join_os_path(
                    dest_dir.as_deref().unwrap_or_default(),
                    self.settings.tv_category.as_deref().unwrap_or_default(),
                ));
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

    async fn test(&self) -> Result<(), DownloadClientError> {
        let build = self.proxy.get_version().await.map_err(|e| {
            tracing::error!("Failed to test uTorrent: {e}");
            match e {
                DownloadClientError::Auth(_) => DownloadClientError::Auth(format!(
                    "Authentication Failure: please verify your credentials and that {NAME}'s WebUI allows this host."
                )),
                other => DownloadClientError::Unavailable(format!(
                    "Unable to connect to {NAME}: {other}"
                )),
            }
        })?;

        if build < MIN_BUILD {
            return Err(DownloadClientError::Other(format!(
                "{NAME} version should be at least 3.0. Version reported is {build}"
            )));
        }

        self.proxy.get_torrents(None).await.map_err(|e| {
            tracing::error!("Failed to get torrents: {e}");
            DownloadClientError::Other(format!("Failed to get the list of torrents: {e}"))
        })?;

        Ok(())
    }
}
