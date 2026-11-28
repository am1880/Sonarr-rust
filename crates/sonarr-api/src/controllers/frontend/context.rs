//! Services the frontend controllers need beyond [`AppState`]: the UI
//! folder, Forms-auth sessions and the `config.xml` store behind
//! `config/host`. The binary installs one [`Frontend`] as an axum
//! `Extension` (`router(state).layer(Extension(Arc::new(frontend)))`);
//! without it the UI answers "not installed", login is unavailable and
//! `config/host` is a 500.
//!
//! [`AppState`]: crate::state::AppState

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::{header, HeaderMap, HeaderValue};
use chrono::{DateTime, Utc};
use sonarr_core::services::auth::{cookie_name, SessionCodec, SessionTicket};

use crate::config::ApiConfig;
use crate::error::ApiError;
use crate::services::UiSessionValidator;

/// The `config.xml` side of `config/host` (upstream `IConfigFileProvider`
/// `GetConfigDictionary` / `SaveConfigDictionary`), implemented by the
/// binary.
#[async_trait]
pub trait HostConfigStore: Send + Sync {
    /// Every `config.xml` setting under its upstream name (`Port`,
    /// `AuthenticationMethod`, ...), in upstream's string form (`True`,
    /// PascalCase enum names). Contains secrets; never log it.
    async fn values(&self) -> Result<BTreeMap<String, String>, ApiError>;

    /// Writes the settings whose value differs (names matched
    /// case-insensitively; `ApiKey` and unknown names ignored) and returns
    /// the HTTP configuration to apply from now on.
    async fn save(&self, values: BTreeMap<String, String>) -> Result<ApiConfig, ApiError>;

    /// `ResetApiKeyCommand`: stores a newly generated API key and returns
    /// the HTTP configuration to apply from now on.
    async fn reset_api_key(&self) -> Result<ApiConfig, ApiError> {
        Err(ApiError::Internal(
            "this configuration store cannot reset the API key".into(),
        ))
    }
}

/// Forms-authentication sessions: the `{instanceName}Auth` cookie.
#[derive(Debug, Clone)]
pub struct FormsSessions {
    codec: SessionCodec,
    cookie_name: String,
}

impl FormsSessions {
    /// Upstream fixes the cookie name from `InstanceName` at startup.
    pub fn new(codec: SessionCodec, instance_name: &str) -> Self {
        Self {
            codec,
            cookie_name: cookie_name(instance_name),
        }
    }

    pub fn cookie_name(&self) -> &str {
        &self.cookie_name
    }

    pub fn codec(&self) -> &SessionCodec {
        &self.codec
    }

    /// The valid session ticket carried by `headers`, if any.
    pub fn ticket(&self, headers: &HeaderMap, now: DateTime<Utc>) -> Option<SessionTicket> {
        cookie_values(headers, &self.cookie_name)
            .into_iter()
            .find_map(|v| self.codec.validate(&v, now))
    }

    /// `Set-Cookie` for `ticket`, as ASP.NET's cookie handler writes it:
    /// `expires` only for persistent ("remember me") sessions, `path` the
    /// URL base (or `/`), `samesite=lax`, `httponly`, `secure` on HTTPS.
    pub fn set_cookie(&self, ticket: &SessionTicket, path_base: &str, https: bool) -> String {
        let mut cookie = format!("{}={}", self.cookie_name, self.codec.encode(ticket));
        if ticket.persistent {
            cookie.push_str("; expires=");
            cookie.push_str(&http_date(ticket.expires_at()));
        }
        push_attributes(&mut cookie, path_base, https);
        cookie
    }

    /// `Set-Cookie` that deletes the session cookie (`SignOutAsync`).
    pub fn delete_cookie(&self, path_base: &str, https: bool) -> String {
        let mut cookie = format!(
            "{}=; expires=Thu, 01 Jan 1970 00:00:00 GMT",
            self.cookie_name
        );
        push_attributes(&mut cookie, path_base, https);
        cookie
    }
}

