//! Hadouken download client (JSON-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/Hadouken`.

mod proxy;

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::common::net::is_localhost;
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, ValidationFailure, Version,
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
    definition: DownloadClientDefinition,
    settings: HadoukenSettings,
    proxy: HadoukenProxy,
    base: TorrentClientBase,
}

impl Hadouken {
    pub const NAME: &'static str = "Hadouken";

    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: HadoukenSettings) -> Result<Self, DownloadClientError> {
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
        settings: HadoukenSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            definition,
            proxy: HadoukenProxy::new(http),
            settings,
            base: TorrentClientBase::new("Hadouken", &ports)?,
        })
    }

    pub fn settings(&self) -> &HadoukenSettings {
        &self.settings
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        self.definition
            .client_info(DownloadProtocol::Torrent, Self::NAME, false)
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

        let removable = self.definition.remove_completed_downloads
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
            output_path: Some(
                OsPath::new(&torrent.save_path)
                    .join_str(&torrent.name)
                    .into_string(),
            ),
            message: (!torrent.error.is_empty()).then(|| torrent.error.clone()),
            status,
            is_encrypted: false,
            can_move_files: removable,
            can_be_removed: removable,
        }
    }

    /// Upstream `TestConnection`.
    async fn test_connection(&self) -> Option<ValidationFailure> {
        let info = match self.proxy.get_system_info(&self.settings).await {
            Ok(info) => info,
            Err(DownloadClientError::Auth(msg)) => {
                tracing::error!("Unable to authenticate with Hadouken: {msg}");
                return Some(ValidationFailure::error(
                    "Password",
                    "Authentication Failure",
                ));
            }
            Err(e) => {
                tracing::error!("Unable to connect to Hadouken: {e}");
                return Some(
                    ValidationFailure::error(
                        "Host",
                        format!("Unable to connect to {}", Self::NAME),
                    )
                    .detail(e.message()),
                );
            }
        };

        let reported = info.versions.get("hadouken").cloned().unwrap_or_default();
        match Version::parse(&reported) {
            Some(version) if version >= Version::new2(5, 1) => None,
            Some(_) => Some(ValidationFailure::error(
                "",
                format!(
                    "{} version should be at least 5.1. Version reported is {reported}",
                    Self::NAME
                ),
            )),
            None => Some(
                ValidationFailure::error("Host", format!("Unable to connect to {}", Self::NAME))
                    .detail(format!("Invalid version '{reported}'")),
            ),
        }
    }
}

#[async_trait]
impl TorrentAdder for Hadouken {
    async fn add_from_magnet_link(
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
            is_localhost: is_localhost(&self.settings.host),
            output_root_folders: dest_dir.map(|d| vec![d.to_string()]).unwrap_or_default(),
            ..Default::default()
        })
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        if let Some(failure) = self.test_connection().await {
            return vec![failure];
        }
        match self.proxy.get_torrents(&self.settings).await {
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
        let client = Hadouken::from_definition(
            DownloadClientDefinition {
                remove_completed_downloads: false,
                ..Default::default()
            },
            HadoukenSettings::default(),
            reqwest::Client::new(),
            ClientPorts::default(),
        )
        .unwrap();
        let items = client.map_torrents(&[torrent(HadoukenTorrentState::Paused, true, 1000)]);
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
