//! Usenet and torrent blackhole (watch folder) clients, ported from
//! upstream `NzbDrone.Core/Download/Clients/Blackhole` (`UsenetBlackhole`,
//! `TorrentBlackhole`, `ScanWatchFolder`).
//!
//! Owner: the blackhole module.
//!
//! The blackholes only write `.nzb` / `.torrent` / magnet files into a
//! folder; another program picks them up and drops finished downloads into
//! the watch folder, which is scanned for items.
//!
//! Upstream's `Download` returns `null` for blackholes (no download id);
//! here [`DownloadClient::download`] returns an empty string instead.

mod scan;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub use crate::sabnzbd::ValidationFailure;
pub use scan::{ScanWatchFolder, WatchFolderItem};

use crate::common::torrent::parse_magnet;
use crate::sabnzbd::shared::{
    clean_file_name, delete_item_data, failures_to_result, fetch_release_file, get_nzb,
};
use crate::{
    DownloadClient, DownloadClientError, DownloadClientInfo, DownloadClientItem,
    DownloadClientItemClientInfo, DownloadProtocol, RemoteRelease,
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

/// Fields of the stored download-client definition the blackholes use.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Definition {
    /// User-given client name; prefixes the download ids.
    name: String,
    remove_completed_downloads: bool,
}

impl Default for Definition {
    fn default() -> Self {
        Self {
            name: String::new(),
            remove_completed_downloads: true,
        }
    }
}

/// Upstream `DownloadClientBase.TestFolder`.
async fn test_folder(folder: &str, property: &str) -> Option<ValidationFailure> {
    let exists = !folder.trim().is_empty()
        && tokio::fs::metadata(folder)
            .await
            .map(|m| m.is_dir())
            .unwrap_or(false);
    if !exists {
        return Some(
            ValidationFailure::error(property, "Folder does not exist").detail(
                "The folder you specified does not exist or is inaccessible. Please verify the folder permissions for the user account which is used to execute Sonarr.",
            ),
        );
    }

    let probe = Path::new(folder).join("sonarr_write_test.txt");
    let writable = match tokio::fs::write(
        &probe,
        b"This file was created to verify if folder is writeable and can be deleted.",
    )
    .await
    {
        Ok(()) => {
            let _ = tokio::fs::remove_file(&probe).await;
            true
        }
        Err(_) => false,
    };
    if !writable {
        tracing::error!("Folder '{folder}' is not writable.");
        return Some(
            ValidationFailure::error(property, "Unable to write to folder").detail(
                "The folder you specified is not writable. Please verify the folder permissions for the user account which is used to execute Sonarr.",
            ),
        );
    }
    None
}

