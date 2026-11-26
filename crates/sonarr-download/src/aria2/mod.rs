//! Aria2 download client (XML-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/Aria2`.

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::{debug, error, warn};

use crate::common::net::{self as support, is_localhost};
use crate::common::os_path::longest_common_path;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::common::xmlrpc::{self, Param, Response, Value};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, ValidationFailure, Version,
};

/// Aria2 settings (upstream `Aria2Settings`); field names match the
/// upstream settings JSON.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Aria2Settings {
    pub host: String,
    pub port: u16,
    pub rpc_path: String,
    pub use_ssl: bool,
    pub secret_token: String,
    pub directory: Option<String>,
}

impl Default for Aria2Settings {
    fn default() -> Self {
        Self {
            host: "localhost".into(),
            port: 6800,
            rpc_path: "/rpc".into(),
            use_ssl: false,
            secret_token: "MySecretToken".into(),
            directory: None,
        }
    }
}

impl std::fmt::Debug for Aria2Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Aria2Settings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("rpc_path", &self.rpc_path)
            .field("use_ssl", &self.use_ssl)
            .field("secret_token", &"<redacted>")
            .field("directory", &self.directory)
            .finish()
    }
}

impl Aria2Settings {
    /// Upstream `Aria2SettingsValidator`.
    pub fn validate(&self) -> Result<(), DownloadClientError> {
        if self.host.trim().is_empty() {
            return Err(DownloadClientError::Other("Host must not be empty.".into()));
        }
        Ok(())
    }
}

/// A download from `tellStatus` / `tellActive` / ... (upstream `Aria2Status`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Aria2Status {
    /// `bittorrent.info.name`.
    pub bittorrent_name: Option<String>,
    pub info_hash: Option<String>,
    pub completed_length: String,
    pub download_speed: String,
    /// `files[].path`; `None` when the response has no `files` member.
    pub files: Option<Vec<String>>,
    pub gid: String,
    pub status: String,
    pub total_length: String,
    pub upload_length: String,
    pub error_message: Option<String>,
}

impl Aria2Status {
    fn from_value(value: &Value) -> Self {
        let s = |name: &str| value.member(name).and_then(Value::to_text);
        let has_bittorrent = value.member("bittorrent");
        Self {
            bittorrent_name: has_bittorrent
                .and_then(|b| b.find_member("name"))
                .and_then(Value::to_text),
            info_hash: s("infoHash").filter(|h| !h.is_empty()),
            completed_length: s("completedLength").unwrap_or_default(),
            download_speed: s("downloadSpeed").unwrap_or_default(),
            files: value
                .member("files")
                .and_then(Value::as_array)
                .map(|files| {
                    files
                        .iter()
                        .map(|f| {
                            f.member("path")
                                .and_then(Value::to_text)
                                .unwrap_or_default()
                        })
                        .collect()
                }),
            gid: s("gid").unwrap_or_default(),
            status: s("status").unwrap_or_default(),
            total_length: s("totalLength").unwrap_or_default(),
            upload_length: s("uploadLength").unwrap_or_default(),
            error_message: s("errorMessage").filter(|m| !m.is_empty()),
        }
    }
}

struct Aria2Proxy {
    http: reqwest::Client,
}

impl Aria2Proxy {
    fn token(settings: &Aria2Settings) -> Param {
        Param::String(format!("token:{}", settings.secret_token))
    }

    async fn execute(
        &self,
        settings: &Aria2Settings,
        method: &str,
        params: Vec<Param>,
    ) -> Result<Value, DownloadClientError> {
        let url = support::build_base_url(
            settings.use_ssl,
            &settings.host,
            settings.port,
            Some(&settings.rpc_path),
        );
        debug!("Executing remote method: {method}");
        let response = self
            .http
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "text/xml")
            .body(xmlrpc::encode_call(method, &params))
            .send()
            .await
            .map_err(|e| support::unavailable("Aria2", e))?;
        let status = response.status();
        let text = response.text().await?;

