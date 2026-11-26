//! Pushover notification, ported from upstream
//! `NzbDrone.Core/Notifications/Pushover`.

use std::io::Write;

use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use async_trait::async_trait;
use base64::Engine;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::common::{
    error_message, health_restored_message, is_blank, null_default, send, titles, Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};

const URL: &str = "https://api.pushover.net/1/messages.json";

/// Pushover priority (upstream `PushoverPriority`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushoverPriority {
    Silent = -2,
    Quiet = -1,
    Normal = 0,
    High = 1,
    Emergency = 2,
}

impl PushoverPriority {
    pub fn from_i32(value: i32) -> Option<Self> {
        Some(match value {
            -2 => Self::Silent,
            -1 => Self::Quiet,
            0 => Self::Normal,
            1 => Self::High,
            2 => Self::Emergency,
            _ => return None,
        })
    }
}

/// Settings of a Pushover connection (upstream `PushoverSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PushoverSettings {
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    #[serde(deserialize_with = "null_default")]
    pub user_key: String,
    #[serde(deserialize_with = "null_default")]
    pub devices: Vec<String>,
    /// A [`PushoverPriority`] value.
    pub priority: i32,
    /// Seconds between retries (emergency priority).
    pub retry: i32,
    /// Seconds until retries stop (emergency priority).
    pub expire: i32,
    /// Message time to live in seconds; 0 for none.
    pub ttl: i32,
    #[serde(deserialize_with = "null_default")]
    pub sound: String,
    /// 64 hex characters (AES-256 key) for end-to-end encryption.
    #[serde(deserialize_with = "null_default")]
    pub encryption_key: String,
}

impl PushoverSettings {
    fn is_emergency(&self) -> bool {
        PushoverPriority::from_i32(self.priority) == Some(PushoverPriority::Emergency)
    }

    /// Upstream `PushoverSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(!is_blank(&self.user_key), "UserKey", "must not be empty");
        if self.is_emergency() {
            v.check(
                (30..=86400).contains(&self.retry),
                "Retry",
                "must be between 30 and 86400",
            );
        }
        v.check(self.ttl >= 0, "Ttl", "must be greater than or equal to '0'");
        if !is_blank(&self.encryption_key) {
            v.check(
                self.encryption_key.len() == 64
                    && self.encryption_key.chars().all(|c| c.is_ascii_hexdigit()),
                "EncryptionKey",
                "must be 64 hexadecimal characters",
            );
        }
        v.finish()
    }
}

fn hex_to_bytes(hex: &str) -> Result<Vec<u8>, NotifyError> {
    if !hex.len().is_multiple_of(2) {
        return Err(NotifyError::InvalidConfig(
            "EncryptionKey: must be 64 hexadecimal characters".into(),
        ));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|b| u8::from_str_radix(b, 16).ok())
                .ok_or_else(|| {
                    NotifyError::InvalidConfig(
                        "EncryptionKey: must be 64 hexadecimal characters".into(),
                    )
                })
        })
        .collect()
}

/// Upstream `EncryptField`: gzip, AES-256-CBC (PKCS7, random IV), then
/// HMAC-SHA256 over `iv || ciphertext`; base64 of `iv || ciphertext || mac`.
pub(crate) fn encrypt_field(plaintext: &str, key: &[u8]) -> Result<String, NotifyError> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(plaintext.as_bytes())?;
    let compressed = encoder.finish()?;

    let mut iv = [0u8; 16];
    getrandom::getrandom(&mut iv)
        .map_err(|e| NotifyError::Other(format!("Unable to generate IV: {e}")))?;

    let encryptor = cbc::Encryptor::<aes::Aes256>::new_from_slices(key, &iv)
        .map_err(|_| NotifyError::InvalidConfig("EncryptionKey: invalid key length".into()))?;
    let ciphertext = encryptor.encrypt_padded_vec_mut::<Pkcs7>(&compressed);

    let mut payload = Vec::with_capacity(16 + ciphertext.len() + 32);
    payload.extend_from_slice(&iv);
    payload.extend_from_slice(&ciphertext);

    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key)
        .map_err(|_| NotifyError::InvalidConfig("EncryptionKey: invalid key length".into()))?;
    mac.update(&payload);
    payload.extend_from_slice(&mac.finalize().into_bytes());

    Ok(base64::engine::general_purpose::STANDARD.encode(payload))
}

