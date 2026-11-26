//! Apprise API notification, ported from upstream
//! `NzbDrone.Core/Notifications/Apprise`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::{
    error_message, health_restored_message, http_failure_message, is_blank, is_valid_url,
    null_default, send, titles, Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImageType, ImportCompleteMessage, ManualInteractionRequiredMessage, Notification,
    NotificationEvent, NotifyError, SeriesAddMessage, SeriesDeleteMessage, SeriesInfo,
};

/// Apprise notification type (upstream `AppriseNotificationType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AppriseNotificationType {
    #[default]
    Info = 0,
    Success = 1,
    Warning = 2,
    Failure = 3,
}

impl AppriseNotificationType {
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::Success,
            2 => Self::Warning,
            3 => Self::Failure,
            _ => Self::Info,
        }
    }
}

/// Settings of an Apprise connection (upstream `AppriseSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppriseSettings {
    #[serde(deserialize_with = "null_default")]
    pub server_url: String,
    #[serde(deserialize_with = "null_default")]
    pub configuration_key: String,
    #[serde(deserialize_with = "null_default")]
    pub stateless_urls: String,
    /// An [`AppriseNotificationType`] value.
    pub notification_type: i32,
    #[serde(deserialize_with = "null_default")]
    pub tags: Vec<String>,
    pub include_poster: bool,
    #[serde(deserialize_with = "null_default")]
    pub auth_username: String,
    #[serde(deserialize_with = "null_default")]
    pub auth_password: String,
}

impl AppriseSettings {
    /// Upstream `AppriseSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        const EITHER: &str = "Use either Configuration Key or Stateless URLs";
        let mut v = Validation::default();
        v.check(
            is_valid_url(&self.server_url),
            "ServerUrl",
            &format!("Invalid Url: '{}'", self.server_url),
        );
        if is_blank(&self.stateless_urls) {
            v.check(
                !is_blank(&self.configuration_key),
                "ConfigurationKey",
                EITHER,
            );
        }
        v.check(
            self.configuration_key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "ConfigurationKey",
            "Allowed characters a-z, 0-9 and -",
        );
        if is_blank(&self.configuration_key) {
            v.check(!is_blank(&self.stateless_urls), "StatelessUrls", EITHER);
        } else {
            v.check(is_blank(&self.stateless_urls), "StatelessUrls", EITHER);
        }
        if !is_blank(&self.stateless_urls) {
            v.check(
                self.tags.is_empty(),
                "Tags",
                "Stateless URLs do not support tags",
            );
        }
        v.finish()
    }
}

/// The Apprise API request body (upstream `ApprisePayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprisePayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub urls: Option<String>,
    pub title: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
    #[serde(rename = "type")]
    pub kind: AppriseNotificationType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

fn poster_url(series: Option<&SeriesInfo>) -> Option<&str> {
    series?
        .images
        .iter()
        .find(|i| i.cover_type == ImageType::Poster)?
        .remote_url
        .as_deref()
}

/// Apprise notification.
#[derive(Debug, Clone)]
pub struct Apprise {
    settings: AppriseSettings,
    client: reqwest::Client,
}

/// A failed Apprise request (upstream `AppriseException` wrapping an
/// `HttpException`).
struct AppriseFailure {
    status: u16,
    body: String,
}