        match xmlrpc::decode_response(&text).map(Response::into_value) {
            Ok(Ok(value)) if status.is_success() => Ok(value),
            Ok(Err(fault)) => {
                let message = format!(
                    "Aria2 returned error code {}: {}",
                    fault.code, fault.message
                );
                if fault.message.eq_ignore_ascii_case("unauthorized") {
                    Err(DownloadClientError::Auth(message))
                } else {
                    Err(DownloadClientError::Other(message))
                }
            }
            _ if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN =>
            {
                Err(DownloadClientError::Auth(format!(
                    "Aria2 rejected the request (HTTP {status})"
                )))
            }
            _ if !status.is_success() => Err(DownloadClientError::Other(format!(
                "Aria2 returned HTTP {status}"
            ))),
            Ok(Ok(value)) => Ok(value),
            Err(e) => Err(e),
        }
    }

    async fn get_version(&self, settings: &Aria2Settings) -> Result<String, DownloadClientError> {
        let value = self
            .execute(settings, "aria2.getVersion", vec![Self::token(settings)])
            .await?;
        Ok(value
            .member("version")
            .and_then(Value::to_text)
            .unwrap_or_default())
    }

    async fn get_from_gid(
        &self,
        settings: &Aria2Settings,
        gid: &str,
    ) -> Result<Aria2Status, DownloadClientError> {
        let value = self
            .execute(
                settings,
                "aria2.tellStatus",
                vec![Self::token(settings), Param::String(gid.to_string())],
            )
            .await?;
        Ok(Aria2Status::from_value(&value))
    }

    async fn get_torrents_method(
        &self,
        settings: &Aria2Settings,
        method: &str,
        args: Vec<Param>,
    ) -> Result<Vec<Aria2Status>, DownloadClientError> {
        let mut params = vec![Self::token(settings)];
        params.extend(args);
        let value = self.execute(settings, method, params).await?;
        Ok(value
            .as_array()
            .map(|items| items.iter().map(Aria2Status::from_value).collect())
            .unwrap_or_default())
    }

    async fn get_torrents(
        &self,
        settings: &Aria2Settings,
    ) -> Result<Vec<Aria2Status>, DownloadClientError> {
        let mut items = self
            .get_torrents_method(settings, "aria2.tellActive", vec![])
            .await?;
        items.extend(
            self.get_torrents_method(
                settings,
                "aria2.tellWaiting",
                vec![Param::Int(0), Param::Int(10 * 1024)],
            )
            .await?,
        );
        items.extend(
            self.get_torrents_method(
                settings,
                "aria2.tellStopped",
                vec![Param::Int(0), Param::Int(10 * 1024)],
            )
            .await?,
        );
        Ok(items)
    }

    async fn get_globals(
        &self,
        settings: &Aria2Settings,
    ) -> Result<HashMap<String, String>, DownloadClientError> {
        let value = self
            .execute(
                settings,
                "aria2.getGlobalOption",
                vec![Self::token(settings)],
            )
            .await?;
        let mut map = HashMap::new();
        if let Value::Struct(members) = value {
            for (k, v) in members {
                map.insert(k, v.to_text().unwrap_or_default());
            }
        }
        Ok(map)
    }

    fn options(settings: &Aria2Settings) -> Param {
        let mut options = Vec::new();
        if let Some(dir) = settings
            .directory
            .as_deref()
            .filter(|d| !d.trim().is_empty())
        {
            options.push(("dir".to_string(), dir.to_string()));
        }
        Param::Struct(options)
    }

    async fn add_magnet(
        &self,
        settings: &Aria2Settings,
        magnet: &str,
    ) -> Result<String, DownloadClientError> {
        let value = self
            .execute(
                settings,
                "aria2.addUri",
                vec![
                    Self::token(settings),
                    Param::StringList(vec![magnet.to_string()]),
                    Self::options(settings),
                ],
            )
            .await?;
        Ok(value.to_text().unwrap_or_default())
    }

    async fn add_torrent(
        &self,
        settings: &Aria2Settings,
        torrent: &[u8],
    ) -> Result<String, DownloadClientError> {
        // The second parameter (URIs) must be sent when options are given.
        let value = self
            .execute(
                settings,
                "aria2.addTorrent",
                vec![
                    Self::token(settings),
                    Param::Base64(torrent.to_vec()),
                    Param::StringList(vec![]),
                    Self::options(settings),
                ],
            )
            .await?;
        Ok(value.to_text().unwrap_or_default())
    }

    async fn remove_torrent(
        &self,
        settings: &Aria2Settings,
        gid: &str,
    ) -> Result<bool, DownloadClientError> {
        let value = self
            .execute(
                settings,
                "aria2.forceRemove",
                vec![Self::token(settings), Param::String(gid.to_string())],
            )
            .await?;
        Ok(value.to_text().as_deref() == Some(gid))
    }

    async fn remove_completed_torrent(
        &self,
        settings: &Aria2Settings,
        gid: &str,
    ) -> Result<bool, DownloadClientError> {
        let value = self
            .execute(
                settings,
                "aria2.removeDownloadResult",
                vec![Self::token(settings), Param::String(gid.to_string())],
            )
            .await?;
        Ok(value.to_text().as_deref() == Some("OK"))
    }
}

