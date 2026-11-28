//! Usenet and torrent blackhole (watch folder) clients, ported from
//! upstream `NzbDrone.Core/Download/Clients/Blackhole` (`UsenetBlackhole`,
//! `TorrentBlackhole`, `ScanWatchFolder`).
//!
//! The blackholes only write `.nzb` / `.torrent` / magnet files into a
//! folder; another program picks them up and drops finished downloads into
//! the watch folder, which is scanned for items.
//!
//! As upstream, [`DownloadClient::download`] returns no download id.

mod scan;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub(crate) use scan::{dotnet_ticks, is_file_locked};
pub use scan::{ScanWatchFolder, WatchFolderItem};

use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::common::usenet_client::fetch_nzb;
use crate::common::validation::test_folder;
use crate::common::{clean_file_name, delete_item_data};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadProtocol, RemoteRelease, ValidationFailure,
};

/// Default `ScanGracePeriod`.
pub const DEFAULT_SCAN_GRACE_PERIOD: Duration = Duration::from_secs(30);

/// Usenet blackhole settings (`UsenetBlackholeSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UsenetBlackholeSettings {
    pub nzb_folder: String,
    pub watch_folder: String,
}

/// Torrent blackhole settings (`TorrentBlackholeSettings`).
///
/// As upstream, a new instance defaults to `readOnly: true`, while stored
/// JSON without `readOnly` / `saveMagnetFiles` reads them as `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorrentBlackholeSettings {
    pub torrent_folder: String,
    pub watch_folder: String,
    #[serde(default)]
    pub save_magnet_files: bool,
    pub magnet_file_extension: String,
    #[serde(default)]
    pub read_only: bool,
}

impl Default for TorrentBlackholeSettings {
    fn default() -> Self {
        Self {
            torrent_folder: String::new(),
            watch_folder: String::new(),
            save_magnet_files: false,
            magnet_file_extension: ".magnet".to_string(),
            read_only: true,
        }
    }
}

fn map_watch_items(
    items: Vec<WatchFolderItem>,
    definition: &DownloadClientDefinition,
    protocol: DownloadProtocol,
    type_name: &str,
    can_move_files: bool,
) -> Vec<DownloadClientItem> {
    items
        .into_iter()
        .map(|item| DownloadClientItem {
            client_info: definition.client_info(protocol, type_name, false),
            download_id: format!("{}_{}", definition.name, item.download_id),
            category: Some("sonarr".to_string()),
            title: item.title,
            total_size: item.total_size,
            remaining_time: item.remaining_time,
            output_path: Some(item.output_path),
            status: item.status,
            can_move_files,
            can_be_removed: definition.remove_completed_downloads,
            ..Default::default()
        })
        .collect()
}

async fn remove_watch_item(
    item: &DownloadClientItem,
    delete_data: bool,
) -> Result<(), DownloadClientError> {
    if !delete_data {
        return Err(DownloadClientError::NotSupported(
            "Blackhole cannot remove DownloadItem without deleting the data as well, ignoring."
                .to_string(),
        ));
    }
    delete_item_data(item).await;
    Ok(())
}

async fn write_file(path: &Path, content: &[u8]) -> Result<(), DownloadClientError> {
    tokio::fs::write(path, content).await?;
    Ok(())
}

macro_rules! blackhole_common {
    () => {
        /// Uses a specific scanner instead of the process-wide one.
        pub fn with_scanner(mut self, scanner: Arc<ScanWatchFolder>) -> Self {
            self.scanner = scanner;
            self
        }

        /// Sets how long an item must stay unchanged before it is reported
        /// as completed (upstream `ScanGracePeriod`, default 30s).
        pub fn with_scan_grace_period(mut self, period: Duration) -> Self {
            self.scan_grace_period = period;
            self
        }
    };
}

/// The Usenet blackhole client (`UsenetBlackhole`).
#[derive(Debug, Clone)]
pub struct UsenetBlackhole {
    definition: DownloadClientDefinition,
    settings: UsenetBlackholeSettings,
    http: reqwest::Client,
    scanner: Arc<ScanWatchFolder>,
    scan_grace_period: Duration,
}

impl UsenetBlackhole {
    /// Creates a client with a default definition and HTTP client.
    pub fn new(settings: UsenetBlackholeSettings) -> Result<Self, DownloadClientError> {
        Ok(Self::with_http_client(
            settings,
            crate::common::http_client()?,
        ))
    }

    /// Creates a client with a default definition and the given HTTP client
    /// (used to fetch `.nzb` files).
    pub fn with_http_client(settings: UsenetBlackholeSettings, http: reqwest::Client) -> Self {
        Self::from_definition(DownloadClientDefinition::default(), settings, http)
    }

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)); the
    /// definition's name prefixes the download ids.
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: UsenetBlackholeSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            definition,
            settings,
            http,
            scanner: ScanWatchFolder::shared(),
            scan_grace_period: DEFAULT_SCAN_GRACE_PERIOD,
        }
    }

    blackhole_common!();

    pub fn settings(&self) -> &UsenetBlackholeSettings {
        &self.settings
    }
}