impl Apprise {
    pub fn new(settings: AppriseSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: AppriseSettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &AppriseSettings {
        &self.settings
    }

    /// Builds the request URL and payload (upstream `SendNotification`).
    pub fn build_request(
        &self,
        title: &str,
        message: &str,
        poster_url: Option<&str>,
    ) -> (String, ApprisePayload) {
        let s = &self.settings;
        let mut payload = ApprisePayload {
            urls: None,
            title: title.to_string(),
            body: message.to_string(),
            attachment: None,
            kind: AppriseNotificationType::from_i32(s.notification_type),
            tag: None,
        };

        let base = s.server_url.trim_end_matches(['/', ' ']);
        let url = if !is_blank(&s.configuration_key) {
            format!("{base}/notify/{}", s.configuration_key)
        } else if !is_blank(&s.stateless_urls) {
            payload.urls = Some(s.stateless_urls.clone());
            format!("{base}/notify")
        } else {
            base.to_string()
        };

        if !s.tags.is_empty() {
            payload.tag = Some(s.tags.join(","));
        }
        if s.include_poster {
            if let Some(poster) = poster_url.filter(|p| !is_blank(p)) {
                payload.attachment = Some(poster.to_string());
            }
        }
        (url, payload)
    }

    async fn post(
        &self,
        title: &str,
        message: &str,
        poster_url: Option<&str>,
    ) -> Result<Result<(), AppriseFailure>, NotifyError> {
        let (url, payload) = self.build_request(title, message, poster_url);
        let s = &self.settings;
        let mut request = self
            .client
            .post(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .json(&payload);
        if !is_blank(&s.auth_username) || !is_blank(&s.auth_password) {
            request = request.basic_auth(&s.auth_username, Some(&s.auth_password));
        }
        match send(request).await {
            Ok(_) => Ok(Ok(())),
            Err(NotifyError::HttpStatus { status, message }) => {
                tracing::error!(
                    "Unable to send message: {}",
                    http_failure_message("POST", status)
                );
                Ok(Err(AppriseFailure {
                    status,
                    body: message,
                }))
            }
            Err(e) => Err(e),
        }
    }

    /// Upstream `AppriseProxy.SendNotification`.
    pub async fn send_notification(
        &self,
        title: &str,
        message: &str,
        poster_url: Option<&str>,
    ) -> Result<(), NotifyError> {
        match self.post(title, message, poster_url).await? {
            Ok(()) => Ok(()),
            Err(f) => Err(NotifyError::HttpStatus {
                status: f.status,
                message: format!(
                    "Unable to send Apprise notifications: {}",
                    http_failure_message("POST", f.status)
                ),
            }),
        }
    }

    async fn notify(
        &self,
        title: &str,
        message: &str,
        series: Option<&SeriesInfo>,
    ) -> Result<(), NotifyError> {
        self.send_notification(title, message, poster_url(series))
            .await
    }
}

#[async_trait]
impl Notification for Apprise {
    fn name(&self) -> &str {
        "Apprise"
    }

    fn link(&self) -> &str {
        "https://github.com/caronc/apprise"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, error: &NotifyError) -> &'static str {
        match error {
            NotifyError::Auth(_) => "AuthUsername",
            _ => "Url",
        }
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.notify(
            titles::EPISODE_GRABBED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.notify(
            titles::EPISODE_DOWNLOADED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.notify(
            titles::IMPORT_COMPLETE,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.notify(
            titles::EPISODE_DELETED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.notify(
            titles::SERIES_ADDED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.notify(
            titles::SERIES_DELETED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.notify(titles::HEALTH_ISSUE, &check.message, None)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.notify(
            titles::HEALTH_RESTORED,
            &health_restored_message(&previous_check.message),
            None,
        )
        .await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.notify(titles::APPLICATION_UPDATE, &message.message, None)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.notify(
            titles::MANUAL_INTERACTION_REQUIRED,
            &message.message,
            message.series.as_ref(),
        )
        .await
    }

    /// Upstream `AppriseProxy.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        const TITLE: &str = "Sonarr - Test Notification";
        const BODY: &str =
            "Success! You have properly configured your apprise notification settings.";
        const POSTER: &str = "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/128.png";

        match self.post(TITLE, BODY, Some(POSTER)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(f)) => {
                let ex_message = format!(
                    "Unable to send Apprise notifications: {}",
                    http_failure_message("POST", f.status)
                );
                if f.status == 401 {
                    tracing::error!("HTTP Auth credentials are invalid: {}", ex_message);
                    return Err(NotifyError::Auth(format!(
                        "HTTP Auth credentials are invalid: {ex_message}"
                    )));
                }
                if !is_blank(&f.body) {
                    let error = serde_json::from_str::<serde_json::Value>(&f.body)
                        .ok()
                        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
                        .unwrap_or_default();
                    tracing::error!("Unable to send test message. Response from API: {}", error);
                    return Err(NotifyError::HttpStatus {
                        status: f.status,
                        message: format!("Unable to send test message. Response from API: {error}"),
                    });
                }
                tracing::error!(
                    "Unable to send test message. Server connection failed: ({}) {}",
                    f.status,
                    ex_message
                );
                Err(NotifyError::HttpStatus {
                    status: f.status,
                    message: format!(
                        "Unable to connect to Apprise API. Server connection failed: ({}) {ex_message}",
                        f.status
                    ),
                })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_stateless_and_keyed_requests() {
        let a = Apprise::with_client(
            AppriseSettings {
                server_url: "http://apprise:8000/ ".into(),
                stateless_urls: "mailto://x".into(),
                notification_type: 2,
                include_poster: true,
                ..Default::default()
            },
            reqwest::Client::new(),
        );
        let (url, payload) = a.build_request("T", "B", Some("http://p"));
        assert_eq!(url, "http://apprise:8000/notify");
        assert_eq!(
            serde_json::to_value(&payload).unwrap(),
            serde_json::json!({"urls":"mailto://x","title":"T","body":"B","attachment":"http://p","type":"warning"})
        );

        let a = Apprise::with_client(
            AppriseSettings {
                server_url: "http://apprise:8000".into(),
                configuration_key: "my-key".into(),
                tags: vec!["a".into(), "b".into()],
                ..Default::default()
            },
            reqwest::Client::new(),
        );
        let (url, payload) = a.build_request("T", "B", Some("http://p"));
        assert_eq!(url, "http://apprise:8000/notify/my-key");
        assert_eq!(
            serde_json::to_value(&payload).unwrap(),
            serde_json::json!({"title":"T","body":"B","type":"info","tag":"a,b"})
        );
    }

    #[test]
    fn validation() {
        let mut s = AppriseSettings {
            server_url: "http://apprise:8000".into(),
            ..Default::default()
        };
        assert!(s.validate().is_err());
        s.configuration_key = "Bad Key".into();
        assert!(s.validate().is_err());
        s.configuration_key = "good-key".into();
        assert!(s.validate().is_ok());
        s.stateless_urls = "x".into();
        assert!(s.validate().is_err());
    }
}
