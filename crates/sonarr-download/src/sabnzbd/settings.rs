use std::fmt;

use serde::{Deserialize, Serialize};

use super::models::SabnzbdPriority;

/// SABnzbd settings (`SabnzbdSettings`), serialised with the same camelCase
/// names upstream stores in the `DownloadClients.Settings` JSON column.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SabnzbdSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub api_key: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tv_category: Option<String>,
    pub recent_tv_priority: i32,
    pub older_tv_priority: i32,
}

impl Default for SabnzbdSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 8080,
            use_ssl: false,
            url_base: None,
            api_key: None,
            username: None,
            password: None,
            tv_category: Some("tv".to_string()),
            recent_tv_priority: SabnzbdPriority::Default as i32,
            older_tv_priority: SabnzbdPriority::Default as i32,
        }
    }
}

impl SabnzbdSettings {
    /// The category, `""` when unset.
    pub fn category(&self) -> &str {
        self.tv_category.as_deref().unwrap_or("")
    }

    /// Settings-level validation (upstream `SabnzbdSettingsValidator`):
    /// returns error messages; the "category is recommended" rule is a
    /// warning upstream and is not reported here.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let blank = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
        if self.host.trim().is_empty() {
            errors.push("Host is required".to_string());
        }
        if self.port == 0 {
            errors.push("Port must be between 1 and 65535".to_string());
        }
        if blank(&self.username) && blank(&self.api_key) {
            errors
                .push("API Key is required when username/password are not configured".to_string());
        }
        if blank(&self.api_key) {
            if blank(&self.username) {
                errors.push("Username is required when API key is not configured".to_string());
            }
            if blank(&self.password) {
                errors.push("Password is required when API key is not configured".to_string());
            }
        }
        errors
    }
}

impl fmt::Debug for SabnzbdSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redact = |v: &Option<String>| v.as_ref().map(|_| "********");
        f.debug_struct("SabnzbdSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("url_base", &self.url_base)
            .field("api_key", &redact(&self.api_key))
            .field("username", &self.username)
            .field("password", &redact(&self.password))
            .field("tv_category", &self.tv_category)
            .field("recent_tv_priority", &self.recent_tv_priority)
            .field("older_tv_priority", &self.older_tv_priority)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_upstream_json() {
        let json = r#"{"host":"sab","port":8080,"useSsl":true,"urlBase":"/sab","apiKey":"k","username":"u","password":"p","tvCategory":"tv","recentTvPriority":-100,"olderTvPriority":1}"#;
        let s: SabnzbdSettings = serde_json::from_str(json).expect("parse");
        assert!(s.use_ssl);
        assert_eq!(s.older_tv_priority, 1);
        let back = serde_json::to_value(&s).expect("ser");
        assert_eq!(
            back,
            serde_json::from_str::<serde_json::Value>(json).expect("json")
        );
        assert!(!format!("{s:?}").contains("\"k\""));
    }

    #[test]
    fn defaults() {
        let s: SabnzbdSettings = serde_json::from_str("{}").expect("parse");
        assert_eq!(s.port, 8080);
        assert_eq!(s.category(), "tv");
        assert_eq!(s.recent_tv_priority, -100);
    }
}
