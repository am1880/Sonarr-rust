//! SABnzbd download client (JSON API), ported from upstream
//! `NzbDrone.Core/Download/Clients/Sabnzbd`.
//!

mod models;
mod proxy;
mod settings;

use std::sync::LazyLock;
use std::time::Duration;

use async_trait::async_trait;
use regex::Regex;

pub use models::{
    parse_time_left, SabnzbdAddResponse, SabnzbdCategory, SabnzbdConfig, SabnzbdConfigMisc,
    SabnzbdDownloadStatus, SabnzbdFullStatus, SabnzbdHistory, SabnzbdHistoryItem, SabnzbdJsonError,
    SabnzbdPriority, SabnzbdQueue, SabnzbdQueueItem, SabnzbdRetryResponse, SabnzbdSorter,
};
pub use proxy::SabnzbdProxy;
pub use settings::SabnzbdSettings;

use crate::common::delete_item_data;
use crate::common::net::is_localhost;
use crate::common::os_path::OsPath;
use crate::common::usenet_client::fetch_nzb;
use crate::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, ValidationFailure,
};

/// Upstream default for `DownloadClientHistoryLimit`.
pub const DEFAULT_HISTORY_LIMIT: u32 = 60;

// patch can be a number (releases) or 'x' (git)
static VERSION_REGEX: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?P<major>\d+)\.(?P<minor>\d+)\.(?P<patch>\d+|x)").ok());

/// A parsed SABnzbd version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SabnzbdVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for SabnzbdVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Upstream `ParseVersion`: `major.minor.patch` (patch may be `x`), or
/// `develop` (treated as 3.0.0).
pub fn parse_version(version: Option<&str>) -> Option<SabnzbdVersion> {
    let version = version.filter(|v| !v.trim().is_empty())?;
    let captures = VERSION_REGEX.as_ref().and_then(|re| re.captures(version));
    match captures {
        Some(c) => {
            let num = |name: &str| -> Option<u32> {
                c.name(name)?.as_str().replace('x', "0").parse().ok()
            };
            Some(SabnzbdVersion {
                major: num("major")?,
                minor: num("minor")?,
                patch: num("patch")?,
            })
        }
        None if version.eq_ignore_ascii_case("develop") => Some(SabnzbdVersion {
            major: 3,
            minor: 0,
            patch: 0,
        }),
        None => None,
    }
}

/// A category with its resolved full path.
#[derive(Debug, Clone)]
struct ResolvedCategory {
    name: Option<String>,
    dir: String,
    full_path: OsPath,
}

/// The SABnzbd download client.
#[derive(Debug, Clone)]
pub struct Sabnzbd {
    definition: DownloadClientDefinition,
    proxy: SabnzbdProxy,
    http: reqwest::Client,
    history_limit: u32,
}

impl Sabnzbd {
    /// Creates a client with a default definition and HTTP client.
    pub fn new(settings: SabnzbdSettings) -> Result<Self, DownloadClientError> {
        Ok(Self::with_http_client(
            settings,
            crate::common::http_client()?,
        ))
    }

