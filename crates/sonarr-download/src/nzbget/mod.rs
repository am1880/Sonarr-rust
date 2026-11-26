//! NZBGet download client (JSON-RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/Nzbget`.
//!
mod models;
mod proxy;
mod settings;

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;

pub use models::{
    NzbgetCategory, NzbgetConfigItem, NzbgetErrorModel, NzbgetGlobalStatus, NzbgetHistoryItem,
    NzbgetParameter, NzbgetPriority, NzbgetQueueItem,
};
pub use proxy::NzbgetProxy;
pub use settings::NzbgetSettings;

use crate::common::delete_item_data;
use crate::common::net::is_localhost;
use crate::common::os_path::OsPath;
use crate::common::usenet_client::fetch_nzb;
use crate::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, ValidationFailure,
};

/// Whether `values` contains `value` exactly.
fn contains(values: &[&str], value: Option<&str>) -> bool {
    value.is_some_and(|v| values.contains(&v))
}

/// Upstream default for `DownloadClientHistoryLimit`.
pub const DEFAULT_HISTORY_LIMIT: usize = 60;

const SUCCESS_STATUS: [&str; 2] = ["SUCCESS", "NONE"];
const DELETE_FAILED_STATUS: [&str; 5] = ["HEALTH", "DUPE", "SCAN", "COPY", "BAD"];

/// The NZBGet download client.
#[derive(Debug)]
pub struct Nzbget {
    definition: DownloadClientDefinition,
    proxy: NzbgetProxy,
    http: reqwest::Client,
    history_limit: usize,
}

/// Joins NZBGet's split 64-bit sizes (`MakeInt64`).
pub fn make_i64(high: u32, low: u32) -> i64 {
    ((i64::from(high)) << 32) | i64::from(low)
}

impl Nzbget {
    /// Creates a client with a default definition and HTTP client.
    pub fn new(settings: NzbgetSettings) -> Result<Self, DownloadClientError> {
        Ok(Self::with_http_client(
            settings,
            crate::common::http_client()?,
        ))
    }

