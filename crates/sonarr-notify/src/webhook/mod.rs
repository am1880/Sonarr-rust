//! Webhook notification (JSON POST/PUT), ported from upstream
//! `NzbDrone.Core/Notifications/Webhook`. Its payload shapes
//! ([`payload`]) are also reused by Notifiarr.

pub(crate) mod dotnet;
pub mod payload;

use async_trait::async_trait;
use reqwest::header::{HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};

use crate::common;
use crate::messages::*;
use crate::{Notification, NotifyError};

pub use payload::*;

/// `WebhookMethod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookMethod {
    Post = 1,
    Put = 2,
}

impl WebhookMethod {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Post),
            2 => Some(Self::Put),
            _ => None,
        }
    }
}

/// A custom header (`KeyValuePair<string, string>`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WebhookHeader {
    #[serde(alias = "Key")]
    pub key: String,
    #[serde(alias = "Value")]
    pub value: String,
}

/// `WebhookSettings`, as stored in the `Notifications.Settings` column.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebhookSettings {
    pub url: String,
    /// [`WebhookMethod`] as its integer value (1 = POST, 2 = PUT).
    pub method: i32,
    pub username: Option<String>,
    pub password: Option<String>,
    pub headers: Vec<WebhookHeader>,
}

impl Default for WebhookSettings {
    fn default() -> Self {
        Self {
            url: String::new(),
            method: WebhookMethod::Post as i32,
            username: None,
            password: None,
            headers: Vec::new(),
        }
    }
}

impl std::fmt::Debug for WebhookSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookSettings")
            .field("method", &self.method)
            .field("username", &self.username.as_ref().map(|_| "<set>"))
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("headers", &self.headers.len())
            .finish_non_exhaustive()
    }
}

impl WebhookSettings {
    /// Upstream `WebhookSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        validate_url(&self.url, "Url")?;
        if WebhookMethod::from_i32(self.method).is_none() {
            return Err(NotifyError::InvalidConfig(format!(
                "Invalid Webhook method {}",
                self.method
            )));
        }
        Ok(())
    }
}

/// `IsValidUrl()`: an absolute http(s) URL.
pub(crate) fn validate_url(url: &str, field: &str) -> Result<(), NotifyError> {
    match url::Url::parse(url) {
        Ok(u) if u.scheme() == "http" || u.scheme() == "https" => Ok(()),
        _ => Err(NotifyError::InvalidConfig(format!("{field}: Invalid Url"))),
    }
}

fn not_blank(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|v| !v.trim().is_empty())
}

/// Posts a JSON body and maps non-success statuses to
/// [`NotifyError::HttpStatus`].
pub(crate) async fn post_json<T: Serialize + ?Sized>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
) -> Result<reqwest::Response, NotifyError> {
    let body = serde_json::to_vec(body).map_err(|e| NotifyError::Other(e.to_string()))?;
    let response = client
        .post(url)
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| NotifyError::Http(e.without_url()))?;
    check_status(response).await
}

/// Turns a non-2xx response into [`NotifyError::HttpStatus`].
pub(crate) async fn check_status(
    response: reqwest::Response,
) -> Result<reqwest::Response, NotifyError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = response.text().await.unwrap_or_default();
    Err(NotifyError::HttpStatus {
        status: status.as_u16(),
        message,
    })
}

/// The webhook notification.
pub struct Webhook {
    settings: WebhookSettings,
    builder: WebhookPayloadBuilder,
    client: reqwest::Client,
}

impl Webhook {
    /// `instance_name` and `application_url` come from the host config
    /// (upstream `InstanceName` / `ApplicationUrl`).
    pub fn new(
        settings: WebhookSettings,
        instance_name: impl Into<String>,
        application_url: impl Into<String>,
    ) -> Result<Self, NotifyError> {
        Ok(Self::with_client(
            settings,
            instance_name,
            application_url,
            common::http_client()?,
        ))
    }

    pub fn with_client(
        settings: WebhookSettings,
        instance_name: impl Into<String>,
        application_url: impl Into<String>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            settings,
            builder: WebhookPayloadBuilder::new(instance_name, application_url),
            client,
        }
    }

    pub fn settings(&self) -> &WebhookSettings {
        &self.settings
    }

    pub fn payload_builder(&self) -> &WebhookPayloadBuilder {
        &self.builder
    }

    /// Upstream `WebhookProxy.SendWebhook`.
    async fn send<T: Serialize + ?Sized>(&self, payload: &T) -> Result<(), NotifyError> {
        let s = &self.settings;
        let method = match WebhookMethod::from_i32(s.method) {
            Some(WebhookMethod::Post) => reqwest::Method::POST,
            Some(WebhookMethod::Put) => reqwest::Method::PUT,
            None => {
                return Err(NotifyError::InvalidConfig(format!(
                    "Invalid Webhook method {}",
                    s.method
                )))
            }
        };

        let body = serde_json::to_vec(payload).map_err(|e| NotifyError::Other(e.to_string()))?;

        let mut request = self
            .client
            .request(method, &s.url)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(body);

        if not_blank(&s.username) || not_blank(&s.password) {
            request = request.basic_auth(
                s.username.clone().unwrap_or_default(),
                Some(s.password.clone().unwrap_or_default()),
            );
        }

        for header in &s.headers {
            let name = HeaderName::from_bytes(header.key.as_bytes()).map_err(|_| {
                NotifyError::InvalidConfig(format!("Invalid header name '{}'", header.key))
            })?;
            let value = HeaderValue::from_str(&header.value).map_err(|_| {
                NotifyError::InvalidConfig(format!("Invalid value for header '{}'", header.key))
            })?;
            request = request.header(name, value);
        }

        let response = request.send().await.map_err(|e| {
            // Never surface the URL: it may contain credentials or tokens.
            NotifyError::Http(e.without_url())
        })?;
        check_status(response).await.map_err(|e| match e {
            NotifyError::HttpStatus { status, message } => NotifyError::HttpStatus {
                status,
                message: format!("Unable to post to webhook: {message}"),
            },
            other => other,
        })?;
        Ok(())
    }
}

#[async_trait]
impl Notification for Webhook {
    fn name(&self) -> &str {
        "Webhook"
    }

    fn link(&self) -> &str {
        "https://wiki.servarr.com/sonarr/settings#connections"
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.send(&self.builder.grab(message)).await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.send(&self.builder.download(message)).await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send(&self.builder.import_complete(message)).await
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.send(&self.builder.rename(message)).await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send(&self.builder.series_add(message)).await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send(&self.builder.series_delete(message)).await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.send(&self.builder.episode_file_delete(message)).await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send(&self.builder.health(check)).await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send(&self.builder.health_restored(previous_check))
            .await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.send(&self.builder.application_update(message)).await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send(&self.builder.manual_interaction_required(message))
            .await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.send(&self.builder.test())
            .await
            .map_err(|e| NotifyError::Other(format!("Unable to send test message: {e}")))
    }
}
