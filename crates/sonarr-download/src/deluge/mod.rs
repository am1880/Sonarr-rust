//! Deluge download client (Web UI JSON-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/Deluge`.

mod proxy;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::proxy::DelugeProxy;
pub use self::proxy::{DelugeLabel, DelugeTorrent};
use crate::common::net::{is_localhost, non_blank};
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, ValidationFailure,
};

/// Implementation name.
pub const NAME: &str = "Deluge";

/// Deluge torrent state strings (`DelugeTorrentStatus.cs`).
pub mod torrent_status {
    pub const PAUSED: &str = "Paused";
    pub const QUEUED: &str = "Queued";
    pub const DOWNLOADING: &str = "Downloading";
    pub const SEEDING: &str = "Seeding";
    pub const CHECKING: &str = "Checking";
    pub const ERROR: &str = "Error";
}

/// Queue priority on add (`DelugePriority.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum DelugePriority {
    Last = 0,
    First = 1,
}

/// Deluge settings (`DelugeSettings.cs`). Field names match upstream's
/// stored JSON (camelCase).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DelugeSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub password: String,
    pub tv_category: Option<String>,
    pub tv_imported_category: Option<String>,
    /// [`DelugePriority`] as an integer.
    pub recent_tv_priority: i32,
    /// [`DelugePriority`] as an integer.
    pub older_tv_priority: i32,
    pub add_paused: bool,
    pub download_directory: Option<String>,
    pub completed_directory: Option<String>,
}

impl Default for DelugeSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 8112,
            use_ssl: false,
            url_base: None,
            password: "deluge".to_string(),
            tv_category: Some("tv-sonarr".to_string()),
            tv_imported_category: None,
            recent_tv_priority: DelugePriority::Last as i32,
            older_tv_priority: DelugePriority::Last as i32,
            add_paused: false,
            download_directory: None,
            completed_directory: None,
        }
    }
}

/// The Deluge client (`Deluge.cs`).
pub struct Deluge {
    definition: DownloadClientDefinition,
    settings: DelugeSettings,
    proxy: DelugeProxy,
    base: TorrentClientBase,
    has_attempted_reconnecting: AtomicBool,
}

impl Deluge {
    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: DelugeSettings) -> Result<Self, DownloadClientError> {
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
        settings: DelugeSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        let proxy = DelugeProxy::new(&settings, http);
        Ok(Self {
            definition,
            settings,
            proxy,
            base: TorrentClientBase::new("Deluge", &ports)?,
            has_attempted_reconnecting: AtomicBool::new(false),
        })
    }

    pub fn settings(&self) -> &DelugeSettings {
        &self.settings
    }

    async fn after_add(
        &self,
        release: &RemoteRelease,
        actual_hash: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.proxy
            .set_torrent_seeding_configuration(actual_hash, release.seed_configuration.as_ref())
            .await?;

        if let Some(category) = non_blank(&self.settings.tv_category) {
            self.proxy.set_torrent_label(actual_hash, category).await?;
        }

        let priority = if release.is_recent {
            self.settings.recent_tv_priority
        } else {
            self.settings.older_tv_priority
        };
        if priority == DelugePriority::First as i32 {
            self.proxy.move_torrent_to_top_in_queue(actual_hash).await?;
        }

        Ok(Some(actual_hash.to_uppercase()))
    }

    fn map_torrent(&self, torrent: DelugeTorrent) -> Option<DownloadClientItem> {
        let hash = torrent.hash.filter(|h| !h.trim().is_empty())?;
        let name = torrent.name.filter(|n| !n.trim().is_empty())?;
        let state = torrent.state.as_deref().unwrap_or_default();

        let remaining_time = if torrent.eta.is_finite() && torrent.eta >= 0.0 {
            Duration::try_from_secs_f64(torrent.eta).unwrap_or(Duration::MAX)
        } else if torrent.eta.is_infinite() && torrent.eta > 0.0 {
            Duration::MAX
        } else {
            Duration::ZERO
        };

        let (status, message) = if state == torrent_status::ERROR {
            (
                DownloadItemStatus::Warning,
                Some("Deluge is reporting an error".to_string()),
            )
        } else if torrent.is_finished && state != torrent_status::CHECKING {
            (DownloadItemStatus::Completed, None)
        } else if state == torrent_status::QUEUED {
            (DownloadItemStatus::Queued, None)
        } else if state == torrent_status::PAUSED {
            (DownloadItemStatus::Paused, None)
        } else {
            (DownloadItemStatus::Downloading, None)
        };

        // Detect whether Deluge is managing the torrent and the seed criteria
        // have been met.
        let can_remove = self.definition.remove_completed_downloads
            && torrent.is_auto_managed
            && torrent.stop_at_ratio
            && torrent.ratio >= torrent.stop_ratio
            && state == torrent_status::PAUSED;

        let output_path = OsPath::from_option(torrent.download_path.as_deref())
            .join_str(&name)
            .into_string();

        Some(DownloadClientItem {
            client_info: self.definition.client_info(
                DownloadProtocol::Torrent,
                NAME,
                non_blank(&self.settings.tv_imported_category).is_some(),
            ),
            download_id: hash.to_uppercase(),
            category: self.settings.tv_category.clone(),
            title: name,
            total_size: torrent.size,
            remaining_size: torrent.size - torrent.bytes_downloaded,
            remaining_time: Some(remaining_time),
            seed_ratio: Some(torrent.ratio),
            output_path: Some(output_path),
            message,
            status,
            is_encrypted: false,
            can_move_files: can_remove,
            can_be_removed: can_remove,
        })
    }

    /// Upstream `TestConnection`.
    async fn test_connection(&self) -> Option<ValidationFailure> {
        match self.proxy.get_version().await {
            Ok(_) => None,
            Err(DownloadClientError::Auth(msg)) => {
                tracing::error!("Unable to authenticate: {msg}");
                Some(ValidationFailure::error(
                    "Password",
                    "Authentication Failure",
                ))
            }
            Err(e) => {
                tracing::error!("Unable to test connection: {e}");
                Some(
                    ValidationFailure::error("Host", format!("Unable to connect to {NAME}"))
                        .detail(e.message()),
                )
            }
        }
    }

    /// Upstream `TestCategory`.
    async fn test_category(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        let category = non_blank(&self.settings.tv_category);
        let imported = non_blank(&self.settings.tv_imported_category);

        if category.is_none() && imported.is_none() {
            return Ok(None);
        }

        let methods = self.proxy.get_methods().await?;
        if !methods.iter().any(|m| m.starts_with("label.")) {
            return Ok(Some(
                ValidationFailure::error("TvCategory", "Label plugin not activated").detail(
                    format!("You must have the Label plugin enabled in {NAME} to use categories."),
                ),
            ));
        }

        let mut labels = self.proxy.get_available_labels().await?;

        for (property, label) in [("TvCategory", category), ("TvImportedCategory", imported)] {
            let Some(label) = label else { continue };
            if !labels.iter().any(|l| l == label) {
                self.proxy.add_label(label).await?;
                labels = self.proxy.get_available_labels().await?;

                if !labels.iter().any(|l| l == label) {
                    return Ok(Some(
                        ValidationFailure::error(property, "Configuration of label failed").detail(
                            format!("Sonarr was unable to add the label '{label}' to {NAME}."),
                        ),
                    ));
                }
            }
        }

        Ok(None)
    }
}

