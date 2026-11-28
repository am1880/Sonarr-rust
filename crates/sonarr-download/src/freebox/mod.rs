//! Freebox Download (Freebox OS download manager), ported from upstream
//! `NzbDrone.Core/Download/Clients/FreeboxDownload`
//! (`TorrentFreeboxDownload`).

mod proxy;

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::clean_file_name;
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, ValidationFailure,
};

use proxy::{encode_base64, FreeboxError};
pub use proxy::{FreeboxProxy, FreeboxTask, FreeboxTaskStatus};

/// Upstream `FreeboxDownloadPriority`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreeboxDownloadPriority {
    Last = 0,
    First = 1,
}

/// Freebox settings (upstream `FreeboxDownloadSettings`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FreeboxDownloadSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub api_url: String,
    pub app_id: String,
    pub app_token: String,
    pub destination_directory: Option<String>,
    pub category: Option<String>,
    pub recent_priority: i32,
    pub older_priority: i32,
    pub add_paused: bool,
}

impl Default for FreeboxDownloadSettings {
    fn default() -> Self {
        Self {
            host: "mafreebox.freebox.fr".to_string(),
            port: 443,
            use_ssl: true,
            api_url: "/api/v1/".to_string(),
            app_id: String::new(),
            app_token: String::new(),
            destination_directory: None,
            category: None,
            recent_priority: 0,
            older_priority: 0,
            add_paused: false,
        }
    }
}

impl std::fmt::Debug for FreeboxDownloadSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FreeboxDownloadSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("api_url", &self.api_url)
            .field("app_id", &self.app_id)
            .field("app_token", &"<redacted>")
            .field("destination_directory", &self.destination_directory)
            .field("category", &self.category)
            .finish_non_exhaustive()
    }
}

fn non_blank(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.trim().is_empty())
}

impl FreeboxDownloadSettings {
    /// Upstream `FreeboxDownloadSettingsValidator` (the rules beyond host /
    /// port).
    pub fn validate(&self) -> Vec<ValidationFailure> {
        let mut out = Vec::new();
        if self.api_url.trim().is_empty() {
            out.push(ValidationFailure::error(
                "ApiUrl",
                "'API URL' must not be empty.",
            ));
        }
        if self.app_id.trim().is_empty() {
            out.push(ValidationFailure::error(
                "AppId",
                "'App ID' must not be empty.",
            ));
        }
        if self.app_token.trim().is_empty() {
            out.push(ValidationFailure::error(
                "AppToken",
                "'App Token' must not be empty.",
            ));
        }
        if let Some(category) = &self.category {
            let ok = regex::Regex::new(r"(?i)^\.?[-a-z]*$")
                .map(|r| r.is_match(category))
                .unwrap_or(true);
            if !ok {
                out.push(ValidationFailure::error(
                    "Category",
                    "Allowed characters a-z and -",
                ));
            }
        }
        if non_blank(&self.category).is_some() && non_blank(&self.destination_directory).is_some() {
            let msg = "Cannot use 'Category' and 'Destination Directory' at the same time.";
            out.push(ValidationFailure::error("DestinationDirectory", msg));
            out.push(ValidationFailure::error("Category", msg));
        }
        out
    }
}

/// The Freebox Download client (upstream `TorrentFreeboxDownload`).
pub struct TorrentFreeboxDownload {
    definition: DownloadClientDefinition,
    settings: FreeboxDownloadSettings,
    proxy: FreeboxProxy,
    base: TorrentClientBase,
}

