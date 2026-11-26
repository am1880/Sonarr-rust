//! Hadouken download client (JSON-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/Hadouken`.

mod proxy;

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::download_station::support::{self, TorrentAdder};
use crate::{
    DownloadClient, DownloadClientError, DownloadClientInfo, DownloadClientItem,
    DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol, RemoteRelease,
};

use proxy::HadoukenProxy;
pub use proxy::{HadoukenSystemInfo, HadoukenTorrent, HadoukenTorrentState};

/// Hadouken settings (upstream `HadoukenSettings`); field names match the
/// upstream settings JSON.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HadoukenSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub username: String,
    pub password: String,
    pub category: Option<String>,
}

impl Default for HadoukenSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 7070,
            use_ssl: false,
            url_base: None,
            username: String::new(),
            password: String::new(),
            category: Some("sonarr-tv".to_string()),
        }
    }
}

impl std::fmt::Debug for HadoukenSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HadoukenSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("url_base", &self.url_base)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("category", &self.category)
            .finish()
    }
}

impl HadoukenSettings {
    /// Upstream `HadoukenSettingsValidator`.
    pub fn validate(&self) -> Result<(), DownloadClientError> {
        if self.host.trim().is_empty() {
            return Err(DownloadClientError::Other("Host must not be empty.".into()));
        }
        if self.port == 0 {
            return Err(DownloadClientError::Other(
                "Port must be between 1 and 65535.".into(),
            ));
        }
        if self.username.is_empty() {
            return Err(DownloadClientError::Other(
                "Username must not be empty.".into(),
            ));
        }
        if self.password.is_empty() {
            return Err(DownloadClientError::Other(
                "Password must not be empty.".into(),
            ));
        }
        Ok(())
    }

    fn category(&self) -> Option<&str> {
        self.category.as_deref().filter(|c| !c.trim().is_empty())
    }
}

/// The Hadouken client (upstream `Hadouken`).
pub struct Hadouken {
    settings: HadoukenSettings,
    proxy: HadoukenProxy,
    torrent_http: reqwest::Client,
    remove_completed_downloads: bool,
}

impl Hadouken {
    pub const NAME: &'static str = "Hadouken";

    pub fn new(settings: HadoukenSettings) -> Result<Self, DownloadClientError> {
        Self::with_http_client(settings, crate::common::http_client()?)
    }

