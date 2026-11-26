//! Notifiarr notification, ported from upstream
//! `NzbDrone.Core/Notifications/Notifiarr`. Like upstream (`Notifiarr :
//! WebhookBase`), Notifiarr receives the webhook payloads built by
//! [`WebhookPayloadBuilder`].

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::{error_message, is_blank, null_default, send, status_of, Validation};
use crate::webhook::WebhookPayloadBuilder;
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, RenameMessage, SeriesAddMessage, SeriesDeleteMessage,
};

const URL: &str = "https://notifiarr.com/api/v1/notification/sonarr";

/// Settings of a Notifiarr connection (upstream `NotifiarrSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifiarrSettings {
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
}

impl NotifiarrSettings {
    /// Upstream `NotifiarrSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.api_key), "ApiKey", "must not be empty");
        v.finish()
    }
}

/// Notifiarr notification.
#[derive(Debug, Clone)]
pub struct Notifiarr {
    settings: NotifiarrSettings,
    builder: WebhookPayloadBuilder,
    client: reqwest::Client,
    url: String,
}

impl Notifiarr {
    /// `builder` carries the instance name and application URL.
    pub fn new(
        settings: NotifiarrSettings,
        builder: WebhookPayloadBuilder,
    ) -> Result<Self, NotifyError> {
        Ok(Self::with_client(
            settings,
            builder,
            crate::common::http_client()?,
        ))
    }

    pub fn with_client(
        settings: NotifiarrSettings,
        builder: WebhookPayloadBuilder,
        client: reqwest::Client,
    ) -> Self {
        Self {
            settings,
            builder,
            client,
            url: URL.to_string(),
        }
    }

    /// Overrides the endpoint (tests).
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    pub fn settings(&self) -> &NotifiarrSettings {
        &self.settings
    }

    pub fn payload_builder(&self) -> &WebhookPayloadBuilder {
        &self.builder
    }

    /// Upstream `NotifiarrProxy.SendNotification`, including its status
    /// mapping (a 400 is logged and treated as success).
    pub async fn send_payload<T: Serialize + ?Sized>(
        &self,
        payload: &T,
    ) -> Result<(), NotifyError> {
        let request = self
            .client
            .post(&self.url)
            .header(reqwest::header::ACCEPT, "application/json")
            .header("X-API-Key", &self.settings.api_key)
            .json(payload);
        let Err(e) = send(request).await else {
            return Ok(());
        };
        let Some(status) = status_of(&e) else {
            return Err(e);
        };
        match status {
            401 => {
                tracing::error!("HTTP 401 - API key is invalid");
                Err(NotifyError::Auth("API key is invalid".into()))
            }
            400 => {
                // A misconfiguration for a specific event on Notifiarr's side;
                // it should not stop all events.
                tracing::error!(
                    "HTTP 400 - Unable to send notification. Ensure Sonarr Integration is enabled & assigned a channel on Notifiarr"
                );
                Ok(())
            }
            502..=504 => {
                tracing::error!("Unable to send notification. Service Unavailable");
                Err(NotifyError::HttpStatus {
                    status,
                    message: "Unable to send notification. Service Unavailable".into(),
                })
            }
            520..=524 => Err(NotifyError::HttpStatus {
                status,
                message: "Cloudflare Related HTTP Error - Unable to send notification".into(),
            }),
            _ => {
                tracing::error!("Unknown HTTP Error - Unable to send notification");
                Err(NotifyError::HttpStatus {
                    status,
                    message: "Unknown HTTP Error - Unable to send notification".into(),
                })
            }
        }
    }
}

#[async_trait]
impl Notification for Notifiarr {
    fn name(&self) -> &str {
        "Notifiarr"
    }

    fn link(&self) -> &str {
        "https://notifiarr.com"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, _error: &NotifyError) -> &'static str {
        "APIKey"
    }

    fn supports(&self, _event: NotificationEvent) -> bool {
        true
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.grab(message))
            .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.download(message))
            .await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.import_complete(message))
            .await
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.rename(message))
            .await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.series_add(message))
            .await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.series_delete(message))
            .await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.episode_file_delete(message))
            .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.health(check))
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.health_restored(previous_check))
            .await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.application_update(message))
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_payload(&self.builder.manual_interaction_required(message))
        .await
    }

    /// Upstream `Notifiarr.SendWebhookTest`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        match self.send_payload(&self.builder.test()).await {
            Ok(()) => Ok(()),
            Err(NotifyError::Auth(m)) => Err(NotifyError::Auth(format!(
                "Unable to send test message: {m}"
            ))),
            Err(e) => {
                let message = match &e {
                    NotifyError::HttpStatus { message, .. } => message.clone(),
                    other => error_message(other, "POST"),
                };
                Err(NotifyError::Other(format!(
                    "Unable to send test message: {message}"
                )))
            }
        }
    }
}