    /// Creates a client with a default definition and the given HTTP client.
    pub fn with_http_client(settings: SabnzbdSettings, http: reqwest::Client) -> Self {
        Self::from_definition(DownloadClientDefinition::default(), settings, http)
    }

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)).
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: SabnzbdSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            definition,
            proxy: SabnzbdProxy::new(http.clone(), settings),
            http,
            history_limit: DEFAULT_HISTORY_LIMIT,
        }
    }

    /// Sets how many history items are read (upstream config
    /// `DownloadClientHistoryLimit`).
    pub fn with_history_limit(mut self, limit: u32) -> Self {
        self.history_limit = limit;
        self
    }

    pub fn settings(&self) -> &SabnzbdSettings {
        self.proxy.settings()
    }

    pub fn proxy(&self) -> &SabnzbdProxy {
        &self.proxy
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        self.definition
            .client_info(DownloadProtocol::Usenet, "SABnzbd", false)
    }

    async fn get_queue(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let queue = self.proxy.get_queue(0, 0).await?;
        Ok(map_queue(&queue, self.client_info()))
    }

    async fn get_history(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let history = self.proxy.get_history(0, self.history_limit).await?;
        Ok(map_history(&history, self.client_info()))
    }

    async fn has_version(
        &self,
        major: u32,
        minor: u32,
        patch: u32,
    ) -> Result<bool, DownloadClientError> {
        let raw = self.proxy.get_version().await?;
        Ok(parse_version(raw.as_deref()).is_some_and(|v| {
            v >= SabnzbdVersion {
                major,
                minor,
                patch,
            }
        }))
    }

    async fn get_categories(
        &self,
        config: &SabnzbdConfig,
    ) -> Result<Vec<ResolvedCategory>, DownloadClientError> {
        let mut complete_dir = OsPath::from_option(config.misc.complete_dir.as_deref());

        if !complete_dir.is_rooted() {
            if self.has_version(2, 0, 0).await? {
                let status = self.proxy.get_full_status().await?;
                complete_dir = OsPath::from_option(status.complete_dir.as_deref());
            } else {
                let queue = self.proxy.get_queue(0, 1).await?;
                let root = OsPath::from_option(queue.default_root_folder.as_deref());
                complete_dir = root.checked_join(&complete_dir).ok_or_else(|| {
                    DownloadClientError::Other(format!(
                        "Cannot combine paths of different platforms ('{}' + '{}')",
                        root.full_path(),
                        complete_dir.full_path()
                    ))
                })?;
            }
        }

        config
            .categories
            .iter()
            .map(|category| {
                let dir = category.dir.clone().unwrap_or_default();
                let relative = OsPath::new(dir.trim_end_matches('*'));
                let full_path = complete_dir.checked_join(&relative).ok_or_else(|| {
                    DownloadClientError::Other(format!(
                        "Cannot combine paths of different platforms ('{}' + '{}')",
                        complete_dir.full_path(),
                        relative.full_path()
                    ))
                })?;
                Ok(ResolvedCategory {
                    name: category.name.clone(),
                    dir,
                    full_path,
                })
            })
            .collect()
    }

    /// Runs upstream's `Test` checks and returns every failure (including
    /// warnings). An error that aborts the checks is reported as a failure.
    async fn validate_all(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        if let Err(e) = self.run_checks(&mut failures).await {
            tracing::error!("Test aborted due to exception: {e}");
            failures.push(ValidationFailure::aborted(&e));
        }
        failures
    }

    async fn run_checks(
        &self,
        failures: &mut Vec<ValidationFailure>,
    ) -> Result<(), DownloadClientError> {
        failures.extend(self.test_connection_and_version().await);
        failures.extend(self.test_authentication().await?);
        failures.extend(self.test_global_config().await?);
        failures.extend(self.test_category().await?);
        Ok(())
    }

    async fn test_connection_and_version(&self) -> Option<ValidationFailure> {
        let raw = match self.proxy.get_version().await {
            Ok(raw) => raw,
            Err(e) => {
                tracing::error!("Unable to connect to SABnzbd: {e}");
                return Some(
                    ValidationFailure::error("Host", "Unable to connect to SABnzbd")
                        .detail(e.to_string()),
                );
            }
        };

        let Some(version) = parse_version(raw.as_deref()) else {
            return Some(ValidationFailure::error(
                "Version",
                format!("Unknown Version: {}", raw.unwrap_or_default()),
            ));
        };

        if raw
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("develop"))
        {
            return Some(
                ValidationFailure::warning(
                    "Version",
                    "Sabnzbd develop version, assuming version 3.0.0 or higher.",
                )
                .detail("Sonarr may not be able to support new features added to SABnzbd when running develop versions."),
            );
        }

        if version.major >= 1 || version.minor >= 7 {
            return None;
        }

        Some(ValidationFailure::error(
            "Version",
            format!("SABnzbd version should be at least 0.7.0. Version reported is {version}"),
        ))
    }

    async fn test_authentication(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        match self.proxy.get_config().await {
            Ok(_) => Ok(None),
            Err(e) => {
                let message = e.to_string().to_ascii_lowercase();
                if message.contains("api key incorrect") {
                    return Ok(Some(ValidationFailure::error(
                        "APIKey",
                        "API Key Incorrect",
                    )));
                }
                if message.contains("api key required") {
                    return Ok(Some(ValidationFailure::error("APIKey", "API Key Required")));
                }
                Err(e)
            }
        }
    }

    async fn test_global_config(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        let config = self.proxy.get_config().await?;
        if config.misc.pre_check && !self.has_version(1, 1, 0).await? {
            return Ok(Some(
                ValidationFailure::error("", "Disable 'Check before download' option in Sabnbzd")
                    .link(self.proxy.base_url(Some("config/switches/")))
                    .detail("Using 'Check before download' affects Sonarr ability to track new downloads. Also Sabnzbd recommends 'Abort jobs that cannot be completed' instead since it's more effective."),
            ));
        }
        Ok(None)
    }

    async fn test_category(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        let config = self.proxy.get_config().await?;
        let tv_category = self.settings().category();
        let categories = self.get_categories(&config).await?;
        let category = categories
            .iter()
            .find(|c| c.name.as_deref().unwrap_or("") == tv_category);

        let sorting_link = || self.proxy.base_url(Some("config/sorting/"));
        let categories_link = || self.proxy.base_url(Some("config/categories/"));

        match category {
            Some(category) => {
                if category.dir.ends_with('*') {
                    return Ok(Some(
                        ValidationFailure::error("TvCategory", "Enable Job folders")
                            .link(categories_link())
                            .detail("Sonarr prefers each download to have a separate folder. With * appended to the Folder/Path Sabnzbd will not create these job folders. Go to Sabnzbd to fix it."),
                    ));
                }
            }
            None => {
                if !tv_category.trim().is_empty() {
                    return Ok(Some(
                        ValidationFailure::error("TvCategory", "Category does not exist")
                            .link(categories_link())
                            .detail("The category you entered doesn't exist in SABnzbd. Create it in SABnzbd first."),
                    ));
                }
            }
        }

        let tv_sorting = || {
            ValidationFailure::error("TvCategory", "Disable TV Sorting")
                .link(sorting_link())
                .detail("You must disable TV sorting for the category Sonarr uses to prevent import issues. Go to Sabnzbd to fix it.")
        };

        // New in SABnzbd 4.1, but on older versions this will be empty and not apply
        if config
            .sorters
            .iter()
            .any(|s| s.is_active && contains_category(s.sort_cats.as_deref(), tv_category))
        {
            return Ok(Some(tv_sorting()));
        }

        let misc = &config.misc;
        if misc.enable_tv_sorting && contains_category(misc.tv_categories.as_deref(), tv_category) {
            return Ok(Some(tv_sorting()));
        }

        if misc.enable_movie_sorting
            && contains_category(misc.movie_categories.as_deref(), tv_category)
        {
            return Ok(Some(
                ValidationFailure::error("TvCategory", "Disable Movie Sorting")
                    .link(sorting_link())
                    .detail("You must disable Movie sorting for the category Sonarr uses to prevent import issues. Go to Sabnzbd to fix it."),
            ));
        }

        if misc.enable_date_sorting
            && contains_category(misc.date_categories.as_deref(), tv_category)
        {
            return Ok(Some(
                ValidationFailure::error("TvCategory", "Disable Date Sorting")
                    .link(sorting_link())
                    .detail("You must disable Date sorting for the category Sonarr uses to prevent import issues. Go to Sabnzbd to fix it."),
            ));
        }

        Ok(None)
    }

    /// Re-queues a failed job (`mode=retry`); returns the new job id.
    pub async fn retry_download(&self, id: &str) -> Result<Option<String>, DownloadClientError> {
        self.proxy.retry_download(id).await
    }
}

