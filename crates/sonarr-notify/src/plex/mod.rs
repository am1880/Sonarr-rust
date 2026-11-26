//! Plex Media Server library update notification, ported from upstream
//! `NzbDrone.Core/Notifications/Plex/Server`.
//!
//! The Plex.tv PIN OAuth flow (`RequestAction` `startOAuth` / `pollOAuth`
//! / `servers`) and the plex.tv `Ping` are not ported: the auth token is
//! entered directly in [`PlexServerSettings::auth_token`].
//!
//! Library updates go through a batching queue (upstream
//! `MediaServerUpdateQueue`): each event queues the series and immediately
//! processes the queue, so events arriving while a refresh is running are
//! folded into the next refresh.

mod proxy;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::os_path::{map_path, parent_dir, relative_path, OsPath};
use self::proxy::{PlexFailure, PlexSection, PlexSectionLocation, PlexServerProxy};
use crate::common::update_queue::MediaServerUpdateQueue;
use crate::common::{is_blank, is_valid_host, null_default, Validation};
use crate::{
    DownloadMessage, EpisodeDeleteMessage, ImportCompleteMessage, Notification, NotificationEvent,
    NotifyError, RenameMessage, SeriesAddMessage, SeriesDeleteMessage, SeriesInfo,
};

/// Settings of a Plex Media Server connection (upstream
/// `PlexServerSettings`), with upstream's stored JSON field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlexServerSettings {
    #[serde(deserialize_with = "null_default")]
    pub host: String,
    pub port: i32,
    pub use_ssl: bool,
    #[serde(deserialize_with = "null_default")]
    pub url_base: String,
    #[serde(deserialize_with = "null_default")]
    pub auth_token: String,
    #[serde(deserialize_with = "null_default")]
    pub sign_in: String,
    pub update_library: bool,
    #[serde(deserialize_with = "null_default")]
    pub map_from: String,
    #[serde(deserialize_with = "null_default")]
    pub map_to: String,
}

impl Default for PlexServerSettings {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 32400,
            use_ssl: false,
            url_base: String::new(),
            auth_token: String::new(),
            sign_in: "startOAuth".into(),
            update_library: true,
            map_from: String::new(),
            map_to: String::new(),
        }
    }
}

