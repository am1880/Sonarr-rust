//! Transmission download client (RPC), ported from upstream
//! `NzbDrone.Core/Download/Clients/Transmission`, and the Vuze client built
//! on it (`Download/Clients/Vuze`).
//!
mod models;
mod proxy;
mod settings;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

pub use models::{TransmissionConfig, TransmissionTorrent, TransmissionTorrentStatus};
pub use proxy::TransmissionCache;
pub use settings::{TransmissionPriority, TransmissionSettings};

use crate::common::net::is_localhost;
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, ValidationFailure,
    Version,
};
use proxy::Proxy;

/// Minimum Vuze RPC protocol version (Vuze 5.0.0.0 with Web Remote).
const VUZE_MINIMUM_PROTOCOL_VERSION: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    Transmission,
    Vuze,
}

impl Flavor {
    fn name(self) -> &'static str {
        match self {
            Flavor::Transmission => "Transmission",
            Flavor::Vuze => "Vuze",
        }
    }
}

/// Upstream `TransmissionBase`: everything Transmission and Vuze share.
struct TransmissionBase {
    flavor: Flavor,
    definition: DownloadClientDefinition,
    settings: TransmissionSettings,
    http: reqwest::Client,
    base: TorrentClientBase,
    cache: Arc<TransmissionCache>,
}