impl TorrentFreeboxDownload {
    pub const NAME: &'static str = "Freebox Download";

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)).
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: FreeboxDownloadSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            definition,
            settings,
            proxy: FreeboxProxy::new(http),
            base: TorrentClientBase::new("TorrentFreeboxDownload", &ports)?,
        })
    }

    /// Talks to `base_url` (scheme, host, port and API URL) instead of the
    /// settings' (tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.proxy = self.proxy.with_base_url(base_url);
        self
    }

    pub fn settings(&self) -> &FreeboxDownloadSettings {
        &self.settings
    }

    /// Upstream `GetDownloadDirectory(remoteEpisode)`.
    async fn download_directory(
        &self,
        release: Option<&RemoteRelease>,
    ) -> Result<String, DownloadClientError> {
        let mut dir = match non_blank(&self.settings.destination_directory) {
            Some(d) => d.trim_end_matches('/').to_string(),
            None => {
                let mut d = self
                    .proxy
                    .download_directory(&self.settings)
                    .await?
                    .trim_end_matches('/')
                    .to_string();
                if let Some(category) = non_blank(&self.settings.category) {
                    d = format!("{d}/{category}");
                }
                d
            }
        };
        if let Some(r) = release.filter(|r| !r.title.trim().is_empty()) {
            dir = format!("{dir}/{}", clean_file_name(&r.title));
        }
        Ok(dir)
    }

    /// Upstream `ToBeQueuedFirst`.
    fn queued_first(&self, release: &RemoteRelease) -> bool {
        let first = FreeboxDownloadPriority::First as i32;
        if release.is_recent {
            self.settings.recent_priority == first
        } else {
            self.settings.older_priority == first
        }
    }

    /// Upstream `GetSeedRatio`: the indexer's ratio in percent.
    fn seed_ratio(release: &RemoteRelease) -> Option<f64> {
        release
            .seed_configuration
            .as_ref()
            .and_then(|c| c.ratio)
            .map(|r| r * 100.0)
    }

    /// Maps the Freebox's torrent tasks (upstream `GetItems` body).
    pub fn map_tasks(&self, tasks: &[FreeboxTask]) -> Vec<DownloadClientItem> {
        let mut items = Vec::new();
        for task in tasks
            .iter()
            .filter(|t| t.task_type.eq_ignore_ascii_case("bt"))
        {
            let output = OsPath::new(task.decoded_download_directory().as_deref().unwrap_or(""));
            if let Some(dest) = non_blank(&self.settings.destination_directory) {
                if !OsPath::new(dest).contains(&output) {
                    continue;
                }
            }
            if let Some(category) = non_blank(&self.settings.category) {
                let in_category = output
                    .full_path()
                    .split(['\\', '/'])
                    .any(|part| part == category);
                if !in_category {
                    continue;
                }
            }

            let client_info =
                self.definition
                    .client_info(DownloadProtocol::Torrent, Self::NAME, false);
            let remove_completed = client_info.remove_completed_downloads;
            let mut item = DownloadClientItem {
                client_info,
                download_id: task.id.clone(),
                category: self.settings.category.clone(),
                title: task.name.clone(),
                total_size: task.size,
                remaining_size: (task.size as f64 * (1.0 - task.rx_pct as f64 / 10000.0)) as i64,
                remaining_time: (task.eta > 0).then(|| Duration::from_secs(task.eta as u64)),
                // Upstream divides the `long` stop ratio by 100 as integers.
                seed_ratio: Some(if task.stop_ratio <= 0 {
                    0.0
                } else {
                    (task.stop_ratio / 100) as f64
                }),
                output_path: (!output.is_empty()).then(|| output.full_path().to_string()),
                ..Default::default()
            };
            use FreeboxTaskStatus as S;
            item.status = match task.status {
                S::Stopped | S::Stopping => DownloadItemStatus::Paused,
                S::Queued => DownloadItemStatus::Queued,
                S::Starting | S::Downloading | S::Retry | S::Checking => {
                    DownloadItemStatus::Downloading
                }
                S::Error => {
                    item.message = Some(task.error_description());
                    DownloadItemStatus::Warning
                }
                S::Done | S::Seeding => DownloadItemStatus::Completed,
                other => {
                    item.message = Some(format!("Unknown download state: {}", other.name()));
                    tracing::info!("Unknown download state: {}", other.name());
                    DownloadItemStatus::Downloading
                }
            };
            let removable = remove_completed && task.status == S::Done;
            item.can_be_removed = removable;
            item.can_move_files = removable;
            items.push(item);
        }
        items
    }
}

#[async_trait]
impl TorrentAdder for TorrentFreeboxDownload {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        _hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        let dir = encode_base64(&self.download_directory(Some(release)).await?);
        let id = self
            .proxy
            .add_task_from_url(
                magnet_link,
                &dir,
                self.settings.add_paused,
                self.queued_first(release),
                Self::seed_ratio(release),
                &self.settings,
            )
            .await?;
        Ok(Some(id))
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        _hash: &str,
        filename: &str,
        content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let dir = encode_base64(&self.download_directory(Some(release)).await?);
        let id = self
            .proxy
            .add_task_from_file(
                filename,
                content,
                &dir,
                self.settings.add_paused,
                self.queued_first(release),
                Self::seed_ratio(release),
                &self.settings,
            )
            .await?;
        Ok(Some(id))
    }
}

