//! Synology Download Station clients (usenet and torrent), ported from
//! upstream `NzbDrone.Core/Download/Clients/DownloadStation`.
//!
//! [`TorrentDownloadStation`] and [`UsenetDownloadStation`] share one
//! implementation and differ in the task type they manage (`BT` / `NZB`),
//! how releases are added, and how remaining time / removability are
//! computed.

mod api;
pub(crate) mod support;
mod task;

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::debug;

use support::TorrentAdder;

pub use api::{
    hash_serial_number, DiskStation, DiskStationApi, DiskStationApiInfo, DiskStationError,
    FileStationFileInfo, TaskApiVersion,
};
pub use task::{DownloadStationTask, DownloadStationTaskStatus};

use crate::{
    DownloadClient, DownloadClientError, DownloadClientInfo, DownloadClientItem,
    DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol, RemoteRelease,
};

/// Download Station settings (upstream `DownloadStationSettings`); field
/// names match the upstream settings JSON.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloadStationSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub username: String,
    pub password: String,
    pub tv_category: Option<String>,
    pub tv_directory: Option<String>,
}

impl Default for DownloadStationSettings {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 5000,
            use_ssl: false,
            username: String::new(),
            password: String::new(),
            tv_category: None,
            tv_directory: None,
        }
    }
}

impl std::fmt::Debug for DownloadStationSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadStationSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("tv_category", &self.tv_category)
            .field("tv_directory", &self.tv_directory)
            .finish()
    }
}

