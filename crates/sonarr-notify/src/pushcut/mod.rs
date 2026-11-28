//! Pushcut notification, ported from upstream
//! `NzbDrone.Core/Notifications/Pushcut`.

use async_trait::async_trait;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};

use crate::common::{
    error_message, health_restored_message, null_default, send, titles, Validation,
    ValidationFailure,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};

const BASE_URL: &str = "https://api.pushcut.io/v1/notifications";

/// Settings of a Pushcut connection (upstream `PushcutSettings`).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PushcutSettings {
    #[serde(deserialize_with = "null_default")]
    pub notification_name: String,
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    pub time_sensitive: bool,
}

impl std::fmt::Debug for PushcutSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushcutSettings")
            .field("notification_name", &self.notification_name)
            .field("api_key", &"<redacted>")
            .field("time_sensitive", &self.time_sensitive)
            .finish()
    }
}

impl PushcutSettings {
    /// Upstream `PushcutSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.not_empty(&self.api_key, "ApiKey");
        v.not_empty(&self.notification_name, "NotificationName");
        v.finish()
    }
}

/// Upstream `PushcutPayload` (serialised with Newtonsoft, camelCase).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PushcutPayload<'a> {
    title: &'a str,
    text: &'a str,
    is_time_sensitive: bool,
}

/// Upstream `PushcutResponse`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PushcutResponse {
    error: Option<String>,
}

/// Pushcut notification.
#[derive(Debug, Clone)]
pub struct Pushcut {
    settings: PushcutSettings,
    client: reqwest::Client,
    base_url: String,
}

impl Pushcut {
    pub fn new(settings: PushcutSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: PushcutSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            base_url: BASE_URL.to_string(),
        }
    }

    /// Overrides the API base (tests); the notification name is appended.
    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into();
        self
    }

    pub fn settings(&self) -> &PushcutSettings {
        &self.settings
    }

    async fn post(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let url = format!(
            "{}/{}",
            self.base_url.trim_end_matches('/'),
            urlencoding_segment(&self.settings.notification_name)
        );
        let payload = PushcutPayload {
            title,
            text: message,
            is_time_sensitive: self.settings.time_sensitive,
        };
        let body = serde_json::to_vec(&payload).map_err(|e| NotifyError::Other(e.to_string()))?;
        send(
            self.client
                .post(url)
                .header("API-Key", &self.settings.api_key)
                .header(ACCEPT, "application/json")
                .header(CONTENT_TYPE, "application/json")
                .body(body),
        )
        .await
        .map(|_| ())
    }

    /// Upstream `PushcutProxy.SendNotification`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        self.post(title, message).await.map_err(|e| {
            if let NotifyError::HttpStatus { .. } = e {
                let message = error_message(&e, "POST");
                tracing::error!("Unable to send Pushcut notification: {message}");
            }
            e
        })
    }
}

/// Percent-encodes a URL path segment (upstream `SetSegment` escapes the
/// value as a path segment).
fn urlencoding_segment(segment: &str) -> String {
    let mut out = String::new();
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// .NET `HttpStatusCode.ToString()` for a status (the enum member name).
fn status_name(status: u16) -> String {
    reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .map(|r| r.chars().filter(|c| c.is_ascii_alphanumeric()).collect())
        .unwrap_or_else(|| status.to_string())
}

#[async_trait]
impl Notification for Pushcut {
    fn name(&self) -> &str {
        "Pushcut"
    }

    fn link(&self) -> &str {
        "https://www.pushcut.io"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_GRABBED, &m.message)
            .await
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DOWNLOADED, &m.message)
            .await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::IMPORT_COMPLETE, &m.message)
            .await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DELETED, &m.message)
            .await
    }

    /// Upstream sends `"{title} added to library"`, not the message.
    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_notification(
            titles::SERIES_ADDED,
            &format!("{} added to library", m.series.title),
        )
        .await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_DELETED, &m.message)
            .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(titles::HEALTH_ISSUE_BRANDED, &check.message)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(
            titles::HEALTH_RESTORED_BRANDED,
            &health_restored_message(&previous_check.message),
        )
        .await
    }

    async fn on_application_update(&self, m: &ApplicationUpdateMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::APPLICATION_UPDATE_BRANDED, &m.message)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::MANUAL_INTERACTION_REQUIRED_BRANDED, &m.message)
            .await
    }

    /// Upstream `PushcutProxy.Test`: HTTP failures become field failures;
    /// anything else (no response at all) propagates.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        let err = match self
            .send_notification(
                "Sonarr Test Title",
                "Success! You have properly configured your Pushcut notification settings.",
            )
            .await
        {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        let NotifyError::HttpStatus { status, message } = &err else {
            return Err(err);
        };
        let exception = format!(
            "Unable to send Pushcut notification: {}",
            error_message(&err, "POST")
        );
        let failure = if *status == 403 {
            tracing::error!("API Key is invalid: {exception}");
            ValidationFailure::new("API Key", format!("API Key is invalid: {exception}"))
        } else if !message.trim().is_empty() {
            let response: PushcutResponse = serde_json::from_str(message).unwrap_or_default();
            let error = response.error.unwrap_or_default();
            tracing::error!("Unable to send test notification. Response from Pushcut: {error}");
            ValidationFailure::new(
                "Url",
                format!("Unable to send test message. Response from API: {error}"),
            )
        } else {
            tracing::error!(
                "Unable to connect to Pushcut API. Server connection failed: ({}) {exception}",
                status_name(*status)
            );
            ValidationFailure::new(
                "Host",
                format!(
                    "Unable to connect to {{service}} API. Server connection failed: ({}) {exception}",
                    status_name(*status)
                ),
            )
        };
        Err(NotifyError::Validation(vec![failure]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(urlencoding_segment("My Notif/1"), "My%20Notif%2F1");
        assert_eq!(status_name(500), "InternalServerError");
        assert_eq!(status_name(404), "NotFound");
    }
}
