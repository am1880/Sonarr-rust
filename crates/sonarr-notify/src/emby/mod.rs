//! Emby / Jellyfin notification and library update, ported from upstream
//! `NzbDrone.Core/Notifications/MediaBrowser`.

use std::sync::LazyLock;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::common::os_path::map_path;
use crate::common::update_queue::MediaServerUpdateQueue;
use crate::common::{
    error_message, health_restored_message, is_blank, is_valid_host, is_valid_url_base,
    null_default, send, status_of, titles, to_url_host, Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, Notification, NotificationEvent, NotifyError, RenameMessage,
    SeriesAddMessage, SeriesDeleteMessage, SeriesInfo,
};

const IMAGE_URL: &str = "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png";

const CREATED: &str = "Created";
const DELETED: &str = "Deleted";
const MODIFIED: &str = "Modified";

/// Settings of an Emby / Jellyfin connection (upstream
/// `MediaBrowserSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaBrowserSettings {
    #[serde(deserialize_with = "null_default")]
    pub host: String,
    pub port: i32,
    pub use_ssl: bool,
    #[serde(deserialize_with = "null_default")]
    pub url_base: String,
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    pub notify: bool,
    pub update_library: bool,
    #[serde(deserialize_with = "null_default")]
    pub map_from: String,
    #[serde(deserialize_with = "null_default")]
    pub map_to: String,
}

impl Default for MediaBrowserSettings {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 8096,
            use_ssl: false,
            url_base: String::new(),
            api_key: String::new(),
            notify: false,
            update_library: true,
            map_from: String::new(),
            map_to: String::new(),
        }
    }
}

impl MediaBrowserSettings {
    /// Upstream `MediaBrowserSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(
            is_valid_host(&self.host),
            "Host",
            "must be valid Host without http://",
        );
        v.check(!is_blank(&self.api_key), "ApiKey", "must not be empty");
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
        v.check(
            is_valid_url_base(&self.url_base),
            "UrlBase",
            "Must be a valid URL path (ie: '/sonarr')",
        );
        v.finish()
    }

    /// Upstream `Address`: `host:port[urlBase]`.
    pub fn address(&self) -> String {
        format!("{}:{}{}", to_url_host(&self.host), self.port, self.url_base)
    }

    fn base_url(&self) -> String {
        let scheme = if self.use_ssl { "https" } else { "http" };
        format!("{scheme}://{}", self.address())
    }
}

/// How well an Emby item matches a series (upstream
/// `MediaBrowserMatchQuality`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchQuality {
    Id,
    Name,
    None,
}

fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let obj = value.as_object()?;
    obj.get(key).or_else(|| {
        obj.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    })
}

fn as_int(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().unwrap_or_default(),
        Some(Value::String(s)) => s.trim().parse().unwrap_or_default(),
        _ => 0,
    }
}

fn match_quality(item: &Value, series: &SeriesInfo) -> MatchQuality {
    if let Some(ids) = get(item, "ProviderIds").filter(|v| v.is_object()) {
        let tvdb = as_int(get(ids, "Tvdb"));
        if tvdb != 0 && tvdb == i64::from(series.tvdb_id) {
            return MatchQuality::Id;
        }
        if let Some(imdb) = get(ids, "Imdb").and_then(Value::as_str) {
            if series.imdb_id.as_deref() == Some(imdb) {
                return MatchQuality::Id;
            }
        }
        let tvmaze = as_int(get(ids, "TvMaze"));
        if tvmaze != 0 && tvmaze == i64::from(series.tv_maze_id) {
            return MatchQuality::Id;
        }
        let tmdb = as_int(get(ids, "Tmdb"));
        if tmdb != 0 && tmdb == i64::from(series.tmdb_id) {
            return MatchQuality::Id;
        }
        let tvrage = as_int(get(ids, "TvRage"));
        if tvrage != 0 && tvrage == i64::from(series.tv_rage_id) {
            return MatchQuality::Id;
        }
    }
    if get(item, "Name").and_then(Value::as_str) == Some(series.title.as_str()) {
        return MatchQuality::Name;
    }
    MatchQuality::None
}

/// Picks the paths of the best-matching items (upstream `GetPaths`
/// grouping): all items of the best match quality, none if nothing
/// matches.
pub(crate) fn best_matching_paths(items: &[Value], series: &SeriesInfo) -> Vec<String> {
    let Some(best) = items.iter().map(|i| match_quality(i, series)).min() else {
        return Vec::new();
    };
    if best == MatchQuality::None {
        tracing::trace!("Could not find series by name");
        return Vec::new();
    }
    let mut paths = Vec::new();
    for item in items.iter().filter(|i| match_quality(i, series) == best) {
        if let Some(path) = get(item, "Path").and_then(Value::as_str) {
            if !paths.iter().any(|p| p == path) {
                paths.push(path.to_string());
            }
        }
    }
    paths
}

