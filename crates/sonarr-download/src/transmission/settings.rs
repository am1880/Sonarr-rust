use serde::{Deserialize, Serialize};

/// Transmission / Vuze settings, stored as upstream's `TransmissionSettings`
/// JSON (camelCase field names, enums as integers).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TransmissionSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Upstream defaults this to `"tv-sonarr"` for new clients but to
    /// `null` when the stored JSON has no value, so deserialisation does too.
    #[serde(default)]
    pub tv_category: Option<String>,
    pub tv_imported_category: Option<String>,
    pub tv_directory: Option<String>,
    /// [`TransmissionPriority`] as integer.
    pub recent_tv_priority: i32,
    /// [`TransmissionPriority`] as integer.
    pub older_tv_priority: i32,
    pub add_paused: bool,
}

impl Default for TransmissionSettings {
    /// Settings for a newly added client.
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 9091,
            use_ssl: false,
            url_base: Some("/transmission/".to_string()),
            username: None,
            password: None,
            tv_category: Some("tv-sonarr".to_string()),
            tv_imported_category: None,
            tv_directory: None,
            recent_tv_priority: TransmissionPriority::Last as i32,
            older_tv_priority: TransmissionPriority::Last as i32,
            add_paused: false,
        }
    }
}

/// Queue position for new torrents (`TransmissionPriority.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum TransmissionPriority {
    Last = 0,
    First = 1,
}

impl TransmissionSettings {
    pub(crate) fn tv_category(&self) -> Option<&str> {
        crate::qbittorrent::torrent_base::non_blank(&self.tv_category)
    }

    pub(crate) fn tv_imported_category(&self) -> Option<&str> {
        crate::qbittorrent::torrent_base::non_blank(&self.tv_imported_category)
    }

    pub(crate) fn tv_directory(&self) -> Option<&str> {
        crate::qbittorrent::torrent_base::non_blank(&self.tv_directory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_upstream_settings_json() {
        let json = r#"{
            "host": "tr", "port": 9092, "useSsl": false, "urlBase": "/transmission/",
            "username": "u", "password": "p", "tvCategory": "sonarr",
            "tvImportedCategory": "done", "tvDirectory": "/downloads/tv",
            "recentTvPriority": 1, "olderTvPriority": 0, "addPaused": true
        }"#;
        let s: TransmissionSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.port, 9092);
        assert_eq!(s.tv_category(), Some("sonarr"));
        assert_eq!(s.tv_directory(), Some("/downloads/tv"));
        assert!(s.add_paused);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["tvImportedCategory"], "done");
    }

    #[test]
    fn missing_category_deserialises_as_none() {
        let s: TransmissionSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.tv_category, None);
        assert_eq!(s.port, 9091);
        assert_eq!(s.url_base.as_deref(), Some("/transmission/"));
        assert_eq!(
            TransmissionSettings::default().tv_category.as_deref(),
            Some("tv-sonarr")
        );
    }
}