/// The Aria2 client (upstream `Aria2`).
pub struct Aria2 {
    definition: DownloadClientDefinition,
    settings: Aria2Settings,
    proxy: Aria2Proxy,
    base: TorrentClientBase,
    wait_tries: u32,
    wait_delay: Duration,
}

impl Aria2 {
    pub const NAME: &'static str = "Aria2";

    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: Aria2Settings) -> Result<Self, DownloadClientError> {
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
        settings: Aria2Settings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            definition,
            proxy: Aria2Proxy { http },
            settings,
            base: TorrentClientBase::new("Aria2", &ports)?,
            wait_tries: 10,
            wait_delay: Duration::from_millis(500),
        })
    }

    /// How long to wait for an added download to show its info hash
    /// (upstream: 10 tries, 500 ms apart).
    pub fn with_add_wait(mut self, tries: u32, delay: Duration) -> Self {
        self.wait_tries = tries;
        self.wait_delay = delay;
        self
    }

    pub fn settings(&self) -> &Aria2Settings {
        &self.settings
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        self.definition
            .client_info(DownloadProtocol::Torrent, Self::NAME, false)
    }

    /// Upstream `Aria2.GetItems` body. Downloads without an info hash (plain
    /// HTTP/FTP downloads) are skipped.
    pub fn map_statuses(&self, torrents: &[Aria2Status]) -> Vec<DownloadClientItem> {
        let mut items = Vec::new();
        for torrent in torrents {
            let first_file = torrent.files.as_ref().and_then(|f| f.first());
            if first_file.is_some_and(|p| p.contains("[METADATA]")) || torrent.status == "removed" {
                continue;
            }
            let Some(info_hash) = torrent.info_hash.as_deref() else {
                debug!(
                    "Skipping aria2 download without info hash, gid '{}'",
                    torrent.gid
                );
                continue;
            };

            let parse = |s: &str| s.trim().parse::<i64>().unwrap_or(0);
            let completed = parse(&torrent.completed_length);
            let total = parse(&torrent.total_length);
            let uploaded = parse(&torrent.upload_length);
            let speed = parse(&torrent.download_speed);

            let status = match torrent.status.as_str() {
                "active" if completed == total => DownloadItemStatus::Completed,
                "active" => DownloadItemStatus::Downloading,
                "waiting" => DownloadItemStatus::Queued,
                "paused" => DownloadItemStatus::Paused,
                "complete" => DownloadItemStatus::Completed,
                _ => DownloadItemStatus::Failed,
            };

            items.push(DownloadClientItem {
                client_info: self.client_info(),
                download_id: info_hash.to_uppercase(),
                category: None,
                title: torrent.bittorrent_name.clone().unwrap_or_default(),
                total_size: total,
                remaining_size: total - completed,
                remaining_time: (speed != 0)
                    .then(|| Duration::from_secs(((total - completed) / speed).max(0) as u64)),
                seed_ratio: Some(if total > 0 {
                    uploaded as f64 / total as f64
                } else {
                    0.0
                }),
                output_path: Some(output_path(torrent)),
                message: torrent.error_message.clone(),
                status,
                is_encrypted: false,
                can_move_files: false,
                can_be_removed: self.definition.remove_completed_downloads
                    && torrent.status == "complete",
            });
        }
        items
    }

    /// Upstream `WaitForTorrent`.
    async fn wait_for_torrent(&self, gid: &str, hash: &str) -> bool {
        for _ in 0..self.wait_tries {
            if let Ok(found) = self.proxy.get_from_gid(&self.settings, gid).await {
                if found
                    .info_hash
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(hash))
                {
                    return true;
                }
            }
            tokio::time::sleep(self.wait_delay).await;
        }
        debug!(
            "Could not find hash {hash} in {} tries at {:?} intervals.",
            self.wait_tries, self.wait_delay
        );
        false
    }
}

