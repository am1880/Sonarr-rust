//! Flood download client (REST API), ported from upstream
//! `NzbDrone.Core/Download/Clients/Flood`.

mod proxy;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::common::net::is_localhost;
use crate::common::os_path::OsPath;
use crate::common::torrent_client::{TorrentAdder, TorrentClientBase};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, SeedConfigProvider, TorrentSeedConfiguration, ValidationFailure,
};

use proxy::FloodProxy;
pub use proxy::FloodTorrent;

/// Extra tags derived from the release (upstream `Flood.Models.AdditionalTags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum AdditionalTag {
    TitleSlug = 0,
    Quality = 1,
    Languages = 2,
    ReleaseGroup = 3,
    Year = 4,
    Indexer = 5,
    Network = 6,
}

impl AdditionalTag {
    pub fn from_id(id: i32) -> Option<Self> {
        Some(match id {
            0 => Self::TitleSlug,
            1 => Self::Quality,
            2 => Self::Languages,
            3 => Self::ReleaseGroup,
            4 => Self::Year,
            5 => Self::Indexer,
            6 => Self::Network,
            _ => return None,
        })
    }
}

/// Flood settings (upstream `FloodSettings`); field names match the
/// upstream settings JSON. `additional_tags` holds [`AdditionalTag`] ids.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FloodSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub username: String,
    pub password: String,
    pub destination: Option<String>,
    pub tags: Vec<String>,
    pub post_import_tags: Vec<String>,
    pub additional_tags: Vec<i32>,
    pub start_on_add: bool,
}

impl Default for FloodSettings {
    fn default() -> Self {
        Self {
            host: "localhost".into(),
            port: 3000,
            use_ssl: false,
            url_base: None,
            username: String::new(),
            password: String::new(),
            destination: None,
            tags: vec!["sonarr".into()],
            post_import_tags: Vec::new(),
            additional_tags: Vec::new(),
            start_on_add: true,
        }
    }
}

impl std::fmt::Debug for FloodSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FloodSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("url_base", &self.url_base)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("destination", &self.destination)
            .field("tags", &self.tags)
            .field("post_import_tags", &self.post_import_tags)
            .field("additional_tags", &self.additional_tags)
            .field("start_on_add", &self.start_on_add)
            .finish()
    }
}

impl FloodSettings {
    /// Upstream `FloodSettingsValidator`.
    pub fn validate(&self) -> Result<(), DownloadClientError> {
        if self.host.trim().is_empty() {
            return Err(DownloadClientError::Other("Host must not be empty.".into()));
        }
        if self.port == 0 {
            return Err(DownloadClientError::Other(
                "Port must be between 1 and 65535.".into(),
            ));
        }
        if self.post_import_tags.iter().any(|t| self.tags.contains(t)) {
            return Err(DownloadClientError::Other(
                "Post-Import Tags must not include any tags in the Tags list.".into(),
            ));
        }
        Ok(())
    }
}

/// The Flood client (upstream `Flood`).
///
/// Flood has no seeding goals of its own: completed torrents are only
/// removable once the goals recorded at grab time (the
/// [`SeedConfigProvider`] port) are met.
pub struct Flood {
    definition: DownloadClientDefinition,
    settings: FloodSettings,
    proxy: FloodProxy,
    base: TorrentClientBase,
    seed_config_provider: Option<Arc<dyn SeedConfigProvider>>,
}