#[async_trait]
impl DownloadClient for UsenetBlackhole {
    fn name(&self) -> &str {
        "Usenet Blackhole"
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Usenet
    }

    fn definition(&self) -> &DownloadClientDefinition {
        &self.definition
    }

    async fn download(
        &self,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError> {
        let (filename, content) = fetch_nzb(&self.http, release).await?;
        let path = Path::new(&self.settings.nzb_folder).join(filename);
        write_file(&path, &content).await?;
        tracing::debug!("NZB Download succeeded, saved to: {}", path.display());
        Ok(None)
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let items = self
            .scanner
            .get_items(&self.settings.watch_folder, self.scan_grace_period)
            .await?;
        Ok(map_watch_items(
            items,
            &self.definition,
            DownloadProtocol::Usenet,
            self.name(),
            true,
        ))
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        remove_watch_item(item, delete_data).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo {
            is_localhost: true,
            output_root_folders: vec![self.settings.watch_folder.clone()],
            ..Default::default()
        })
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        failures.extend(test_folder(&self.settings.nzb_folder, "NzbFolder", true).await);
        failures.extend(test_folder(&self.settings.watch_folder, "WatchFolder", true).await);
        failures
    }
}

/// The torrent blackhole client (`TorrentBlackhole`), with upstream's
/// `PreferTorrentFile`.
#[derive(Debug, Clone)]
pub struct TorrentBlackhole {
    definition: DownloadClientDefinition,
    settings: TorrentBlackholeSettings,
    base: TorrentClientBase,
    scanner: Arc<ScanWatchFolder>,
    scan_grace_period: Duration,
}

impl TorrentBlackhole {
    /// Creates a client with a default definition and no ports.
    pub fn new(settings: TorrentBlackholeSettings) -> Result<Self, DownloadClientError> {
        Self::from_definition(
            DownloadClientDefinition::default(),
            settings,
            ClientPorts::default(),
        )
    }

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)); the
    /// definition's name prefixes the download ids.
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: TorrentBlackholeSettings,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            definition,
            settings,
            base: TorrentClientBase::new("TorrentBlackhole", &ports)?,
            scanner: ScanWatchFolder::shared(),
            scan_grace_period: DEFAULT_SCAN_GRACE_PERIOD,
        })
    }

    blackhole_common!();

    pub fn settings(&self) -> &TorrentBlackholeSettings {
        &self.settings
    }
}

#[async_trait]
impl TorrentAdder for TorrentBlackhole {
    fn prefer_torrent_file(&self) -> bool {
        true
    }

    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        _hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        if !self.settings.save_magnet_files {
            return Err(DownloadClientError::NotSupported(
                "Blackhole does not support magnet links.".to_string(),
            ));
        }
        let title = clean_file_name(&release.title);
        let extension = self.settings.magnet_file_extension.trim_matches('.');
        let path = Path::new(&self.settings.torrent_folder).join(format!("{title}.{extension}"));
        write_file(&path, magnet_link.as_bytes()).await?;
        tracing::debug!("Saving magnet link succeeded, saved to: {}", path.display());
        Ok(None)
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        _hash: &str,
        _filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let title = clean_file_name(&release.title);
        let path = Path::new(&self.settings.torrent_folder).join(format!("{title}.torrent"));
        write_file(&path, file_content).await?;
        tracing::debug!("Torrent Download succeeded, saved to: {}", path.display());
        Ok(None)
    }
}

#[async_trait]
impl DownloadClient for TorrentBlackhole {
    fn name(&self) -> &str {
        "Torrent Blackhole"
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
        let items = self
            .scanner
            .get_items(&self.settings.watch_folder, self.scan_grace_period)
            .await?;
        Ok(map_watch_items(
            items,
            &self.definition,
            DownloadProtocol::Torrent,
            self.name(),
            !self.settings.read_only,
        ))
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        remove_watch_item(item, delete_data).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo {
            is_localhost: true,
            output_root_folders: vec![self.settings.watch_folder.clone()],
            ..Default::default()
        })
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        failures.extend(test_folder(&self.settings.torrent_folder, "TorrentFolder", true).await);
        failures.extend(test_folder(&self.settings.watch_folder, "WatchFolder", true).await);
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torrent_settings_defaults_match_upstream() {
        assert!(TorrentBlackholeSettings::default().read_only);
        let stored: TorrentBlackholeSettings =
            serde_json::from_str(r#"{"torrentFolder":"/t","watchFolder":"/w"}"#).expect("parse");
        assert!(!stored.read_only);
        assert!(!stored.save_magnet_files);
        assert_eq!(stored.magnet_file_extension, ".magnet");
        let json = serde_json::to_value(&stored).expect("ser");
        assert_eq!(json["magnetFileExtension"], ".magnet");
        assert_eq!(json["readOnly"], false);
    }

    #[test]
    fn usenet_settings_json() {
        let s: UsenetBlackholeSettings =
            serde_json::from_str(r#"{"nzbFolder":"/n","watchFolder":"/w"}"#).expect("parse");
        assert_eq!(s.nzb_folder, "/n");
    }
}
