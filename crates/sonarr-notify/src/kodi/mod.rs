//! Kodi (XBMC) JSON-RPC notification and library update, ported from
//! upstream `NzbDrone.Core/Notifications/Xbmc`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::common::update_queue::MediaServerUpdateQueue;
use crate::common::{
    build_base_url, error_message, health_restored_message, is_blank, is_connect_error,
    is_valid_host, is_valid_url_base, null_default, send, titles, to_url_host, Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, RenameMessage, SeriesAddMessage, SeriesDeleteMessage, SeriesInfo,
};

const IMAGE_URL: &str = "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png";

/// Settings of a Kodi connection (upstream `XbmcSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct XbmcSettings {
    #[serde(deserialize_with = "null_default")]
    pub host: String,
    pub port: i32,
    pub use_ssl: bool,
    #[serde(deserialize_with = "null_default")]
    pub url_base: String,
    #[serde(deserialize_with = "null_default")]
    pub username: String,
    #[serde(deserialize_with = "null_default")]
    pub password: String,
    /// Seconds.
    pub display_time: i32,
    pub notify: bool,
    pub update_library: bool,
    pub clean_library: bool,
    pub always_update: bool,
}

impl Default for XbmcSettings {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 8080,
            use_ssl: false,
            url_base: "/jsonrpc".into(),
            username: String::new(),
            password: String::new(),
            display_time: 5,
            notify: false,
            update_library: false,
            clean_library: false,
            always_update: false,
        }
    }
}

impl XbmcSettings {
    /// Upstream `XbmcSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(
            is_valid_host(&self.host),
            "Host",
            "must be valid Host without http://",
        );
        v.check(
            self.display_time >= 2,
            "DisplayTime",
            "must be greater than or equal to '2'",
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
}

/// A Kodi TV show (`VideoLibrary.GetTvShows` result item).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct TvShow {
    #[serde(rename = "tvshowid")]
    pub tv_show_id: i64,
    #[serde(deserialize_with = "null_default")]
    pub label: String,
    #[serde(rename = "imdbnumber", deserialize_with = "null_default")]
    pub imdb_number: String,
    #[serde(deserialize_with = "null_default")]
    pub file: String,
}

/// An active Kodi player (`Player.GetActivePlayers` result item).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ActivePlayer {
    #[serde(rename = "playerid")]
    pub player_id: i64,
    #[serde(rename = "type", deserialize_with = "null_default")]
    pub kind: String,
}

/// Finds the Kodi path of `series` among `shows` by TVDB id (Kodi's
/// `imdbnumber`) or title (upstream `XbmcService.GetSeriesPath`).
pub fn find_series_path(shows: &[TvShow], series: &SeriesInfo) -> Option<String> {
    shows
        .iter()
        .find(|s| {
            let tvdb_id = s.imdb_number.trim().parse::<i32>().unwrap_or(0);
            tvdb_id == series.tvdb_id || s.label == series.title
        })
        .map(|s| s.file.clone())
}

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Upstream `CreateNextId`: an 8 character id.
fn next_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or_default();
    let n = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = (u64::from(nanos) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15)) as u32;
    format!("{mixed:08x}")
}

static UPDATE_QUEUE: LazyLock<MediaServerUpdateQueue<bool>> =
    LazyLock::new(MediaServerUpdateQueue::default);

/// Kodi notification (upstream `Xbmc`).
#[derive(Debug, Clone)]
pub struct Xbmc {
    settings: XbmcSettings,
    client: reqwest::Client,
}