    pub fn with_http_client(
        settings: HadoukenSettings,
        http: reqwest::Client,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            proxy: HadoukenProxy::new(http),
            settings,
            torrent_http: support::torrent_fetch_client()?,
            remove_completed_downloads: true,
        })
    }

    /// The client definition's "Remove Completed" flag (upstream
    /// `DownloadClientDefinition.RemoveCompletedDownloads`, default `true`),
    /// which gates `can_move_files` / `can_be_removed`.
    pub fn with_remove_completed_downloads(mut self, value: bool) -> Self {
        self.remove_completed_downloads = value;
        self
    }

    pub fn settings(&self) -> &HadoukenSettings {
        &self.settings
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        DownloadClientItemClientInfo {
            protocol: DownloadProtocol::Torrent,
            type_name: Self::NAME.to_string(),
            remove_completed_downloads: self.remove_completed_downloads,
            has_post_import_category: false,
            ..Default::default()
        }
    }

    /// Maps Hadouken torrents to download items (upstream `GetItems` body).
    pub fn map_torrents(&self, torrents: &[HadoukenTorrent]) -> Vec<DownloadClientItem> {
        let category = self.settings.category();
        torrents
            .iter()
            .filter(|t| category.is_none_or(|c| t.label == c))
            .map(|torrent| self.map_torrent(torrent))
            .collect()
    }

    fn map_torrent(&self, torrent: &HadoukenTorrent) -> DownloadClientItem {
        let mut eta = Duration::ZERO;
        if torrent.download_rate > 0 && torrent.total_size > 0 {
            eta = Duration::from_secs_f64(torrent.total_size as f64 / torrent.download_rate as f64);
        }

        let status = if !torrent.error.is_empty() {
            DownloadItemStatus::Warning
        } else if torrent.is_finished && torrent.state != HadoukenTorrentState::CheckingFiles {
            DownloadItemStatus::Completed
        } else if torrent.state == HadoukenTorrentState::QueuedForChecking {
            DownloadItemStatus::Queued
        } else if torrent.state == HadoukenTorrentState::Paused {
            DownloadItemStatus::Paused
        } else {
            DownloadItemStatus::Downloading
        };

        let removable = self.remove_completed_downloads
            && torrent.is_finished
            && torrent.state == HadoukenTorrentState::Paused;

        DownloadClientItem {
            client_info: self.client_info(),
            download_id: torrent.info_hash.to_uppercase(),
            category: None,
            title: torrent.name.clone(),
            total_size: torrent.total_size,
            remaining_size: torrent.total_size - torrent.downloaded_bytes,
            remaining_time: Some(eta),
            seed_ratio: Some(if torrent.downloaded_bytes <= 0 {
                0.0
            } else {
                torrent.uploaded_bytes as f64 / torrent.downloaded_bytes as f64
            }),
            output_path: Some(support::path_join(&torrent.save_path, &torrent.name)),
            message: (!torrent.error.is_empty()).then(|| torrent.error.clone()),
            status,
            is_encrypted: false,
            can_move_files: removable,
            can_be_removed: removable,
        }
    }

    async fn test_connection(&self) -> Result<(), DownloadClientError> {
        let info = match self.proxy.get_system_info(&self.settings).await {
            Ok(info) => info,
            Err(DownloadClientError::Auth(msg)) => {
                return Err(DownloadClientError::Auth(format!(
                    "Authentication Failure ({msg})"
                )))
            }
            Err(e) => {
                return Err(DownloadClientError::Unavailable(format!(
                    "Unable to connect to {}: {e}",
                    Self::NAME
                )))
            }
        };

        let reported = info.versions.get("hadouken").cloned().unwrap_or_default();
        let version = support::parse_version(&reported).ok_or_else(|| {
            DownloadClientError::Unavailable(format!(
                "Unable to connect to {}: invalid version '{reported}'",
                Self::NAME
            ))
        })?;
        if support::version_lt(&version, &[5, 1]) {
            return Err(DownloadClientError::Other(format!(
                "{} version should be at least 5.1. Version reported is {reported}",
                Self::NAME
            )));
        }
        Ok(())
    }
}

#[async_trait]
impl TorrentAdder for Hadouken {
    async fn add_from_magnet(
        &self,
        _release: &RemoteRelease,
        hash: &str,
        magnet: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy.add_torrent_uri(&self.settings, magnet).await?;
        Ok(Some(hash.to_uppercase()))
    }

    async fn add_from_torrent_file(
        &self,
        _release: &RemoteRelease,
        _hash: &str,
        _filename: &str,
        content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(content);
        let id = self
            .proxy
            .add_torrent_file(&self.settings, &encoded)
            .await?;
        Ok(Some(id.to_uppercase()))
    }
}