fn non_blank(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

impl DownloadStationSettings {
    /// Upstream `DownloadStationSettingsValidator`.
    pub fn validate(&self) -> Result<(), DownloadClientError> {
        let fail = |m: &str| Err(DownloadClientError::Other(m.to_string()));
        if self.host.trim().is_empty() {
            return fail("Host must not be empty.");
        }
        if self.port == 0 {
            return fail("Port must be between 1 and 65535.");
        }
        if let Some(dir) = non_blank(&self.tv_directory) {
            if dir.starts_with('/') {
                return fail("Cannot start with /");
            }
        }
        if let Some(category) = self.tv_category.as_deref() {
            let rest = category.strip_prefix('.').unwrap_or(category);
            if !rest.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
                return fail("Allowed characters a-z and -");
            }
            if !category.is_empty() && non_blank(&self.tv_directory).is_some() {
                return fail("Cannot use Category and Directory");
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Torrent,
    Usenet,
}

impl Kind {
    fn task_type(self) -> &'static str {
        match self {
            Kind::Torrent => "bt",
            Kind::Usenet => "nzb",
        }
    }
}

struct Inner {
    kind: Kind,
    settings: DownloadStationSettings,
    ds: DiskStation,
    http: reqwest::Client,
    torrent_http: reqwest::Client,
    remove_completed_downloads: bool,
}

fn remaining_size(task: &DownloadStationTask) -> i64 {
    let downloaded = task
        .transfer
        .get("size_downloaded")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or_else(|| {
            debug!("Task {} has invalid size_downloaded", task.title);
            0
        });
    task.size - downloaded.max(0)
}

fn download_speed(task: &DownloadStationTask) -> i64 {
    task.transfer
        .get("speed_download")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or_else(|| {
            debug!("Task {} has invalid speed_download", task.title);
            0
        })
        .max(0)
}

fn seed_ratio(task: &DownloadStationTask) -> Option<f64> {
    let parse = |k: &str| {
        task.transfer
            .get(k)
            .and_then(|s| s.trim().parse::<i64>().ok())
    };
    match (parse("size_downloaded"), parse("size_uploaded")) {
        (Some(down), Some(up)) => Some(if down <= 0 {
            0.0
        } else {
            up as f64 / down as f64
        }),
        _ => None,
    }
}

fn item_status(task: &DownloadStationTask) -> DownloadItemStatus {
    use DownloadStationTaskStatus as S;
    match task.status {
        S::Unknown | S::Waiting | S::FilehostingWaiting => {
            if task.size == 0 || remaining_size(task) > 0 {
                DownloadItemStatus::Queued
            } else {
                DownloadItemStatus::Completed
            }
        }
        S::Paused => DownloadItemStatus::Paused,
        S::Finished | S::Seeding => DownloadItemStatus::Completed,
        S::Error => DownloadItemStatus::Failed,
        _ => DownloadItemStatus::Downloading,
    }
}

fn item_message(task: &DownloadStationTask) -> Option<String> {
    let extra = task.status_extra.as_ref()?;
    match task.status {
        DownloadStationTaskStatus::Extracting => {
            let progress = extra.get("unzip_progress")?.trim().parse::<i64>().ok()?;
            Some(format!("Extracting: {progress}%"))
        }
        DownloadStationTaskStatus::Error => extra.get("error_detail").cloned(),
        _ => None,
    }
}

fn create_download_id(id: &str, hashed_serial: &str) -> String {
    format!("{hashed_serial}:{id}")
}

fn parse_download_id(id: &str) -> Result<&str, DownloadClientError> {
    id.split(':')
        .nth(1)
        .ok_or_else(|| DownloadClientError::Other(format!("Invalid Download Station id '{id}'")))
}

impl Inner {
    fn new(
        kind: Kind,
        settings: DownloadStationSettings,
        http: reqwest::Client,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            kind,
            settings,
            ds: DiskStation::new(http.clone()),
            http,
            torrent_http: support::torrent_fetch_client()?,
            remove_completed_downloads: true,
        })
    }

    fn name(&self) -> &'static str {
        "Download Station"
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        DownloadClientItemClientInfo {
            protocol: match self.kind {
                Kind::Torrent => DownloadProtocol::Torrent,
                Kind::Usenet => DownloadProtocol::Usenet,
            },
            type_name: self.name().to_string(),
            remove_completed_downloads: self.remove_completed_downloads,
            has_post_import_category: false,
            ..Default::default()
        }
    }

    async fn get_tasks(&self) -> Result<Vec<DownloadStationTask>, DownloadClientError> {
        let wanted = self.kind.task_type();
        Ok(self
            .ds
            .get_tasks(&self.settings)
            .await?
            .into_iter()
            .filter(|t| t.task_type.eq_ignore_ascii_case(wanted))
            .collect())
    }

    /// Upstream `GetDefaultDir`.
    async fn default_dir(&self) -> Result<Option<String>, DownloadClientError> {
        let config = self.ds.get_config(&self.settings).await?;
        Ok(config
            .get("default_destination")
            .and_then(|v| v.as_str())
            .map(str::to_string))
    }

    /// Upstream `GetDownloadDirectory`.
    async fn download_directory(&self) -> Result<Option<String>, DownloadClientError> {
        if let Some(dir) = non_blank(&self.settings.tv_directory) {
            return Ok(Some(dir.trim_start_matches('/').to_string()));
        }
        let dest = self.default_dir().await?;
        match (
            dest.as_deref().filter(|d| !d.trim().is_empty()),
            non_blank(&self.settings.tv_category),
        ) {
            (Some(dest), Some(category)) => {
                Ok(Some(format!("{}/{category}", dest.trim_end_matches('/'))))
            }
            _ => Ok(dest.map(|d| d.trim_end_matches('/').to_string())),
        }
    }

    async fn output_path(
        &self,
        output_path: &str,
        task: &DownloadStationTask,
        serial: &str,
    ) -> Result<String, DownloadClientError> {
        let full = self
            .ds
            .remap_to_full_path(&self.settings, output_path, serial)
            .await?;
        Ok(support::path_join(&full, &task.title))
    }

    /// Whether the task lies in the configured directory / category.
    fn in_scope(&self, output_path: &str) -> bool {
        if let Some(dir) = non_blank(&self.settings.tv_directory) {
            let dir = format!("/{dir}");
            return support::path_contains(&dir, output_path);
        }
        if let Some(category) = non_blank(&self.settings.tv_category) {
            return output_path.split(['\\', '/']).any(|d| d == category);
        }
        true
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let tasks = self.get_tasks().await?;
        let serial = self.ds.hashed_serial_number(&self.settings).await?;

        let global_speed: i64 = tasks
            .iter()
            .filter(|t| t.status == DownloadStationTaskStatus::Downloading)
            .map(download_speed)
            .sum();
        let mut total_remaining: i64 = 0;

        let mut items = Vec::new();
        for task in &tasks {
            let destination = task
                .detail
                .get("destination")
                .map(String::as_str)
                .unwrap_or("");
            let output_path = format!("/{destination}");
            let task_remaining = remaining_size(task);

            if self.kind == Kind::Usenet && task.status != DownloadStationTaskStatus::Paused {
                total_remaining += task_remaining;
            }

            if !self.in_scope(&output_path) {
                continue;
            }

            let status = item_status(task);
            let mut item = DownloadClientItem {
                client_info: self.client_info(),
                category: self.settings.tv_category.clone(),
                download_id: create_download_id(&task.id, &serial),
                title: task.title.clone(),
                total_size: task.size,
                remaining_size: task_remaining,
                status,
                message: item_message(task),
                ..Default::default()
            };

            match self.kind {
                Kind::Torrent => {
                    let speed = download_speed(task);
                    item.remaining_time = (speed > 0)
                        .then(|| Duration::from_secs((task_remaining / speed).max(0) as u64));
                    item.seed_ratio = seed_ratio(task);
                    let finished = task.status == DownloadStationTaskStatus::Finished;
                    item.can_move_files = self.remove_completed_downloads && finished;
                    item.can_be_removed = item.can_move_files;
                }
                Kind::Usenet => {
                    item.can_be_removed = true;
                    item.can_move_files = true;
                    if status != DownloadItemStatus::Paused && global_speed > 0 {
                        item.remaining_time = Some(Duration::from_secs(
                            (total_remaining / global_speed).max(0) as u64,
                        ));
                    }
                }
            }

            if matches!(
                status,
                DownloadItemStatus::Completed | DownloadItemStatus::Failed
            ) {
                item.output_path = Some(self.output_path(&output_path, task, &serial).await?);
            }

            items.push(item);
        }
        Ok(items)
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let serial = self.ds.hashed_serial_number(&self.settings).await?;
        // Download Station returns the path without the leading `/`, which
        // is needed to resolve the full path.
        let path = format!("/{}", self.download_directory().await?.unwrap_or_default());
        let full = self
            .ds
            .remap_to_full_path(&self.settings, &path, &serial)
            .await
            .inspect_err(|e| debug!("Failed to get config from Download Station: {e}"))?;
        Ok(DownloadClientInfo {
            is_localhost: support::is_localhost(&self.settings.host),
            output_root_folders: vec![full],
            ..Default::default()
        })
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        if delete_data {
            support::delete_item_data(item).await;
        }
        let id = parse_download_id(&item.download_id)?;
        self.ds.remove_task(&self.settings, id).await?;
        debug!("{} removed correctly", item.download_id);
        Ok(())
    }

    /// Finds the single task whose `uri` matches, as upstream's
    /// `SingleOrDefault`.
    async fn find_added_task(&self, uri: &str, what: &str) -> Result<String, DownloadClientError> {
        let serial = self.ds.hashed_serial_number(&self.settings).await?;
        let tasks = self.get_tasks().await?;
        let matching: Vec<&DownloadStationTask> = tasks
            .iter()
            .filter(|t| t.detail.get("uri").map(String::as_str) == Some(uri))
            .collect();
        match matching.as_slice() {
            [task] => Ok(create_download_id(&task.id, &serial)),
            [] => {
                debug!("No such task {uri} in Download Station");
                Err(DownloadClientError::Other(format!(
                    "Failed to add {what} task to Download Station"
                )))
            }
            _ => Err(DownloadClientError::Other(format!(
                "Failed to add {what} task to Download Station: more than one matching task"
            ))),
        }
    }

    async fn add_from_url(&self, url: &str, what: &str) -> Result<String, DownloadClientError> {
        self.ds.hashed_serial_number(&self.settings).await?;
        let dir = self.download_directory().await?;
        self.ds
            .add_task_from_url(&self.settings, url, dir.as_deref())
            .await?;
        self.find_added_task(url, what).await
    }

    async fn add_from_data(
        &self,
        data: &[u8],
        filename: &str,
        uri: &str,
        what: &str,
    ) -> Result<String, DownloadClientError> {
        self.ds.hashed_serial_number(&self.settings).await?;
        let dir = self.download_directory().await?;
        self.ds
            .add_task_from_data(&self.settings, data, filename, dir.as_deref())
            .await?;
        self.find_added_task(uri, what).await
    }

    // -- test() ---------------------------------------------------------

    async fn test_connection(&self) -> Result<(), DownloadClientError> {
        let info = match self.ds.task_api_info(&self.settings).await {
            Ok(info) => info,
            Err(DownloadClientError::Auth(msg)) => {
                return Err(DownloadClientError::Auth(format!(
                    "Authentication Failure: Please verify your credentials. Also verify if the host running Sonarr isn't blocked from accessing {} by WhiteList limitations in the {} configuration. ({msg})",
                    self.name(),
                    self.name()
                )))
            }
            Err(e) => {
                return Err(DownloadClientError::Unavailable(format!(
                    "Unable to connect to {}: {e}",
                    self.name()
                )))
            }
        };
        debug!(
            "Download Station api version information: Min {} - Max {}",
            info.min_version, info.max_version
        );
        if info.min_version > 2 || info.max_version < 2 {
            return Err(DownloadClientError::Other(format!(
                "Download Station API version not supported, should be at least 2. It supports from {} to {}",
                info.min_version, info.max_version
            )));
        }
        Ok(())
    }

    async fn test_output_path(&self) -> Result<(), DownloadClientError> {
        let result: Result<(), DownloadClientError> = async {
            let Some(dir) = self.download_directory().await? else {
                return Err(DownloadClientError::Other(format!(
                    "No default destination: You must login into your Diskstation as {} and manually set it up into DownloadStation settings under BT/HTTP/FTP/NZB -> Location.",
                    self.settings.username
                )));
            };
            let shared_folder = dir.split(['\\', '/']).next().unwrap_or("").to_string();
            let info = self
                .ds
                .get_info_file_or_directory(&self.settings, &format!("/{dir}"))
                .await?;
            if info.additional.is_none() {
                return Err(DownloadClientError::Other(format!(
                    "Shared folder does not exist: The Diskstation does not have a Shared Folder with the name '{shared_folder}', are you sure you specified it correctly?"
                )));
            }
            if !info.is_dir {
                return Err(DownloadClientError::Other(format!(
                    "Folder does not exist: The folder '{dir}' does not exist, it must be created manually inside the Shared Folder '{shared_folder}'."
                )));
            }
            Ok(())
        }
        .await;

        match result {
            Ok(()) => Ok(()),
            Err(DownloadClientError::Auth(m)) => Err(DownloadClientError::Auth(m)),
            Err(e @ DownloadClientError::Other(_)) => Err(e),
            Err(e) => Err(DownloadClientError::Other(format!(
                "Unknown exception: {e}"
            ))),
        }
    }

    async fn test(&self) -> Result<(), DownloadClientError> {
        self.test_connection().await?;
        self.test_output_path().await?;
        if let Err(e) = self.get_items().await {
            let what = match self.kind {
                Kind::Torrent => "torrents",
                Kind::Usenet => "NZBs",
            };
            return Err(DownloadClientError::Other(format!(
                "Failed to get the list of {what}: {e}"
            )));
        }
        Ok(())
    }
}

