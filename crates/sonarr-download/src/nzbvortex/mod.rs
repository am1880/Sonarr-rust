//! NZBVortex client (JSON API over HTTPS with nonce / SHA-256 session
//! login), ported from upstream `NzbDrone.Core/Download/Clients/NzbVortex`.

mod proxy;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::os_path::OsPath;
use crate::common::usenet_client::fetch_nzb;
use crate::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, ValidationFailure,
    Version,
};

pub use proxy::{NzbVortexFile, NzbVortexProxy, NzbVortexQueueItem, NzbVortexState};

/// Upstream `NzbVortexPriority`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NzbVortexPriority {
    Low = -1,
    Normal = 0,
    High = 1,
}

/// NZBVortex settings (upstream `NzbVortexSettings`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NzbVortexSettings {
    pub host: String,
    pub port: u16,
    pub url_base: Option<String>,
    pub api_key: Option<String>,
    pub tv_category: Option<String>,
    pub recent_tv_priority: i32,
    pub older_tv_priority: i32,
}

impl Default for NzbVortexSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 4321,
            url_base: None,
            api_key: None,
            tv_category: Some("TV Shows".to_string()),
            recent_tv_priority: NzbVortexPriority::Normal as i32,
            older_tv_priority: NzbVortexPriority::Normal as i32,
        }
    }
}

impl std::fmt::Debug for NzbVortexSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NzbVortexSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("url_base", &self.url_base)
            .field("api_key", &"<redacted>")
            .field("tv_category", &self.tv_category)
            .field("recent_tv_priority", &self.recent_tv_priority)
            .field("older_tv_priority", &self.older_tv_priority)
            .finish()
    }
}

impl NzbVortexSettings {
    pub(crate) fn category(&self) -> Option<&str> {
        self.tv_category.as_deref().filter(|c| !c.trim().is_empty())
    }
}

/// The NZBVortex client (upstream `NzbVortex`).
pub struct NzbVortex {
    definition: DownloadClientDefinition,
    settings: NzbVortexSettings,
    http: reqwest::Client,
    proxy: NzbVortexProxy,
}

