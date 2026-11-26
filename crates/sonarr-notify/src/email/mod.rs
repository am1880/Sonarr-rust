//! Email notification (SMTP), ported from upstream
//! `NzbDrone.Core/Notifications/Email`.
//!
//! Message construction is separate from delivery: [`Email`] builds an
//! [`EmailMessage`] and hands it to an [`EmailTransport`]; the default
//! [`SmtpTransport`] sends it with `lettre`, tests can capture it.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use lettre::message::{header::ContentType, Mailbox};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use serde::{Deserialize, Serialize};

use crate::messages::*;
use crate::{Notification, NotificationEvent, NotifyError};

use crate::common::titles::{
    APPLICATION_UPDATE_BRANDED as APPLICATION_UPDATE_TITLE_BRANDED,
    EPISODE_DELETED_BRANDED as EPISODE_DELETED_TITLE_BRANDED,
    EPISODE_DOWNLOADED_BRANDED as EPISODE_DOWNLOADED_TITLE_BRANDED,
    EPISODE_GRABBED_BRANDED as EPISODE_GRABBED_TITLE_BRANDED,
    HEALTH_ISSUE_BRANDED as HEALTH_ISSUE_TITLE_BRANDED,
    HEALTH_RESTORED_BRANDED as HEALTH_RESTORED_TITLE_BRANDED,
    IMPORT_COMPLETE as IMPORT_COMPLETE_TITLE,
    MANUAL_INTERACTION_REQUIRED_BRANDED as MANUAL_INTERACTION_REQUIRED_TITLE_BRANDED,
    SERIES_ADDED_BRANDED as SERIES_ADDED_TITLE_BRANDED,
    SERIES_DELETED_BRANDED as SERIES_DELETED_TITLE_BRANDED,
};

/// `EmailEncryptionType` (stored as an integer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailEncryptionType {
    Preferred = 0,
    Always = 1,
    Never = 2,
}

impl EmailEncryptionType {
    /// Unknown values behave as `Preferred`, like upstream's `switch`
    /// default.
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Always,
            2 => Self::Never,
            _ => Self::Preferred,
        }
    }
}

/// `EmailSettings`, as stored in the `Notifications.Settings` column.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EmailSettings {
    pub server: String,
    pub port: i32,
    /// [`EmailEncryptionType`] as its integer value.
    pub use_encryption: i32,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
}

impl Default for EmailSettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            port: 587,
            use_encryption: EmailEncryptionType::Preferred as i32,
            username: None,
            password: None,
            from: String::new(),
            to: Vec::new(),
            cc: Vec::new(),
            bcc: Vec::new(),
        }
    }
}

impl std::fmt::Debug for EmailSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmailSettings")
            .field("server", &self.server)
            .field("port", &self.port)
            .field("use_encryption", &self.use_encryption)
            .field("username", &self.username.as_ref().map(|_| "<set>"))
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("from", &self.from)
            .field("to", &self.to)
            .field("cc", &self.cc)
            .field("bcc", &self.bcc)
            .finish()
    }
}

/// FluentValidation's `EmailAddress()` check: an `@` that is neither the
/// first nor the last character.
fn is_email_address(value: &str) -> bool {
    match value.find('@') {
        Some(idx) => idx > 0 && idx < value.len() - 1 && value.rfind('@') == Some(idx),
        None => false,
    }
}

impl EmailSettings {
    pub fn encryption(&self) -> EmailEncryptionType {
        EmailEncryptionType::from_i32(self.use_encryption)
    }

    /// Upstream `EmailSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let invalid = |m: &str| Err(NotifyError::InvalidConfig(m.to_string()));
        if self.server.trim().is_empty() {
            return invalid("Server: must not be empty");
        }
        if !(1..=65535).contains(&self.port) {
            return invalid("Port: must be between 1 and 65535");
        }
        if self.from.trim().is_empty() {
            return invalid("From: must not be empty");
        }
        for (field, list) in [("To", &self.to), ("Cc", &self.cc), ("Bcc", &self.bcc)] {
            if let Some(bad) = list.iter().find(|a| !is_email_address(a)) {
                return Err(NotifyError::InvalidConfig(format!(
                    "{field}: '{bad}' is not a valid email address"
                )));
            }
        }
        if self.to.is_empty() && self.cc.is_empty() && self.bcc.is_empty() {
            return invalid("To: at least one of To, Cc or Bcc must be set");
        }
        Ok(())
    }
}

/// A plain-text email, as built by upstream's `SendEmail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailMessage {
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
}

fn parse_address(kind: &str, address: &str) -> Result<Mailbox, NotifyError> {
    Mailbox::from_str(address.trim()).map_err(|e| {
        tracing::error!("{kind} email address '{address}' invalid: {e}");
        NotifyError::InvalidConfig(format!("{kind} email address '{address}' invalid"))
    })
}

impl EmailMessage {
    /// Builds the MIME message (`text/plain`).
    pub fn to_lettre(&self) -> Result<lettre::Message, NotifyError> {
        let mut builder = lettre::Message::builder()
            .from(parse_address("From", &self.from)?)
            .subject(self.subject.clone())
            .header(ContentType::TEXT_PLAIN);
        for a in &self.to {
            builder = builder.to(parse_address("To", a)?);
        }
        for a in &self.cc {
            builder = builder.cc(parse_address("CC", a)?);
        }
        for a in &self.bcc {
            builder = builder.bcc(parse_address("BCC", a)?);
        }
        builder
            .body(self.body.clone())
            .map_err(|e| NotifyError::Other(format!("Unable to build email: {e}")))
    }
}

