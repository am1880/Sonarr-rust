//! Join notification, ported from upstream
//! `NzbDrone.Core/Notifications/Join`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::simple::unable_to_send_test_message;
use crate::common::{
    error_message, health_restored_message, null_default, send, titles, Validation,
    ValidationFailure,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};

const URL: &str = "https://joinjoaomgcd.appspot.com/_ah/api/messaging/v1/sendPush";
const ICON: &str = "https://cdn.rawgit.com/Sonarr/Sonarr/main/Logo/256.png";
const SMALL_ICON: &str = "https://cdn.rawgit.com/Sonarr/Sonarr/main/Logo/96-Outline-White.png";

/// Upstream `JoinPriority`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinPriority {
    Silent = -2,
    Quiet = -1,
    Normal = 0,
    High = 1,
    Emergency = 2,
}

/// Settings of a Join connection (upstream `JoinSettings`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JoinSettings {
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    /// Deprecated upstream (hidden unless set).
    #[serde(deserialize_with = "null_default")]
    pub device_ids: String,
    #[serde(deserialize_with = "null_default")]
    pub device_names: String,
    /// A [`JoinPriority`] value.
    pub priority: i32,
}

impl Default for JoinSettings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            device_ids: String::new(),
            device_names: String::new(),
            priority: JoinPriority::Normal as i32,
        }
    }
}

impl std::fmt::Debug for JoinSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinSettings")
            .field("api_key", &"<redacted>")
            .field("device_ids", &self.device_ids)
            .field("device_names", &self.device_names)
            .field("priority", &self.priority)
            .finish()
    }
}

impl JoinSettings {
    /// Upstream `JoinSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.not_empty(&self.api_key, "ApiKey");
        v.check(
            self.device_ids.trim().is_empty(),
            "DeviceIds",
            "Use Device Names instead",
        );
        v.finish()
    }
}

/// Upstream `JoinResponseModel`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JoinResponse {
    success: bool,
    #[serde(rename = "userAuthError")]
    user_auth_error: bool,
    #[serde(rename = "errorMessage")]
    error_message: Option<String>,
}

/// A failed Join push (upstream `JoinException` and subclasses).
#[derive(Debug, Clone, PartialEq, Eq)]
enum JoinFailure {
    Auth,
    InvalidDevice(String),
    Other(String),
}

/// Join notification.
#[derive(Debug, Clone)]
pub struct Join {
    settings: JoinSettings,
    client: reqwest::Client,
    url: String,
}

impl Join {
    pub fn new(settings: JoinSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: JoinSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            url: URL.to_string(),
        }
    }

    /// Overrides the endpoint (tests).
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    pub fn settings(&self) -> &JoinSettings {
        &self.settings
    }

    /// The query of a push (upstream `JoinProxy.SendNotification`).
    fn query<'a>(&'a self, title: &'a str, message: &'a str) -> Vec<(&'static str, String)> {
        let s = &self.settings;
        let mut query = Vec::new();
        if !s.device_names.trim().is_empty() {
            query.push(("deviceNames", s.device_names.clone()));
        } else if !s.device_ids.trim().is_empty() {
            query.push(("deviceIds", s.device_ids.clone()));
        } else {
            query.push(("deviceId", "group.all".to_string()));
        }
        query.push(("apikey", s.api_key.clone()));
        query.push(("title", title.to_string()));
        query.push(("text", message.to_string()));
        query.push(("icon", ICON.to_string()));
        query.push(("smallicon", SMALL_ICON.to_string()));
        query.push(("priority", s.priority.to_string()));
        query
    }

    async fn push(
        &self,
        title: &str,
        message: &str,
    ) -> Result<Result<(), JoinFailure>, NotifyError> {
        let body = send(
            self.client
                .get(&self.url)
                .query(&self.query(title, message)),
        )
        .await?;
        let res: JoinResponse = serde_json::from_str(&body)
            .map_err(|e| NotifyError::Other(format!("Invalid response from Join: {e}")))?;
        if res.success {
            return Ok(Ok(()));
        }
        if res.user_auth_error {
            return Ok(Err(JoinFailure::Auth));
        }
        Ok(Err(match res.error_message {
            // Upstream matches Join's error strings: there is no code.
            Some(m) if m == "No devices to send to" => JoinFailure::InvalidDevice(m),
            Some(m) if m == "No device to send message to" => JoinFailure::Auth,
            Some(m) => JoinFailure::Other(m),
            None => JoinFailure::Other("Unknown error. Join message failed to send.".into()),
        }))
    }

    fn failure_error(failure: JoinFailure) -> NotifyError {
        match failure {
            JoinFailure::Auth => NotifyError::Auth("Authentication failed.".into()),
            JoinFailure::InvalidDevice(m) | JoinFailure::Other(m) => NotifyError::Other(m),
        }
    }

    /// Upstream `JoinProxy.SendNotification(title, message, settings)`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        match self.push(title, message).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(failure)) => {
                tracing::error!("Unable to send Join message.");
                Err(Self::failure_error(failure))
            }
            Err(e) => Err(e),
        }
    }
}

#[async_trait]
impl Notification for Join {
    fn name(&self) -> &str {
        "Join"
    }

    fn link(&self) -> &str {
        "https://joaoapps.com/join/"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_GRABBED_BRANDED, &m.message)
            .await
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DOWNLOADED_BRANDED, &m.message)
            .await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::IMPORT_COMPLETE_BRANDED, &m.message)
            .await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DELETED_BRANDED, &m.message)
            .await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_ADDED_BRANDED, &m.message)
            .await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_DELETED_BRANDED, &m.message)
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

    /// Upstream `JoinProxy.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        let failure = match self
            .push("Test Notification", "This is a test message from Sonarr.")
            .await
        {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(JoinFailure::InvalidDevice(_))) => {
                tracing::error!("Unable to send test Join message. Invalid Device IDs supplied.");
                ValidationFailure::new("DeviceIds", "Device IDs appear invalid.")
            }
            Ok(Err(failure)) => {
                tracing::error!("Unable to send test Join message.");
                let e = Self::failure_error(failure);
                ValidationFailure::new(
                    "ApiKey",
                    unable_to_send_test_message(&error_message(&e, "GET")),
                )
            }
            Err(e) => {
                tracing::error!("Unable to send test Join message. Server connection failed.");
                ValidationFailure::new(
                    "ApiKey",
                    unable_to_send_test_message(&error_message(&e, "GET")),
                )
            }
        };
        Err(NotifyError::Validation(vec![failure]))
    }
}
