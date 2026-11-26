//! Forms-authentication session tickets (upstream: the ASP.NET cookie
//! handler's `{instanceName}Auth` cookie with a 7-day sliding expiry).
//!
//! Upstream's cookie value is an ASP.NET Data Protection payload we cannot
//! read, so tickets here are our own format: `v1.<payload>.<mac>`, where
//! `payload` is base64url JSON (`user`, `identifier`, issue/expiry times,
//! whether the cookie is persistent) and `mac` an HMAC-SHA256 over it with a
//! 32-byte key kept in `<app data>/auth-cookie.key`. A cookie issued by
//! upstream Sonarr is simply not valid here, so the user signs in again.

use std::path::{Path, PathBuf};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Duration, TimeZone, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use super::password::random_bytes;
use super::AuthError;

/// `CookieAuthenticationOptions.ExpireTimeSpan`.
pub const SESSION_LIFETIME_DAYS: i64 = 7;

/// File (under the app data folder) holding the signing key.
pub const KEY_FILE: &str = "auth-cookie.key";

const KEY_LEN: usize = 32;
const VERSION: &str = "v1";

/// The cookie name upstream derives from `InstanceName`: diacritics
/// removed, every run of characters other than ASCII letters and digits
/// dropped, then `Auth` appended (`Sonarr` → `SonarrAuth`).
pub fn cookie_name(instance_name: &str) -> String {
    let cleaned: String = instance_name
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .filter(char::is_ascii_alphanumeric)
        .collect();
    format!("{cleaned}Auth")
}

/// What a session cookie says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTicket {
    /// The `user` claim.
    #[serde(rename = "u")]
    pub username: String,
    /// The `identifier` claim (user GUID).
    #[serde(rename = "i")]
    pub identifier: String,
    /// Issue time, Unix seconds.
    #[serde(rename = "iat")]
    pub issued: i64,
    /// Expiry, Unix seconds.
    #[serde(rename = "exp")]
    pub expires: i64,
    /// `AuthenticationProperties.IsPersistent` ("Remember me").
    #[serde(rename = "p")]
    pub persistent: bool,
}

impl SessionTicket {
    /// A ticket issued at `now`, valid for [`SESSION_LIFETIME_DAYS`].
    pub fn new(username: &str, identifier: &str, persistent: bool, now: DateTime<Utc>) -> Self {
        Self {
            username: username.to_string(),
            identifier: identifier.to_string(),
            issued: now.timestamp(),
            expires: (now + Duration::days(SESSION_LIFETIME_DAYS)).timestamp(),
            persistent,
        }
    }

    pub fn expires_at(&self) -> DateTime<Utc> {
        Utc.timestamp_opt(self.expires, 0)
            .single()
            .unwrap_or_default()
    }

    pub fn is_valid_at(&self, now: DateTime<Utc>) -> bool {
        now.timestamp() < self.expires
    }

    /// ASP.NET's sliding expiration: re-issue once more than half the
    /// lifetime has passed.
    pub fn needs_renewal(&self, now: DateTime<Utc>) -> bool {
        let half = (self.expires - self.issued) / 2;
        now.timestamp() - self.issued > half
    }

    /// The same session re-issued at `now`.
    pub fn renewed(&self, now: DateTime<Utc>) -> Self {
        Self::new(&self.username, &self.identifier, self.persistent, now)
    }
}

/// Signs and verifies [`SessionTicket`]s.
#[derive(Clone)]
pub struct SessionCodec {
    key: [u8; KEY_LEN],
}

impl std::fmt::Debug for SessionCodec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionCodec(<key redacted>)")
    }
}

impl SessionCodec {
    pub fn from_key(key: [u8; KEY_LEN]) -> Self {
        Self { key }
    }

    /// A codec with a fresh random key (sessions do not survive a restart).
    pub fn random() -> Result<Self, AuthError> {
        let mut key = [0u8; KEY_LEN];
        random_bytes(&mut key).map_err(|e| AuthError::Random(e.to_string()))?;
        Ok(Self { key })
    }