impl Xbmc {
    pub fn new(settings: XbmcSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: XbmcSettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &XbmcSettings {
        &self.settings
    }

    /// Sends a JSON-RPC call and returns the raw response (upstream
    /// `XbmcJsonApiProxy.ProcessRequest`).
    async fn process_request(&self, method: &str, params: Value) -> Result<String, NotifyError> {
        let s = &self.settings;
        let url = build_base_url(s.use_ssl, &s.host, s.port, &s.url_base);
        let body = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": next_id(),
        });
        let mut request = self
            .client
            .post(url)
            .header(
                reqwest::header::ACCEPT,
                "application/json-rpc, application/json",
            )
            .json(&body);
        if !is_blank(&s.username) {
            request = request.basic_auth(&s.username, Some(&s.password));
        }
        let response = send(request).await?;
        tracing::trace!("Response: {}", response);
        check_for_error(&response)?;
        Ok(response)
    }

    /// `JSONRPC.Version` (raw response).
    pub async fn get_json_version(&self) -> Result<String, NotifyError> {
        self.process_request("JSONRPC.Version", json!([])).await
    }

    /// `GUI.ShowNotification`.
    pub async fn notify(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        self.process_request(
            "GUI.ShowNotification",
            json!([
                title,
                message,
                IMAGE_URL,
                self.settings.display_time.saturating_mul(1000)
            ]),
        )
        .await?;
        Ok(())
    }

    /// `VideoLibrary.Scan`, for `path` or the whole library. Returns the
    /// `result` string (`"OK"` on success).
    pub async fn update_library_path(&self, path: Option<&str>) -> Result<String, NotifyError> {
        let params = match path {
            Some(p) => json!([p]),
            None => json!([]),
        };
        let response = self.process_request("VideoLibrary.Scan", params).await?;
        let json: Value = parse(&response)?;
        Ok(json
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    /// `VideoLibrary.Clean`.
    pub async fn clean_library(&self) -> Result<(), NotifyError> {
        self.process_request("VideoLibrary.Clean", json!([]))
            .await?;
        Ok(())
    }

    /// `Player.GetActivePlayers`.
    pub async fn get_active_players(&self) -> Result<Vec<ActivePlayer>, NotifyError> {
        let response = self
            .process_request("Player.GetActivePlayers", json!([]))
            .await?;
        let json = parse(&response)?;
        Ok(json
            .get("result")
            .cloned()
            .and_then(|r| serde_json::from_value(r).ok())
            .unwrap_or_default())
    }

    /// `VideoLibrary.GetTvShows` with `file` and `imdbnumber`.
    pub async fn get_series(&self) -> Result<Vec<TvShow>, NotifyError> {
        let response = self
            .process_request("VideoLibrary.GetTvShows", json!([["file", "imdbnumber"]]))
            .await?;
        let json = parse(&response)?;
        Ok(json
            .get("result")
            .and_then(|r| r.get("tvshows"))
            .cloned()
            .and_then(|r| serde_json::from_value(r).ok())
            .unwrap_or_default())
    }

    async fn check_if_video_player_open(&self) -> Result<bool, NotifyError> {
        if self.settings.always_update {
            return Ok(false);
        }
        tracing::debug!(
            "Determining if there are any active players on Kodi host: {}",
            self.settings.address()
        );
        let players = self.get_active_players().await?;
        Ok(players.iter().any(|p| p.kind == "video"))
    }

    /// Updates the library for `series` unless a video is playing
    /// (upstream `XbmcService.Update`). Scan failures are logged, not
    /// returned.
    pub async fn update(&self, series: &SeriesInfo) -> Result<(), NotifyError> {
        if self.check_if_video_player_open().await? {
            tracing::debug!("Video is currently playing, skipping library update");
            return Ok(());
        }
        if let Err(e) = self.update_series_library(series).await {
            tracing::debug!("{}", error_message(&e, "POST"));
        }
        Ok(())
    }

    async fn update_series_library(&self, series: &SeriesInfo) -> Result<(), NotifyError> {
        let shows = self.get_series().await?;
        let series_path = if shows.is_empty() {
            tracing::debug!("No TV shows returned from Kodi");
            None
        } else {
            find_series_path(&shows, series)
        };
        match &series_path {
            Some(path) => tracing::debug!(
                "Updating series {} (Kodi path: {}) on Kodi host: {}",
                series.title,
                path,
                self.settings.address()
            ),
            None => tracing::debug!(
                "Series {} doesn't exist on Kodi host: {}, Updating Entire Library",
                series.title,
                self.settings.address()
            ),
        }
        let response = self.update_library_path(series_path.as_deref()).await?;
        if !response.eq_ignore_ascii_case("OK") {
            tracing::debug!("Failed to update library for: {}", self.settings.address());
        }
        Ok(())
    }

    /// Cleans the library unless a video is playing (upstream
    /// `XbmcService.Clean`).
    pub async fn clean(&self) -> Result<(), NotifyError> {
        if self.check_if_video_player_open().await? {
            tracing::debug!("Video is currently playing, skipping library clean");
            return Ok(());
        }
        self.clean_library().await
    }

    fn log_connect_error(&self) {
        tracing::debug!(
            "Unable to connect to Kodi Host: {}:{}",
            self.settings.host,
            self.settings.port
        );
    }

    async fn notify_if_enabled(&self, header: &str, message: &str) -> Result<(), NotifyError> {
        if !self.settings.notify {
            return Ok(());
        }
        match self.notify(header, message).await {
            Err(e) if is_connect_error(&e) => {
                self.log_connect_error();
                Ok(())
            }
            other => other,
        }
    }

    fn identifier(&self) -> String {
        format!("{}:{}", self.settings.host, self.settings.port)
    }

    async fn update_and_clean(&self, series: &SeriesInfo, clean: bool) -> Result<(), NotifyError> {
        if self.settings.update_library || self.settings.clean_library {
            tracing::debug!(
                "Scheduling library update for series {} {}",
                series.id,
                series.title
            );
            UPDATE_QUEUE.add(&self.identifier(), series, clean);
        }
        // Runs on the next `process_queue`, like upstream.
        Ok(())
    }

    /// Processes pending library updates (upstream `ProcessQueue`); see
    /// [`Notification::process_queue`].
    async fn process_update_queue(&self) -> Result<(), NotifyError> {
        UPDATE_QUEUE
            .process(&self.identifier(), |items| async move {
                tracing::debug!("Performing library update for {} series", items.len());
                for item in items {
                    let result = async {
                        if self.settings.update_library {
                            self.update(&item.series).await?;
                        }
                        if item.info.contains(&true) && self.settings.clean_library {
                            self.clean().await?;
                        }
                        Ok::<(), NotifyError>(())
                    }
                    .await;
                    match result {
                        Err(e) if is_connect_error(&e) => self.log_connect_error(),
                        other => other?,
                    }
                }
                Ok(())
            })
            .await
    }
}

fn parse(response: &str) -> Result<Value, NotifyError> {
    serde_json::from_str(response)
        .map_err(|e| NotifyError::Other(format!("Invalid response from XBMC: {e}")))
}

/// Upstream `XbmcJsonApiProxy.CheckForError`.
fn check_for_error(response: &str) -> Result<(), NotifyError> {
    if response.trim().is_empty() {
        return Err(NotifyError::Other(
            "Invalid response from XBMC, the response is not valid JSON".into(),
        ));
    }
    if response.starts_with("{\"error\"") {
        let json = parse(response)?;
        let error = json.get("error");
        let field = |name: &str| match error.and_then(|e| e.get(name)) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        };
        return Err(NotifyError::Other(format!(
            "XBMC Json Error. Code = {}, Message: {}",
            field("code"),
            field("message")
        )));
    }
    Ok(())
}

