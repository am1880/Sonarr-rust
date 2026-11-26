//! SendGrid notification (mail via the v3 `mail/send` API), ported from
//! upstream `NzbDrone.Core/Notifications/SendGrid`.

use serde::{Deserialize, Serialize};

use crate::common::simple::{
    plain_title_notification, unable_to_send_test_message, TEST_BODY, TEST_TITLE,
};
use crate::common::{error_message, is_blank, null_default, send, status_of, Validation};
use crate::NotifyError;

/// Settings of a SendGrid connection (upstream `SendGridSettings`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SendGridSettings {
    /// API base URL (not shown in the UI; default
    /// `https://api.sendgrid.com/v3/`).
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    #[serde(deserialize_with = "null_default")]
    pub from: String,
    #[serde(deserialize_with = "null_default")]
    pub recipients: Vec<String>,
}

impl Default for SendGridSettings {
    fn default() -> Self {
        Self {
            base_url: "https://api.sendgrid.com/v3/".to_string(),
            api_key: String::new(),
            from: String::new(),
            recipients: Vec::new(),
        }
    }
}

impl std::fmt::Debug for SendGridSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SendGridSettings")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

/// FluentValidation's `EmailAddress()` (ASP.NET Core compatible mode): one
/// `@` that is neither first nor last.
pub(crate) fn is_email_address(value: &str) -> bool {
    let mut parts = value.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), Some(domain), None) => !local.is_empty() && !domain.is_empty(),
        _ => false,
    }
}

impl SendGridSettings {
    /// Upstream `SendGridSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.api_key), "ApiKey", "must not be empty");
        v.check(!is_blank(&self.from), "From", "must not be empty");
        v.check(
            is_blank(&self.from) || is_email_address(&self.from),
            "From",
            "is not a valid email address",
        );
        v.check(!self.recipients.is_empty(), "Recipients", "must not be empty");
        for r in &self.recipients {
            v.check(
                !is_blank(r) && is_email_address(r),
                "Recipients",
                "is not a valid email address",
            );
        }
        v.finish()
    }
}

#[derive(Serialize)]
struct Email<'a> {
    email: &'a str,
}

#[derive(Serialize)]
struct Content<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    value: &'a str,
}

#[derive(Serialize)]
struct Personalization<'a> {
    to: Vec<Email<'a>>,
    subject: &'a str,
}

/// Upstream `SendGridPayload` (camelCase JSON).
#[derive(Serialize)]
struct Payload<'a> {
    content: Vec<Content<'a>>,
    from: Email<'a>,
    personalizations: Vec<Personalization<'a>>,
}

/// SendGrid notification.
#[derive(Debug, Clone)]
pub struct SendGrid {
    settings: SendGridSettings,
    client: reqwest::Client,
}

impl SendGrid {
    pub fn new(settings: SendGridSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: SendGridSettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &SendGridSettings {
        &self.settings
    }

    /// Upstream `SendGridProxy.SendNotification`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let s = &self.settings;
        let payload = Payload {
            content: vec![Content {
                kind: "text/plain",
                value: message,
            }],
            from: Email { email: &s.from },
            personalizations: vec![Personalization {
                to: s.recipients.iter().map(|r| Email { email: r }).collect(),
                subject: title,
            }],
        };
        let url = format!("{}/mail/send", s.base_url.trim_end_matches('/'));
        let request = self
            .client
            .post(url)
            .bearer_auth(&s.api_key)
            .json(&payload);
        match send(request).await {
            Ok(_) => Ok(()),
            Err(e) => match status_of(&e) {
                Some(401) => Err(NotifyError::Auth(
                    "Unauthorized - AuthToken is invalid".into(),
                )),
                Some(status) => Err(NotifyError::HttpStatus {
                    status,
                    message: format!("Unable to connect to SendGrid. Status Code: {status}"),
                }),
                None => Err(e),
            },
        }
    }
}

plain_title_notification!(SendGrid, name: "SendGrid", link: "https://sendgrid.com/", {
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        self.send_notification(TEST_TITLE, TEST_BODY)
            .await
            .map_err(|e| {
                let message = match &e {
                    NotifyError::Auth(m) => m.clone(),
                    NotifyError::HttpStatus { message, .. } => message.clone(),
                    other => error_message(other, "POST"),
                };
                tracing::error!("Unable to send test message: {message}");
                NotifyError::Other(unable_to_send_test_message(&message))
            })
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_addresses() {
        assert!(is_email_address("a@b"));
        assert!(!is_email_address("ab"));
        assert!(!is_email_address("@b"));
        assert!(!is_email_address("a@b@c"));
    }

    #[test]
    fn validation() {
        let Err(NotifyError::Validation(f)) = SendGridSettings::default().validate() else {
            panic!("expected failures");
        };
        let fields: Vec<_> = f.iter().map(|f| f.property_name.as_str()).collect();
        assert_eq!(fields, ["ApiKey", "From", "Recipients"]);
    }
}