impl NzbVortex {
    pub const NAME: &'static str = "NZBVortex";

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)).
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: NzbVortexSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            definition,
            proxy: NzbVortexProxy::new(http.clone()),
            settings,
            http,
        }
    }

    /// Talks to `base_url` (`.../api`) instead of `https://host:port` (tests;
    /// upstream always uses HTTPS).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.proxy = self.proxy.with_base_url(base_url);
        self
    }

    pub fn settings(&self) -> &NzbVortexSettings {
        &self.settings
    }

    fn map_status(item: &NzbVortexQueueItem) -> DownloadItemStatus {
        if item.is_paused {
            return DownloadItemStatus::Paused;
        }
        match item.state {
            NzbVortexState::Waiting => DownloadItemStatus::Queued,
            NzbVortexState::Done => DownloadItemStatus::Completed,
            NzbVortexState::UncompressFailed
            | NzbVortexState::CheckFailedDataCorrupt
            | NzbVortexState::BadlyEncoded => DownloadItemStatus::Failed,
            _ => DownloadItemStatus::Downloading,
        }
    }

    /// Upstream `GetOutputPath`: the destination when it is the job
    /// folder, otherwise (finished downloads only) the job's first file.
    async fn output_path(
        &self,
        item: &NzbVortexQueueItem,
        out: &mut DownloadClientItem,
    ) -> Result<Option<String>, DownloadClientError> {
        let path = OsPath::new(item.destination_path.as_deref().unwrap_or_default());
        if path.file_name().as_deref() == Some(item.ui_title.as_str()) {
            return Ok(Some(path.into_string()));
        }
        if item.state != NzbVortexState::Done {
            return Ok(None);
        }
        let files = self.proxy.get_files(item.id, &self.settings).await?;
        if files.len() > 1 {
            let message = format!(
                "Download contains multiple files and is not in a job folder: {}",
                path.full_path()
            );
            out.status = DownloadItemStatus::Warning;
            tracing::debug!("{message}");
            out.message = Some(message);
        }
        let first = files.first().ok_or_else(|| {
            DownloadClientError::Other("Sequence contains no elements".to_string())
        })?;
        Ok(Some(
            path.join(&OsPath::new(&first.file_name)).into_string(),
        ))
    }

    async fn map_item(
        &self,
        item: &NzbVortexQueueItem,
    ) -> Result<DownloadClientItem, DownloadClientError> {
        let mut out = DownloadClientItem {
            client_info: self
                .definition
                .client_info(DownloadProtocol::Usenet, Self::NAME, false),
            download_id: item.add_uuid.clone().unwrap_or_else(|| item.id.to_string()),
            category: item.group_name.clone(),
            title: item.ui_title.clone(),
            total_size: item.total_download_size,
            remaining_size: item.total_download_size - item.downloaded_size,
            remaining_time: None,
            can_be_removed: true,
            can_move_files: true,
            status: Self::map_status(item),
            ..Default::default()
        };
        out.output_path = self.output_path(item, &mut out).await?;
        if item.state == NzbVortexState::PasswordRequest {
            out.is_encrypted = true;
        }
        if out.status == DownloadItemStatus::Completed {
            out.remaining_time = Some(std::time::Duration::ZERO);
        }
        Ok(out)
    }

    /// Upstream `TestConnection`.
    async fn test_connection(&self) -> Option<ValidationFailure> {
        match self.proxy.get_version(&self.settings).await {
            Ok(_) => None,
            Err(e) => {
                tracing::error!("Unable to connect to NZBVortex: {e}");
                Some(
                    ValidationFailure::error("Host", "Unable to connect to NZBVortex")
                        .detail(e.message()),
                )
            }
        }
    }

    /// Upstream `TestApiVersion`: at least API level 2.3.
    async fn test_api_version(&self) -> Option<ValidationFailure> {
        let level = match self.proxy.get_api_version(&self.settings).await {
            Ok(level) => level,
            Err(e) => {
                tracing::error!("Unable to connect to NZBVortex: {e}");
                return Some(ValidationFailure::error(
                    "Host",
                    "Unable to connect to NZBVortex",
                ));
            }
        };
        let Some(version) = Version::parse(&level) else {
            return Some(ValidationFailure::error(
                "Host",
                "Unable to connect to NZBVortex",
            ));
        };
        if version.major() < 2 || (version.major() == 2 && version.minor() < 3) {
            return Some(ValidationFailure::error(
                "Host",
                format!(
                    "{} version should be at least 2.3. Version reported is {level}",
                    Self::NAME
                ),
            ));
        }
        None
    }

    /// Upstream `TestAuthentication`: only an authentication failure is a
    /// field failure; other errors abort the test.
    async fn test_authentication(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        match self.proxy.get_queue(1, &self.settings).await {
            Ok(_) => Ok(None),
            Err(DownloadClientError::Auth(_)) => Ok(Some(ValidationFailure::error(
                "ApiKey",
                "API Key Incorrect",
            ))),
            Err(e) => Err(e),
        }
    }

    /// Upstream `TestCategory`.
    async fn test_category(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        let groups = self.proxy.get_groups(&self.settings).await?;
        let category = self.settings.tv_category.as_deref().unwrap_or_default();
        if groups.iter().any(|g| g.group_name == category) {
            return Ok(None);
        }
        if self.settings.category().is_some() {
            return Ok(Some(
                ValidationFailure::error("TvCategory", "Group does not exist").detail(format!(
                    "The group you entered doesn't exist in {0}. Create it in {0} first.",
                    Self::NAME
                )),
            ));
        }
        Ok(None)
    }

    /// Upstream `NzbVortexSettingsValidator` (the rules beyond host / port).
    pub fn validate_settings(&self) -> Vec<ValidationFailure> {
        let s = &self.settings;
        let mut failures = Vec::new();
        if s.api_key.as_deref().is_none_or(|k| k.trim().is_empty()) {
            failures.push(ValidationFailure::error("ApiKey", "API Key is required"));
        }
        if s.category().is_none() {
            failures.push(ValidationFailure::warning(
                "TvCategory",
                "A category is recommended",
            ));
        }
        failures
    }
}