/// Upstream `Flood.HandleTags`: the tags sent with a new torrent.
pub fn handle_tags(
    release: &RemoteRelease,
    settings: &FloodSettings,
) -> Result<Vec<String>, DownloadClientError> {
    let mut result: Vec<String> = Vec::new();
    let mut push = |tag: Option<String>| {
        if let Some(tag) = tag {
            if !tag.trim().is_empty() && !result.contains(&tag) {
                result.push(tag);
            }
        }
    };

    for tag in &settings.tags {
        push(Some(tag.clone()));
    }

    for &id in &settings.additional_tags {
        let tag = AdditionalTag::from_id(id)
            .ok_or_else(|| DownloadClientError::Other("Unexpected additional tag ID".into()))?;
        let series = release.series.as_ref();
        match tag {
            AdditionalTag::TitleSlug => push(series.map(|s| s.title_slug.clone())),
            AdditionalTag::Quality => push(release.quality.clone()),
            AdditionalTag::Languages => {
                for language in &release.languages {
                    push(Some(language.clone()));
                }
            }
            AdditionalTag::ReleaseGroup => push(release.release_group.clone()),
            AdditionalTag::Year => push(series.map(|s| s.year.to_string())),
            AdditionalTag::Indexer => push(Some(release.indexer.clone())),
            AdditionalTag::Network => push(series.and_then(|s| s.network.clone())),
        }
    }

    Ok(result)
}

impl Flood {
    pub const NAME: &'static str = "Flood";

    /// Creates a client with a default definition, HTTP client and no ports.
    pub fn new(settings: FloodSettings) -> Result<Self, DownloadClientError> {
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
        settings: FloodSettings,
        http: reqwest::Client,
        ports: ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            definition,
            proxy: FloodProxy::new(http),
            settings,
            base: TorrentClientBase::new("Flood", &ports)?,
            seed_config_provider: ports.seed_config,
        })
    }

    pub fn settings(&self) -> &FloodSettings {
        &self.settings
    }

    fn client_info(&self) -> DownloadClientItemClientInfo {
        self.definition.client_info(
            DownloadProtocol::Torrent,
            Self::NAME,
            !self.settings.post_import_tags.is_empty(),
        )
    }

    /// Looks up the grab-time seed goals of the completed torrents.
    async fn seed_configurations(
        &self,
        torrents: &std::collections::BTreeMap<String, FloodTorrent>,
    ) -> HashMap<String, TorrentSeedConfiguration> {
        let mut configs = HashMap::new();
        let Some(provider) = &self.seed_config_provider else {
            return configs;
        };
        if !self.definition.remove_completed_downloads {
            return configs;
        }
        for (id, torrent) in torrents {
            let completed = torrent
                .status
                .iter()
                .any(|s| s == "seeding" || s == "complete");
            if completed {
                if let Some(config) = provider.get_seed_configuration(&id.to_uppercase()).await {
                    configs.insert(id.to_uppercase(), config);
                }
            }
        }
        configs
    }

    /// Maps Flood torrents (id → torrent) to items (upstream `GetItems`
    /// body); `seed_configs` holds the grab-time seed goals by upper-case
    /// id and `now` is used for the seed-time check.
    pub fn map_torrents<'a>(
        &self,
        torrents: impl IntoIterator<Item = (&'a String, &'a FloodTorrent)>,
        seed_configs: &HashMap<String, TorrentSeedConfiguration>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<DownloadClientItem> {
        let mut items = Vec::new();
        for (id, properties) in torrents {
            if !self
                .settings
                .tags
                .iter()
                .all(|t| properties.tags.contains(t))
            {
                continue;
            }
            if !self.settings.post_import_tags.is_empty()
                && self
                    .settings
                    .post_import_tags
                    .iter()
                    .all(|t| properties.tags.contains(t))
            {
                continue;
            }

            let has = |s: &str| properties.status.iter().any(|v| v == s);
            let status = if has("seeding") || has("complete") {
                DownloadItemStatus::Completed
            } else if has("stopped") {
                DownloadItemStatus::Paused
            } else if has("error") {
                DownloadItemStatus::Warning
            } else if has("downloading") {
                DownloadItemStatus::Downloading
            } else {
                DownloadItemStatus::Queued
            };

            let mut item = DownloadClientItem {
                client_info: self.client_info(),
                download_id: id.clone(),
                title: properties.name.clone(),
                output_path: Some(properties.directory.clone()),
                category: properties.tags.first().cloned(),
                remaining_size: properties.size_bytes - properties.bytes_done,
                total_size: properties.size_bytes,
                seed_ratio: Some(properties.ratio),
                message: properties.message.clone(),
                remaining_time: (properties.eta > 0)
                    .then(|| Duration::from_secs(properties.eta as u64)),
                status,
                can_move_files: false,
                can_be_removed: false,
                is_encrypted: false,
            };

            if self.definition.remove_completed_downloads
                && item.status == DownloadItemStatus::Completed
            {
                if let Some(seed) = seed_configs.get(&item.download_id.to_uppercase()) {
                    let ratio_reached = seed.ratio.is_some_and(|r| properties.ratio >= r);
                    let time_reached = !ratio_reached
                        && matches!(properties.date_finished, Some(f) if f > 0)
                        && seed.seed_time.is_some_and(|goal| {
                            let finished = properties.date_finished.unwrap_or_default();
                            let elapsed = now.timestamp() - finished;
                            elapsed >= 0 && Duration::from_secs(elapsed as u64) >= goal
                        });
                    if ratio_reached || time_reached {
                        item.can_move_files = true;
                        item.can_be_removed = true;
                    }
                }
            }

            items.push(item);
        }
        items
    }
}