impl PlexServerSettings {
    /// Upstream `PlexServerSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(
            is_valid_host(&self.host),
            "Host",
            "must be valid Host without http://",
        );
        v.check(
            (1..=65535).contains(&self.port),
            "Port",
            "must be between 1 and 65535",
        );
        v.check(
            is_blank(&self.map_to) || !is_blank(&self.map_from),
            "MapFrom",
            "must not be empty",
        );
        v.check(
            is_blank(&self.map_from) || !is_blank(&self.map_to),
            "MapTo",
            "must not be empty",
        );
        v.finish()
    }

    fn identifier(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// A Plex Media Server version (`System.Version` with four parts).
type PlexVersion = (u64, u64, u64, u64);

/// Parses the leading `a.b.c.d` of a Plex version string such as
/// `1.20.0.12345-abcdef` (upstream regex `^(\d+[.-]){4}`).
pub(crate) fn parse_plex_version(raw: &str) -> Option<PlexVersion> {
    let mut parts = Vec::with_capacity(4);
    let mut rest = raw;
    for _ in 0..4 {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let (num, tail) = rest.split_at(digits);
        let sep = tail.chars().next()?;
        if sep != '.' && sep != '-' {
            return None;
        }
        parts.push(num.parse::<u64>().ok()?);
        rest = &tail[1..];
    }
    Some((parts[0], parts[1], parts[2], parts[3]))
}

const VERSION_CACHE_TTL: Duration = Duration::from_secs(2 * 60 * 60);

static VERSION_CACHE: LazyLock<Mutex<HashMap<String, (Instant, PlexVersion)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static UPDATE_QUEUE: LazyLock<MediaServerUpdateQueue<bool>> =
    LazyLock::new(MediaServerUpdateQueue::default);

/// Plex Media Server notification (upstream `PlexServer` +
/// `PlexServerService`).
#[derive(Debug, Clone)]
pub struct PlexServer {
    settings: PlexServerSettings,
    proxy: PlexServerProxy,
}

impl PlexServer {
    /// Creates the notification. `client_identifier` is Sonarr's
    /// `PlexClientIdentifier` config value (sent as
    /// `X-Plex-Client-Identifier`).
    pub fn new(
        settings: PlexServerSettings,
        client_identifier: impl Into<String>,
    ) -> Result<Self, NotifyError> {
        Ok(Self::with_client(
            settings,
            client_identifier,
            crate::common::http_client()?,
        ))
    }

    /// Like [`PlexServer::new`] with a caller-supplied HTTP client.
    pub fn with_client(
        settings: PlexServerSettings,
        client_identifier: impl Into<String>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            settings,
            proxy: PlexServerProxy {
                client,
                client_identifier: client_identifier.into(),
            },
        }
    }

    pub fn settings(&self) -> &PlexServerSettings {
        &self.settings
    }

    fn update_if_enabled(&self, series: &SeriesInfo) {
        if self.settings.update_library {
            tracing::debug!(
                "Scheduling library update for series {} {}",
                series.id,
                series.title
            );
            UPDATE_QUEUE.add(&self.settings.identifier(), series, false);
        }
    }

    /// Processes pending library updates for this server (upstream
    /// `ProcessQueue`); see [`Notification::process_queue`].
    async fn process_update_queue(&self) -> Result<(), NotifyError> {
        UPDATE_QUEUE
            .process(&self.settings.identifier(), |items| async move {
                if self.settings.update_library {
                    tracing::debug!("Performing library update for {} series", items.len());
                    let series: Vec<SeriesInfo> = items.into_iter().map(|i| i.series).collect();
                    self.update_library(&series).await?;
                }
                Ok(())
            })
            .await
    }

    /// Queues a library update; it runs on the next
    /// [`Notification::process_queue`], like upstream.
    fn queue_update(&self, series: &SeriesInfo) -> Result<(), NotifyError> {
        self.update_if_enabled(series);
        Ok(())
    }

    /// Updates the library for `series` (upstream
    /// `PlexServerService.UpdateLibrary`).
    pub async fn update_library(&self, series: &[SeriesInfo]) -> Result<(), NotifyError> {
        let result = self.update_library_inner(series).await;
        if let Err(e) = &result {
            tracing::warn!(
                "Failed to Update Plex host: {}: {}",
                self.settings.host,
                proxy_error_text(e)
            );
        }
        result.map_err(NotifyError::from)
    }

    async fn update_library_inner(&self, series: &[SeriesInfo]) -> Result<(), PlexFailure> {
        tracing::debug!("Sending Update Request to Plex Server");
        let started = Instant::now();

        let version = self.cached_version().await?;
        validate_version(version)?;

        let sections = self.proxy.get_tv_sections(&self.settings).await?;
        for s in series {
            self.update_sections(s, &sections).await?;
        }

        tracing::debug!(
            "Finished sending Update Request to Plex Server (took {} ms)",
            started.elapsed().as_millis()
        );
        Ok(())
    }

    async fn cached_version(&self) -> Result<PlexVersion, PlexFailure> {
        let key = self.settings.identifier();
        {
            let cache = VERSION_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((at, v)) = cache.get(&key) {
                if at.elapsed() < VERSION_CACHE_TTL {
                    return Ok(*v);
                }
            }
        }
        tracing::debug!("Getting version from Plex host: {}", self.settings.host);
        let raw = self.proxy.version(&self.settings).await?;
        let version = parse_plex_version(&raw).ok_or_else(|| {
            PlexFailure::Unexpected(NotifyError::Other(format!(
                "Unable to parse Plex Media Server version '{raw}'"
            )))
        })?;
        VERSION_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (Instant::now(), version));
        Ok(version)
    }

    async fn update_sections(
        &self,
        series: &SeriesInfo,
        sections: &[PlexSection],
    ) -> Result<(), PlexFailure> {
        // Upstream `GetBestRootFolderPath`: the configured root folder, else
        // the parent directory.
        let root_folder_path = series
            .root_folder_path
            .clone()
            .filter(|p| !is_blank(p))
            .unwrap_or_else(|| parent_dir(&series.path));
        let series_relative_path = relative_path(&root_folder_path, &series.path);

        let mapped_path = if is_blank(&self.settings.map_to) {
            OsPath::new(&root_folder_path)
        } else {
            let mapped = map_path(
                &root_folder_path,
                &self.settings.map_from,
                &self.settings.map_to,
            );
            tracing::trace!(
                "Mapping Path from {} to {} for partial scan",
                root_folder_path,
                mapped
            );
            OsPath::new(&mapped)
        };

        // Try to update every matching section location before falling back
        // to updating all section locations.
        let mut matched = false;
        for section in sections {
            if let Some(location) = section
                .locations
                .iter()
                .find(|l| OsPath::new(&l.path).path_equals(&mapped_path))
            {
                tracing::debug!("Updating matching section location, {}", location.path);
                self.update_section_path(&series_relative_path, section, location)
                    .await?;
                matched = true;
            }
        }

        if matched {
            return Ok(());
        }

        tracing::debug!("Unable to find matching section location, updating all TV sections");
        for section in sections {
            for location in &section.locations {
                self.update_section_path(&series_relative_path, section, location)
                    .await?;
            }
        }
        Ok(())
    }

    async fn update_section_path(
        &self,
        series_relative_path: &str,
        section: &PlexSection,
        location: &PlexSectionLocation,
    ) -> Result<(), PlexFailure> {
        let path = section_update_path(&location.path, series_relative_path);
        tracing::debug!("Updating section location, {}", location.path);
        self.proxy.update(section.id, &path, &self.settings).await
    }
}