static UPDATE_QUEUE: LazyLock<MediaBrowserQueue> = LazyLock::new(MediaBrowserQueue::default);

type MediaBrowserQueue = MediaServerUpdateQueue<&'static str>;

/// Emby / Jellyfin notification (upstream `MediaBrowser`, provider name
/// `"Emby / Jellyfin"`).
#[derive(Debug, Clone)]
pub struct MediaBrowser {
    settings: MediaBrowserSettings,
    client: reqwest::Client,
}

impl MediaBrowser {
    pub fn new(settings: MediaBrowserSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: MediaBrowserSettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &MediaBrowserSettings {
        &self.settings
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.settings.base_url(), path);
        self.client
            .request(method, url)
            .header("X-MediaBrowser-Token", &self.settings.api_key)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("MediaBrowser Token=\"{}\"", self.settings.api_key),
            )
    }

    /// Sends an admin notification (upstream `MediaBrowserProxy.Notify`).
    pub async fn notify(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let body = json!({
            "name": title,
            "description": message,
            "imageUrl": IMAGE_URL,
        });
        send(
            self.request(reqwest::Method::POST, "/Notifications/Admin")
                .json(&body),
        )
        .await?;
        Ok(())
    }

    async fn test_connection(&self) -> Result<(), NotifyError> {
        let body = send(self.request(reqwest::Method::GET, "/System/Configuration")).await?;
        tracing::trace!("Response: {}", body);
        Ok(())
    }

    async fn get_paths(&self, series: &SeriesInfo) -> Result<Vec<String>, NotifyError> {
        let request = self.request(reqwest::Method::GET, "/Items").query(&[
            ("recursive", "true"),
            ("includeItemTypes", "Series"),
            ("fields", "Path,ProviderIds"),
            ("years", &series.year.to_string()),
        ]);
        let body = send(request).await?;
        let json: Value = serde_json::from_str(&body)
            .map_err(|e| NotifyError::Other(format!("Invalid response from Emby/Jellyfin: {e}")))?;
        let items = get(&json, "Items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let paths = best_matching_paths(&items, series);
        if !paths.is_empty() {
            tracing::trace!("Found series by name/id: {}", paths.join(" "));
        }
        Ok(paths)
    }

    async fn update_path(&self, path: &str, update_type: Option<&str>) -> Result<(), NotifyError> {
        let mut update = serde_json::Map::new();
        update.insert("path".into(), Value::String(path.to_string()));
        if let Some(t) = update_type {
            update.insert("updateType".into(), Value::String(t.to_string()));
        }
        let body = json!({ "updates": [Value::Object(update)] });
        send(
            self.request(reqwest::Method::POST, "/Library/Media/Updated")
                .json(&body),
        )
        .await?;
        Ok(())
    }

    /// Updates the library for `series` (upstream
    /// `MediaBrowserService.Update`). `update_type` is `Created`,
    /// `Modified`, `Deleted` or `None` to let the server decide.
    pub async fn update(
        &self,
        series: &SeriesInfo,
        update_type: Option<&str>,
    ) -> Result<(), NotifyError> {
        let mut paths = self.get_paths(series).await?;
        let mapped = map_path(&series.path, &self.settings.map_from, &self.settings.map_to);
        if !paths.contains(&mapped) {
            paths.push(mapped);
        }
        for path in &paths {
            self.update_path(path, update_type).await?;
        }
        Ok(())
    }

    async fn notify_if_enabled(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        if self.settings.notify {
            self.notify(title, message).await
        } else {
            Ok(())
        }
    }

    fn identifier(&self) -> String {
        format!("{}:{}", self.settings.host, self.settings.port)
    }

    async fn update_if_enabled(
        &self,
        series: &SeriesInfo,
        update_type: &'static str,
    ) -> Result<(), NotifyError> {
        if self.settings.update_library {
            tracing::debug!(
                "Scheduling library update for series {} {}",
                series.id,
                series.title
            );
            UPDATE_QUEUE.add(&self.identifier(), series, update_type);
        }
        // Runs on the next `process_queue`, like upstream.
        Ok(())
    }

    /// Processes pending library updates (upstream `ProcessQueue`); see
    /// [`Notification::process_queue`].
    async fn process_update_queue(&self) -> Result<(), NotifyError> {
        UPDATE_QUEUE
            .process(&self.identifier(), |items| async move {
                if self.settings.update_library {
                    tracing::debug!("Performing library update for {} series", items.len());
                    for item in items {
                        // If there is only one update type for the series use
                        // that, otherwise send none and let Emby decide.
                        let update_type = match item.info.as_slice() {
                            [single] => Some(*single),
                            _ => None,
                        };
                        self.update(&item.series, update_type).await?;
                    }
                }
                Ok(())
            })
            .await
    }
}