/// Delivers built emails.
#[async_trait]
pub trait EmailTransport: Send + Sync {
    async fn send(
        &self,
        settings: &EmailSettings,
        message: &EmailMessage,
    ) -> Result<(), NotifyError>;
}

/// SMTP delivery via `lettre` (upstream `Email.Send` with MailKit).
#[derive(Debug, Clone, Copy, Default)]
pub struct SmtpTransport;

fn tls_parameters(server: &str) -> Result<TlsParameters, NotifyError> {
    TlsParameters::new(server.to_string())
        .map_err(|e| NotifyError::Other(format!("Unable to configure TLS: {e}")))
}

#[async_trait]
impl EmailTransport for SmtpTransport {
    async fn send(
        &self,
        settings: &EmailSettings,
        message: &EmailMessage,
    ) -> Result<(), NotifyError> {
        let email = message.to_lettre()?;
        let port = u16::try_from(settings.port)
            .map_err(|_| NotifyError::InvalidConfig("Port: must be between 1 and 65535".into()))?;
        let server = settings.server.as_str();

        // MailKit: Always -> SslOnConnect (465) / StartTls; Never -> None;
        // Preferred -> Auto (SslOnConnect on 465, else STARTTLS when
        // available).
        let tls = match (settings.encryption(), port) {
            (EmailEncryptionType::Never, _) => Tls::None,
            (_, 465) => Tls::Wrapper(tls_parameters(server)?),
            (EmailEncryptionType::Always, _) => Tls::Required(tls_parameters(server)?),
            (EmailEncryptionType::Preferred, _) => Tls::Opportunistic(tls_parameters(server)?),
        };

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(server)
            .port(port)
            .tls(tls)
            .timeout(Some(Duration::from_secs(10)));

        if let Some(username) = settings
            .username
            .as_deref()
            .filter(|u| !u.trim().is_empty())
        {
            tracing::debug!("Authenticating to mail server");
            builder = builder.credentials(Credentials::new(
                username.to_string(),
                settings.password.clone().unwrap_or_default(),
            ));
        }

        tracing::debug!("Sending to mail server");
        builder
            .build()
            .send(email)
            .await
            .map_err(|e| NotifyError::Other(format!("Error sending email: {e}")))?;
        Ok(())
    }
}

/// The email notification.
pub struct Email {
    settings: EmailSettings,
    transport: Arc<dyn EmailTransport>,
}

impl Email {
    pub fn new(settings: EmailSettings) -> Self {
        Self::with_transport(settings, Arc::new(SmtpTransport))
    }

    pub fn with_transport(settings: EmailSettings, transport: Arc<dyn EmailTransport>) -> Self {
        Self {
            settings,
            transport,
        }
    }

    pub fn settings(&self) -> &EmailSettings {
        &self.settings
    }

    /// Builds the message upstream's `SendEmail` would send.
    pub fn build_message(&self, subject: &str, body: &str) -> EmailMessage {
        EmailMessage {
            from: self.settings.from.clone(),
            to: self.settings.to.clone(),
            cc: self.settings.cc.clone(),
            bcc: self.settings.bcc.clone(),
            subject: subject.to_string(),
            body: body.to_string(),
        }
    }

    async fn send_email(&self, subject: &str, body: &str) -> Result<(), NotifyError> {
        let message = self.build_message(subject, body);
        // Validate addresses up front, as upstream parses them first.
        message.to_lettre()?;
        tracing::debug!("Sending email Subject: {subject}");
        match self.transport.send(&self.settings, &message).await {
            Ok(()) => {
                tracing::debug!("Email sent. Subject: {subject}");
                Ok(())
            }
            Err(e) => {
                tracing::error!("Error sending email. Subject: {subject}");
                tracing::debug!("{e}");
                Err(e)
            }
        }
    }
}

#[async_trait]
impl Notification for Email {
    fn name(&self) -> &str {
        "Email"
    }

    fn link(&self) -> &str {
        ""
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, _error: &NotifyError) -> &'static str {
        "Server"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        // Upstream Email does not implement OnRename.
        !matches!(event, NotificationEvent::Rename)
    }

    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.send_email(
            EPISODE_GRABBED_TITLE_BRANDED,
            &format!("{} sent to queue.", m.message),
        )
        .await
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_email(
            EPISODE_DOWNLOADED_TITLE_BRANDED,
            &format!("{} Downloaded and sorted.", m.message),
        )
        .await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_email(
            IMPORT_COMPLETE_TITLE,
            &format!(
                "All expected episode files in {} downloaded and sorted.",
                m.message
            ),
        )
        .await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.send_email(
            EPISODE_DELETED_TITLE_BRANDED,
            &format!("{} deleted.", m.message),
        )
        .await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_email(SERIES_ADDED_TITLE_BRANDED, &m.message)
            .await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_email(SERIES_DELETED_TITLE_BRANDED, &m.message)
            .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_email(HEALTH_ISSUE_TITLE_BRANDED, &check.message)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_email(
            HEALTH_RESTORED_TITLE_BRANDED,
            &format!(
                "The following issue is now resolved: {}",
                previous_check.message
            ),
        )
        .await
    }

    async fn on_application_update(&self, m: &ApplicationUpdateMessage) -> Result<(), NotifyError> {
        self.send_email(APPLICATION_UPDATE_TITLE_BRANDED, &m.message)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_email(
            MANUAL_INTERACTION_REQUIRED_TITLE_BRANDED,
            &format!("{} requires manual interaction.", m.message),
        )
        .await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.send_email(
            "Sonarr - Test Notification",
            "Success! You have properly configured your email notification settings",
        )
        .await
        .map_err(|e| NotifyError::Other(format!("Unable to send test message: {e}")))
    }
}