macro_rules! download_station_common {
    ($ty:ident) => {
        impl $ty {
            pub fn settings(&self) -> &DownloadStationSettings {
                &self.inner.settings
            }

            /// The client definition's "Remove Completed" flag (default `true`).
            pub fn with_remove_completed_downloads(mut self, value: bool) -> Self {
                self.inner.remove_completed_downloads = value;
                self
            }

            /// The DiskStation API client (exposes the serial number and
            /// shared-folder resolution).
            pub fn disk_station(&self) -> &DiskStation {
                &self.inner.ds
            }

            /// Upstream `SharedFolderResolver.RemapToFullPath`.
            pub async fn remap_to_full_path(
                &self,
                shared_folder_path: &str,
                serial_number: &str,
            ) -> Result<String, DownloadClientError> {
                self.inner
                    .ds
                    .remap_to_full_path(&self.inner.settings, shared_folder_path, serial_number)
                    .await
            }

            /// Upstream `SerialNumberProvider.GetSerialNumber` (hashed).
            pub async fn serial_number(&self) -> Result<String, DownloadClientError> {
                self.inner
                    .ds
                    .hashed_serial_number(&self.inner.settings)
                    .await
            }
        }
    };
}

/// Download Station for torrents (upstream `TorrentDownloadStation`).
pub struct TorrentDownloadStation {
    inner: Inner,
}