/// Pushover notification.
#[derive(Debug, Clone)]
pub struct Pushover {
    settings: PushoverSettings,
    client: reqwest::Client,
    url: String,
}

impl Pushover {
    pub fn new(settings: PushoverSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: PushoverSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            url: URL.to_string(),
        }
    }

    /// Overrides the messages endpoint (tests).
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    pub fn settings(&self) -> &PushoverSettings {
        &self.settings
    }

    /// Upstream `PushoverProxy.SendNotification`.
    pub async fn send_notification(&self, title: &str, message: &str) -> Result<(), NotifyError> {
        let s = &self.settings;
        let encrypted = !is_blank(&s.encryption_key);
        let (title, message) = if encrypted {
            let key = hex_to_bytes(&s.encryption_key)?;
            (encrypt_field(title, &key)?, encrypt_field(message, &key)?)
        } else {
            (title.to_string(), message.to_string())
        };

        let mut form: Vec<(&str, String)> = vec![
            ("token", s.api_key.clone()),
            ("user", s.user_key.clone()),
            ("device", s.devices.join(",")),
            ("title", title),
            ("message", message),
            ("priority", s.priority.to_string()),
        ];
        if encrypted {
            form.push(("encrypted", "1".into()));
        }
        if s.is_emergency() {
            form.push(("retry", s.retry.to_string()));
            form.push(("expire", s.expire.to_string()));
        }
        if s.ttl > 0 {
            form.push(("ttl", s.ttl.to_string()));
        }
        if !is_blank(&s.sound) {
            form.push(("sound", s.sound.clone()));
        }

        send(self.client.post(&self.url).form(&form)).await?;
        Ok(())
    }
}

#[async_trait]
impl Notification for Pushover {
    fn name(&self) -> &str {
        "Pushover"
    }

    fn link(&self) -> &str {
        "https://pushover.net/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, _error: &NotifyError) -> &'static str {
        "ApiKey"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_GRABBED, &message.message)
            .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::EPISODE_DOWNLOADED, &message.message)
            .await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_notification(titles::IMPORT_COMPLETE, &message.message)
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
        self.send_notification(titles::HEALTH_ISSUE, &check.message)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(
            titles::HEALTH_RESTORED,
            &health_restored_message(&previous_check.message),
        )
        .await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::APPLICATION_UPDATE, &message.message)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::MANUAL_INTERACTION_REQUIRED, &message.message)
            .await
    }

    /// Upstream `PushoverProxy.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        self.send_notification("Test Notification", "This is a test message from Sonarr")
            .await
            .map_err(|e| {
                let message = error_message(&e, "POST");
                tracing::error!("Unable to send test message: {}", message);
                NotifyError::Other(format!("Unable to send test message: {message}"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockDecryptMut;
    use std::io::Read;

    #[test]
    fn encryption_round_trips() {
        let key = hex_to_bytes(&"ab".repeat(32)).unwrap();
        let encoded = encrypt_field("hello world", &key).unwrap();
        let data = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        let (body, mac) = data.split_at(data.len() - 32);
        let mut check = <Hmac<Sha256> as Mac>::new_from_slice(&key).unwrap();
        check.update(body);
        check.verify_slice(mac).unwrap();
        let (iv, ciphertext) = body.split_at(16);
        let decryptor = cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, iv).unwrap();
        let compressed = decryptor
            .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
            .unwrap();
        let mut plain = String::new();
        flate2::read::GzDecoder::new(&compressed[..])
            .read_to_string(&mut plain)
            .unwrap();
        assert_eq!(plain, "hello world");
    }

    #[test]
    fn validation() {
        let mut s = PushoverSettings {
            user_key: "u".into(),
            ..Default::default()
        };
        assert!(s.validate().is_ok());
        s.priority = 2;
        s.retry = 10;
        assert!(s.validate().is_err());
        s.retry = 60;
        assert!(s.validate().is_ok());
        s.encryption_key = "zz".into();
        assert!(s.validate().is_err());
    }
}