fn push_attributes(cookie: &mut String, path_base: &str, https: bool) {
    let path = if path_base.is_empty() { "/" } else { path_base };
    cookie.push_str("; path=");
    cookie.push_str(path);
    if https {
        cookie.push_str("; secure");
    }
    cookie.push_str("; samesite=lax; httponly");
}

/// RFC 1123 date as cookies use it.
pub fn http_date(t: DateTime<Utc>) -> String {
    t.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// Values of the cookie `name` in every `Cookie` header.
pub fn cookie_values(headers: &HeaderMap, name: &str) -> Vec<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| {
            let (k, v) = pair.trim().split_once('=')?;
            (k.trim() == name).then(|| v.trim().trim_matches('"').to_string())
        })
        .collect()
}

impl UiSessionValidator for FormsSessions {
    fn is_authenticated(&self, headers: &HeaderMap) -> bool {
        self.ticket(headers, Utc::now()).is_some()
    }
}

/// Frontend services, shared as an `Extension<Arc<Frontend>>`.
pub struct Frontend {
    ui_folder: Option<PathBuf>,
    sessions: Option<Arc<FormsSessions>>,
    host_config: Option<Arc<dyn HostConfigStore>>,
    /// Generated HTML per (file, URL base), like upstream's
    /// `_generatedContent` in production.
    pub(crate) html_cache: Mutex<HashMap<(PathBuf, String), String>>,
}

impl std::fmt::Debug for Frontend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frontend")
            .field("ui_folder", &self.ui_folder)
            .field("sessions", &self.sessions.is_some())
            .field("host_config", &self.host_config.is_some())
            .finish()
    }
}

impl Frontend {
    /// `ui_folder` is upstream's `<startup folder>/UI`; `None` when there is
    /// no UI bundle at all.
    pub fn new(ui_folder: Option<PathBuf>) -> Self {
        Self {
            ui_folder,
            sessions: None,
            host_config: None,
            html_cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_sessions(mut self, sessions: Arc<FormsSessions>) -> Self {
        self.sessions = Some(sessions);
        self
    }

    pub fn with_host_config(mut self, store: Arc<dyn HostConfigStore>) -> Self {
        self.host_config = Some(store);
        self
    }

    pub fn ui_folder(&self) -> Option<&Path> {
        self.ui_folder.as_deref()
    }

    pub fn sessions(&self) -> Option<&Arc<FormsSessions>> {
        self.sessions.as_ref()
    }

    pub fn host_config(&self) -> Option<&Arc<dyn HostConfigStore>> {
        self.host_config.as_ref()
    }

    /// Drops generated HTML (after a configuration change).
    pub fn clear_cache(&self) {
        match self.html_cache.lock() {
            Ok(mut c) => c.clear(),
            Err(p) => p.into_inner().clear(),
        }
    }
}

/// Appends a `Set-Cookie` header.
pub fn append_set_cookie(headers: &mut HeaderMap, cookie: &str) {
    if let Ok(v) = HeaderValue::from_str(cookie) {
        headers.append(header::SET_COOKIE, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies() {
        let s = FormsSessions::new(SessionCodec::random().unwrap(), "Sonarr");
        let now = Utc::now();
        let t = SessionTicket::new("admin", "id", false, now);
        let set = s.set_cookie(&t, "/tv", false);
        assert!(set.starts_with("SonarrAuth=v1."));
        assert!(set.ends_with("; path=/tv; samesite=lax; httponly"));
        assert!(!set.contains("expires"));
        let value = set.split(';').next().unwrap();
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("other=1; {value}")).unwrap(),
        );
        assert_eq!(s.ticket(&h, now), Some(t.clone()));
        assert!(s.is_authenticated(&h));
        let p = SessionTicket::new("admin", "id", true, now);
        assert!(s.set_cookie(&p, "", true).contains("; expires="));
        assert!(s.set_cookie(&p, "", true).contains("; path=/; secure;"));
        assert!(s
            .delete_cookie("", false)
            .starts_with("SonarrAuth=; expires=Thu, 01 Jan 1970"));
    }
}