/// Upstream `ContainsCategory`: an empty or missing list matches every
/// category; an empty category is SABnzbd's `Default`.
fn contains_category(categories: Option<&[String]>, category: &str) -> bool {
    let Some(categories) = categories.filter(|c| !c.is_empty()) else {
        return true;
    };
    let category = if category.trim().is_empty() {
        "Default"
    } else {
        category
    };
    categories.iter().any(|c| c == category)
}

/// Upstream `RemovesCompletedDownloads`.
pub fn removes_completed_downloads(misc: &SabnzbdConfigMisc) -> bool {
    match misc.history_retention_option.as_deref() {
        Some("all") => return false,
        Some("number-archive" | "number-delete") => return true,
        Some("days-archive" | "days-delete") => return misc.history_retention_number < 14,
        Some("all-archive" | "all-delete") => return true,
        _ => {}
    }

    // Pre SABnzbd 4.3 settings.
    let Some(retention) = misc
        .history_retention
        .as_deref()
        .filter(|r| !r.trim().is_empty())
    else {
        return false;
    };

    if let Some(days) = retention.strip_suffix('d') {
        let days: i64 = days.parse().unwrap_or(0);
        return days < 14;
    }

    retention != "0"
}

/// Maps the SABnzbd queue (upstream `GetQueue`).
pub fn map_queue(
    queue: &SabnzbdQueue,
    client_info: DownloadClientItemClientInfo,
) -> Vec<DownloadClientItem> {
    let mut items = Vec::new();
    for slot in &queue.items {
        if slot.status == SabnzbdDownloadStatus::Deleted {
            continue;
        }

        let mut item = DownloadClientItem {
            client_info: client_info.clone(),
            download_id: slot.id.clone().unwrap_or_default(),
            category: slot.category.clone(),
            title: slot.title.clone().unwrap_or_default(),
            total_size: (slot.size * 1024.0 * 1024.0) as i64,
            remaining_size: (slot.sizeleft * 1024.0 * 1024.0) as i64,
            remaining_time: Some(slot.timeleft),
            can_be_removed: true,
            can_move_files: true,
            ..Default::default()
        };

        if (queue.paused && slot.priority != SabnzbdPriority::Force)
            || slot.status == SabnzbdDownloadStatus::Paused
        {
            item.status = DownloadItemStatus::Paused;
            item.remaining_time = None;
        } else if matches!(
            slot.status,
            SabnzbdDownloadStatus::Queued
                | SabnzbdDownloadStatus::Grabbing
                | SabnzbdDownloadStatus::Propagating
        ) {
            item.status = DownloadItemStatus::Queued;
        } else {
            item.status = DownloadItemStatus::Downloading;
        }

        if let Some(title) = item.title.strip_prefix("ENCRYPTED /") {
            item.title = title.to_string();
            item.is_encrypted = true;
        }

        items.push(item);
    }
    items
}