    /// Reads the key from `<app_data>/auth-cookie.key`, creating it (mode
    /// 0600) when missing or malformed. Blocking file I/O.
    pub fn load_or_create(app_data: &Path) -> Result<Self, AuthError> {
        let path = key_path(app_data);
        match std::fs::read(&path) {
            Ok(bytes) if bytes.len() == KEY_LEN => {
                let mut key = [0u8; KEY_LEN];
                key.copy_from_slice(&bytes);
                return Ok(Self { key });
            }
            Ok(_) => tracing::warn!(
                target: "sonarr::Auth",
                "{} is malformed, generating a new session key (existing sessions end)",
                path.display()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AuthError::Io(format!("{}: {e}", path.display()))),
        }
        let codec = Self::random()?;
        write_key(&path, &codec.key)?;
        Ok(codec)
    }

    fn mac(&self, payload: &str) -> Option<Hmac<Sha256>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).ok()?;
        mac.update(VERSION.as_bytes());
        mac.update(b".");
        mac.update(payload.as_bytes());
        Some(mac)
    }

    /// The cookie value for `ticket`.
    pub fn encode(&self, ticket: &SessionTicket) -> String {
        let json = serde_json::to_vec(ticket).unwrap_or_default();
        let payload = URL_SAFE_NO_PAD.encode(json);
        let tag = self
            .mac(&payload)
            .map(|m| URL_SAFE_NO_PAD.encode(m.finalize().into_bytes()))
            .unwrap_or_default();
        format!("{VERSION}.{payload}.{tag}")
    }

    /// The ticket in `value` when its signature is valid (expiry is not
    /// checked here; see [`SessionCodec::validate`]).
    pub fn decode(&self, value: &str) -> Option<SessionTicket> {
        let mut parts = value.trim().splitn(3, '.');
        let (version, payload, tag) = (parts.next()?, parts.next()?, parts.next()?);
        if version != VERSION {
            return None;
        }
        let tag = URL_SAFE_NO_PAD.decode(tag).ok()?;
        self.mac(payload)?.verify_slice(&tag).ok()?;
        let json = URL_SAFE_NO_PAD.decode(payload).ok()?;
        serde_json::from_slice(&json).ok()
    }

    /// The ticket when it is authentic and unexpired at `now`.
    pub fn validate(&self, value: &str, now: DateTime<Utc>) -> Option<SessionTicket> {
        self.decode(value).filter(|t| t.is_valid_at(now))
    }
}

/// `<app_data>/auth-cookie.key`.
pub fn key_path(app_data: &Path) -> PathBuf {
    app_data.join(KEY_FILE)
}

fn write_key(path: &Path, key: &[u8]) -> Result<(), AuthError> {
    use std::io::Write as _;
    let io = |e: std::io::Error| AuthError::Io(format!("{}: {e}", path.display()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(io)?;
    file.write_all(key).map_err(io)?;
    file.sync_all().map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_names_follow_upstream() {
        assert_eq!(cookie_name("Sonarr"), "SonarrAuth");
        assert_eq!(cookie_name("Sonarr 4K"), "Sonarr4KAuth");
        assert_eq!(cookie_name("Sónarr-Ánime"), "SonarrAnimeAuth");
    }

    #[test]
    fn tickets_round_trip_and_reject_tampering() {
        let codec = SessionCodec::random().unwrap();
        let now = Utc::now();
        let t = SessionTicket::new("admin", "id-1", true, now);
        let v = codec.encode(&t);
        assert_eq!(codec.validate(&v, now), Some(t.clone()));
        assert!(codec
            .validate(&v, now + Duration::days(SESSION_LIFETIME_DAYS))
            .is_none());
        let other = SessionCodec::random().unwrap();
        assert!(other.decode(&v).is_none());
        let mut tampered = v.clone();
        tampered.replace_range(5..6, if &v[5..6] == "A" { "B" } else { "A" });
        assert!(codec.decode(&tampered).is_none());
        assert!(codec.decode("garbage").is_none());
    }

    #[test]
    fn sliding_renewal_after_half_life() {
        let now = Utc::now();
        let t = SessionTicket::new("a", "b", false, now);
        assert!(!t.needs_renewal(now + Duration::days(3)));
        assert!(t.needs_renewal(now + Duration::days(4)));
        let r = t.renewed(now + Duration::days(4));
        assert_eq!(r.expires, (now + Duration::days(11)).timestamp());
    }

    #[test]
    fn key_is_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let a = SessionCodec::load_or_create(dir.path()).unwrap();
        let b = SessionCodec::load_or_create(dir.path()).unwrap();
        let t = SessionTicket::new("a", "b", false, Utc::now());
        assert!(b.decode(&a.encode(&t)).is_some());
    }
}
