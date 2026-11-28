//! qBittorrent download client (Web API v1 and v2), ported from upstream
//! `NzbDrone.Core/Download/Clients/QBittorrent`.
//!

mod models;
mod proxy;
mod settings;

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::StatusCode;

pub use models::{
    QBittorrentLabel, QBittorrentMaxRatioAction, QBittorrentPreferences, QBittorrentTorrent,
    QBittorrentTorrentFile, QBittorrentTorrentProperties,
};
pub use proxy::QBittorrentCache;
pub use settings::{
    QBittorrentContentLayout, QBittorrentPriority, QBittorrentSeedTimeType, QBittorrentSettings,
    QBittorrentState,
};

use proxy::{error_status, lock, select_proxy, Proxy, SeedingTimeEntry, SEEDING_TIME_CACHE_TTL};

use crate::common::net::is_localhost;
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, ValidationFailure, Version,
};

const NAME: &str = "qBittorrent";

/// The qBittorrent download client (upstream `QBittorrent`).
pub struct QBittorrent {
    definition: DownloadClientDefinition,
    settings: QBittorrentSettings,
    http: reqwest::Client,
    base: TorrentClientBase,
    cache: Arc<QBittorrentCache>,
}

impl QBittorrent {
    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: QBittorrentSettings) -> Result<Self, DownloadClientError> {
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
        settings: QBittorrentSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            definition,
            settings,
            http,
            base: TorrentClientBase::new("QBittorrent", &ports)?,
            cache: Arc::new(QBittorrentCache::default()),
        })
    }

    /// Shares API-version, login-cookie and seeding-time caches with other
    /// instances (upstream keeps these process-wide).
    pub fn with_cache(mut self, cache: Arc<QBittorrentCache>) -> Self {
        self.cache = cache;
        self
    }

    pub fn settings(&self) -> &QBittorrentSettings {
        &self.settings
    }

    async fn proxy(&self, force: bool) -> Result<(Proxy<'_>, Version), DownloadClientError> {
        select_proxy(&self.http, &self.settings, &self.cache, force).await
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        self.definition.client_info(
            DownloadProtocol::Torrent,
            NAME,
            self.settings.tv_imported_category().is_some(),
        )
    }

    /// Files of a torrent, as paths relative to its save path (upstream
    /// `GetFiles`), including files that were not selected for download.
    pub async fn get_files(
        &self,
        item: &DownloadClientItem,
    ) -> Result<Vec<String>, DownloadClientError> {
        let (proxy, _) = self.proxy(false).await?;
        Ok(proxy
            .get_torrent_files(&item.download_id.to_lowercase())
            .await?
            .into_iter()
            .map(|f| f.name)
            .collect())
    }

    /// Fills in the output path for clients older than API 2.6.1, which do
    /// not report `content_path` (upstream `GetImportItem`).
    async fn import_item(
        &self,
        item: &DownloadClientItem,
    ) -> Result<DownloadClientItem, DownloadClientError> {
        if item
            .output_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
        {
            return Ok(item.clone());
        }

        let (proxy, _) = self.proxy(false).await?;
        let hash = item.download_id.to_lowercase();
        let files = proxy.get_torrent_files(&hash).await?;
        let Some(first) = files.first() else {
            tracing::debug!("No files found for torrent {} in qBittorrent", item.title);
            return Ok(item.clone());
        };

        let properties = proxy.get_torrent_properties(&hash).await?;
        let save_path = OsPath::new(properties.save_path.as_deref().unwrap_or_default());

        // qBittorrent returns '/' separators even on Windows; take the first
        // path component.
        let top = first
            .name
            .split(['/', '\\'])
            .find(|s| !s.is_empty())
            .unwrap_or_default();

        let mut result = item.clone();
        result.output_path = Some(save_path.join_str(top).into_string());
        Ok(result)
    }

    /// Runs upstream's `Test` checks; warnings are included with
    /// `is_warning` set.
    async fn validate_all(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        if let Some(f) = self.test_connection().await {
            let is_error = !f.is_warning;
            failures.push(f);
            if is_error {
                return failures;
            }
        }
        failures.extend(self.test_category().await);
        failures.extend(self.test_priority_support().await);
        failures.extend(self.test_seed_time_type_support().await);
        failures.extend(self.test_get_torrents().await);
        failures
    }

    async fn test_connection(&self) -> Option<ValidationFailure> {
        match self.test_connection_inner().await {
            Ok(f) => f,
            Err(DownloadClientError::Auth(msg)) => {
                tracing::error!("{msg}");
                let property = if self.settings.api_key().is_some() {
                    "ApiKey"
                } else {
                    "Username"
                };
                Some(
                    ValidationFailure::error(property, "Authentication Failure").detail(format!(
                        "Please verify your credentials. Also verify if the host running Sonarr isn't blocked from accessing {NAME} by WhiteList limitations in the {NAME} configuration."
                    )),
                )
            }
            Err(DownloadClientError::Unavailable(msg)) => {
                tracing::error!("Unable to connect to qBittorrent: {msg}");
                Some(
                    ValidationFailure::error("Host", format!("Unable to connect to {NAME}"))
                        .detail("Please verify the hostname and port."),
                )
            }
            Err(e) => {
                tracing::error!("Unable to test qBittorrent: {e}");
                Some(
                    ValidationFailure::error("Host", format!("Unable to connect to {NAME}"))
                        .detail(e.message()),
                )
            }
        }
    }

    async fn test_connection_inner(
        &self,
    ) -> Result<Option<ValidationFailure>, DownloadClientError> {
        let (proxy, _) = self.proxy(true).await?;
        let version = proxy.get_api_version().await?;

        if version < Version::new2(1, 5) {
            // API version 5 introduced the "save_path" property in /query/torrents.
            return Ok(Some(ValidationFailure::error(
                "Host",
                format!("{NAME} version should be at least 3.2.4. Version reported is {version}"),
            )));
        } else if version < Version::new2(1, 6) {
            // API version 6 introduced support for labels.
            if self.settings.tv_category().is_some() {
                return Ok(Some(
                    ValidationFailure::error("Category", "Category is not supported").detail(
                        "Categories are not supported until qBittorrent version 3.3.0. Please upgrade or try again with an empty Category.",
                    ),
                ));
            }
        } else if self.settings.tv_category().is_none() {
            // Labels are supported, but no category is configured.
            return Ok(Some(
                ValidationFailure::warning("TvCategory", "Category is recommended").detail(
                    "Sonarr will not attempt to import completed downloads without a category.",
                ),
            ));
        }

        let config = proxy.get_config().await?;
        if removes_completed_downloads(&config) {
            return Ok(Some(
                ValidationFailure::error(
                    "",
                    "qBittorrent is configured to remove torrents when they reach their Share Ratio Limit",
                )
                .detail(
                    "Sonarr will be unable to perform Completed Download Handling as configured. You can fix this in qBittorrent ('Tools -> Options...' in the menu) by changing 'Options -> BitTorrent -> Share Ratio Limiting' from 'Remove them' to 'Pause them'",
                ),
            ));
        }

        Ok(None)
    }

    async fn test_category(&self) -> Option<ValidationFailure> {
        match self.test_category_inner().await {
            Ok(f) => f,
            Err(e) => Some(ValidationFailure::error(
                "",
                format!("Unknown exception: {}", e.message()),
            )),
        }
    }

    async fn test_category_inner(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        let category = self.settings.tv_category();
        let imported = self.settings.tv_imported_category();
        if category.is_none() && imported.is_none() {
            return Ok(None);
        }

        // API v1 does not need categories to exist up front.
        let (proxy, _) = self.proxy(true).await?;
        if proxy.get_api_version().await? < Version::new2(2, 0) {
            return Ok(None);
        }

        let mut labels = proxy.get_labels().await?;
        for (property, label) in [("TvCategory", category), ("TvImportedCategory", imported)] {
            let Some(label) = label else { continue };
            if labels.contains_key(label) {
                continue;
            }
            proxy.add_label(label).await?;
            labels = proxy.get_labels().await?;
            if !labels.contains_key(label) {
                return Ok(Some(
                    ValidationFailure::error(property, "Configuration of category failed")
                        .detail("Sonarr was unable to add the label to qBittorrent."),
                ));
            }
        }
        Ok(None)
    }

    async fn test_priority_support(&self) -> Option<ValidationFailure> {
        let recent_default = self.settings.recent_tv_priority == QBittorrentPriority::Last as i32;
        let older_default = self.settings.older_tv_priority == QBittorrentPriority::Last as i32;
        if recent_default && older_default {
            return None;
        }

        let config = match self.proxy(false).await {
            Ok((proxy, _)) => proxy.get_config().await,
            Err(e) => Err(e),
        };
        match config {
            Ok(config) if !config.queueing_enabled => {
                let property = if !recent_default {
                    "RecentTvPriority"
                } else {
                    "OlderTvPriority"
                };
                Some(
                    ValidationFailure::error(property, "Queueing Not Enabled").detail(
                        "Torrent Queueing is not enabled in your qBittorrent settings. Enable it in qBittorrent or select 'Last' as priority.",
                    ),
                )
            }
            Ok(_) => None,
            Err(e) => {
                tracing::error!("Failed to test qBittorrent: {e}");
                Some(ValidationFailure::error(
                    "",
                    format!("Unknown exception: {}", e.message()),
                ))
            }
        }
    }

    async fn test_seed_time_type_support(&self) -> Option<ValidationFailure> {
        if !self.settings.inactive_seed_time() {
            return None;
        }
        let version = match self.proxy(false).await {
            Ok((proxy, _)) => proxy.get_api_version().await,
            Err(e) => Err(e),
        };
        match version {
            // inactiveSeedingTimeLimit was added in API v2.9.2 (qBittorrent 4.6.0).
            Ok(v) if v < Version::new(2, 9, 2) => Some(
                ValidationFailure::warning("SeedTimeType", "Inactive Seed Time is not supported")
                    .detail(
                        "Inactive seeding time limits are not supported until qBittorrent version 4.6.0. Sonarr will send the Seed Time as a total seeding time limit instead. Please upgrade qBittorrent or set Seed Time Type to Total.",
                    ),
            ),
            Ok(_) => None,
            Err(e) => Some(ValidationFailure::error("", format!("Unknown exception: {}", e.message()))),
        }
    }

    async fn test_get_torrents(&self) -> Option<ValidationFailure> {
        let result = match self.proxy(false).await {
            Ok((proxy, _)) => proxy.get_torrents().await.map(|_| ()),
            Err(e) => Err(e),
        };
        result.err().map(|e| {
            tracing::error!("Failed to get torrents: {e}");
            ValidationFailure::error(
                "",
                format!("Failed to get the list of torrents: {}", e.message()),
            )
        })
    }

    /// Waits up to 1s for a just-added torrent to show up.
    async fn wait_for_torrent(&self, proxy: &Proxy<'_>, hash: &str) -> bool {
        for _ in 0..10 {
            if proxy.is_torrent_loaded(&hash.to_lowercase()).await {
                return true;
            }
            tracing::trace!("Torrent '{hash}' not yet visible in qbit, waiting 100ms.");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tracing::warn!(
            "Failed to load torrent '{hash}' within 500 ms, skipping additional parameters."
        );
        false
    }

    /// The shared tail of upstream `AddFromMagnetLink` / `AddFromTorrentFile`.
    async fn add_torrent(
        &self,
        release: &RemoteRelease,
        hash: &str,
        source: TorrentSource<'_>,
    ) -> Result<Option<String>, DownloadClientError> {
        let (proxy, api_version) = self.proxy(false).await?;

        if let TorrentSource::Magnet(magnet) = source {
            if !proxy.get_config().await?.dht_enabled && !magnet.contains("&tr=") {
                return Err(DownloadClientError::NotSupported(
                    "Magnet Links without trackers not supported if DHT is disabled".to_string(),
                ));
            }
        }

        let seed = release
            .seed_configuration
            .as_ref()
            .filter(|s| s.ratio.is_some() || s.seed_time.is_some());
        let set_share_limits = seed.is_some();
        let add_has_set_share_limits = set_share_limits && api_version >= Version::new(2, 8, 1);
        let wanted_priority = if release.is_recent {
            self.settings.recent_tv_priority
        } else {
            self.settings.older_tv_priority
        };
        let move_to_top = wanted_priority == QBittorrentPriority::First as i32;
        let force_start = self.settings.initial_state() == Some(QBittorrentState::ForceStart);
        let tags: Vec<String> = release
            .series
            .as_ref()
            .map(|s| s.tags.clone())
            .unwrap_or_default();
        let add_tags = self.settings.add_series_tags && !tags.is_empty();

        let add_seed = if add_has_set_share_limits { seed } else { None };
        let added = match source {
            TorrentSource::Magnet(magnet) => proxy.add_torrent_from_url(magnet, add_seed).await,
            TorrentSource::File { filename, content } => {
                proxy
                    .add_torrent_from_file(filename, content, add_seed)
                    .await
            }
        };
        if let Err(e) = added {
            if error_status(&e) == Some(StatusCode::CONFLICT) {
                let what = match source {
                    TorrentSource::Magnet(_) => "magnet link",
                    TorrentSource::File { .. } => "torrent file",
                };
                return Err(DownloadClientError::Rejected(format!(
                    "QBittorrent rejected the {what} due to a conflict"
                )));
            }
            return Err(e);
        }

        let set_after = !add_has_set_share_limits && set_share_limits;
        if !(set_after || move_to_top || force_start || add_tags) {
            return Ok(Some(hash.to_string()));
        }
        if !self.wait_for_torrent(&proxy, hash).await {
            return Ok(Some(hash.to_string()));
        }

        let lower = hash.to_lowercase();
        if let (true, Some(seed)) = (set_after, seed) {
            if let Err(e) = proxy.set_torrent_seeding_configuration(&lower, seed).await {
                tracing::warn!("Failed to set the torrent seed criteria for {hash}: {e}");
            }
        }
        if move_to_top {
            if let Err(e) = proxy.move_torrent_to_top_in_queue(&lower).await {
                tracing::warn!("Failed to set the torrent priority for {hash}: {e}");
            }
        }
        if force_start {
            if let Err(e) = proxy.set_force_start(&lower, true).await {
                tracing::warn!("Failed to set ForceStart for {hash}: {e}");
            }
        }
        if add_tags {
            if let Err(e) = proxy.add_tags(&lower, &tags).await {
                tracing::warn!("Failed to add tags for {hash}: {e}");
            }
        }

        Ok(Some(hash.to_string()))
    }

    async fn has_reached_seed_limit(
        &self,
        proxy: &Proxy<'_>,
        torrent: &QBittorrentTorrent,
        config: &QBittorrentPreferences,
    ) -> Result<bool, DownloadClientError> {
        if torrent.ratio_limit >= 0.0 {
            if torrent.ratio_limit - torrent.ratio <= 0.001 {
                return Ok(true);
            }
        } else if torrent.ratio_limit == -2.0
            && config.max_ratio_enabled
            && config.max_ratio - torrent.ratio <= 0.001
        {
            return Ok(true);
        }

        Ok(self
            .has_reached_seeding_time_limit(proxy, torrent, config)
            .await?
            || has_reached_inactive_seeding_time_limit(torrent, config))
    }

    async fn has_reached_seeding_time_limit(
        &self,
        proxy: &Proxy<'_>,
        torrent: &QBittorrentTorrent,
        config: &QBittorrentPreferences,
    ) -> Result<bool, DownloadClientError> {
        let limit = if torrent.seeding_time_limit >= 0 {
            torrent.seeding_time_limit * 60
        } else if torrent.seeding_time_limit == -2 && config.max_seeding_time_enabled {
            config.max_seeding_time * 60
        } else {
            return Ok(false);
        };

        if let Some(seeding_time) = torrent.seeding_time {
            // Not provided by the list API, but use it if it ever is.
            return Ok(seeding_time >= limit);
        }

        let key = format!(
            "{}{}{}",
            self.settings.host, self.settings.port, torrent.hash
        );
        let now = Instant::now();
        let cached = lock(&self.cache.seeding_time)
            .get(&key)
            .copied()
            .filter(|e| e.expires > now);

        if let Some(mut entry) = cached {
            let to_go = limit - entry.seeding_time;
            let elapsed = now.duration_since(entry.last_fetched).as_secs_f64();
            if to_go <= 0 {
                // Already reached the limit, keep the cache alive.
                entry.expires = now + SEEDING_TIME_CACHE_TTL;
                lock(&self.cache.seeding_time).insert(key, entry);
                return Ok(true);
            } else if to_go as f64 > elapsed {
                // Cannot have reached the limit since the last check.
                entry.expires = now + SEEDING_TIME_CACHE_TTL;
                lock(&self.cache.seeding_time).insert(key, entry);
                return Ok(false);
            }
        }

        let properties = proxy.get_torrent_properties(&torrent.hash).await?;
        let entry = SeedingTimeEntry {
            last_fetched: Instant::now(),
            seeding_time: properties.seeding_time,
            expires: Instant::now() + SEEDING_TIME_CACHE_TTL,
        };
        lock(&self.cache.seeding_time).insert(key, entry);

        Ok(entry.seeding_time >= limit)
    }

    fn map_torrent(
        &self,
        torrent: &QBittorrentTorrent,
        config: &QBittorrentPreferences,
        version: Version,
    ) -> DownloadClientItem {
        let category = torrent
            .category
            .clone()
            .filter(|c| !c.trim().is_empty())
            .or_else(|| torrent.label.clone());

        let mut item = DownloadClientItem {
            client_info: self.client_info(),
            download_id: torrent.hash.to_uppercase(),
            category,
            title: torrent.name.clone(),
            total_size: torrent.size,
            remaining_size: (torrent.size as f64 * (1.0 - torrent.progress)) as i64,
            remaining_time: remaining_time(torrent),
            seed_ratio: Some(f64::from(torrent.ratio)),
            ..Default::default()
        };

        match torrent.state.as_str() {
            // Some error occurred; applies to paused torrents. Warning so
            // failed download handling isn't triggered.
            "error" => {
                item.status = DownloadItemStatus::Warning;
                item.message = Some("qBittorrent is reporting an error".to_string());
            }
            "stoppedDL" | "pausedDL" => item.status = DownloadItemStatus::Paused,
            "queuedDL" | "checkingDL" | "checkingUP" | "checkingResumeData" => {
                item.status = DownloadItemStatus::Queued;
            }
            "pausedUP" | "stoppedUP" | "uploading" | "stalledUP" | "queuedUP" | "forcedUP" => {
                item.status = DownloadItemStatus::Completed;
                // qBittorrent sends eta=8640000 for completed torrents.
                item.remaining_time = Some(Duration::ZERO);
            }
            "stalledDL" => {
                item.status = DownloadItemStatus::Warning;
                item.message = Some("The download is stalled with no connections".to_string());
            }
            "missingFiles" => {
                item.status = DownloadItemStatus::Warning;
                item.message = Some("qBittorrent is reporting missing files".to_string());
            }
            "metaDL" | "forcedMetaDL" => {
                if config.dht_enabled {
                    item.status = DownloadItemStatus::Queued;
                    item.message = Some("qBittorrent is downloading metadata".to_string());
                } else {
                    item.status = DownloadItemStatus::Warning;
                    item.message = Some(
                        "qBittorrent cannot resolve magnet link with DHT disabled".to_string(),
                    );
                }
            }
            "forcedDL" | "moving" | "downloading" => item.status = DownloadItemStatus::Downloading,
            other => {
                // New state in the API? Default to downloading.
                item.message = Some(format!("Unknown download state: {other}"));
                tracing::info!("Unknown download state: {other}");
                item.status = DownloadItemStatus::Downloading;
            }
        }

        if version >= Version::new(2, 6, 1) && item.status == DownloadItemStatus::Completed {
            // root_path (qBittorrent 5.0, API 2.11.2) is the torrent's top
            // folder, or empty without one. Prefer it when set: a single-file
            // torrent wrapped in a subfolder has content_path pointing at the
            // file and root_path at the folder.
            let root_path = torrent
                .root_path
                .as_deref()
                .filter(|p| !p.trim().is_empty());
            let use_root_path = version >= Version::new(2, 11, 2)
                && root_path.is_some()
                && torrent.root_path != torrent.save_path;

            if let (true, Some(root)) = (use_root_path, root_path) {
                item.output_path = os_path_string(Some(root));
            } else if torrent.content_path != torrent.save_path {
                item.output_path = os_path_string(torrent.content_path.as_deref());
            } else {
                item.status = DownloadItemStatus::Warning;
                item.message = Some("Unable to Import. Path matches client base download directory, it's possible 'Keep top-level folder' is disabled for this torrent or 'Torrent Content Layout' is NOT set to 'Original' or 'Create Subfolder'?".to_string());
            }
        }

        item
    }
}