    /// Creates a client with a default definition and the given HTTP client.
    pub fn with_http_client(settings: NzbgetSettings, http: reqwest::Client) -> Self {
        Self::from_definition(DownloadClientDefinition::default(), settings, http)
    }

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)).
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: NzbgetSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            definition,
            proxy: NzbgetProxy::new(http.clone(), settings),
            http,
            history_limit: DEFAULT_HISTORY_LIMIT,
        }
    }

    /// Sets how many history items are read (`DownloadClientHistoryLimit`).
    pub fn with_history_limit(mut self, limit: usize) -> Self {
        self.history_limit = limit;
        self
    }

    pub fn settings(&self) -> &NzbgetSettings {
        self.proxy.settings()
    }

    pub fn proxy(&self) -> &NzbgetProxy {
        &self.proxy
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        self.definition
            .client_info(DownloadProtocol::Usenet, "NZBGet", false)
    }

    /// Runs upstream's `Test` checks and returns every failure.
    async fn validate_all(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        if let Some(f) = self.test_connection().await {
            failures.push(f);
        }
        let checks = async {
            let config = self.proxy.get_config().await?;
            Ok::<_, DownloadClientError>(
                [self.test_category(&config), self.test_settings(&config)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
            )
        };
        match checks.await {
            Ok(f) => failures.extend(f),
            Err(e) => {
                tracing::error!("Test aborted due to exception: {e}");
                failures.push(ValidationFailure::aborted(&e));
            }
        }
        failures
    }

    async fn test_connection(&self) -> Option<ValidationFailure> {
        let result = self.proxy.get_version().await;
        match result {
            Ok(raw) => {
                let version = raw.split('-').next().unwrap_or("").to_string();
                match parse_dotnet_version(&version) {
                    Some(v) if v < vec![12, 0] => Some(ValidationFailure::error(
                        "",
                        format!(
                            "NZBGet version should be at least 12.0. Version reported is {version}"
                        ),
                    )),
                    Some(_) => None,
                    None => {
                        tracing::error!("Unable to connect to NZBGet: invalid version '{version}'");
                        Some(ValidationFailure::error(
                            "Host",
                            "Unable to connect to NZBGet",
                        ))
                    }
                }
            }
            Err(e) => {
                if e.to_string()
                    .to_ascii_lowercase()
                    .contains("authentication failed")
                {
                    return Some(ValidationFailure::error(
                        "Username",
                        "Authentication Failure",
                    ));
                }
                tracing::error!("Unable to connect to NZBGet: {e}");
                Some(ValidationFailure::error(
                    "Host",
                    "Unable to connect to NZBGet",
                ))
            }
        }
    }

    fn test_category(&self, config: &HashMap<String, String>) -> Option<ValidationFailure> {
        let tv_category = self.settings().category();
        if !tv_category.trim().is_empty()
            && !get_categories(config).iter().any(|c| c.name == tv_category)
        {
            return Some(
                ValidationFailure::error("TvCategory", "Category does not exist")
                    .link(self.proxy.base_url(None))
                    .detail("The category you entered doesn't exist in NZBGet. Create it in NZBGet first."),
            );
        }
        None
    }

    fn test_settings(&self, config: &HashMap<String, String>) -> Option<ValidationFailure> {
        let keep_history = config.get("KeepHistory").map(String::as_str).unwrap_or("7");
        // int.TryParse with NumberStyles.None: digits only.
        let value = if !keep_history.is_empty() && keep_history.bytes().all(|b| b.is_ascii_digit())
        {
            keep_history.parse::<i32>().ok()
        } else {
            None
        };
        match value {
            None | Some(0) => Some(
                ValidationFailure::error("", "NzbGet setting KeepHistory should be greater than 0")
                    .link(self.proxy.base_url(None))
                    .detail("NzbGet setting KeepHistory is set to 0. Which prevents Sonarr from seeing completed downloads."),
            ),
            Some(v) if v > 25000 => Some(
                ValidationFailure::error("", "NzbGet setting KeepHistory should be less than 25000")
                    .link(self.proxy.base_url(None))
                    .detail("NzbGet setting KeepHistory is set too high."),
            ),
            Some(_) => None,
        }
    }

    /// Moves a failed history item back to the queue.
    pub async fn retry_download(&self, id: &str) -> Result<(), DownloadClientError> {
        self.proxy.retry_download(id).await
    }
}

/// `System.Version.Parse`: 2 to 4 non-negative integer components.
fn parse_dotnet_version(version: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = version.split('.').map(|p| p.trim().parse().ok()).collect();
    parts.filter(|p| (2..=4).contains(&p.len()))
}

/// Reads the categories from NZBGet's config (upstream `GetCategories`).
pub fn get_categories(config: &HashMap<String, String>) -> Vec<NzbgetCategory> {
    let mut categories = Vec::new();
    for i in 1..100 {
        let get = |key: &str| config.get(&format!("Category{i}.{key}")).cloned();
        let Some(name) = get("Name") else {
            break;
        };

        let mut dest_dir = get("DestDir").unwrap_or_default();
        if dest_dir.trim().is_empty() {
            let main_dir = config.get("MainDir").cloned().unwrap_or_default();
            dest_dir = config
                .get("DestDir")
                .cloned()
                .unwrap_or_default()
                .replace("${MainDir}", &main_dir);

            let append = config
                .get("AppendCategoryDir")
                .map(String::as_str)
                .unwrap_or("yes");
            if append == "yes" {
                dest_dir = if dest_dir.is_empty() {
                    name.clone()
                } else {
                    OsPath::new(&dest_dir)
                        .checked_join(&OsPath::new(&name))
                        .map(OsPath::into_string)
                        .unwrap_or_else(|| format!("{dest_dir}/{name}"))
                };
            }
        }

        categories.push(NzbgetCategory {
            name,
            dest_dir,
            unpack: get("Unpack").as_deref() == Some("yes"),
            def_script: get("DefScript"),
            aliases: get("Aliases"),
        });
    }
    categories
}

