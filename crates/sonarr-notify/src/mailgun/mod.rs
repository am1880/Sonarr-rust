//! Mailgun notification (mail via the Mailgun `messages` API), ported from
//! upstream `NzbDrone.Core/Notifications/Mailgun` (implementation name
//! `MailGun`).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::simple::unable_to_send_test_message;
use crate::common::{
    error_message, health_restored_message, is_blank, null_default, send, status_of, titles,
    Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};

const BASE_URL_EU: &str = "https://api.eu.mailgun.net/v3";
const BASE_URL_US: &str = "https://api.mailgun.net/v3";

/// Settings of a Mailgun connection (upstream `MailgunSettings`).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MailgunSettings {
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    pub use_eu_endpoint: bool,
    #[serde(deserialize_with = "null_default")]
    pub from: String,
    #[serde(deserialize_with = "null_default")]
    pub sender_domain: String,
    #[serde(deserialize_with = "null_default")]
    pub recipients: Vec<String>,
}

impl std::fmt::Debug for MailgunSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailgunSettings")
            .field("api_key", &"<redacted>")
            .field("use_eu_endpoint", &self.use_eu_endpoint)
            .field("sender_domain", &self.sender_domain)
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

impl MailgunSettings {
    /// Upstream `MailGunSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.api_key), "ApiKey", "must not be empty");
        v.check(!is_blank(&self.from), "From", "must not be empty");
        v.check(
            !self.recipients.is_empty(),
            "Recipients",
            "must not be empty",
        );
        v.finish()
    }
}

/// Mailgun notification.
#[derive(Debug, Clone)]
pub struct Mailgun {
    settings: MailgunSettings,
    client: reqwest::Client,
    base_url: Option<String>,
}

impl Mailgun {
    pub fn new(settings: MailgunSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: MailgunSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            base_url: None,
        }
    }

    /// Overrides the API base URL (default by region; tests).
    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = Some(url.into());
        self
    }

    pub fn settings(&self) -> &MailgunSettings {
        &self.settings
    }

    /// Upstream `MailgunProxy.SendNotification`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let s = &self.settings;
        let base = self.base_url.as_deref().unwrap_or(if s.use_eu_endpoint {
            BASE_URL_EU
        } else {
            BASE_URL_US
        });
        let mut form: Vec<(&str, &str)> = vec![("from", &s.from)];
        form.extend(s.recipients.iter().map(|r| ("to", r.as_str())));
        form.push(("subject", title));
        form.push(("text", message));

        let request = self
            .client
            .post(format!(
                "{}/{}/messages",
                base.trim_end_matches('/'),
                s.sender_domain
            ))
            .basic_auth("api", Some(&s.api_key))
            .form(&form);
        match send(request).await {
            Ok(_) => Ok(()),
            Err(e) => match status_of(&e) {
                Some(401) => Err(NotifyError::Auth("Unauthorised - ApiKey is invalid".into())),
                Some(status) => Err(NotifyError::HttpStatus {
                    status,
                    message: format!("Unable to connect to Mailgun. Status code: {status}"),
                }),
                None => Err(e),
            },
        }
    }
}

#[async_trait]
impl Notification for Mailgun {
    fn name(&self) -> &str {
        "Mailgun"
    }

    fn link(&self) -> &str {
        "https://mailgun.com"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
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
        self.send_notification(titles::EPISODE_DELETED, &format!("{} deleted.", m.message))
            .await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_ADDED, &m.message)
            .await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::SERIES_DELETED, &m.message)
            .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(titles::HEALTH_ISSUE, &check.message)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        // Upstream uses the branded title here only.
        self.send_notification(
            titles::HEALTH_RESTORED_BRANDED,
            &health_restored_message(&previous_check.message),
        )
        .await
    }

    async fn on_application_update(&self, m: &ApplicationUpdateMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::APPLICATION_UPDATE, &m.message)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::MANUAL_INTERACTION_REQUIRED, &m.message)
            .await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        match self
            .send_notification(
                "Test Notification",
                "This is a test message from Sonarr, though Mailgun.",
            )
            .await
        {
            Ok(()) => {
                tracing::info!("Successfully sent email though Mailgun.");
                Ok(())
            }
            Err(e) => {
                let message = match &e {
                    NotifyError::Auth(m) => m.clone(),
                    NotifyError::HttpStatus { message, .. } => message.clone(),
                    other => error_message(other, "POST"),
                };
                tracing::error!("Unable to send test message though Mailgun: {message}");
                Err(NotifyError::Other(unable_to_send_test_message(&message)))
            }
        }
    }
}