#[async_trait]
impl DownloadClient for NzbVortex {
    fn name(&self) -> &str {
        Self::NAME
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
        let priority = if release.is_recent {
            self.settings.recent_tv_priority
        } else {
            self.settings.older_tv_priority
        };
        let (filename, content) = fetch_nzb(&self.http, release).await?;
        let id = self
            .proxy
            .download_nzb(&content, &filename, priority, &self.settings)
            .await?;
        id.map(Some)
            .ok_or_else(|| DownloadClientError::Other(format!("Failed to add nzb {filename}")))
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let queue = self.proxy.get_queue(30, &self.settings).await?;
        let mut items = Vec::with_capacity(queue.len());
        for item in &queue {
            items.push(self.map_item(item).await?);
        }
        Ok(items)
    }

    /// Upstream `RemoveItem`: by numeric id, else by `AddUUID` looked up in
    /// the queue.
    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        if let Ok(id) = item.download_id.parse::<i32>() {
            return self.proxy.remove(id, delete_data, &self.settings).await;
        }
        let queue = self.proxy.get_queue(30, &self.settings).await?;
        if let Some(found) = queue
            .iter()
            .find(|q| q.add_uuid.as_deref() == Some(item.download_id.as_str()))
        {
            self.proxy
                .remove(found.id, delete_data, &self.settings)
                .await?;
        }
        Ok(())
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo {
            is_localhost: self.settings.host == "127.0.0.1" || self.settings.host == "localhost",
            ..Default::default()
        })
    }

    /// Upstream `Test`: every step runs (a failed connection test does not
    /// stop the others); an unexpected error aborts the rest.
    async fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        failures.extend(self.test_connection().await);
        failures.extend(self.test_api_version().await);
        let outcome = match self.test_authentication().await {
            Ok(auth) => {
                failures.extend(auth);
                self.test_category().await
            }
            Err(e) => Err(e),
        };
        match outcome {
            Ok(category) => failures.extend(category),
            Err(e) => {
                tracing::error!("Test aborted due to exception: {e}");
                failures.push(ValidationFailure::aborted(&e));
            }
        }
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queued(state: NzbVortexState) -> NzbVortexQueueItem {
        NzbVortexQueueItem {
            id: 1,
            ui_title: "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE".into(),
            downloaded_size: 1000,
            total_download_size: 10,
            group_name: Some("tv".into()),
            state,
            ..Default::default()
        }
    }

    #[test]
    fn states_map_like_upstream() {
        assert_eq!(
            NzbVortex::map_status(&queued(NzbVortexState::Waiting)),
            DownloadItemStatus::Queued
        );
        assert_eq!(
            NzbVortex::map_status(&queued(NzbVortexState::Downloading)),
            DownloadItemStatus::Downloading
        );
        for failed in [
            NzbVortexState::UncompressFailed,
            NzbVortexState::CheckFailedDataCorrupt,
            NzbVortexState::BadlyEncoded,
        ] {
            assert_eq!(
                NzbVortex::map_status(&queued(failed)),
                DownloadItemStatus::Failed
            );
        }
        let mut paused = queued(NzbVortexState::Done);
        paused.is_paused = true;
        assert_eq!(NzbVortex::map_status(&paused), DownloadItemStatus::Paused);
    }

    #[test]
    fn settings_defaults_match_upstream() {
        let json = serde_json::to_value(NzbVortexSettings::default()).unwrap();
        assert_eq!(json["host"], "localhost");
        assert_eq!(json["port"], 4321);
        assert_eq!(json["tvCategory"], "TV Shows");
        assert_eq!(json["recentTvPriority"], 0);
    }
}