#[async_trait]
impl Notification for Xbmc {
    fn name(&self) -> &str {
        "Kodi"
    }

    fn link(&self) -> &str {
        "https://kodi.tv/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, _error: &NotifyError) -> &'static str {
        "Host"
    }

    fn supports(&self, _event: NotificationEvent) -> bool {
        true
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled("Sonarr - Grabbed", &message.message)
            .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled("Sonarr - Downloaded", &message.message)
            .await?;
        self.update_and_clean(&message.series, message.is_upgrade())
            .await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled("Sonarr - Imported", &message.message)
            .await?;
        self.update_and_clean(&message.series, true).await
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.update_and_clean(&message.series, true).await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.notify_if_enabled("Sonarr - Deleted", &message.message)
            .await?;
        self.update_and_clean(&message.series, true).await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.notify_if_enabled("Sonarr - Added", &message.message)
            .await?;
        self.update_and_clean(&message.series, true).await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        if !message.deleted_files {
            return Ok(());
        }
        self.notify_if_enabled("Sonarr - Deleted", &message.message)
            .await?;
        self.update_and_clean(&message.series, true).await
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

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.notify_if_enabled(titles::MANUAL_INTERACTION_REQUIRED, &message.message)
            .await
    }

    /// Upstream `XbmcService.Test`: always sends a GUI notification.
    async fn process_queue(&self) -> Result<(), NotifyError> {
        self.process_update_queue().await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        self.notify(
            "Test Notification",
            "Success! Kodi has been successfully configured!",
        )
        .await
        .map_err(|e| {
            let message = error_message(&e, "POST");
            tracing::error!("Unable to send test message: {}", message);
            NotifyError::Other(format!("Unable to send test message: {message}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_eight_chars() {
        let a = next_id();
        let b = next_id();
        assert_eq!(a.len(), 8);
        assert_ne!(a, b);
    }

    #[test]
    fn json_errors() {
        let err = check_for_error(
            r#"{"error":{"code":-32601,"message":"Method not found."},"id":"1","jsonrpc":"2.0"}"#,
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "XBMC Json Error. Code = -32601, Message: Method not found."
        );
        assert!(check_for_error("").is_err());
        assert!(check_for_error(r#"{"id":"1","result":"OK"}"#).is_ok());
    }
}
