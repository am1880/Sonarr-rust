//! Simplepush notification, ported from upstream
//! `NzbDrone.Core/Notifications/Simplepush`.

use serde::{Deserialize, Serialize};

use crate::common::simple::{
    plain_title_notification, unable_to_send_test_message, TEST_BODY, TEST_TITLE,
};
use crate::common::{error_message, is_blank, null_default, send, Validation, ValidationFailure};
use crate::NotifyError;

const URL: &str = "https://api.simplepush.io/send";

/// Settings of a Simplepush connection (upstream `SimplepushSettings`).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SimplepushSettings {
    #[serde(deserialize_with = "null_default")]
    pub key: String,
    #[serde(deserialize_with = "null_default")]
    pub event: String,
}

impl std::fmt::Debug for SimplepushSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimplepushSettings")
            .field("key", &"<redacted>")
            .field("event", &self.event)
            .finish()
    }
}

impl SimplepushSettings {
    /// Upstream `SimplepushSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.key), "Key", "must not be empty");
        v.finish()
    }
}

/// Simplepush notification.
#[derive(Debug, Clone)]
pub struct Simplepush {
    settings: SimplepushSettings,
    client: reqwest::Client,
    url: String,
}

impl Simplepush {
    pub fn new(settings: SimplepushSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: SimplepushSettings, client: reqwest::Client) -> Self {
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

    pub fn settings(&self) -> &SimplepushSettings {
        &self.settings
    }

    /// Upstream `SimplepushProxy.SendNotification`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let form = [
            ("key", self.settings.key.as_str()),
            ("event", self.settings.event.as_str()),
            ("title", title),
            ("msg", message),
        ];
        send(self.client.post(&self.url).form(&form))
            .await
            .map(|_| ())
    }
}

plain_title_notification!(Simplepush, name: "Simplepush", link: "https://simplepush.io/", {
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        self.send_notification(TEST_TITLE, TEST_BODY)
            .await
            .map_err(|e| {
                let message = error_message(&e, "POST");
                tracing::error!("Unable to send test message: {message}");
                NotifyError::Validation(vec![ValidationFailure::new(
                    "ApiKey",
                    unable_to_send_test_message(&message),
                )])
            })
    }
});