/// Extracts the version number from Transmission's version string, e.g.
/// `"4.0.6 (38c164933e)"` or `"2.84+ ()"` (upstream regex
/// `(?<!\(|(\d|\.)+)(\d|\.)+(?!\)|(\d|\.)+)`): the first run of digits and
/// dots not directly preceded by `(` or followed by `)`.
fn extract_version_number(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    let is_part = |b: u8| b.is_ascii_digit() || b == b'.';
    let mut i = 0;
    while i < bytes.len() {
        if !is_part(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_part(bytes[i]) {
            i += 1;
        }
        let preceded = start > 0 && bytes[start - 1] == b'(';
        let followed = i < bytes.len() && bytes[i] == b')';
        if !preceded && !followed {
            return Some(&raw[start..i]);
        }
    }
    None
}

fn parse_client_version(raw: &str) -> Result<Version, DownloadClientError> {
    extract_version_number(raw)
        .and_then(Version::parse)
        .ok_or_else(|| DownloadClientError::Parse(format!("invalid Transmission version '{raw}'")))
}

/// Upstream converts `eta` with `TimeSpan.FromSeconds`, falling back to
/// milliseconds when that overflows (some versions report milliseconds).
fn eta_to_duration(eta: i64) -> Option<Duration> {
    // TimeSpan.MaxValue.TotalSeconds
    const MAX_TIMESPAN_SECONDS: f64 = 922_337_203_685.477_5;
    let eta = u64::try_from(eta).ok()?;
    if eta as f64 > MAX_TIMESPAN_SECONDS {
        Some(Duration::from_millis(eta))
    } else {
        Some(Duration::from_secs(eta))
    }
}

impl TransmissionBase {
    fn new(
        flavor: Flavor,
        definition: DownloadClientDefinition,
        settings: TransmissionSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            flavor,
            definition,
            settings,
            http,
            base: TorrentClientBase::new(flavor.name(), &ports)?,
            cache: Arc::new(TransmissionCache::default()),
        })
    }

    fn proxy(&self) -> Proxy<'_> {
        Proxy {
            http: &self.http,
            settings: &self.settings,
            cache: &self.cache,
        }
    }

    fn name(&self) -> &'static str {
        self.flavor.name()
    }

    /// Upstream `SupportsLabels`: Transmission 4.0+ only.
    async fn supports_labels(&self) -> Result<bool, DownloadClientError> {
        match self.flavor {
            Flavor::Vuze => Ok(false),
            Flavor::Transmission => self.has_client_version(Version::new2(4, 0)).await,
        }
    }

    async fn has_client_version(&self, min: Version) -> Result<bool, DownloadClientError> {
        let raw = self.proxy().get_client_version(false).await?;
        Ok(parse_client_version(&raw)? >= min)
    }

    /// Upstream `GetDownloadDirectory`.
    async fn download_directory(
        &self,
        supports_labels: bool,
    ) -> Result<Option<String>, DownloadClientError> {
        if let Some(dir) = self.settings.tv_directory() {
            return Ok(Some(dir.to_string()));
        }
        let Some(category) = self.settings.tv_category() else {
            return Ok(None);
        };
        if supports_labels {
            return Ok(None);
        }
        let config = self.proxy().get_config().await?;
        Ok(Some(format!(
            "{}/{category}",
            config.download_dir.trim_end_matches('/')
        )))
    }

    fn output_path(&self, output_path: &OsPath, torrent: &TransmissionTorrent) -> OsPath {
        match self.flavor {
            Flavor::Transmission => output_path.join_str(&torrent.name.replace(':', "_")),
            Flavor::Vuze => {
                // Like uTorrent: a multi-file torrent's downloadDir is its job
                // folder, a single-file torrent's is the root folder.
                if output_path.file_name().as_deref() == Some(torrent.name.as_str())
                    || torrent.file_count() > 1
                {
                    tracing::trace!("Vuze output directory: {}", output_path.full_path());
                    output_path.clone()
                } else {
                    let path = output_path.join_str(&torrent.name);
                    tracing::trace!("Vuze output file: {}", path.full_path());
                    path
                }
            }
        }
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let proxy = self.proxy();
        let torrents = proxy.get_torrents(None).await?;
        let supports_labels = self.supports_labels().await?;
        let download_directory = self.download_directory(supports_labels).await?;
        let mut config = None;

        let client_info = self.definition.client_info(
            DownloadProtocol::Torrent,
            self.name(),
            self.settings.tv_imported_category().is_some() && supports_labels,
        );

        let mut items = Vec::new();
        for torrent in &torrents {
            let output_path = OsPath::new(&torrent.download_dir);

            if let (Some(category), true) = (self.settings.tv_category(), supports_labels) {
                if !torrent.labels.is_empty() {
                    if !torrent
                        .labels
                        .iter()
                        .any(|l| l.to_lowercase() == category.to_lowercase())
                    {
                        continue;
                    }
                } else if !output_path
                    .full_path()
                    .split(['\\', '/'])
                    .any(|segment| segment == category)
                {
                    // Torrents from before an upgrade to Transmission 4 are
                    // matched by their category subfolder.
                    continue;
                }
            }

            if let Some(dir) = download_directory
                .as_deref()
                .filter(|d| !d.trim().is_empty())
            {
                if !OsPath::new(dir).contains(&output_path) {
                    continue;
                }
            }

            let seed_ratio = if torrent.downloaded_ever <= 0 {
                0.0
            } else {
                torrent.uploaded_ever as f64 / torrent.downloaded_ever as f64
            };

            let mut item = DownloadClientItem {
                client_info: client_info.clone(),
                download_id: torrent.hash_string.to_uppercase(),
                category: self.settings.tv_category.clone(),
                title: torrent.name.clone(),
                output_path: Some(self.output_path(&output_path, torrent).into_string())
                    .filter(|p| !p.is_empty()),
                total_size: torrent.total_size,
                remaining_size: torrent.left_until_done,
                seed_ratio: Some(seed_ratio),
                remaining_time: if torrent.eta >= 0 {
                    eta_to_duration(torrent.eta)
                } else {
                    None
                },
                ..Default::default()
            };

            use TransmissionTorrentStatus as S;
            let error = torrent
                .error_string
                .as_deref()
                .filter(|e| !e.trim().is_empty());
            item.status = if let Some(error) = error {
                item.message = Some(format!("{} is reporting an error: {error}", self.name()));
                DownloadItemStatus::Warning
            } else if torrent.total_size == 0 {
                DownloadItemStatus::Queued
            } else if (torrent.left_until_done == 0
                && matches!(torrent.status, S::Stopped | S::Seeding | S::SeedingWait))
                || (torrent.is_finished && !matches!(torrent.status, S::Check | S::CheckWait))
            {
                DownloadItemStatus::Completed
            } else if torrent.status == S::Queued {
                DownloadItemStatus::Queued
            } else {
                DownloadItemStatus::Downloading
            };

            item.can_be_removed = item.client_info.remove_completed_downloads
                && self
                    .has_reached_seed_limit(torrent, seed_ratio, &mut config)
                    .await?;
            item.can_move_files = item.can_be_removed && torrent.status == S::Stopped;

            items.push(item);
        }
        Ok(items)
    }

    async fn config<'c>(
        &self,
        config: &'c mut Option<TransmissionConfig>,
    ) -> Result<&'c TransmissionConfig, DownloadClientError> {
        if config.is_none() {
            *config = Some(self.proxy().get_config().await?);
        }
        config
            .as_ref()
            .ok_or_else(|| DownloadClientError::Other("missing Transmission config".to_string()))
    }

    async fn has_reached_seed_limit(
        &self,
        torrent: &TransmissionTorrent,
        ratio: f64,
        config: &mut Option<TransmissionConfig>,
    ) -> Result<bool, DownloadClientError> {
        let is_stopped = torrent.status == TransmissionTorrentStatus::Stopped;
        let is_seeding = torrent.status == TransmissionTorrentStatus::Seeding;

        if torrent.seed_ratio_mode == 1 {
            if is_stopped && ratio >= torrent.seed_ratio_limit {
                return Ok(true);
            }
        } else if torrent.seed_ratio_mode == 0 && is_stopped {
            let config = self.config(config).await?;
            if config.seed_ratio_limited && ratio >= config.seed_ratio_limit {
                return Ok(true);
            }
        }

        // Transmission has no seed time limit; use the idle limit instead,
        // but only when it was set per torrent.
        if torrent.seed_idle_mode == 1 {
            if (is_stopped || is_seeding) && torrent.seconds_seeding > torrent.seed_idle_limit * 60
            {
                return Ok(true);
            }
        } else if torrent.seed_idle_mode == 0 && is_stopped {
            // The global idle limit is a real idle limit: if it's configured,
            // 'Stopped' is enough.
            if self.config(config).await?.idle_seeding_limit_enabled {
                return Ok(true);
            }
        }

        Ok(false)
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        let hash = match self.flavor {
            Flavor::Transmission => item.download_id.to_lowercase(),
            Flavor::Vuze => item.download_id.clone(),
        };
        self.proxy().remove_torrent(&hash, delete_data).await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let supports_labels = self.supports_labels().await?;
        let dest = match self.download_directory(supports_labels).await? {
            Some(dir) => dir,
            None => self.proxy().get_config().await?.download_dir,
        };
        Ok(DownloadClientInfo {
            is_localhost: is_localhost(&self.settings.host),
            sorting_mode: None,
            removes_completed_downloads: false,
            output_root_folders: vec![OsPath::new(&dest).into_string()],
        })
    }

    async fn add(
        &self,
        release: &RemoteRelease,
        hash: &str,
        source: Source<'_>,
    ) -> Result<Option<String>, DownloadClientError> {
        let proxy = self.proxy();
        let supports_labels = self.supports_labels().await?;
        let dir = self.download_directory(supports_labels).await?;
        match source {
            Source::Url(url) => proxy.add_torrent_from_url(url, dir.as_deref()).await?,
            Source::Data(data) => proxy.add_torrent_from_data(data, dir.as_deref()).await?,
        }
        proxy
            .set_torrent_seeding_configuration(hash, release.seed_configuration.as_ref())
            .await?;

        let priority = if release.is_recent {
            self.settings.recent_tv_priority
        } else {
            self.settings.older_tv_priority
        };
        if priority == TransmissionPriority::First as i32 {
            proxy.move_torrent_to_top_in_queue(hash).await?;
        }
        Ok(Some(hash.to_string()))
    }

    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        if !self.supports_labels().await? {
            return Err(DownloadClientError::NotSupported(format!(
                "{} does not support marking items as imported",
                self.name()
            )));
        }
        let Some(imported) = self.settings.tv_imported_category() else {
            return Ok(());
        };
        if self.settings.tv_category.as_deref() == Some(imported) {
            return Ok(());
        }

        let proxy = self.proxy();
        let hash = item.download_id.to_lowercase();
        let torrents = proxy
            .get_torrents(Some(std::slice::from_ref(&hash)))
            .await?;
        let Some(torrent) = torrents.into_iter().next() else {
            tracing::warn!("Could not find torrent with hash \"{hash}\" in Transmission.");
            return Ok(());
        };

        let mut labels: Vec<String> = Vec::new();
        for label in torrent.labels.into_iter().chain([imported.to_string()]) {
            if !labels
                .iter()
                .any(|l| l.to_lowercase() == label.to_lowercase())
            {
                labels.push(label);
            }
        }
        if let Some(category) = self.settings.tv_category() {
            labels.retain(|l| l.to_lowercase() != category.to_lowercase());
        }

        if let Err(e) = proxy.set_torrent_labels(&hash, &labels).await {
            tracing::warn!(
                "Failed to set post-import torrent label \"{imported}\" for {} in Transmission: {e}",
                item.title
            );
        }
        Ok(())
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        if let Some(failure) = self.test_connection().await {
            return vec![failure];
        }

        let mut failures = Vec::new();
        match self.supports_labels().await {
            Ok(false)
                if self.settings.tv_category().is_some()
                    && self.settings.tv_directory().is_some() =>
            {
                failures.push(ValidationFailure::error(
                    "TvCategory",
                    "Cannot use Category and Directory",
                ));
            }
            Ok(_) => {}
            Err(e) => failures.push(ValidationFailure::error(
                "",
                format!("Unknown exception: {}", e.message()),
            )),
        }

        if let Err(e) = self.proxy().get_torrents(None).await {
            tracing::error!("Failed to get torrents: {e}");
            failures.push(ValidationFailure::error(
                "",
                format!("Failed to get the list of torrents: {}", e.message()),
            ));
        }
        failures
    }

    async fn test_connection(&self) -> Option<ValidationFailure> {
        match self.validate_version().await {
            Ok(failure) => failure,
            Err(DownloadClientError::Auth(msg)) => {
                tracing::error!("{msg}");
                Some(
                    ValidationFailure::error("Username", "Authentication Failure").detail(format!(
                        "Please verify your credentials. Also verify if the host running Sonarr isn't blocked from accessing {0} by WhiteList limitations in the {0} configuration.",
                        self.name()
                    )),
                )
            }
            Err(DownloadClientError::Unavailable(msg)) => {
                tracing::error!("{msg}");
                Some(
                    ValidationFailure::error(
                        "Host",
                        format!("Unable to connect to {}", self.name()),
                    )
                    .detail(msg),
                )
            }
            Err(e) => {
                tracing::error!("Failed to test: {e}");
                Some(ValidationFailure::error(
                    "",
                    format!("Unknown exception: {}", e.message()),
                ))
            }
        }
    }

    async fn validate_version(&self) -> Result<Option<ValidationFailure>, DownloadClientError> {
        match self.flavor {
            Flavor::Transmission => {
                let raw = self.proxy().get_client_version(true).await?;
                tracing::debug!("Transmission version information: {raw}");
                let version = parse_client_version(&raw)?;
                if version < Version::new2(2, 40) {
                    return Ok(Some(ValidationFailure::error(
                        "",
                        format!(
                            "Transmission version should be at least 2.40. Version reported is {version}"
                        ),
                    )));
                }
                Ok(None)
            }
            Flavor::Vuze => {
                let raw = self.proxy().get_protocol_version().await?;
                tracing::debug!("Vuze protocol version information: {raw}");
                match raw.trim().parse::<i64>() {
                    Ok(v) if v >= VUZE_MINIMUM_PROTOCOL_VERSION => Ok(None),
                    _ => Ok(Some(ValidationFailure::error(
                        "",
                        "Protocol version not supported, use Vuze 5.0.0.0 or higher with Vuze Web Remote plugin.",
                    ))),
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Url(&'a str),
    Data(&'a [u8]),
}

#[async_trait]
impl TorrentAdder for TransmissionBase {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        self.add(release, hash, Source::Url(magnet_link)).await
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        _filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        self.add(release, hash, Source::Data(file_content)).await
    }
}

macro_rules! transmission_client {
    ($(#[$meta:meta])* $ty:ident, $flavor:expr) => {
        $(#[$meta])*
        pub struct $ty(TransmissionBase);

        impl $ty {
            /// Creates a client with a default definition, HTTP client and
            /// no ports.
            pub fn new(settings: TransmissionSettings) -> Result<Self, DownloadClientError> {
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
                settings: TransmissionSettings,
                http: reqwest::Client,
                ports: ClientPorts,
            ) -> Result<Self, DownloadClientError> {
                TransmissionBase::new($flavor, definition, settings, http, ports).map(Self)
            }

            /// Shares session-id and version caches with other instances.
            pub fn with_cache(mut self, cache: Arc<TransmissionCache>) -> Self {
                self.0.cache = cache;
                self
            }

            pub fn settings(&self) -> &TransmissionSettings {
                &self.0.settings
            }

        }

        #[async_trait]
        impl DownloadClient for $ty {
            fn name(&self) -> &str {
                self.0.name()
            }

            fn protocol(&self) -> DownloadProtocol {
                DownloadProtocol::Torrent
            }

            fn definition(&self) -> &DownloadClientDefinition {
                &self.0.definition
            }

            async fn download(
                &self,
                release: &RemoteRelease,
            ) -> Result<Option<String>, DownloadClientError> {
                self.0.base.download(&self.0, release).await
            }

            async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
                self.0.get_items().await
            }

            async fn remove_item(
                &self,
                item: &DownloadClientItem,
                delete_data: bool,
            ) -> Result<(), DownloadClientError> {
                self.0.remove_item(item, delete_data).await
            }

            async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
                self.0.get_status().await
            }

            async fn mark_item_as_imported(
                &self,
                item: &DownloadClientItem,
            ) -> Result<(), DownloadClientError> {
                self.0.mark_item_as_imported(item).await
            }

            async fn validate(&self) -> Vec<ValidationFailure> {
                self.0.validate().await
            }
        }
    };
}

transmission_client!(
    /// The Transmission download client (upstream `Transmission`).
    Transmission,
    Flavor::Transmission
);

transmission_client!(
    /// The Vuze download client (upstream `Vuze`), which speaks the
    /// Transmission RPC through the Vuze Web Remote plugin.
    Vuze,
    Flavor::Vuze
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_version_numbers() {
        for raw in [
            "2.84 ()",
            "2.84+ ()",
            "2.84 (other info)",
            "2.84 (2.84)",
            "2.84",
        ] {
            assert_eq!(extract_version_number(raw), Some("2.84"), "{raw}");
        }
        assert_eq!(extract_version_number("4.0.6 (38c164933e)"), Some("4.0.6"));
        assert_eq!(extract_version_number("(1.0)"), None);
    }

    #[test]
    fn eta_falls_back_to_milliseconds() {
        assert_eq!(
            eta_to_duration(2_147_483_648),
            Some(Duration::from_secs(2_147_483_648))
        );
        assert_eq!(
            eta_to_duration(2_147_483_648_000),
            Some(Duration::from_millis(2_147_483_648_000))
        );
        assert_eq!(eta_to_duration(-1), None);
    }
}
