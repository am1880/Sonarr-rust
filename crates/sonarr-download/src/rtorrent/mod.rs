//! rTorrent download client (XML-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/rTorrent`.

mod proxy;
pub(crate) mod torrent_base;
mod xmlrpc;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use self::proxy::{RTorrentProxy, RTorrentTorrent};
use self::torrent_base::{non_blank, TorrentAdder};
use crate::{
    DownloadClient, DownloadClientError, DownloadClientInfo, DownloadClientItem,
    DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol, RemoteRelease,
    TorrentSeedConfiguration,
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

/// Source of the seeding goals recorded when a release was grabbed
/// (upstream `IDownloadSeedConfigProvider`), keyed by upper-case info hash.
/// rTorrent has no seeding goals of its own, so these decide whether a
/// finished torrent may be removed.
pub trait SeedConfigProvider: Send + Sync {
    fn get_seed_configuration(&self, info_hash: &str) -> Option<TorrentSeedConfiguration>;
}

/// The rTorrent client (`RTorrent.cs`).
pub struct RTorrent {
    settings: RTorrentSettings,
    proxy: RTorrentProxy,
    fetch_http: reqwest::Client,
    seed_config_provider: Option<Arc<dyn SeedConfigProvider>>,
    add_tries: usize,
    add_retry_delay: Duration,
}

impl RTorrent {
    pub fn new(settings: RTorrentSettings) -> Result<Self, DownloadClientError> {
        let proxy = RTorrentProxy::new(&settings)?;
        Ok(Self {
            settings,
            proxy,
            fetch_http: torrent_base::fetch_client()?,
            seed_config_provider: None,
            add_tries: 10,
            add_retry_delay: Duration::from_millis(500),
        })
    }

    /// Sets the provider of cached seeding goals used by [`get_items`]
    /// to decide `can_move_files` / `can_be_removed`.
    ///
    /// [`get_items`]: DownloadClient::get_items
    pub fn with_seed_config_provider(mut self, provider: Arc<dyn SeedConfigProvider>) -> Self {
        self.seed_config_provider = Some(provider);
        self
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

    fn map_torrent(&self, torrent: RTorrentTorrent) -> Option<DownloadClientItem> {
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

        // Upstream only decides removal when the definition removes completed
        // downloads; core ANDs these with that flag.
        let mut can_remove = false;
        if torrent.is_finished {
            let seed_config = self
                .seed_config_provider
                .as_ref()
                .and_then(|p| p.get_seed_configuration(&hash));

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
            client_info: DownloadClientItemClientInfo {
                protocol: DownloadProtocol::Torrent,
                type_name: NAME.to_string(),
                has_post_import_category: non_blank(&self.settings.tv_imported_category).is_some(),
                ..Default::default()
            },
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
    ) -> Result<String, DownloadClientError> {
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

        Ok(hash.to_string())
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: Vec<u8>,
    ) -> Result<String, DownloadClientError> {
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

        Ok(hash.to_string())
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

    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        torrent_base::download_torrent(self, &self.fetch_http, release).await
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let torrents = self.proxy.get_torrents().await?;
        tracing::debug!(
            "Retrieved metadata of {} torrents in client",
            torrents.len()
        );

        Ok(torrents
            .into_iter()
            .filter_map(|t| self.map_torrent(t))
            .collect())
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        if delete_data {
            torrent_base::delete_item_data(&item.title, item.output_path.as_deref()).await;
        }

        self.proxy.remove_torrent(&item.download_id).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo {
            is_localhost: torrent_base::is_localhost(&self.settings.host),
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

    async fn test(&self) -> Result<(), DownloadClientError> {
        // Connection / version.
        let version = self.proxy.get_version().await.map_err(|e| {
            tracing::error!("Failed to test rTorrent: {e}");
            DownloadClientError::Unavailable(format!("Unable to connect to {NAME}: {e}"))
        })?;

        if !version_at_least(&version, &[0, 9, 0]) {
            return Err(DownloadClientError::Other(format!(
                "{NAME} version should be at least 0.9.0. Version reported is {version}"
            )));
        }

        // Torrent listing.
        self.proxy.get_torrents().await.map_err(|e| {
            tracing::error!("Failed to get torrents: {e}");
            DownloadClientError::Other(format!("Failed to get the list of torrents: {e}"))
        })?;

        // Directory validation (upstream `RTorrentDirectoryValidator`): only
        // checks the path when rTorrent runs on this host.
        if let Some(dir) = non_blank(&self.settings.tv_directory) {
            if self.settings.host == "localhost" || self.settings.host == "127.0.0.1" {
                let exists = tokio::fs::metadata(dir)
                    .await
                    .map(|m| m.is_dir())
                    .unwrap_or(false);
                if !exists {
                    return Err(DownloadClientError::Other(format!(
                        "Folder '{dir}' does not exist"
                    )));
                }
            }
        }

        Ok(())
    }
}

/// Compares a dotted version string against a minimum (upstream
/// `new Version(version) < new Version("0.9.0")`).
fn version_at_least(version: &str, minimum: &[u64]) -> bool {
    let parts: Vec<u64> = version
        .split('.')
        .map(|p| {
            p.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect();

    for (i, min) in minimum.iter().enumerate() {
        let v = parts.get(i).copied().unwrap_or(0);
        if v != *min {
            return v > *min;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(version_at_least("0.9.0", &[0, 9, 0]));
        assert!(version_at_least("0.9.8", &[0, 9, 0]));
        assert!(version_at_least("0.10.1", &[0, 9, 0]));
        assert!(!version_at_least("0.8.9", &[0, 9, 0]));
        assert!(!version_at_least("0.0.0", &[0, 9, 0]));
    }
}
