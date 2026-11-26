use std::fmt;

use serde::{Deserialize, Serialize};

use super::models::NzbgetPriority;

/// NZBGet settings (`NzbgetSettings`), with upstream's stored camelCase
/// JSON names.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NzbgetSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tv_category: Option<String>,
    pub recent_tv_priority: i32,
    pub older_tv_priority: i32,
    pub add_paused: bool,
}

impl Default for NzbgetSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 6789,
            use_ssl: false,
            url_base: None,
            username: None,
            password: None,
            tv_category: Some("tv".to_string()),
            recent_tv_priority: NzbgetPriority::Normal as i32,
            older_tv_priority: NzbgetPriority::Normal as i32,
            add_paused: false,
        }
    }
}

impl NzbgetSettings {
    /// The category, `""` when unset.
    pub fn category(&self) -> &str {
        self.tv_category.as_deref().unwrap_or("")
    }

    /// Settings-level validation (upstream `NzbgetSettingsValidator`),
    /// without the "category is recommended" warning.
    pub fn validate(&self) -> Vec<String> {
        let blank = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
        let mut errors = Vec::new();
        if self.host.trim().is_empty() {
            errors.push("Host is required".to_string());
        }
        if self.port == 0 {
            errors.push("Port must be between 1 and 65535".to_string());
        }
        if blank(&self.username) && !blank(&self.password) {
            errors.push("Username is required when a password is set".to_string());
        }
        if blank(&self.password) && !blank(&self.username) {
            errors.push("Password is required when a username is set".to_string());
        }
        errors
    }
}

impl fmt::Debug for NzbgetSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NzbgetSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_ssl", &self.use_ssl)
            .field("url_base", &self.url_base)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "********"))
            .field("tv_category", &self.tv_category)
            .field("recent_tv_priority", &self.recent_tv_priority)
            .field("older_tv_priority", &self.older_tv_priority)
            .field("add_paused", &self.add_paused)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_upstream_json() {
        let json = r#"{"host":"nzbget","port":6789,"useSsl":false,"urlBase":null,"username":"u","password":"p","tvCategory":"tv","recentTvPriority":50,"olderTvPriority":0,"addPaused":true}"#;
        let s: NzbgetSettings = serde_json::from_str(json).expect("parse");
        assert!(s.add_paused);
        assert_eq!(s.recent_tv_priority, 50);
        assert_eq!(
            serde_json::to_value(&s).expect("ser"),
            serde_json::from_str::<serde_json::Value>(json).expect("json")
        );
        assert!(!format!("{s:?}").contains("\"p\""));
    }
}