fn drone_or(parameters: &[NzbgetParameter], fallback: i32) -> String {
    parameters
        .iter()
        .find(|p| p.name == "drone")
        .and_then(NzbgetParameter::value_string)
        .unwrap_or_else(|| fallback.to_string())
}

/// Maps NZBGet's queue (upstream `GetQueue`).
pub fn map_queue(
    queue: &[NzbgetQueueItem],
    global_status: &NzbgetGlobalStatus,
    client_info: DownloadClientItemClientInfo,
) -> Vec<DownloadClientItem> {
    let mut total_remaining_size: i64 = 0;
    let mut items = Vec::new();

    for entry in queue {
        let total_size = make_i64(entry.file_size_hi, entry.file_size_lo);
        let paused_size = make_i64(entry.paused_size_hi, entry.paused_size_lo);
        let remaining_size = make_i64(entry.remaining_size_hi, entry.remaining_size_lo);

        let mut item = DownloadClientItem {
            client_info: client_info.clone(),
            download_id: drone_or(&entry.parameters, entry.nzb_id),
            title: entry.nzb_name.clone().unwrap_or_default(),
            total_size,
            category: entry.category.clone(),
            can_move_files: true,
            can_be_removed: true,
            ..Default::default()
        };

        if global_status.download_paused || (remaining_size == paused_size && remaining_size != 0) {
            item.status = DownloadItemStatus::Paused;
            item.remaining_size = remaining_size;
        } else {
            item.status = if entry.active_downloads == 0 && remaining_size != 0 {
                DownloadItemStatus::Queued
            } else {
                DownloadItemStatus::Downloading
            };

            item.remaining_size = remaining_size - paused_size;

            if global_status.download_rate != 0 {
                let secs =
                    (total_remaining_size + item.remaining_size) / global_status.download_rate;
                item.remaining_time = Some(Duration::from_secs(secs.max(0).unsigned_abs()));
                total_remaining_size += item.remaining_size;
            }
        }

        items.push(item);
    }

    items
}

/// Maps NZBGet's history (upstream `GetHistory`), at most `limit` items.
pub fn map_history(
    history: &[NzbgetHistoryItem],
    limit: usize,
    client_info: DownloadClientItemClientInfo,
) -> Vec<DownloadClientItem> {
    let mut items = Vec::new();

    for entry in history.iter().take(limit) {
        let item_dir = entry
            .final_dir
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .or(entry.dest_dir.as_deref());
        let output_path = OsPath::from_option(item_dir);

        let status_text = |s: &Option<String>| s.clone().unwrap_or_default();
        let mut item = DownloadClientItem {
            client_info: client_info.clone(),
            download_id: drone_or(&entry.parameters, entry.id),
            title: entry.name.clone().unwrap_or_default(),
            total_size: make_i64(entry.file_size_hi, entry.file_size_lo),
            output_path: (!output_path.is_empty()).then(|| output_path.into_string()),
            category: entry.category.clone(),
            message: Some(format!(
                "PAR Status: {} - Unpack Status: {} - Move Status: {} - Script Status: {} - Delete Status: {} - Mark Status: {}",
                status_text(&entry.par_status),
                status_text(&entry.unpack_status),
                status_text(&entry.move_status),
                status_text(&entry.script_status),
                status_text(&entry.delete_status),
                status_text(&entry.mark_status),
            )),
            status: DownloadItemStatus::Completed,
            remaining_time: Some(Duration::ZERO),
            can_move_files: true,
            can_be_removed: true,
            ..Default::default()
        };

        if entry.delete_status.as_deref() == Some("MANUAL") {
            if entry.mark_status.as_deref() == Some("BAD") {
                item.status = DownloadItemStatus::Failed;
                items.push(item);
            }
            continue;
        }

        if !contains(&SUCCESS_STATUS, entry.par_status.as_deref()) {
            item.status = DownloadItemStatus::Failed;
        }

        if entry.unpack_status.as_deref() == Some("SPACE") {
            item.status = DownloadItemStatus::Warning;
        } else if !contains(&SUCCESS_STATUS, entry.unpack_status.as_deref()) {
            item.status = DownloadItemStatus::Failed;
        }

        if !contains(&SUCCESS_STATUS, entry.move_status.as_deref()) {
            item.status = DownloadItemStatus::Warning;
        }

        if !contains(&SUCCESS_STATUS, entry.script_status.as_deref()) {
            item.status = DownloadItemStatus::Failed;
        }

        let delete_status = entry.delete_status.as_deref();
        if !contains(&SUCCESS_STATUS, delete_status)
            && delete_status.is_some_and(|d| !d.trim().is_empty())
        {
            item.status = if contains(&DELETE_FAILED_STATUS, delete_status) {
                DownloadItemStatus::Failed
            } else {
                DownloadItemStatus::Warning
            };
        }

        items.push(item);
    }

    items
}