#[derive(Clone, Copy)]
enum TorrentSource<'a> {
    Magnet(&'a str),
    File {
        filename: &'a str,
        content: &'a [u8],
    },
}

fn os_path_string(path: Option<&str>) -> Option<String> {
    path.map(OsPath::new)
        .filter(|p| !p.is_empty())
        .map(OsPath::into_string)
}

fn removes_completed_downloads(config: &QBittorrentPreferences) -> bool {
    const MINIMUM_RETENTION: i64 = 60 * 24 * 14; // 14 days in minutes
    (config.max_ratio_enabled
        || (config.max_seeding_time_enabled && config.max_seeding_time < MINIMUM_RETENTION))
        && matches!(
            config.max_ratio_action,
            QBittorrentMaxRatioAction::Remove | QBittorrentMaxRatioAction::DeleteFiles
        )
}

fn remaining_time(torrent: &QBittorrentTorrent) -> Option<Duration> {
    if torrent.eta < 0 || torrent.eta > 365 * 24 * 3600 {
        return None;
    }
    // qBittorrent sends eta=8640000 when unknown, e.g. queued.
    if torrent.eta == 8_640_000 {
        return None;
    }
    u64::try_from(torrent.eta).ok().map(Duration::from_secs)
}

fn has_reached_inactive_seeding_time_limit(
    torrent: &QBittorrentTorrent,
    config: &QBittorrentPreferences,
) -> bool {
    let limit = if torrent.inactive_seeding_time_limit >= 0 {
        torrent.inactive_seeding_time_limit * 60
    } else if torrent.inactive_seeding_time_limit == -2 && config.max_inactive_seeding_time_enabled
    {
        config.max_inactive_seeding_time * 60
    } else {
        return false;
    };
    chrono::Utc::now().timestamp() - torrent.last_activity > limit
}