/// The path to refresh within a section location (upstream
/// `UpdateSectionPath`).
pub(crate) fn section_update_path(location_path: &str, series_relative_path: &str) -> String {
    let separator = if location_path.contains('\\') {
        "\\"
    } else {
        "/"
    };
    let relative = series_relative_path.replace(['\\', '/'], separator);
    format!(
        "{}{}{}",
        location_path.trim_end_matches(separator),
        separator,
        relative
    )
}

fn validate_version(version: PlexVersion) -> Result<(), PlexFailure> {
    if ((1, 3, 0, 0)..(1, 3, 1, 0)).contains(&version) {
        return Err(PlexFailure::Plex {
            status: None,
            message: format!(
                "Found version {}.{}.{}.{}, upgrade to PMS 1.3.1 to fix library updating and then restart Sonarr",
                version.0, version.1, version.2, version.3
            ),
        });
    }
    Ok(())
}

fn proxy_error_text(f: &PlexFailure) -> String {
    match f {
        PlexFailure::Auth => "Unauthorized - AuthToken is invalid".into(),
        PlexFailure::Plex { message, .. } => message.clone(),
        PlexFailure::Unexpected(e) => e.to_string(),
    }
}

#[async_trait]
impl Notification for PlexServer {
    fn name(&self) -> &str {
        "Plex Media Server"
    }

    fn link(&self) -> &str {
        "https://www.plex.tv/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, error: &NotifyError) -> &'static str {
        match error {
            NotifyError::Auth(_) => "AuthToken",
            _ => "Host",
        }
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        matches!(
            event,
            NotificationEvent::Download
                | NotificationEvent::Upgrade
                | NotificationEvent::ImportComplete
                | NotificationEvent::Rename
                | NotificationEvent::SeriesAdd
                | NotificationEvent::SeriesDelete
                | NotificationEvent::EpisodeFileDelete
                | NotificationEvent::EpisodeFileDeleteForUpgrade
        )
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.queue_update(&message.series)
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.queue_update(&message.series)
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.queue_update(&message.series)
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.queue_update(&message.series)
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.queue_update(&message.series)
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        if message.deleted_files {
            self.queue_update(&message.series)
        } else {
            Ok(())
        }
    }

    async fn process_queue(&self) -> Result<(), NotifyError> {
        self.process_update_queue().await
    }

    /// Upstream `PlexServerService.Test`: lists the TV sections.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        VERSION_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.settings.identifier());

        match self.proxy.get_tv_sections(&self.settings).await {
            Ok(sections) if sections.is_empty() => Err(NotifyError::InvalidConfig(
                "At least one TV library is required".into(),
            )),
            Ok(_) => Ok(()),
            Err(PlexFailure::Auth) => {
                tracing::error!("Unable to connect to Plex Media Server: invalid auth token");
                Err(NotifyError::Auth("Authentication Token is invalid".into()))
            }
            Err(PlexFailure::Plex { message, .. }) => {
                Err(NotifyError::Other(format!("Unable to connect: {message}")))
            }
            Err(PlexFailure::Unexpected(e)) => {
                tracing::error!("Unable to connect to Plex Media Server: {e}");
                Err(NotifyError::Other(
                    "Unable to connect to Plex Media Server".into(),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(
            parse_plex_version("1.20.0.12345-abcdef"),
            Some((1, 20, 0, 12345))
        );
        assert_eq!(parse_plex_version("1.3.0.1-x"), Some((1, 3, 0, 1)));
        assert_eq!(parse_plex_version("1.2.3"), None);
        assert!(validate_version((1, 3, 0, 5)).is_err());
        assert!(validate_version((1, 3, 1, 0)).is_ok());
    }

    #[test]
    fn section_paths() {
        assert_eq!(section_update_path("/tv/", "Show"), "/tv/Show");
        assert_eq!(section_update_path("S:\\", "Show"), "S:\\Show");
        assert_eq!(section_update_path("C:\\TV", "a/b"), "C:\\TV\\a\\b");
    }

    #[test]
    fn settings_defaults_and_validation() {
        let s: PlexServerSettings = serde_json::from_str(
            r#"{"host":"localhost","port":32400,"useSsl":false,"urlBase":null,"authToken":"x","updateLibrary":true,"mapFrom":"/a"}"#,
        )
        .unwrap();
        assert_eq!(s.url_base, "");
        let err = s.validate().unwrap_err().to_string();
        assert!(err.contains("MapTo"), "{err}");
        let d = PlexServerSettings::default();
        assert_eq!(d.port, 32400);
        assert!(d.update_library);
    }
}