fn map_watch_items(
    items: Vec<WatchFolderItem>,
    definition: &Definition,
    protocol: DownloadProtocol,
    type_name: &str,
    can_move_files: bool,
) -> Vec<DownloadClientItem> {
    items
        .into_iter()
        .map(|item| DownloadClientItem {
            client_info: DownloadClientItemClientInfo {
                protocol,
                type_name: type_name.to_string(),
                name: definition.name.clone(),
                remove_completed_downloads: definition.remove_completed_downloads,
                ..Default::default()
            },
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
        return Err(DownloadClientError::Other(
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
        /// Sets the stored definition's name (prefix of download ids) and
        /// its "remove completed downloads" flag (default `true`).
        pub fn with_definition(
            mut self,
            name: impl Into<String>,
            remove_completed_downloads: bool,
        ) -> Self {
            self.definition = Definition {
                name: name.into(),
                remove_completed_downloads,
            };
            self
        }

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
    settings: UsenetBlackholeSettings,
    http: reqwest::Client,
    scanner: Arc<ScanWatchFolder>,
    scan_grace_period: Duration,
    definition: Definition,
}

impl UsenetBlackhole {
    pub fn new(settings: UsenetBlackholeSettings) -> Result<Self, DownloadClientError> {
        let http =
            crate::common::http_client().map_err(|e| DownloadClientError::Http(e.without_url()))?;
        Ok(Self::with_http_client(settings, http))
    }

    pub fn with_http_client(settings: UsenetBlackholeSettings, http: reqwest::Client) -> Self {
        Self {
            settings,
            http,
            scanner: ScanWatchFolder::shared(),
            scan_grace_period: DEFAULT_SCAN_GRACE_PERIOD,
            definition: Definition::default(),
        }
    }

    blackhole_common!();

    pub fn settings(&self) -> &UsenetBlackholeSettings {
        &self.settings
    }

    /// Upstream `Test` checks.
    pub async fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        failures.extend(test_folder(&self.settings.nzb_folder, "NzbFolder").await);
        failures.extend(test_folder(&self.settings.watch_folder, "WatchFolder").await);
        failures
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

    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        let (filename, content) = get_nzb(&self.http, release).await?;
        let path = Path::new(&self.settings.nzb_folder).join(filename);
        write_file(&path, &content).await?;
        tracing::debug!("NZB Download succeeded, saved to: {}", path.display());
        Ok(String::new())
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

    async fn test(&self) -> Result<(), DownloadClientError> {
        failures_to_result(&self.validate().await)
    }
}

/// The torrent blackhole client (`TorrentBlackhole`).
#[derive(Debug, Clone)]
pub struct TorrentBlackhole {
    settings: TorrentBlackholeSettings,
    /// Does not follow redirects: a `.torrent` URL may redirect to a magnet.
    http: reqwest::Client,
    scanner: Arc<ScanWatchFolder>,
    scan_grace_period: Duration,
    definition: Definition,
}

const MAX_REDIRECTS: usize = 10;

impl TorrentBlackhole {
    pub fn new(settings: TorrentBlackholeSettings) -> Result<Self, DownloadClientError> {
        let http = crate::common::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| DownloadClientError::Http(e.without_url()))?;
        Ok(Self::with_http_client(settings, http))
    }

    /// Uses the given HTTP client; it should not follow redirects, so that
    /// redirects to magnet links can be handled.
    pub fn with_http_client(settings: TorrentBlackholeSettings, http: reqwest::Client) -> Self {
        Self {
            settings,
            http,
            scanner: ScanWatchFolder::shared(),
            scan_grace_period: DEFAULT_SCAN_GRACE_PERIOD,
            definition: Definition::default(),
        }
    }

    blackhole_common!();

    pub fn settings(&self) -> &TorrentBlackholeSettings {
        &self.settings
    }

    /// Upstream `Test` checks.
    pub async fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        failures.extend(test_folder(&self.settings.torrent_folder, "TorrentFolder").await);
        failures.extend(test_folder(&self.settings.watch_folder, "WatchFolder").await);
        failures
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        content: &[u8],
    ) -> Result<String, DownloadClientError> {
        let title = clean_file_name(&release.title);
        let path = Path::new(&self.settings.torrent_folder).join(format!("{title}.torrent"));
        write_file(&path, content).await?;
        tracing::debug!("Torrent Download succeeded, saved to: {}", path.display());
        Ok(String::new())
    }

    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        magnet: &str,
    ) -> Result<String, DownloadClientError> {
        if let Err(e) = parse_magnet(magnet) {
            return Err(DownloadClientError::Rejected(format!(
                "Failed to parse magnetlink for episode '{}': {e}",
                release.title
            )));
        }
        if !self.settings.save_magnet_files {
            return Err(DownloadClientError::Rejected(
                "Magnet not supported by download client. (Blackhole does not support magnet links.)"
                    .to_string(),
            ));
        }
        let title = clean_file_name(&release.title);
        let extension = self.settings.magnet_file_extension.trim_matches('.');
        let path = Path::new(&self.settings.torrent_folder).join(format!("{title}.{extension}"));
        write_file(&path, magnet.as_bytes()).await?;
        tracing::debug!("Saving magnet link succeeded, saved to: {}", path.display());
        Ok(String::new())
    }

    /// Upstream `DownloadFromWebUrl`: fetches the `.torrent`, following
    /// redirects manually so a redirect to a magnet link is honoured.
    async fn download_from_web_url(
        &self,
        release: &RemoteRelease,
        url: &str,
    ) -> Result<String, DownloadClientError> {
        let mut current = url::Url::parse(url)
            .map_err(|e| DownloadClientError::Rejected(format!("Invalid torrent URL: {e}")))?;

        for _ in 0..=MAX_REDIRECTS {
            let response = fetch_release_file(
                &self.http,
                current.as_str(),
                Some("application/x-bittorrent"),
                "torrent",
            )
            .await?;

            if response.status().is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        DownloadClientError::Rejected(
                            "Remote website tried to redirect without providing a location."
                                .to_string(),
                        )
                    })?;
                tracing::trace!("Torrent request is being redirected");
                if location.starts_with("magnet:") {
                    return self.add_from_magnet_link(release, &location).await;
                }
                current = current.join(&location).map_err(|e| {
                    DownloadClientError::Rejected(format!("Invalid redirect location: {e}"))
                })?;
                continue;
            }

            let content = response
                .bytes()
                .await
                .map_err(|e| DownloadClientError::Http(e.without_url()))?;
            tracing::debug!(
                "Downloading torrent for episode '{}' finished ({} bytes)",
                release.title,
                content.len()
            );
            return self.add_from_torrent_file(release, &content).await;
        }

        Err(DownloadClientError::Rejected(
            "Downloading torrent failed: too many redirects".to_string(),
        ))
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

    /// Upstream `TorrentClientBase.Download` with `PreferTorrentFile`.
    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        let non_blank = |v: &Option<String>| v.clone().filter(|s| !s.trim().is_empty());
        let download_url = non_blank(&release.download_url);

        let (mut magnet_url, torrent_url) = match download_url {
            Some(url) if url.starts_with("magnet:") => (Some(url), None),
            other => (None, other),
        };
        if let Some(magnet) = non_blank(&release.magnet_url) {
            magnet_url = Some(magnet);
        }

        if let Some(content) = release.file_content.as_deref() {
            return self.add_from_torrent_file(release, content).await;
        }

        // Upstream rethrows a failed torrent download when a magnet exists,
        // and otherwise silently returns no id; the failure is surfaced in
        // both cases here.
        if let Some(torrent_url) = torrent_url {
            return self.download_from_web_url(release, &torrent_url).await;
        }

        if let Some(magnet) = magnet_url {
            return self.add_from_magnet_link(release, &magnet).await;
        }

        Err(DownloadClientError::Rejected(
            "Release has neither a torrent URL nor a magnet link".to_string(),
        ))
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

    async fn test(&self) -> Result<(), DownloadClientError> {
        failures_to_result(&self.validate().await)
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