/// Maps the SABnzbd history (upstream `GetHistory`), including job-folder
/// output path resolution.
pub fn map_history(
    history: &SabnzbdHistory,
    client_info: DownloadClientItemClientInfo,
) -> Vec<DownloadClientItem> {
    let mut items = Vec::new();
    for slot in &history.items {
        if slot.status == SabnzbdDownloadStatus::Deleted {
            continue;
        }

        let title = slot.title.clone().unwrap_or_default();
        let mut item = DownloadClientItem {
            client_info: client_info.clone(),
            download_id: slot.id.clone().unwrap_or_default(),
            category: slot.category.clone(),
            title: title.clone(),
            total_size: slot.size,
            remaining_size: 0,
            remaining_time: Some(Duration::ZERO),
            message: slot.fail_message.clone(),
            can_be_removed: true,
            can_move_files: true,
            ..Default::default()
        };

        item.status = match slot.status {
            SabnzbdDownloadStatus::Failed => {
                let disk_full = slot.fail_message.as_deref().is_some_and(|m| {
                    m.trim()
                        .eq_ignore_ascii_case("Unpacking failed, write error or disk is full?")
                });
                if disk_full {
                    DownloadItemStatus::Warning
                } else {
                    DownloadItemStatus::Failed
                }
            }
            SabnzbdDownloadStatus::Completed => DownloadItemStatus::Completed,
            // Verifying/Moving etc
            _ => DownloadItemStatus::Downloading,
        };

        let output_path = OsPath::from_option(slot.storage.as_deref());
        if !output_path.is_empty() {
            let mut resolved = output_path.clone();
            let mut parent = output_path.directory();
            while !parent.is_empty() {
                if parent.file_name().as_deref() == Some(title.as_str()) {
                    resolved = parent.clone();
                }
                parent = parent.directory();
            }
            item.output_path = Some(resolved.into_string());
        }

        items.push(item);
    }
    items
}

