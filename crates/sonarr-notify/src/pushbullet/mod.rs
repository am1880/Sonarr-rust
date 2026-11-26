//! Pushbullet notification, ported from upstream
//! `NzbDrone.Core/Notifications/PushBullet`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::{
    error_message, health_restored_message, is_blank, null_default, send, status_of, titles,
    Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};

const API_URL: &str = "https://api.pushbullet.com/v2";

/// Settings of a Pushbullet connection (upstream `PushBulletSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PushBulletSettings {
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    #[serde(deserialize_with = "null_default")]
    pub device_ids: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub channel_tags: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub sender_id: String,
}

impl PushBulletSettings {
    /// Upstream `PushBulletSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.api_key), "ApiKey", "must not be empty");
        v.finish()
    }
}

/// A Pushbullet device (upstream `PushBulletDevice`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct PushBulletDevice {
    #[serde(rename = "iden", deserialize_with = "null_default")]
    pub id: String,
    #[serde(deserialize_with = "null_default")]
    pub nickname: String,
    #[serde(deserialize_with = "null_default")]
    pub manufacturer: String,
    #[serde(deserialize_with = "null_default")]
    pub model: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DevicesResponse {
    #[serde(deserialize_with = "null_default")]
    devices: Vec<PushBulletDevice>,
}

/// Where a push goes.
enum Target<'a> {
    Channel(&'a str),
    Device(&'a str),
    AllDevices,
}

/// Pushbullet notification (provider name `"Pushbullet"`).
#[derive(Debug, Clone)]
pub struct PushBullet {
    settings: PushBulletSettings,
    client: reqwest::Client,
    api_url: String,
}

impl PushBullet {
    pub fn new(settings: PushBulletSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: PushBulletSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            api_url: API_URL.to_string(),
        }
    }

    /// Overrides the API base URL (default `https://api.pushbullet.com/v2`;
    /// tests).
    pub fn with_api_url(mut self, url: impl Into<String>) -> Self {
        self.api_url = url.into();
        self
    }

    pub fn settings(&self) -> &PushBulletSettings {
        &self.settings
    }

    async fn push(
        &self,
        title: &str,
        message: &str,
        target: &Target<'_>,
    ) -> Result<(), NotifyError> {
        let mut form: Vec<(&str, String)> = Vec::new();
        match target {
            Target::Channel(tag) if !is_blank(tag) => form.push(("channel_tag", tag.to_string())),
            Target::Device(id) if !is_blank(id) => match id.parse::<i64>() {
                Ok(n) => form.push(("device_id", n.to_string())),
                Err(_) => form.push(("device_iden", id.to_string())),
            },
            _ => {}
        }
        form.push(("type", "note".into()));
        form.push(("title", title.to_string()));
        form.push(("body", message.to_string()));
        if !is_blank(&self.settings.sender_id) {
            form.push(("source_device_iden", self.settings.sender_id.clone()));
        }

        let request = self
            .client
            .post(format!("{}/pushes", self.api_url))
            .basic_auth(&self.settings.api_key, Some(""))
            .form(&form);
        send(request).await.map(|_| ())
    }

    /// Upstream `PushBulletProxy.SendNotification`: to every channel tag,
    /// else every device id, else all devices. A 401 fails immediately;
    /// other HTTP failures are collected.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let s = &self.settings;
        let targets: Vec<Target<'_>> = if !s.channel_tags.is_empty() {
            s.channel_tags.iter().map(|t| Target::Channel(t)).collect()
        } else if !s.device_ids.is_empty() {
            s.device_ids.iter().map(|d| Target::Device(d)).collect()
        } else {
            vec![Target::AllDevices]
        };

        let mut error = false;
        for target in &targets {
            match self.push(title, message, target).await {
                Ok(()) => {}
                Err(e) if status_of(&e) == Some(401) => {
                    tracing::error!("Access token is invalid");
                    return Err(e);
                }
                Err(e) if status_of(&e).is_some() => {
                    let name = match target {
                        Target::Channel(t) | Target::Device(t) => t,
                        Target::AllDevices => "all devices",
                    };
                    tracing::error!(
                        "Unable to send test message to {}: {}",
                        name,
                        error_message(&e, "POST")
                    );
                    error = true;
                }
                // Transport failures are not caught upstream.
                Err(e) => return Err(e),
            }
        }

        if error {
            return Err(NotifyError::Other(
                "Unable to send PushBullet notifications to all channels or devices".into(),
            ));
        }
        Ok(())
    }

    /// Lists the account's devices (upstream `GetDevices`). A 401 is an
    /// error; other HTTP failures give an empty list.
    pub async fn get_devices(&self) -> Result<Vec<PushBulletDevice>, NotifyError> {
        let request = self
            .client
            .get(format!("{}/devices", self.api_url))
            .basic_auth(&self.settings.api_key, Some(""));
        match send(request).await {
            Ok(body) => Ok(serde_json::from_str::<DevicesResponse>(&body)
                .map_err(|e| NotifyError::Other(format!("Invalid response from Pushbullet: {e}")))?
                .devices),
            Err(e) if status_of(&e) == Some(401) => {
                tracing::error!("Access token is invalid");
                Err(NotifyError::Auth("Access token is invalid".into()))
            }
            Err(e) if status_of(&e).is_some() => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// Device select options (upstream `RequestAction("getDevices")`):
    /// `(id, nickname)` for named devices, sorted case-insensitively.
    pub async fn device_options(&self) -> Result<Vec<(String, String)>, NotifyError> {
        if is_blank(&self.settings.api_key) {
            return Ok(Vec::new());
        }
        let mut options: Vec<(String, String)> = self
            .get_devices()
            .await?
            .into_iter()
            .filter(|d| !is_blank(&d.nickname))
            .map(|d| (d.id, d.nickname))
            .collect();
        options.sort_by_key(|(_, name)| name.to_lowercase());
        Ok(options)
    }
}

#[async_trait]
impl Notification for PushBullet {
    fn name(&self) -> &str {
        "Pushbullet"
    }

    fn link(&self) -> &str {
        "https://www.pushbullet.com/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, _error: &NotifyError) -> &'static str {
        "ApiKey"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_GRABBED_BRANDED, &message.message)
            .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DOWNLOADED_BRANDED, &message.message)
            .await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::IMPORT_COMPLETE_BRANDED, &message.message)
            .await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DELETED, &message.message)
            .await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_ADDED, &message.message)
            .await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_DELETED, &message.message)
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

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::APPLICATION_UPDATE_BRANDED, &message.message)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(
            titles::MANUAL_INTERACTION_REQUIRED_BRANDED,
            &message.message,
        )
        .await
    }

    /// Upstream `PushBulletProxy.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        match self
            .send_notification(
                "Sonarr - Test Notification",
                "This is a test message from Sonarr",
            )
            .await
        {
            Ok(()) => Ok(()),
            Err(e) if status_of(&e) == Some(401) => {
                tracing::error!("API Key is invalid");
                Err(NotifyError::Auth("API Key is invalid".into()))
            }
            Err(e) => {
                let message = error_message(&e, "POST");
                tracing::error!("Unable to send test message: {}", message);
                Err(NotifyError::Other(format!(
                    "Unable to send test message: {message}"
                )))
            }
        }
    }
}