/// Pure half of Flood's [`get_import_item`](DownloadClient::get_import_item).
pub fn apply_content_paths(
    item: &DownloadClientItem,
    paths: &[String],
) -> Result<DownloadClientItem, DownloadClientError> {
    let mut result = item.clone();
    let base = item.output_path.clone().unwrap_or_default();
    match paths {
        [] => {
            return Err(DownloadClientError::Unavailable(format!(
                "Failed to fetch list of contents of torrent: {}",
                item.download_id
            )))
        }
        [single] => result.output_path = Some(OsPath::new(&base).join_str(single).into_string()),
        many => {
            let firsts: Vec<&str> = many
                .iter()
                .map(|p| p.split(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(""))
                .collect();
            if firsts.iter().all(|f| *f == firsts[0]) {
                result.output_path = Some(OsPath::new(&base).join_str(firsts[0]).into_string());
            }
        }
    }
    Ok(result)
}

#[async_trait]
impl TorrentAdder for Flood {
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        let tags = handle_tags(release, &self.settings)?;
        self.proxy
            .add_torrent_by_url(magnet, &tags, &self.settings)
            .await?;
        Ok(Some(hash.to_string()))
    }

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        _filename: &str,
        content: &[u8],
    ) -> Result<Option<String>, DownloadClientError> {
        let tags = handle_tags(release, &self.settings)?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(content);
        self.proxy
            .add_torrent_by_file(&encoded, &tags, &self.settings)
            .await?;
        Ok(Some(hash.to_string()))
    }
}