/// Upstream `Aria2.GetOutputPath`.
fn output_path(torrent: &Aria2Status) -> String {
    match torrent.files.as_deref() {
        Some([single]) => single.clone(),
        Some(files) if !files.is_empty() => longest_common_path(files),
        _ => String::new(),
    }
}

#[async_trait]
impl TorrentAdder for Aria2 {
    async fn add_from_magnet_link(
        &self,
        _release: &RemoteRelease,
        hash: &str,
        magnet: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        let gid = self.proxy.add_magnet(&self.settings, magnet).await?;
        if !self.wait_for_torrent(&gid, hash).await {
            warn!("Aria2 could not add magnet in time, download may remain stuck: {hash}.");
        } else {
            debug!("Aria2 AddFromMagnetLink '{hash}' -> '{gid}'");
        }
        Ok(Some(hash.to_string()))
    }

    async fn add_from_torrent_file(
        &self,
        _release: &RemoteRelease,
        hash: &str,
        filename: &str,
        content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let gid = self.proxy.add_torrent(&self.settings, content).await?;
        if !self.wait_for_torrent(&gid, hash).await {
            warn!("Aria2 could not add torrent in time, download may remain stuck: {filename}.");
        }
        Ok(Some(hash.to_string()))
    }
}

#[async_trait]
impl DownloadClient for Aria2 {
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
        Ok(self.map_statuses(&torrents))
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        // Aria2 doesn't support file deletion: https://github.com/aria2/aria2/issues/728
        let hash = item.download_id.to_lowercase();
        let torrents = self.proxy.get_torrents(&self.settings).await?;
        let Some(found) = torrents
            .iter()
            .find(|t| t.info_hash.as_deref().map(str::to_lowercase).as_deref() == Some(&hash))
        else {
            error!("Aria2 could not find infoHash '{hash}' for deletion.");
            return Ok(());
        };

        debug!("Aria2 removing hash:'{hash}' gid:'{}'", found.gid);

        let removed = if matches!(found.status.as_str(), "complete" | "error" | "removed") {
            self.proxy
                .remove_completed_torrent(&self.settings, &found.gid)
                .await?
        } else {
            self.proxy
                .remove_torrent(&self.settings, &found.gid)
                .await?
        };
        if !removed {
            error!("Aria2 error while deleting {hash}.");
            return Ok(());
        }

