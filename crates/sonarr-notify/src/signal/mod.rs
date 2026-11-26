//! Signal notification (via a `signal-cli-rest-api` server), ported from
//! upstream `NzbDrone.Core/Notifications/Signal`.

use serde::{Deserialize, Serialize};

use crate::common::simple::{
    plain_title_notification, unable_to_send_test_message, TEST_BODY, TEST_TITLE,
};
use crate::common::{
    build_base_url, error_message, is_blank, null_default, send, Validation, ValidationFailure,
};
use crate::NotifyError;

/// Settings of a Signal connection (upstream `SignalSettings`).
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SignalSettings {
    #[serde(deserialize_with = "null_default")]
    pub host: String,
    pub port: i32,
    pub use_ssl: bool,
    #[serde(deserialize_with = "null_default")]
    pub sender_number: String,
    /// Group id or phone number.
    #[serde(deserialize_with = "null_default")]
    pub receiver_id: String,
    #[serde(deserialize_with = "null_default")]
    pub auth_username: String,
    #[serde(deserialize_with = "null_default")]
    pub auth_password: String,
}

impl std::fmt::Debug for SignalSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignalSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("sender_number", &"<redacted>")
            .field("auth_password", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl SignalSettings {
    /// Upstream `SignalSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.host), "Host", "must not be empty");
        v.check(self.port != 0, "Port", "must not be empty");
        v.check(
            !is_blank(&self.sender_number),
            "SenderNumber",
            "must not be empty",
        );
        v.check(
            !is_blank(&self.receiver_id),
            "ReceiverId",
            "must not be empty",
        );
        v.finish()
    }
}

/// Upstream `SignalPayload`.
#[derive(Serialize)]
struct Payload<'a> {
    message: String,
    number: &'a str,
    recipients: [&'a str; 1],
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SignalError {
    #[serde(deserialize_with = "null_default")]
    error: String,
}

/// Signal notification.
#[derive(Debug, Clone)]
pub struct Signal {
    settings: SignalSettings,
    client: reqwest::Client,
}

impl Signal {
    pub fn new(settings: SignalSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: SignalSettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &SignalSettings {
        &self.settings
    }

    /// Upstream `SignalProxy.SendNotification`: title and message as two
    /// lines to `POST /v2/send`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let s = &self.settings;
        let url = build_base_url(s.use_ssl, &s.host, s.port, "/v2/send");
        let payload = Payload {
            message: format!("{title}\n{message}\n"),
            number: &s.sender_number,
            recipients: [&s.receiver_id],
        };
        let mut request = self.client.post(url).json(&payload);
        if !is_blank(&s.auth_username) && !is_blank(&s.auth_password) {
            request = request.basic_auth(&s.auth_username, Some(&s.auth_password));
        }
        send(request).await.map(|_| ())
    }

    /// Upstream `SignalProxy.Test` failure mapping.
    fn test_failure(err: &NotifyError) -> ValidationFailure {
        match err {
            NotifyError::HttpStatus {
                status: 400,
                message: body,
            } => {
                if body
                    .to_lowercase()
                    .contains("400 the plain http request was sent to https port")
                {
                    return ValidationFailure::new("UseSsl", "SSL seems to be required");
                }
                let error = serde_json::from_str::<SignalError>(body)
                    .map(|e| e.error)
                    .unwrap_or_else(|_| body.clone());
                let lower = error.to_lowercase();
                let property = if lower.contains("invalid group id") {
                    "ReceiverId"
                } else if lower.contains("invalid account") {
                    "SenderNumber"
                } else {
                    "Host"
                };
                ValidationFailure::new(property, unable_to_send_test_message(&error))
            }
            NotifyError::HttpStatus { status: 401, .. } => {
                ValidationFailure::new("AuthUsername", "Invalid username or password")
            }
            other => ValidationFailure::new(
                "Host",
                unable_to_send_test_message(&error_message(other, "POST")),
            ),
        }
    }
}

plain_title_notification!(Signal, name: "Signal", link: "https://signal.org/", {
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        self.send_notification(TEST_TITLE, TEST_BODY)
            .await
            .map_err(|e| {
                let failure = Self::test_failure(&e);
                tracing::error!("Unable to send test message: {}", failure.error_message);
                NotifyError::Validation(vec![failure])
            })
    }
});