impl TorrentDownloadStation {
    pub fn new(settings: DownloadStationSettings) -> Result<Self, DownloadClientError> {
        Self::with_http_client(settings, crate::common::http_client()?)
    }

    pub fn with_http_client(
        settings: DownloadStationSettings,
        http: reqwest::Client,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            inner: Inner::new(Kind::Torrent, settings, http)?,
        })
    }
}

download_station_common!(TorrentDownloadStation);

/// Download Station for Usenet (upstream `UsenetDownloadStation`).
pub struct UsenetDownloadStation {
    inner: Inner,
}

impl UsenetDownloadStation {
    pub fn new(settings: DownloadStationSettings) -> Result<Self, DownloadClientError> {
        Self::with_http_client(settings, crate::common::http_client()?)
    }

    pub fn with_http_client(
        settings: DownloadStationSettings,
        http: reqwest::Client,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            inner: Inner::new(Kind::Usenet, settings, http)?,
        })
    }
}

download_station_common!(UsenetDownloadStation);

#[async_trait]
impl TorrentAdder for TorrentDownloadStation {
    async fn add_from_magnet(
        &self,
        _release: &RemoteRelease,
        _hash: &str,
        magnet: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.inner.add_from_url(magnet, "magnet").await.map(Some)
    }

    async fn add_from_torrent_file(
        &self,
        _release: &RemoteRelease,
        _hash: &str,
        filename: &str,
        content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let uri = support::file_name_without_extension(filename).to_string();
        self.inner
            .add_from_data(content, filename, &uri, "torrent")
            .await
            .map(Some)
    }
}