#[async_trait]
impl DownloadClient for Hadouken {
    fn name(&self) -> &str {
        Self::NAME
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Torrent
    }

    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        support::download_torrent(self, &self.torrent_http, release).await
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let torrents = self.proxy.get_torrents(&self.settings).await?;
        Ok(self.map_torrents(&torrents))
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        if delete_data {
            self.proxy
                .remove_torrent_and_data(&self.settings, &item.download_id)
                .await
        } else {
            self.proxy
                .remove_torrent(&self.settings, &item.download_id)
                .await
        }
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let config = self.proxy.get_config(&self.settings).await?;
        let dest_dir = config
            .get("bittorrent.defaultSavePath")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());

        Ok(DownloadClientInfo {
            is_localhost: support::is_localhost(&self.settings.host),
            output_root_folders: dest_dir.map(|d| vec![d.to_string()]).unwrap_or_default(),
            ..Default::default()
        })
    }

    async fn test(&self) -> Result<(), DownloadClientError> {
        self.test_connection().await?;
        if let Err(e) = self.proxy.get_torrents(&self.settings).await {
            return Err(DownloadClientError::Other(format!(
                "Failed to get the list of torrents: {e}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";

    fn torrent(state: HadoukenTorrentState, finished: bool, downloaded: i64) -> HadoukenTorrent {
        HadoukenTorrent {
            info_hash: "HASH".into(),
            is_finished: finished,
            state,
            name: TITLE.into(),
            total_size: 1000,
            downloaded_bytes: downloaded,
            save_path: "somepath".into(),
            label: "sonarr-tv".into(),
            ..Default::default()
        }
    }

    fn client() -> Hadouken {
        Hadouken::new(HadoukenSettings::default()).unwrap()
    }

    #[test]
    fn queued_item_should_have_required_properties() {
        let items =
            client().map_torrents(&[torrent(HadoukenTorrentState::QueuedForChecking, false, 0)]);
        let item = &items[0];
        assert_eq!(item.status, DownloadItemStatus::Queued);
        assert_ne!(item.remaining_size, 0);
        assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
        assert!(!item.download_id.is_empty());
    }

    #[test]
    fn downloading_item_should_have_required_properties() {
        let items =
            client().map_torrents(&[torrent(HadoukenTorrentState::Downloading, false, 100)]);
        assert_eq!(items[0].status, DownloadItemStatus::Downloading);
        assert_ne!(items[0].remaining_size, 0);
    }

    #[test]
    fn failed_item_should_have_required_properties() {
        let mut t = torrent(HadoukenTorrentState::Downloading, false, 100);
        t.error = "some error".into();
        let items = client().map_torrents(&[t]);
        assert_eq!(items[0].status, DownloadItemStatus::Warning);
        assert_eq!(items[0].message.as_deref(), Some("some error"));
    }

    #[test]
    fn completed_download_should_have_required_properties() {
        let items = client().map_torrents(&[torrent(HadoukenTorrentState::Paused, true, 1000)]);
        let item = &items[0];
        assert_eq!(item.status, DownloadItemStatus::Completed);
        assert_eq!(item.remaining_size, 0);
        assert_eq!(item.remaining_time, Some(Duration::ZERO));
        assert!(item.can_be_removed);
        assert!(item.can_move_files);
        assert_eq!(
            item.output_path.as_deref(),
            Some("somepath/Droned.S01E01.Pilot.1080p.WEB-DL-DRONE")
        );
    }

    #[test]
    fn completed_download_not_removable_without_remove_completed() {
        let items = client()
            .with_remove_completed_downloads(false)
            .map_torrents(&[torrent(HadoukenTorrentState::Paused, true, 1000)]);
        assert!(!items[0].can_be_removed);
        assert!(!items[0].can_move_files);
    }

    #[test]
    fn checking_files_is_not_completed() {
        let items =
            client().map_torrents(&[torrent(HadoukenTorrentState::CheckingFiles, true, 1000)]);
        assert_eq!(items[0].status, DownloadItemStatus::Downloading);
    }

    #[test]
    fn get_items_should_return_torrents_with_download_id_uppercase() {
        let mut t = torrent(HadoukenTorrentState::Paused, true, 1000);
        t.info_hash = "hash".into();
        assert_eq!(client().map_torrents(&[t])[0].download_id, "HASH");
    }

    #[test]
    fn get_items_should_ignore_torrents_with_a_different_category() {
        let mut t = torrent(HadoukenTorrentState::Paused, true, 1000);
        t.label = "sonarr-tv-other".into();
        assert!(client().map_torrents(&[t]).is_empty());
    }
}
