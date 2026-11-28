//! rTorrent download client (XML-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/rTorrent`. Credentials are sent with
//! Basic auth, or Digest auth when the server's challenge asks for it.

mod proxy;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use self::proxy::{RTorrentProxy, RTorrentTorrent};
use crate::common::net::{is_localhost, non_blank};
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, SeedConfigProvider,
    ValidationFailure, Version,
};

/// Implementation name.
pub const NAME: &str = "rTorrent";

/// The view imported torrents are pushed onto (`<appname>_imported`).
pub const IMPORTED_VIEW: &str = "sonarr_imported";

/// Torrent priority (`RTorrentPriority.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum RTorrentPriority {
    VeryLow = 0,
    Low = 1,
    Normal = 2,
    High = 3,
}

impl RTorrentPriority {
    /// Maps a stored integer to a priority.
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::VeryLow),
            1 => Some(Self::Low),
            2 => Some(Self::Normal),
            3 => Some(Self::High),
            _ => None,
        }
    }
}

/// rTorrent settings (`RTorrentSettings.cs`). Field names match upstream's
/// stored JSON (camelCase).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RTorrentSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    /// URL path of the XML-RPC endpoint (e.g. `RPC2`, `plugins/rpc/rpc.php`).
    pub url_base: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tv_category: Option<String>,
    pub tv_imported_category: Option<String>,
    pub tv_directory: Option<String>,
    /// [`RTorrentPriority`] as an integer.
    pub recent_tv_priority: i32,
    /// [`RTorrentPriority`] as an integer.
    pub older_tv_priority: i32,
    pub add_stopped: bool,
}

impl Default for RTorrentSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 8080,
            use_ssl: false,
            url_base: Some("RPC2".to_string()),
            username: None,
            password: None,
            tv_category: Some("tv-sonarr".to_string()),
            tv_imported_category: None,
            tv_directory: None,
            recent_tv_priority: RTorrentPriority::Normal as i32,
            older_tv_priority: RTorrentPriority::Normal as i32,
            add_stopped: false,
        }
    }
}

/// The rTorrent client (`RTorrent.cs`).
///
/// rTorrent has no seeding goals of its own: finished torrents are only
/// removable once the goals recorded at grab time (the
/// [`SeedConfigProvider`] port) are met.
pub struct RTorrent {
    definition: DownloadClientDefinition,
    settings: RTorrentSettings,
    proxy: RTorrentProxy,
    base: TorrentClientBase,
    seed_config_provider: Option<Arc<dyn SeedConfigProvider>>,
    add_tries: usize,
    add_retry_delay: Duration,
}

impl RTorrent {
    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: RTorrentSettings) -> Result<Self, DownloadClientError> {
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
        settings: RTorrentSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        let proxy = RTorrentProxy::new(&settings, http);
        Ok(Self {
            definition,
            settings,
            proxy,
            base: TorrentClientBase::new("RTorrent", &ports)?,
            seed_config_provider: ports.seed_config,
            add_tries: 10,
            add_retry_delay: Duration::from_millis(500),
        })
    }

    /// Overrides how often (and how far apart) the client checks that an
    /// added torrent shows up (default: 10 tries, 500 ms apart).
    pub fn with_add_verification(mut self, tries: usize, retry_delay: Duration) -> Self {
        self.add_tries = tries.max(1);
        self.add_retry_delay = retry_delay;
        self
    }

    pub fn settings(&self) -> &RTorrentSettings {
        &self.settings
    }

    fn priority(&self, release: &RemoteRelease) -> i32 {
        if release.is_recent {
            self.settings.recent_tv_priority
        } else {
            self.settings.older_tv_priority
        }
    }

    async fn wait_for_torrent(&self, hash: &str) -> bool {
        for i in 0..self.add_tries {
            if self.proxy.has_hash_torrent(hash).await {
                return true;
            }
            if i + 1 < self.add_tries {
                tokio::time::sleep(self.add_retry_delay).await;
            }
        }

        tracing::debug!(
            "Could not find hash {hash} in {} tries at {} ms intervals.",
            self.add_tries,
            self.add_retry_delay.as_millis()
        );
        false
    }

    async fn map_torrent(&self, torrent: RTorrentTorrent) -> Option<DownloadClientItem> {
        // Don't concern ourselves with categories other than specified.
        if let Some(category) = non_blank(&self.settings.tv_category) {
            if torrent.category.as_deref() != Some(category) {
                return None;
            }
        }

        let path = torrent.path.clone().unwrap_or_default();
        if path.trim().is_empty() {
            tracing::warn!(
                "Torrent '{}' has an empty download path and will not be processed. Adjust this to an absolute path in rTorrent",
                torrent.name.as_deref().unwrap_or_default()
            );
            return None;
        }
        if path.starts_with('.') {
            tracing::warn!(
                "Torrent '{}' has a download path starting with '.' and will not be processed. Adjust this to an absolute path in rTorrent",
                torrent.name.as_deref().unwrap_or_default()
            );
            return None;
        }

        let hash = torrent.hash.clone().unwrap_or_default();

        let remaining_time = if torrent.down_rate > 0 {
            Duration::from_secs((torrent.remaining_size / torrent.down_rate).max(0) as u64)
        } else {
            Duration::ZERO
        };

        let status = if torrent.is_finished {
            DownloadItemStatus::Completed
        } else if torrent.is_active {
            DownloadItemStatus::Downloading
        } else {
            DownloadItemStatus::Paused
        };

        let mut can_remove = false;
        if self.definition.remove_completed_downloads && torrent.is_finished {
            let seed_config = match &self.seed_config_provider {
                Some(provider) => provider.get_seed_configuration(&hash).await,
                None => None,
            };

            if let Some(seed_config) = seed_config {
                let ratio = torrent.ratio as f64 / 1000.0;
                if seed_config.ratio.is_some_and(|goal| ratio >= goal) {
                    tracing::trace!("{} has met seed ratio goal", hash);
                    can_remove = true;
                } else if let Some(goal) = seed_config.seed_time {
                    let finished = chrono::DateTime::from_timestamp(torrent.finished_time, 0)
                        .unwrap_or_default();
                    let seeded = chrono::Utc::now() - finished;
                    if seeded.to_std().map(|s| s >= goal).unwrap_or(false) {
                        tracing::trace!("{} has met seed time goal", hash);
                        can_remove = true;
                    }
                } else {
                    tracing::trace!("{} seeding goals have not yet been reached", hash);
                }
            }
        }

        Some(DownloadClientItem {
            client_info: self.definition.client_info(
                DownloadProtocol::Torrent,
                NAME,
                non_blank(&self.settings.tv_imported_category).is_some(),
            ),
            download_id: hash,
            category: torrent.category,
            title: torrent.name.unwrap_or_default(),
            total_size: torrent.total_size,
            remaining_size: torrent.remaining_size,
            remaining_time: Some(remaining_time),
            // Upstream reports rTorrent's raw ratio (permille) here.
            seed_ratio: Some(torrent.ratio as f64),
            output_path: Some(path),
            message: None,
            status,
            is_encrypted: false,
            can_move_files: can_remove,
            can_be_removed: can_remove,
        })
    }
}