#[async_trait]
impl TorrentAdder for QBittorrent {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.add_torrent(release, hash, TorrentSource::Magnet(magnet_link))
            .await
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        self.add_torrent(
            release,
            hash,
            TorrentSource::File {
                filename,
                content: file_content,
            },
        )
        .await
    }
}

#[async_trait]
impl DownloadClient for QBittorrent {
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

    async fn get_import_item(
        &self,
        item: &DownloadClientItem,
        _previous_import_attempt: Option<&DownloadClientItem>,
    ) -> Result<DownloadClientItem, DownloadClientError> {
        self.import_item(item).await
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let (proxy, _) = self.proxy(false).await?;
        let version = proxy.get_api_version().await?;
        let config = proxy.get_config().await?;
        let torrents = proxy.get_torrents().await?;

        let mut items = Vec::with_capacity(torrents.len());
        for torrent in &torrents {
            let mut item = self.map_torrent(torrent, &config, version);

            // Avoid removing torrents that haven't reached the global max
            // ratio. Removal also requires the torrent to be paused, in case a
            // higher max ratio was set on the torrent itself.
            let removable = item.client_info.remove_completed_downloads
                && matches!(torrent.state.as_str(), "pausedUP" | "stoppedUP")
                && self
                    .has_reached_seed_limit(&proxy, torrent, &config)
                    .await?;
            item.can_move_files = removable;
            item.can_be_removed = removable;

            items.push(item);
        }
        Ok(items)
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        let (proxy, _) = self.proxy(false).await?;
        proxy
            .remove_torrent(&item.download_id.to_lowercase(), delete_data)
            .await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let (proxy, _) = self.proxy(false).await?;
        let version = proxy.get_api_version().await?;
        let config = proxy.get_config().await?;

        let mut dest = OsPath::new(&config.save_path);

        if let Some(category) = self.settings.tv_category() {
            if version >= Version::new2(2, 0) {
                let labels = proxy.get_labels().await?;
                if let Some(save_path) = labels
                    .get(category)
                    .and_then(|l| l.save_path.as_deref())
                    .filter(|p| !p.trim().is_empty())
                {
                    let save_path = if save_path.starts_with("//") {
                        tracing::trace!(
                            "Replacing double forward slashes in path '{save_path}'. If this is not meant to be a Windows UNC path fix the 'Save Path' in qBittorrent's {category} category"
                        );
                        save_path.replace('/', "\\")
                    } else {
                        save_path.to_string()
                    };
                    let label_dir = OsPath::new(&save_path);
                    dest = if label_dir.is_rooted() {
                        label_dir
                    } else {
                        dest.join(&label_dir)
                    };
                }
            }
        }

        Ok(DownloadClientInfo {
            is_localhost: is_localhost(&self.settings.host),
            sorting_mode: None,
            removes_completed_downloads: removes_completed_downloads(&config),
            output_root_folders: vec![dest.into_string()],
        })
    }

    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        let Some(imported) = self.settings.tv_imported_category() else {
            return Ok(());
        };
        if self.settings.tv_category() == Some(imported) {
            return Ok(());
        }
        let result = match self.proxy(false).await {
            Ok((proxy, _)) => {
                proxy
                    .set_torrent_label(&item.download_id.to_lowercase(), imported)
                    .await
            }
            Err(e) => Err(e),
        };
        if result.is_err() {
            tracing::warn!(
                "Failed to set post-import torrent label \"{imported}\" for {} in qBittorrent. Does the label exist?",
                item.title
            );
        }
        Ok(())
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        self.validate_all().await
    }
}
