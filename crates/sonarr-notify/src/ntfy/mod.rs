//! ntfy notification, ported from upstream
//! `NzbDrone.Core/Notifications/Ntfy`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::{
    error_message, health_restored_message, is_blank, is_valid_url, null_default, send, status_of,
    titles, Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};

const DEFAULT_PUSH_URL: &str = "https://ntfy.sh";
const ICON_URL: &str = "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/256.png";
const INVALID_TOPICS: &[&str] = &[
    "announcements",
    "app",
    "docs",
    "settings",
    "stats",
    "mytopic-rw",
    "mytopic-ro",
    "mytopic-wo",
];

/// ntfy priority (upstream `NtfyPriority`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NtfyPriority {
    Min = 1,
    Low = 2,
    Default = 3,
    High = 4,
    Max = 5,
}

/// A custom request header (upstream `KeyValuePair<string, string>`,
/// stored as `{"key": ..., "value": ...}`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NtfyHeader {
    #[serde(alias = "Key", deserialize_with = "null_default")]
    pub key: String,
    #[serde(alias = "Value", deserialize_with = "null_default")]
    pub value: String,
}

/// Settings of a ntfy connection (upstream `NtfySettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NtfySettings {
    #[serde(deserialize_with = "null_default")]
    pub server_url: String,
    #[serde(deserialize_with = "null_default")]
    pub access_token: String,
    #[serde(deserialize_with = "null_default")]
    pub user_name: String,
    #[serde(deserialize_with = "null_default")]
    pub password: String,
    /// A [`NtfyPriority`] value.
    pub priority: i32,
    #[serde(deserialize_with = "null_default")]
    pub topics: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub tags: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub click_url: String,
    #[serde(deserialize_with = "null_default")]
    pub headers: Vec<NtfyHeader>,
}

impl Default for NtfySettings {
    fn default() -> Self {
        Self {
            server_url: String::new(),
            access_token: String::new(),
            user_name: String::new(),
            password: String::new(),
            priority: NtfyPriority::Default as i32,
            topics: Vec::new(),
            tags: Vec::new(),
            click_url: String::new(),
            headers: Vec::new(),
        }
    }
}

impl NtfySettings {
    /// Upstream `NtfySettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!self.topics.is_empty(), "Topics", "must not be empty");
        v.check(
            (1..=5).contains(&self.priority),
            "Priority",
            "must be between 1 and 5",
        );
        if !is_blank(&self.server_url) {
            v.check(
                is_valid_url(&self.server_url),
                "ServerUrl",
                &format!("Invalid Url: '{}'", self.server_url),
            );
        }
        if !is_blank(&self.click_url) {
            v.check(
                is_valid_url(&self.click_url),
                "ClickUrl",
                &format!("Invalid Url: '{}'", self.click_url),
            );
        }
        if is_blank(&self.access_token) {
            if !is_blank(&self.password) {
                v.check(!is_blank(&self.user_name), "UserName", "must not be empty");
            }
            if !is_blank(&self.user_name) {
                v.check(!is_blank(&self.password), "Password", "must not be empty");
            }
        }
        for topic in &self.topics {
            // Upstream's regex is unanchored: one valid character suffices.
            let valid = !topic.is_empty()
                && topic
                    .chars()
                    .any(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && !INVALID_TOPICS.contains(&topic.as_str());
            v.check(valid, "Topics", "Invalid topic");
        }
        v.finish()
    }
}

/// ntfy notification (provider name `"ntfy.sh"`).
#[derive(Debug, Clone)]
pub struct Ntfy {
    settings: NtfySettings,
    client: reqwest::Client,
}

impl Ntfy {
    pub fn new(settings: NtfySettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: NtfySettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &NtfySettings {
        &self.settings
    }

    async fn send_to_topic(
        &self,
        title: &str,
        message: &str,
        topic: &str,
    ) -> Result<(), NotifyError> {
        let s = &self.settings;
        let server_url = if is_blank(&s.server_url) {
            DEFAULT_PUSH_URL
        } else {
            s.server_url.as_str()
        };
        let url = format!("{}/{}", server_url.trim_end_matches('/'), topic);

        let priority = s.priority.to_string();
        let tags = s.tags.join(",");
        let mut query: Vec<(&str, &str)> = vec![
            ("title", title),
            ("message", message),
            ("priority", &priority),
            ("icon", ICON_URL),
        ];
        if !s.tags.is_empty() {
            query.push(("tags", &tags));
        }
        if !is_blank(&s.click_url) {
            query.push(("click", &s.click_url));
        }

        let mut request = self.client.post(url).query(&query);
        if !is_blank(&s.access_token) {
            request = request.bearer_auth(&s.access_token);
        } else if !is_blank(&s.user_name) && !is_blank(&s.password) {
            request = request.basic_auth(&s.user_name, Some(&s.password));
        }
        for header in &s.headers {
            request = request.header(header.key.as_str(), header.value.as_str());
        }

        send(request).await.map(|_| ())
    }

    /// Upstream `NtfyProxy.SendNotification`: posts to every topic. A 401
    /// or 403 fails immediately; other failures are collected.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let mut error = false;
        for topic in &self.settings.topics {
            match self.send_to_topic(title, message, topic).await {
                Ok(()) => {}
                Err(e) if matches!(status_of(&e), Some(401 | 403)) => {
                    tracing::error!("Authorization is required");
                    return Err(e);
                }
                Err(e) if status_of(&e).is_some() => {
                    tracing::error!(
                        "Unable to send test message to {}: {}",
                        topic,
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
                "Unable to send Ntfy notifications to all topics".into(),
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl Notification for Ntfy {
    fn name(&self) -> &str {
        "ntfy.sh"
    }

    fn link(&self) -> &str {
        "https://ntfy.sh/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, error: &NotifyError) -> &'static str {
        match error {
            NotifyError::Auth(m) if m.contains("username") => "UserName",
            NotifyError::Auth(_) => "AccessToken",
            _ => "ServerUrl",
        }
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

    /// Upstream `NtfyProxy.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        let s = &self.settings;
        match self
            .send_notification(
                "Sonarr - Test Notification",
                "This is a test message from Sonarr",
            )
            .await
        {
            Ok(()) => Ok(()),
            Err(e) if matches!(status_of(&e), Some(401 | 403)) => {
                if !is_blank(&s.access_token) {
                    tracing::error!("Invalid token");
                    Err(NotifyError::Auth("Access Token is invalid".into()))
                } else if !is_blank(&s.user_name) && !is_blank(&s.password) {
                    tracing::error!("Invalid username or password");
                    Err(NotifyError::Auth("Invalid username or password".into()))
                } else {
                    tracing::error!("Authorization is required");
                    Err(NotifyError::Auth("Authorization is required".into()))
                }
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
    fn deserializes_upstream_settings() {
        let s: NtfySettings = serde_json::from_str(
            r#"{"serverUrl":null,"priority":4,"topics":["a"],"tags":null,"headers":[{"key":"X-A","value":"1"}]}"#,
        )
        .unwrap();
        assert_eq!(s.priority, 4);
        assert!(s.tags.is_empty());
        assert_eq!(s.headers[0].key, "X-A");
        assert!(s.validate().is_ok());
    }

    #[test]
    fn validation() {
        let mut s = NtfySettings {
            topics: vec!["docs".into()],
            ..Default::default()
        };
        assert!(s.validate().is_err());
        s.topics = vec!["sonarr".into()];
        s.password = "p".into();
        assert!(s.validate().is_err());
        s.access_token = "tk".into();
        assert!(s.validate().is_ok());
        s.topics.clear();
        assert!(s.validate().is_err());
    }
}