#[async_trait]
impl Notification for MediaBrowser {
    fn name(&self) -> &str {
        "Emby / Jellyfin"
    }

    fn link(&self) -> &str {
        "https://emby.media/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, error: &NotifyError) -> &'static str {
        match error {
            NotifyError::Auth(_) => "ApiKey",
            NotifyError::InvalidConfig(m) if m.contains("Send Notifications") => "Notify",
            _ => "Host",
        }
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::ManualInteractionRequired)
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::EPISODE_GRABBED_BRANDED, &message.message)
            .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::EPISODE_DOWNLOADED_BRANDED, &message.message)
            .await?;
        self.update_if_enabled(&message.series, CREATED).await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::IMPORT_COMPLETE_BRANDED, &message.message)
            .await?;
        self.update_if_enabled(&message.series, CREATED).await
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.update_if_enabled(&message.series, MODIFIED).await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::EPISODE_DELETED_BRANDED, &message.message)
            .await?;
        self.update_if_enabled(&message.series, DELETED).await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::SERIES_ADDED_BRANDED, &message.message)
            .await?;
        self.update_if_enabled(&message.series, CREATED).await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::SERIES_DELETED_BRANDED, &message.message)
            .await?;
        self.update_if_enabled(&message.series, DELETED).await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::HEALTH_ISSUE_BRANDED, &check.message)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.notify_if_enabled(
            titles::HEALTH_RESTORED_BRANDED,
            &health_restored_message(&previous_check.message),
        )
        .await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::APPLICATION_UPDATE_BRANDED, &message.message)
            .await
    }

    /// Upstream `MediaBrowserService.Test`.
    async fn process_queue(&self) -> Result<(), NotifyError> {
        self.process_update_queue().await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        tracing::debug!(
            "Testing connection to Emby/Jellyfin : {}",
            self.settings.address()
        );
        if let Err(e) = self.test_connection().await {
            if status_of(&e) == Some(401) {
                return Err(NotifyError::Auth("API Key is invalid".into()));
            }
            tracing::error!("Unable to send test message: {}", error_message(&e, "GET"));
            return Err(NotifyError::Other(format!(
                "Unable to send test message: {}",
                error_message(&e, "GET")
            )));
        }

        if self.settings.notify {
            if let Err(e) = self
                .notify(
                    "Test from Sonarr",
                    "Success! MediaBrowser has been successfully configured!",
                )
                .await
            {
                if status_of(&e) == Some(404) {
                    return Err(NotifyError::InvalidConfig(
                        "Unable to send notification to Emby. If you're using Jellyfin disable 'Send Notifications'"
                            .into(),
                    ));
                }
                return Err(e);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_prefers_ids_over_names() {
        let series = SeriesInfo {
            title: "Show".into(),
            tvdb_id: 5,
            ..Default::default()
        };
        let items = vec![
            json!({"Name": "Show", "Path": "/by-name"}),
            json!({"Name": "Other", "Path": "/by-id", "ProviderIds": {"Tvdb": "5"}}),
            json!({"Name": "Nope", "Path": "/none"}),
        ];
        assert_eq!(best_matching_paths(&items, &series), vec!["/by-id"]);
        assert_eq!(
            best_matching_paths(&items[..1], &series),
            vec!["/by-name".to_string()]
        );
        assert!(best_matching_paths(&items[2..], &series).is_empty());
        assert!(best_matching_paths(&[], &series).is_empty());
    }

    #[test]
    fn matches_tv_rage_ids() {
        let series = SeriesInfo {
            title: "Show".into(),
            tv_rage_id: 77,
            ..Default::default()
        };
        let items = vec![
            json!({"Name": "Show", "Path": "/by-name"}),
            json!({"Name": "X", "Path": "/by-rage", "ProviderIds": {"TvRage": 77}}),
        ];
        assert_eq!(best_matching_paths(&items, &series), vec!["/by-rage"]);
    }
}