        if delete_data {
            crate::common::delete_item_data(item).await;
        }
        Ok(())
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let globals = self.proxy.get_globals(&self.settings).await?;
        Ok(DownloadClientInfo {
            is_localhost: is_localhost(&self.settings.host),
            output_root_folders: vec![globals.get("dir").cloned().unwrap_or_default()],
            ..Default::default()
        })
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        let unable = |detail: String| {
            vec![ValidationFailure::error("Host", "Unable to connect to Aria2").detail(detail)]
        };
        let version = match self.proxy.get_version(&self.settings).await {
            Ok(version) => version,
            Err(e) => {
                tracing::error!("Failed to test Aria2: {e}");
                return unable(e.to_string());
            }
        };
        match Version::parse(&version) {
            Some(parsed) if parsed >= Version::new(1, 34, 0) => Vec::new(),
            Some(_) => vec![ValidationFailure::error(
                "",
                format!("Aria2 version should be at least 1.34.0. Version reported is {version}"),
            )],
            None => unable(format!("Unable to parse Aria2 version '{version}'")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(status: &str, completed: &str, total: &str) -> Aria2Status {
        Aria2Status {
            bittorrent_name: Some("Show.S01E01".into()),
            info_hash: Some("abcdef".into()),
            completed_length: completed.into(),
            download_speed: "0".into(),
            files: Some(vec![
                "/downloads/Show.S01E01/a.mkv".into(),
                "/downloads/Show.S01E01/b.nfo".into(),
            ]),
            gid: "gid1".into(),
            status: status.into(),
            total_length: total.into(),
            upload_length: "500".into(),
            error_message: None,
        }
    }

    fn client() -> Aria2 {
        Aria2::new(Aria2Settings::default()).unwrap()
    }

    #[test]
    fn maps_statuses() {
        for (s, completed, expected) in [
            ("active", "1000", DownloadItemStatus::Completed),
            ("active", "100", DownloadItemStatus::Downloading),
            ("waiting", "0", DownloadItemStatus::Queued),
            ("paused", "0", DownloadItemStatus::Paused),
            ("error", "0", DownloadItemStatus::Failed),
            ("complete", "1000", DownloadItemStatus::Completed),
            ("weird", "0", DownloadItemStatus::Failed),
        ] {
            let items = client().map_statuses(&[status(s, completed, "1000")]);
            assert_eq!(items[0].status, expected, "{s}");
            assert_eq!(items[0].can_be_removed, s == "complete");
        }
    }

    #[test]
    fn maps_fields() {
        let mut s = status("active", "250", "1000");
        s.download_speed = "75".into();
        let item = &client().map_statuses(&[s])[0];
        assert_eq!(item.download_id, "ABCDEF");
        assert_eq!(item.title, "Show.S01E01");
        assert_eq!(item.remaining_size, 750);
        assert_eq!(item.remaining_time, Some(Duration::from_secs(10)));
        assert_eq!(item.seed_ratio, Some(0.5));
        assert_eq!(item.output_path.as_deref(), Some("/downloads/Show.S01E01"));
        assert!(!item.can_move_files);
    }

    #[test]
    fn single_file_output_path_and_skips() {
        let mut single = status("complete", "1000", "1000");
        single.files = Some(vec!["/downloads/a.mkv".into()]);
        assert_eq!(
            client().map_statuses(&[single])[0].output_path.as_deref(),
            Some("/downloads/a.mkv")
        );

        let mut metadata = status("active", "0", "0");
        metadata.files = Some(vec!["[METADATA]abc".into()]);
        let removed = status("removed", "0", "0");
        let mut no_hash = status("active", "0", "0");
        no_hash.info_hash = None;
        assert!(client()
            .map_statuses(&[metadata, removed, no_hash])
            .is_empty());

        let not_removable = Aria2::from_definition(
            DownloadClientDefinition {
                remove_completed_downloads: false,
                ..Default::default()
            },
            Aria2Settings::default(),
            reqwest::Client::new(),
            ClientPorts::default(),
        )
        .unwrap()
        .map_statuses(&[status("complete", "1000", "1000")]);
        assert!(!not_removable[0].can_be_removed);
    }
}