#[async_trait]
impl DownloadClient for TorrentDownloadStation {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Torrent
    }

    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        support::download_torrent(self, &self.inner.torrent_http, release).await
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        self.inner.get_items().await
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.inner.remove_item(item, delete_data).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        self.inner.get_status().await
    }

    async fn test(&self) -> Result<(), DownloadClientError> {
        self.inner.test().await
    }
}

#[async_trait]
impl DownloadClient for UsenetDownloadStation {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Usenet
    }

    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError> {
        let (filename, data) = support::fetch_nzb(&self.inner.http, release).await?;
        tracing::info!("Adding report [{}] to the queue.", release.title);
        self.inner
            .add_from_data(&data, &filename, &filename, "NZB")
            .await
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        self.inner.get_items().await
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.inner.remove_item(item, delete_data).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        self.inner.get_status().await
    }

    async fn test(&self) -> Result<(), DownloadClientError> {
        self.inner.test().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn task(status: DownloadStationTaskStatus, size: i64, downloaded: &str) -> DownloadStationTask {
        DownloadStationTask {
            id: "id1".into(),
            size,
            status,
            task_type: "BT".into(),
            title: "title".into(),
            transfer: HashMap::from([
                ("size_downloaded".to_string(), downloaded.to_string()),
                ("size_uploaded".to_string(), "10".to_string()),
                ("speed_download".to_string(), "0".to_string()),
            ]),
            ..Default::default()
        }
    }

    #[test]
    fn status_mapping() {
        use DownloadItemStatus as I;
        use DownloadStationTaskStatus as S;
        for (api, expected) in [
            (S::Downloading, I::Downloading),
            (S::Error, I::Failed),
            (S::Extracting, I::Downloading),
            (S::Finished, I::Completed),
            (S::Finishing, I::Downloading),
            (S::HashChecking, I::Downloading),
            (S::CaptchaNeeded, I::Downloading),
            (S::Paused, I::Paused),
            (S::Seeding, I::Completed),
            (S::FilehostingWaiting, I::Queued),
            (S::Waiting, I::Queued),
            (S::Unknown, I::Queued),
            (S::Undefined(99), I::Downloading),
        ] {
            assert_eq!(item_status(&task(api, 1000, "0")), expected, "{api:?}");
        }
        // Waiting with nothing remaining is completed; zero size is queued.
        assert_eq!(item_status(&task(S::Waiting, 1000, "1000")), I::Completed);
        assert_eq!(item_status(&task(S::Waiting, 0, "0")), I::Queued);
    }

    #[test]
    fn sizes_ratio_and_messages() {
        let t = task(DownloadStationTaskStatus::Downloading, 1000, "100");
        assert_eq!(remaining_size(&t), 900);
        assert_eq!(seed_ratio(&t), Some(0.1));
        let bad = task(DownloadStationTaskStatus::Downloading, 1000, "abc");
        assert_eq!(remaining_size(&bad), 1000);
        assert_eq!(seed_ratio(&bad), None);

        let mut extracting = task(DownloadStationTaskStatus::Extracting, 1000, "1000");
        extracting.status_extra = Some(HashMap::from([(
            "unzip_progress".to_string(),
            "42".to_string(),
        )]));
        assert_eq!(
            item_message(&extracting).as_deref(),
            Some("Extracting: 42%")
        );
        let mut failed = task(DownloadStationTaskStatus::Error, 1000, "10");
        failed.status_extra = Some(HashMap::from([(
            "error_detail".to_string(),
            "broken_link".to_string(),
        )]));
        assert_eq!(item_message(&failed).as_deref(), Some("broken_link"));
    }

    #[test]
    fn download_ids() {
        assert_eq!(create_download_id("dbid_1", "ABC"), "ABC:dbid_1");
        assert_eq!(parse_download_id("ABC:dbid_1").unwrap(), "dbid_1");
        assert!(parse_download_id("nocolon").is_err());
    }

    #[test]
    fn settings_validation() {
        let ok = DownloadStationSettings::default();
        assert!(ok.validate().is_ok());
        let slash = DownloadStationSettings {
            tv_directory: Some("/video".into()),
            ..Default::default()
        };
        assert!(slash.validate().is_err());
        let bad_cat = DownloadStationSettings {
            tv_category: Some("tv_1".into()),
            ..Default::default()
        };
        assert!(bad_cat.validate().is_err());
        let both = DownloadStationSettings {
            tv_category: Some("tv".into()),
            tv_directory: Some("video".into()),
            ..Default::default()
        };
        assert!(both.validate().is_err());
        let json: DownloadStationSettings = serde_json::from_str(
            r#"{"host":"nas","port":5001,"useSsl":true,"tvCategory":"sonarr"}"#,
        )
        .unwrap();
        assert_eq!(json.tv_category.as_deref(), Some("sonarr"));
        assert!(json.use_ssl);
        assert!(!format!("{json:?}").contains("password\": \""));
    }
}