#[async_trait]
impl TorrentAdder for Deluge {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        _hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        let actual_hash = self
            .proxy
            .add_torrent_from_magnet(magnet_link, &self.settings)
            .await?
            .filter(|h| !h.trim().is_empty())
            .ok_or_else(|| {
                DownloadClientError::Rejected(format!(
                    "Deluge failed to add magnet for '{}'",
                    release.title
                ))
            })?;

        self.after_add(release, &actual_hash).await
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        _hash: &str,
        filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let actual_hash = self
            .proxy
            .add_torrent_from_file(filename, file_content, &self.settings)
            .await?
            .filter(|h| !h.trim().is_empty())
            .ok_or_else(|| {
                DownloadClientError::Rejected(format!("Deluge failed to add torrent {filename}"))
            })?;

        self.after_add(release, &actual_hash).await
    }
}

#[async_trait]
impl DownloadClient for Deluge {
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
        let torrents = match non_blank(&self.settings.tv_category) {
            Some(category) => self.proxy.get_torrents_by_label(category).await?,
            None => self.proxy.get_torrents().await?,
        };

        let total = torrents.len();
        let items: Vec<DownloadClientItem> = torrents
            .into_iter()
            .filter_map(|t| self.map_torrent(t))
            .collect();
        let ignored_count = total - items.len();

        // Torrents without a hash or name usually mean Deluge lost its
        // daemon connection: reconnect once, then only warn.
        if ignored_count > 0 {
            if self.has_attempted_reconnecting.load(Ordering::Relaxed) {
                tracing::warn!(
                    "{ignored_count} torrent(s) were ignored because they did not have a hash or title. Deluge may have disconnected from it's daemon. If you continue to see this error, check Deluge for invalid torrents."
                );
            } else {
                self.has_attempted_reconnecting
                    .store(true, Ordering::Relaxed);
                self.proxy.reconnect_to_daemon().await?;
            }
        } else {
            self.has_attempted_reconnecting
                .store(false, Ordering::Relaxed);
        }

        Ok(items)
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.proxy
            .remove_torrent(&item.download_id.to_lowercase(), delete_data)
            .await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let config = self.proxy.get_config().await?;

        let dest_dir = if let Some(dir) = non_blank(&self.settings.completed_directory) {
            Some(dir.to_string())
        } else if let Some(dir) = non_blank(&self.settings.download_directory) {
            Some(dir.to_string())
        } else {
            // Upstream always fetches the label options; they are only
            // needed (and only meaningful) when a category is set.
            let label = match non_blank(&self.settings.tv_category) {
                Some(category) => self.proxy.get_label_options(Some(category)).await?,
                None => None,
            };

            match label {
                // A label with an enabled completed path wins over the global one.
                Some(label) if label.apply_move_completed && label.move_completed => {
                    label.move_completed_path
                }
                _ if config.get("move_completed") == Some(&Value::Bool(true)) => config
                    .get("move_completed_path")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                _ => config
                    .get("download_location")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }
        };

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
                match self
                    .proxy
                    .set_torrent_label(&item.download_id.to_lowercase(), imported)
                    .await
                {
                    Ok(()) => {}
                    Err(DownloadClientError::Unavailable(_)) => {
                        tracing::warn!(
                            "Failed to set torrent post-import label \"{imported}\" for {} in Deluge. Does the label exist?",
                            item.title
                        );
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        if let Some(failure) = self.test_connection().await {
            return vec![failure];
        }

        let mut failures = Vec::new();
        match self.test_category().await {
            Ok(Some(failure)) => failures.push(failure),
            Ok(None) => {}
            Err(e) => failures.push(ValidationFailure::aborted(&e)),
        }

        if let Err(e) = self.proxy.get_torrents().await {
            tracing::error!("Unable to get torrents: {e}");
            failures.push(ValidationFailure::error(
                "",
                format!("Failed to get the list of torrents: {}", e.message()),
            ));
        }

        failures
    }
}