#[async_trait]
impl DownloadClient for TorrentFreeboxDownload {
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
        let tasks = self.proxy.get_tasks(&self.settings).await?;
        Ok(self.map_tasks(&tasks))
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        Ok(self
            .proxy
            .delete_task(&item.download_id, delete_data, &self.settings)
            .await?)
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let dir = self.download_directory(None).await?;
        let host = self.settings.host.as_str();
        Ok(DownloadClientInfo {
            is_localhost: host == "127.0.0.1" || host == "::1" || host == "localhost",
            output_root_folders: vec![dir],
            ..Default::default()
        })
    }

    /// Upstream `Test`: authentication only, its failure reported on the
    /// fields it concerns.
    async fn validate(&self) -> Vec<ValidationFailure> {
        match self.proxy.authenticate(&self.settings).await {
            Ok(()) => Vec::new(),
            Err(FreeboxError::Unavailable(m)) => vec![
                ValidationFailure::error("Host", m.clone()),
                ValidationFailure::error("Port", m),
            ],
            Err(FreeboxError::Auth(m)) => vec![
                ValidationFailure::error("AppId", m.clone()),
                ValidationFailure::error("AppToken", m),
            ],
            Err(FreeboxError::ApiUrl(m)) => vec![ValidationFailure::error("ApiUrl", m)],
            Err(e @ FreeboxError::Other(_)) => {
                tracing::error!("Test aborted due to exception: {}", e.message());
                vec![ValidationFailure::aborted(&e.into())]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(settings: FreeboxDownloadSettings) -> TorrentFreeboxDownload {
        TorrentFreeboxDownload::from_definition(
            DownloadClientDefinition {
                remove_completed_downloads: true,
                ..Default::default()
            },
            settings,
            reqwest::Client::new(),
            ClientPorts::default(),
        )
        .unwrap()
    }

    fn task(status: FreeboxTaskStatus, dir: &str) -> FreeboxTask {
        FreeboxTask {
            id: "id0".into(),
            name: "name".into(),
            download_dir: Some(encode_base64(dir)),
            status,
            task_type: "bt".into(),
            size: 1000,
            rx_pct: 2500,
            stop_ratio: 150,
            eta: 10,
            ..Default::default()
        }
    }

    #[test]
    fn statuses_map_like_upstream() {
        use FreeboxTaskStatus as S;
        let c = client(FreeboxDownloadSettings::default());
        for (status, expected) in [
            (S::Stopped, DownloadItemStatus::Paused),
            (S::Stopping, DownloadItemStatus::Paused),
            (S::Queued, DownloadItemStatus::Queued),
            (S::Starting, DownloadItemStatus::Downloading),
            (S::Downloading, DownloadItemStatus::Downloading),
            (S::Retry, DownloadItemStatus::Downloading),
            (S::Checking, DownloadItemStatus::Downloading),
            (S::Error, DownloadItemStatus::Warning),
            (S::Seeding, DownloadItemStatus::Completed),
            (S::Done, DownloadItemStatus::Completed),
            (S::Unknown, DownloadItemStatus::Downloading),
        ] {
            let items = c.map_tasks(&[task(status, "/d")]);
            assert_eq!(items[0].status, expected, "{status:?}");
            let removable = status == S::Done;
            assert_eq!(items[0].can_be_removed, removable);
            assert_eq!(items[0].can_move_files, removable);
        }
        let item = &c.map_tasks(&[task(S::Downloading, "/d")])[0];
        assert_eq!(item.remaining_size, 750);
        assert_eq!(item.seed_ratio, Some(1.0));
        assert_eq!(item.remaining_time, Some(Duration::from_secs(10)));
        assert_eq!(item.output_path.as_deref(), Some("/d"));

        let mut error = task(S::Error, "/d");
        error.error = Some("internal".into());
        assert_eq!(
            c.map_tasks(&[error])[0].message.as_deref(),
            Some("Internal error.")
        );
    }

    #[test]
    fn filters_type_destination_and_category() {
        let mut other = task(FreeboxTaskStatus::Done, "/d");
        other.task_type = "nzb".into();
        assert!(client(FreeboxDownloadSettings::default())
            .map_tasks(&[other])
            .is_empty());

        let dest = client(FreeboxDownloadSettings {
            destination_directory: Some("/somepath".into()),
            ..Default::default()
        });
        assert!(dest
            .map_tasks(&[task(FreeboxTaskStatus::Done, "/elsewhere/x")])
            .is_empty());
        assert_eq!(
            dest.map_tasks(&[task(FreeboxTaskStatus::Done, "/somepath/x")])
                .len(),
            1
        );

        let cat = client(FreeboxDownloadSettings {
            category: Some("sonarr".into()),
            ..Default::default()
        });
        assert!(cat
            .map_tasks(&[task(FreeboxTaskStatus::Done, "/d/other/x")])
            .is_empty());
        assert_eq!(
            cat.map_tasks(&[task(FreeboxTaskStatus::Done, "/d/sonarr/x")])
                .len(),
            1
        );
    }

    #[test]
    fn queue_first_and_seed_ratio() {
        let c = client(FreeboxDownloadSettings {
            recent_priority: 1,
            older_priority: 0,
            ..Default::default()
        });
        let mut release = RemoteRelease {
            is_recent: true,
            ..Default::default()
        };
        assert!(c.queued_first(&release));
        release.is_recent = false;
        assert!(!c.queued_first(&release));
        release.seed_configuration = Some(crate::TorrentSeedConfiguration {
            ratio: Some(1.5),
            seed_time: None,
        });
        assert_eq!(TorrentFreeboxDownload::seed_ratio(&release), Some(150.0));
    }

    #[test]
    fn settings_validation() {
        let failures = FreeboxDownloadSettings {
            category: Some("Bad_Cat".into()),
            destination_directory: Some("/x".into()),
            ..Default::default()
        }
        .validate();
        let props: Vec<_> = failures.iter().map(|f| f.property_name.as_str()).collect();
        assert_eq!(
            props,
            [
                "AppId",
                "AppToken",
                "Category",
                "DestinationDirectory",
                "Category"
            ]
        );
    }
}