#[async_trait]
impl TorrentAdder for RTorrent {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy
            .add_torrent_from_url(
                magnet_link,
                non_blank(&self.settings.tv_category),
                self.priority(release),
                non_blank(&self.settings.tv_directory),
                self.settings.add_stopped,
            )
            .await?;

        // Wait a bit for the magnet to be resolved.
        if !self.wait_for_torrent(hash).await {
            tracing::warn!(
                "rTorrent could not resolve magnet within {} seconds, download may remain stuck: {}.",
                (self.add_tries as u128 * self.add_retry_delay.as_millis()) / 1000,
                release.title
            );
        }

        Ok(Some(hash.to_string()))
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy
            .add_torrent_from_file(
                filename,
                file_content,
                non_blank(&self.settings.tv_category),
                self.priority(release),
                non_blank(&self.settings.tv_directory),
                self.settings.add_stopped,
            )
            .await?;

        if !self.wait_for_torrent(hash).await {
            tracing::debug!(
                "rTorrent didn't add the torrent within {} seconds: {filename}.",
                (self.add_tries as u128 * self.add_retry_delay.as_millis()) / 1000
            );
            return Err(DownloadClientError::Rejected(
                "Downloading torrent failed".to_string(),
            ));
        }

        Ok(Some(hash.to_string()))
    }
}

#[async_trait]
impl DownloadClient for RTorrent {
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
        let torrents = self.proxy.get_torrents().await?;
        tracing::debug!(
            "Retrieved metadata of {} torrents in client",
            torrents.len()
        );

        let mut items = Vec::with_capacity(torrents.len());
        for torrent in torrents {
            if let Some(item) = self.map_torrent(torrent).await {
                items.push(item);
            }
        }
        Ok(items)
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        if delete_data {
            crate::common::delete_item_data(item).await;
        }

        self.proxy.remove_torrent(&item.download_id).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo {
            is_localhost: is_localhost(&self.settings.host),
            ..Default::default()
        })
    }

    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        let hash = item.download_id.to_lowercase();

        // Set post-import label.
        if let Some(imported) = non_blank(&self.settings.tv_imported_category) {
            if Some(imported) != self.settings.tv_category.as_deref() {
                if let Err(e) = self.proxy.set_torrent_label(&hash, imported).await {
                    tracing::warn!(
                        "Failed to set torrent post-import label \"{imported}\" for {} in rTorrent. Does the label exist? {e}",
                        item.title
                    );
                }
            }
        }

        // Set post-import view.
        if let Err(e) = self
            .proxy
            .push_torrent_unique_view(&hash, IMPORTED_VIEW)
            .await
        {
            tracing::warn!(
                "Failed to set torrent post-import view \"{IMPORTED_VIEW}\" for {} in rTorrent. {e}",
                item.title
            );
        }

        Ok(())
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        // Connection / version.
        match self.proxy.get_version().await {
            Ok(version) => {
                if Version::parse_lenient(&version) < Version::new(0, 9, 0) {
                    return vec![ValidationFailure::error(
                        "",
                        format!(
                            "{NAME} version should be at least 0.9.0. Version reported is {version}"
                        ),
                    )];
                }
            }
            Err(e) => {
                tracing::error!("Failed to test rTorrent: {e}");
                return vec![ValidationFailure::error(
                    "Host",
                    format!("Unable to connect to {NAME}"),
                )
                .detail(e.message())];
            }
        }

        let mut failures = Vec::new();

        // Torrent listing.
        if let Err(e) = self.proxy.get_torrents().await {
            tracing::error!("Failed to get torrents: {e}");
            failures.push(ValidationFailure::error(
                "",
                format!("Failed to get the list of torrents: {}", e.message()),
            ));
        }

        // Directory validation (upstream `RTorrentDirectoryValidator`): only
        // checks the path when rTorrent runs on this host.
        if let Some(dir) = non_blank(&self.settings.tv_directory) {
            if self.settings.host == "localhost" || self.settings.host == "127.0.0.1" {
                if let Some(failure) =
                    crate::common::validation::test_folder(dir, "TvDirectory", false).await
                {
                    failures.push(failure);
                }
            }
        }

        failures
    }
}
