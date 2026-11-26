//! Prowl notification, ported from upstream
//! `NzbDrone.Core/Notifications/Prowl`.

use serde::{Deserialize, Serialize};

use crate::common::simple::{
    plain_title_notification, unable_to_send_test_message, TEST_BODY, TEST_TITLE,
};
use crate::common::{
    error_message, is_blank, is_connect_error, null_default, send, status_of, Validation,
    ValidationFailure,
};
use crate::NotifyError;

const PUSH_URL: &str = "https://api.prowlapp.com/publicapi/add";

/// Upstream `ProwlPriority`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProwlPriority {
    VeryLow = -2,
    Low = -1,
    Normal = 0,
    High = 1,
    Emergency = 2,
}

/// Settings of a Prowl connection (upstream `ProwlSettings`).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProwlSettings {
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    /// A [`ProwlPriority`] value.
    pub priority: i32,
}

impl std::fmt::Debug for ProwlSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProwlSettings")
            .field("api_key", &"<redacted>")
            .field("priority", &self.priority)
            .finish()
    }
}

impl ProwlSettings {
    /// Upstream `ProwlSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.api_key), "ApiKey", "must not be empty");
        v.finish()
    }
}

/// Prowl notification.
#[derive(Debug, Clone)]
pub struct Prowl {
    settings: ProwlSettings,
    client: reqwest::Client,
    url: String,
}

impl Prowl {
    pub fn new(settings: ProwlSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: ProwlSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            url: PUSH_URL.to_string(),
        }
    }

    /// Overrides the endpoint (tests).
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    pub fn settings(&self) -> &ProwlSettings {
        &self.settings
    }

    /// Upstream `ProwlProxy.SendNotification`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let priority = self.settings.priority.to_string();
        let form = [
            ("apikey", self.settings.api_key.as_str()),
            ("application", "Sonarr"),
            ("event", title),
            ("description", message),
            ("priority", priority.as_str()),
        ];
        match send(self.client.post(&self.url).form(&form)).await {
            Ok(_) => Ok(()),
            Err(e) if status_of(&e) == Some(401) => {
                // Upstream logs the key here; we never do.
                tracing::error!("Prowl API key is invalid");
                Err(NotifyError::Auth("Apikey is invalid".into()))
            }
            Err(e) if status_of(&e).is_some() => Err(NotifyError::Other(format!(
                "Unable to send text message: {}",
                error_message(&e, "POST")
            ))),
            Err(e) if is_connect_error(&e) => Err(NotifyError::Other(
                "Failed to connect to prowl, please check your settings.".into(),
            )),
            Err(e) => Err(e),
        }
    }
}

plain_title_notification!(Prowl, name: "Prowl", link: "https://www.prowlapp.com/", {
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        self.send_notification(TEST_TITLE, TEST_BODY)
            .await
            .map_err(|e| {
                let message = error_message(&e, "POST");
                NotifyError::Validation(vec![ValidationFailure::new(
                    "ApiKey",
                    unable_to_send_test_message(&message),
                )])
            })
    }
});