#[async_trait]
impl DownloadClient for Flood {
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
        let seed_configs = self.seed_configurations(&torrents).await;
        Ok(self.map_torrents(&torrents, &seed_configs, chrono::Utc::now()))
    }

    /// Upstream `Flood.GetImportItem`: points the output path at the single
    /// file, or at the common base directory of a multi-file torrent.
    async fn get_import_item(
        &self,
        item: &DownloadClientItem,
        _previous_import_attempt: Option<&DownloadClientItem>,
    ) -> Result<DownloadClientItem, DownloadClientError> {
        let paths = self
            .proxy
            .get_torrent_content_paths(&item.download_id, &self.settings)
            .await?;
        apply_content_paths(item, &paths)
    }

    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.proxy
            .delete_torrent(&item.download_id, delete_data, &self.settings)
            .await
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        let mut dest_dir = self
            .proxy
            .get_client_settings(&self.settings)
            .await?
            .directory_default
            .unwrap_or_default();
        if let Some(destination) = self.settings.destination.as_deref() {
            if !destination.trim().is_empty() {
                dest_dir = destination.to_string();
            }
        }
        Ok(DownloadClientInfo {
            is_localhost: is_localhost(&self.settings.host),
            output_root_folders: vec![dest_dir],
            ..Default::default()
        })
    }

    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        if self.settings.post_import_tags.is_empty() {
            return Ok(());
        }
        let torrents = self.proxy.get_torrents(&self.settings).await?;
        if let Some(torrent) = torrents.get(&item.download_id) {
            let mut tags = torrent.tags.clone();
            for tag in &self.settings.post_import_tags {
                if !tags.contains(tag) {
                    tags.push(tag.clone());
                }
            }
            self.proxy
                .set_torrents_tags(&item.download_id, &tags, &self.settings)
                .await?;
        }
        Ok(())
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        match self.proxy.auth_verify(&self.settings).await {
            Ok(()) => Vec::new(),
            Err(e @ DownloadClientError::Auth(_)) => {
                vec![ValidationFailure::error("Password", e.message())]
            }
            Err(e) => vec![ValidationFailure::error("Host", e.message())],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReleaseSeriesInfo;

    /// Real-client finding (Flood 4.8): a wrong password showed
    /// "authentication failed: Failed to authenticate with Flood."; upstream
    /// shows the exception message alone.
    #[test]
    fn test_messages_carry_no_error_kind_prefix() {
        let e = DownloadClientError::Auth("Failed to authenticate with Flood.".into());
        assert_eq!(e.message(), "Failed to authenticate with Flood.");
        assert_eq!(
            ValidationFailure::aborted(&e).message,
            "Test was aborted due to an error: Failed to authenticate with Flood."
        );
    }

    fn torrent(status: &[&str], tags: &[&str]) -> FloodTorrent {
        FloodTorrent {
            bytes_done: 500,
            directory: "/downloads/show".into(),
            eta: 10,
            name: "Show.S01E01".into(),
            ratio: 0.5,
            size_bytes: 1000,
            status: status.iter().map(|s| s.to_string()).collect(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    fn client(settings: FloodSettings) -> Flood {
        Flood::new(settings).unwrap()
    }

    fn map_one(flood: &Flood, t: FloodTorrent) -> Vec<DownloadClientItem> {
        map_with(flood, t, None)
    }

    fn map_with(
        flood: &Flood,
        t: FloodTorrent,
        seed: Option<TorrentSeedConfiguration>,
    ) -> Vec<DownloadClientItem> {
        let map = std::collections::BTreeMap::from([("HASH".to_string(), t)]);
        let seeds: HashMap<String, TorrentSeedConfiguration> =
            seed.map(|s| ("HASH".to_string(), s)).into_iter().collect();
        flood.map_torrents(&map, &seeds, chrono::Utc::now())
    }

    #[test]
    fn maps_statuses() {
        let flood = client(FloodSettings::default());
        for (status, expected) in [
            (vec!["seeding"], DownloadItemStatus::Completed),
            (vec!["complete", "inactive"], DownloadItemStatus::Completed),
            (vec!["stopped"], DownloadItemStatus::Paused),
            (vec!["error"], DownloadItemStatus::Warning),
            (
                vec!["downloading", "active"],
                DownloadItemStatus::Downloading,
            ),
            (vec!["checking"], DownloadItemStatus::Queued),
        ] {
            let items = map_one(&flood, torrent(&status, &["sonarr"]));
            assert_eq!(items[0].status, expected, "{status:?}");
        }
    }

    #[test]
    fn maps_fields() {
        let flood = client(FloodSettings::default());
        let item = &map_one(&flood, torrent(&["downloading"], &["sonarr", "x"]))[0];
        assert_eq!(item.download_id, "HASH");
        assert_eq!(item.category.as_deref(), Some("sonarr"));
        assert_eq!(item.remaining_size, 500);
        assert_eq!(item.remaining_time, Some(Duration::from_secs(10)));
        assert_eq!(item.output_path.as_deref(), Some("/downloads/show"));
        assert!(!item.can_be_removed);
        assert!(!item.client_info.has_post_import_category);
    }

    #[test]
    fn filters_by_tags_and_post_import_tags() {
        let settings = FloodSettings {
            post_import_tags: vec!["imported".into()],
            ..Default::default()
        };
        let flood = client(settings);
        assert!(map_one(&flood, torrent(&["seeding"], &["other"])).is_empty());
        assert!(map_one(&flood, torrent(&["seeding"], &["sonarr", "imported"])).is_empty());
        let items = map_one(&flood, torrent(&["seeding"], &["sonarr"]));
        assert_eq!(items.len(), 1);
        assert!(items[0].client_info.has_post_import_category);
    }

    #[test]
    fn seed_ratio_and_time_gate_removal() {
        let flood = client(FloodSettings::default());
        let t = torrent(&["seeding"], &["sonarr"]);
        assert!(!map_one(&flood, t.clone())[0].can_be_removed);

        let ratio_goal = TorrentSeedConfiguration {
            ratio: Some(0.4),
            seed_time: None,
        };
        let item = &map_with(&flood, t.clone(), Some(ratio_goal))[0];
        assert!(item.can_be_removed && item.can_move_files);

        let time_goal = TorrentSeedConfiguration {
            ratio: Some(1.0),
            seed_time: Some(Duration::from_secs(60)),
        };
        assert!(!map_with(&flood, t.clone(), Some(time_goal))[0].can_be_removed);
        let mut finished = t.clone();
        finished.date_finished = Some(chrono::Utc::now().timestamp() - 120);
        assert!(map_with(&flood, finished.clone(), Some(time_goal))[0].can_be_removed);

        let flood = Flood::from_definition(
            DownloadClientDefinition {
                remove_completed_downloads: false,
                ..Default::default()
            },
            FloodSettings::default(),
            reqwest::Client::new(),
            ClientPorts::default(),
        )
        .unwrap();
        let low_goal = TorrentSeedConfiguration {
            ratio: Some(0.1),
            seed_time: None,
        };
        assert!(!map_with(&flood, finished, Some(low_goal))[0].can_be_removed);
    }

    #[test]
    fn handles_additional_tags() {
        let settings = FloodSettings {
            additional_tags: (0..=6).collect(),
            ..Default::default()
        };
        let release = RemoteRelease {
            indexer: "Torznab".into(),
            quality: Some("Bluray-2160p".into()),
            release_group: Some("Example-Raws".into()),
            languages: vec!["English".into(), "French".into()],
            series: Some(ReleaseSeriesInfo {
                title_slug: "big-buck-bunny".into(),
                year: 2020,
                network: Some("C-SPAN".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let tags = handle_tags(&release, &settings).unwrap();
        assert_eq!(
            tags,
            vec![
                "sonarr",
                "big-buck-bunny",
                "Bluray-2160p",
                "English",
                "French",
                "Example-Raws",
                "2020",
                "Torznab",
                "C-SPAN"
            ]
        );

        let bad = FloodSettings {
            additional_tags: vec![9],
            ..Default::default()
        };
        assert!(handle_tags(&release, &bad).is_err());

        // Empty values are dropped.
        let settings = FloodSettings {
            additional_tags: vec![3, 6],
            tags: vec![],
            ..Default::default()
        };
        assert!(handle_tags(&RemoteRelease::default(), &settings)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn import_item_output_path() {
        let item = DownloadClientItem {
            output_path: Some("/downloads".into()),
            ..Default::default()
        };
        let single = apply_content_paths(&item, &["a.mkv".into()]).unwrap();
        assert_eq!(single.output_path.as_deref(), Some("/downloads/a.mkv"));
        let multi = apply_content_paths(&item, &["dir/a.mkv".into(), "dir/b.nfo".into()]).unwrap();
        assert_eq!(multi.output_path.as_deref(), Some("/downloads/dir"));
        let mixed = apply_content_paths(&item, &["a/a.mkv".into(), "b/b.nfo".into()]).unwrap();
        assert_eq!(mixed.output_path.as_deref(), Some("/downloads"));
        assert!(apply_content_paths(&item, &[]).is_err());
    }

    #[test]
    fn validates_settings() {
        assert!(FloodSettings::default().validate().is_ok());
        let bad = FloodSettings {
            post_import_tags: vec!["sonarr".into()],
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }
}