#[async_trait]
impl DownloadClient for Sabnzbd {
    fn name(&self) -> &str {
        "SABnzbd"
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
            .download_nzb(&content, &filename, settings.category(), priority)
            .await?;

        response.ids.into_iter().next().map(Some).ok_or_else(|| {
            DownloadClientError::Rejected(
                "SABnzbd rejected the NZB for an unknown reason".to_string(),
            )
        })
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let tv_category = self.settings().category().to_string();
        let mut items = self.get_queue().await?;
        items.extend(self.get_history().await?);
        Ok(items
            .into_iter()
            .filter(|item| {
                let category = item.category.as_deref().unwrap_or("");
                category == tv_category || (category == "*" && tv_category.trim().is_empty())
            })
            .collect())
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        let queue = self.get_queue().await?;
        let in_queue = queue.iter().any(|q| q.download_id == item.download_id);

        if in_queue {
            self.proxy
                .remove_from_queue(&item.download_id, delete_data)
                .await
        } else {
            if delete_data && item.status == DownloadItemStatus::Completed {
                delete_item_data(item).await;
            }
            self.proxy
                .remove_from_history(
                    &item.download_id,
                    delete_data,
                    item.status == DownloadItemStatus::Failed,
                )
                .await
        }
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let config = self.proxy.get_config().await?;
        let categories = self.get_categories(&config).await?;
        let tv_category = self.settings().category();

        let category = categories
            .iter()
            .find(|c| c.name.as_deref().unwrap_or("") == tv_category)
            .or_else(|| categories.iter().find(|c| c.name.as_deref() == Some("*")));

        let mut status = DownloadClientInfo {
            is_localhost: is_localhost(&self.settings().host),
            ..Default::default()
        };

        if let Some(category) = category {
            let misc = &config.misc;
            if (misc.enable_tv_sorting
                && contains_category(misc.tv_categories.as_deref(), tv_category))
                || config
                    .sorters
                    .iter()
                    .any(|s| s.is_active && contains_category(s.sort_cats.as_deref(), tv_category))
            {
                status.sorting_mode = Some("TV".to_string());
            } else if misc.enable_movie_sorting
                && contains_category(misc.movie_categories.as_deref(), tv_category)
            {
                status.sorting_mode = Some("Movie".to_string());
            } else if misc.enable_date_sorting
                && contains_category(misc.date_categories.as_deref(), tv_category)
            {
                status.sorting_mode = Some("Date".to_string());
            }

            status.output_root_folders = vec![category.full_path.full_path().to_string()];
        }

        status.removes_completed_downloads = removes_completed_downloads(&config.misc);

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
    fn version_parsing() {
        assert_eq!(
            parse_version(Some("1.1.x")),
            Some(SabnzbdVersion {
                major: 1,
                minor: 1,
                patch: 0
            })
        );
        assert_eq!(
            parse_version(Some("1.0.0RC1")),
            Some(SabnzbdVersion {
                major: 1,
                minor: 0,
                patch: 0
            })
        );
        assert_eq!(
            parse_version(Some("develop")),
            Some(SabnzbdVersion {
                major: 3,
                minor: 0,
                patch: 0
            })
        );
        assert_eq!(parse_version(Some("foo")), None);
        assert_eq!(parse_version(None), None);
    }

    #[test]
    fn contains_category_rules() {
        assert!(contains_category(None, "tv"));
        assert!(contains_category(Some(&[]), "tv"));
        assert!(contains_category(Some(&["Default".to_string()]), ""));
        assert!(!contains_category(Some(&["tv-custom".to_string()]), "tv"));
        assert!(!contains_category(Some(&[String::new()]), ""));
    }
}