#[async_trait]
impl DownloadClient for Nzbget {
    fn name(&self) -> &str {
        "NZBGet"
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
        let settings = self.settings();
        let priority = if release.is_recent {
            settings.recent_tv_priority
        } else {
            settings.older_tv_priority
        };
        let (filename, content) = fetch_nzb(&self.http, release).await?;
        let response = self
            .proxy
            .download_nzb(
                &content,
                &filename,
                settings.category(),
                priority,
                settings.add_paused,
            )
            .await?;
        response.map(Some).ok_or_else(|| {
            DownloadClientError::Rejected(
                "NZBGet rejected the NZB for an unknown reason".to_string(),
            )
        })
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let global_status = self.proxy.get_global_status().await?;
        let queue = self.proxy.get_queue().await?;
        let history = self.proxy.get_history().await?;

        let tv_category = self.settings().category();
        let mut items = map_queue(&queue, &global_status, self.client_info());
        items.extend(map_history(
            &history,
            self.history_limit,
            self.client_info(),
        ));
        Ok(items
            .into_iter()
            .filter(|i| i.category.as_deref().unwrap_or("") == tv_category)
            .collect())
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        if delete_data {
            delete_item_data(item).await;
        }
        self.proxy.remove_item(&item.download_id).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let config = self.proxy.get_config().await?;
        let tv_category = self.settings().category();
        let category = get_categories(&config)
            .into_iter()
            .find(|c| c.name == tv_category);

        let mut status = DownloadClientInfo {
            is_localhost: is_localhost(&self.settings().host),
            ..Default::default()
        };
        if let Some(category) = category {
            status.output_root_folders = vec![OsPath::new(&category.dest_dir).into_string()];
        }
        Ok(status)
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        self.validate_all().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_i64_joins_halves() {
        assert_eq!(make_i64(0, 1000), 1000);
        assert_eq!(make_i64(1, 0), 1 << 32);
    }

    #[test]
    fn categories_fall_back_to_main_dir() {
        let config: HashMap<String, String> = [
            ("Category1.Name", "tv"),
            ("MainDir", "/downloads"),
            ("DestDir", "${MainDir}/completed"),
            ("Category2.Name", "movies"),
            ("Category2.DestDir", "/movies"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let cats = get_categories(&config);
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0].dest_dir, "/downloads/completed/tv");
        assert_eq!(cats[1].dest_dir, "/movies");
    }

    #[test]
    fn dotnet_version() {
        assert!(parse_dotnet_version("11.0").is_some_and(|v| v < vec![12, 0]));
        assert!(parse_dotnet_version("12.0").is_some_and(|v| v >= vec![12, 0]));
        assert!(parse_dotnet_version("13").is_none());
    }
}
