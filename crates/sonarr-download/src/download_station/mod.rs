//! Synology Download Station clients (usenet and torrent), ported from
//! upstream `NzbDrone.Core/Download/Clients/DownloadStation`.
//!
//! [`TorrentDownloadStation`] and [`UsenetDownloadStation`] share one
//! implementation and differ in the task type they manage (`BT` / `NZB`),
//! how releases are added, and how remaining time / removability are
//! computed.

mod api;
mod task;

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::debug;

pub use api::{
    hash_serial_number, DiskStation, DiskStationApi, DiskStationApiInfo, DiskStationError,
    FileStationFileInfo, TaskApiVersion,
};
pub use task::{DownloadStationTask, DownloadStationTaskStatus};

use crate::common::net::{is_localhost, non_blank};
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::common::usenet_client::fetch_nzb;
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, ValidationFailure,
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
    definition: DownloadClientDefinition,
    settings: DownloadStationSettings,
    ds: DiskStation,
    http: reqwest::Client,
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
        definition: DownloadClientDefinition,
        settings: DownloadStationSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            kind,
            definition,
            settings,
            ds: DiskStation::new(http.clone()),
            http,
        }
    }

    fn name(&self) -> &'static str {
        "Download Station"
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        let protocol = match self.kind {
            Kind::Torrent => DownloadProtocol::Torrent,
            Kind::Usenet => DownloadProtocol::Usenet,
        };
        self.definition.client_info(protocol, self.name(), false)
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
        Ok(OsPath::new(&full).join_str(&task.title).into_string())
    }

    /// Whether the task lies in the configured directory / category.
    fn in_scope(&self, output_path: &str) -> bool {
        if let Some(dir) = non_blank(&self.settings.tv_directory) {
            let dir = format!("/{dir}");
            return OsPath::new(&dir).contains(&OsPath::new(output_path));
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
                    item.can_move_files = self.definition.remove_completed_downloads && finished;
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
            is_localhost: is_localhost(&self.settings.host),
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
            crate::common::delete_item_data(item).await;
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

    // -- validate() -----------------------------------------------------

    /// Upstream `TestConnection` / `ValidateVersion`.
    async fn test_connection(&self) -> Option<ValidationFailure> {
        let info = match self.ds.task_api_info(&self.settings).await {
            Ok(info) => info,
            Err(DownloadClientError::Auth(msg)) => {
                tracing::error!("Unable to authenticate with Download Station");
                return Some(
                    ValidationFailure::error("Username", "Authentication Failure").detail(format!(
                        "Please verify your credentials. Also verify if the host running Sonarr isn't blocked from accessing {0} by WhiteList limitations in the {0} configuration. ({msg})",
                        self.name()
                    )),
                );
            }
            Err(e) => {
                tracing::error!("Unable to connect to Download Station: {e}");
                return Some(
                    ValidationFailure::error(
                        "Host",
                        format!("Unable to connect to {}", self.name()),
                    )
                    .detail(e.message()),
                );
            }
        };
        debug!(
            "Download Station api version information: Min {} - Max {}",
            info.min_version, info.max_version
        );
        if info.min_version > 2 || info.max_version < 2 {
            return Some(ValidationFailure::error(
                "",
                format!(
                    "Download Station API version not supported, should be at least 2. It supports from {} to {}",
                    info.min_version, info.max_version
                ),
            ));
        }
        None
    }

    /// Upstream `TestOutputPath`.
    async fn test_output_path(&self) -> Option<ValidationFailure> {
        let property = if non_blank(&self.settings.tv_directory).is_some() {
            "TvDirectory"
        } else {
            "TvCategory"
        };
        let result: Result<Option<ValidationFailure>, DownloadClientError> = async {
            let Some(dir) = self.download_directory().await? else {
                return Ok(Some(
                    ValidationFailure::error(property, "No default destination").detail(format!(
                        "You must login into your Diskstation as {} and manually set it up into DownloadStation settings under BT/HTTP/FTP/NZB -> Location.",
                        self.settings.username
                    )),
                ));
            };
            let shared_folder = dir.split(['\\', '/']).next().unwrap_or("").to_string();
            let info = self
                .ds
                .get_info_file_or_directory(&self.settings, &format!("/{dir}"))
                .await?;
            if info.additional.is_none() {
                return Ok(Some(
                    ValidationFailure::error(property, "Shared folder does not exist").detail(format!(
                        "The Diskstation does not have a Shared Folder with the name '{shared_folder}', are you sure you specified it correctly?"
                    )),
                ));
            }
            if !info.is_dir {
                return Ok(Some(
                    ValidationFailure::error(property, "Folder does not exist").detail(format!(
                        "The folder '{dir}' does not exist, it must be created manually inside the Shared Folder '{shared_folder}'."
                    )),
                ));
            }
            Ok(None)
        }
        .await;

        match result {
            Ok(failure) => failure,
            Err(e @ DownloadClientError::Auth(_)) => {
                // The user may lack permission to access Download Station.
                tracing::error!("{e}");
                Some(ValidationFailure::error("", e.message()))
            }
            Err(e) => {
                tracing::error!("Error testing Download Station output path: {e}");
                Some(ValidationFailure::error(
                    "",
                    format!("Unknown exception: {}", e.message()),
                ))
            }
        }
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        if let Some(failure) = self.test_connection().await {
            return vec![failure];
        }
        let mut failures = Vec::new();
        if let Some(failure) = self.test_output_path().await {
            failures.push(failure);
        }
        if let Err(e) = self.get_items().await {
            let what = match self.kind {
                Kind::Torrent => "torrents",
                Kind::Usenet => "NZBs",
            };
            failures.push(ValidationFailure::error(
                "",
                format!("Failed to get the list of {what}: {e}"),
            ));
        }
        failures
    }
}

macro_rules! download_station_common {
    ($ty:ident) => {
        impl $ty {
            pub fn settings(&self) -> &DownloadStationSettings {
                &self.inner.settings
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
    base: TorrentClientBase,
}

impl TorrentDownloadStation {
    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: DownloadStationSettings) -> Result<Self, DownloadClientError> {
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
        settings: DownloadStationSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            inner: Inner::new(Kind::Torrent, definition, settings, http),
            base: TorrentClientBase::new("TorrentDownloadStation", &ports)?,
        })
    }
}

download_station_common!(TorrentDownloadStation);

/// Download Station for Usenet (upstream `UsenetDownloadStation`).
pub struct UsenetDownloadStation {
    inner: Inner,
}

impl UsenetDownloadStation {
    /// Creates a client with a default definition and HTTP client.
    pub fn new(settings: DownloadStationSettings) -> Result<Self, DownloadClientError> {
        Ok(Self::from_definition(
            DownloadClientDefinition::default(),
            settings,
            crate::common::http_client()?,
        ))
    }

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)).
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: DownloadStationSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            inner: Inner::new(Kind::Usenet, definition, settings, http),
        }
    }
}

download_station_common!(UsenetDownloadStation);

#[async_trait]
impl TorrentAdder for TorrentDownloadStation {
    async fn add_from_magnet_link(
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
        let uri = crate::common::file_name_without_extension(filename).to_string();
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

    fn definition(&self) -> &DownloadClientDefinition {
        &self.inner.definition
    }

    async fn download(
        &self,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError> {
        self.base.download(self, release).await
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

    async fn validate(&self) -> Vec<ValidationFailure> {
        self.inner.validate().await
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

    fn definition(&self) -> &DownloadClientDefinition {
        &self.inner.definition
    }

    async fn download(
        &self,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError> {
        let (filename, data) = fetch_nzb(&self.inner.http, release).await?;
        self.inner
            .add_from_data(&data, &filename, &filename, "NZB")
            .await
            .map(Some)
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

    async fn validate(&self) -> Vec<ValidationFailure> {
        self.inner.validate().await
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
