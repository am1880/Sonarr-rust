use serde::{Deserialize, Serialize};

/// qBittorrent settings, stored as upstream's `QBittorrentSettings` JSON
/// (camelCase field names, enums as integers).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QBittorrentSettings {
    pub host: String,
    pub port: u16,
    pub use_ssl: bool,
    pub url_base: Option<String>,
    pub api_key: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub tv_category: Option<String>,
    pub tv_imported_category: Option<String>,
    /// [`QBittorrentPriority`] as integer.
    pub recent_tv_priority: i32,
    /// [`QBittorrentPriority`] as integer.
    pub older_tv_priority: i32,
    /// [`QBittorrentState`] as integer.
    pub initial_state: i32,
    pub sequential_order: bool,
    pub first_and_last: bool,
    /// [`QBittorrentContentLayout`] as integer.
    pub content_layout: i32,
    pub add_series_tags: bool,
    /// [`QBittorrentSeedTimeType`] as integer.
    pub seed_time_type: i32,
}

impl Default for QBittorrentSettings {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 8080,
            use_ssl: false,
            url_base: None,
            api_key: None,
            username: None,
            password: None,
            tv_category: Some("tv-sonarr".to_string()),
            tv_imported_category: None,
            recent_tv_priority: QBittorrentPriority::Last as i32,
            older_tv_priority: QBittorrentPriority::Last as i32,
            initial_state: QBittorrentState::Start as i32,
            sequential_order: false,
            first_and_last: false,
            content_layout: QBittorrentContentLayout::Default as i32,
            add_series_tags: false,
            seed_time_type: QBittorrentSeedTimeType::Total as i32,
        }
    }
}

/// Queue position for new torrents (`QBittorrentPriority.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum QBittorrentPriority {
    Last = 0,
    First = 1,
}

/// Initial state for new torrents (`QBittorrentState.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum QBittorrentState {
    Start = 0,
    ForceStart = 1,
    Stop = 2,
}

/// Torrent content layout (`QBittorrentContentLayout.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum QBittorrentContentLayout {
    Default = 0,
    Original = 1,
    Subfolder = 2,
}

/// How the indexer's seed time is sent (`QBittorrentSeedTimeType.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum QBittorrentSeedTimeType {
    Total = 0,
    Inactive = 1,
}

impl QBittorrentSettings {
    pub(crate) fn tv_category(&self) -> Option<&str> {
        super::torrent_base::non_blank(&self.tv_category)
    }

    pub(crate) fn tv_imported_category(&self) -> Option<&str> {
        super::torrent_base::non_blank(&self.tv_imported_category)
    }

    pub(crate) fn api_key(&self) -> Option<&str> {
        super::torrent_base::non_blank(&self.api_key)
    }

    pub(crate) fn username(&self) -> Option<&str> {
        super::torrent_base::non_blank(&self.username)
    }

    pub(crate) fn password(&self) -> Option<&str> {
        super::torrent_base::non_blank(&self.password)
    }

    pub(crate) fn has_username_or_password(&self) -> bool {
        self.username().is_some() || self.password().is_some()
    }

    pub(crate) fn initial_state(&self) -> Option<QBittorrentState> {
        match self.initial_state {
            0 => Some(QBittorrentState::Start),
            1 => Some(QBittorrentState::ForceStart),
            2 => Some(QBittorrentState::Stop),
            _ => None,
        }
    }

    pub(crate) fn inactive_seed_time(&self) -> bool {
        self.seed_time_type == QBittorrentSeedTimeType::Inactive as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_upstream_settings_json() {
        let json = r#"{
            "host": "qbit", "port": 8090, "useSsl": true, "urlBase": "/qb",
            "username": "admin", "password": "secret", "tvCategory": "tv",
            "tvImportedCategory": "tv-done", "recentTvPriority": 1, "olderTvPriority": 0,
            "initialState": 1, "sequentialOrder": true, "firstAndLast": true,
            "contentLayout": 2, "addSeriesTags": true, "seedTimeType": 1
        }"#;
        let s: QBittorrentSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.host, "qbit");
        assert_eq!(s.port, 8090);
        assert_eq!(s.tv_imported_category.as_deref(), Some("tv-done"));
        assert_eq!(s.initial_state(), Some(QBittorrentState::ForceStart));
        assert!(s.inactive_seed_time());
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["tvCategory"], "tv");
        assert_eq!(back["firstAndLast"], true);
    }

    #[test]
    fn defaults_match_upstream() {
        let s: QBittorrentSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.host, "localhost");
        assert_eq!(s.port, 8080);
        assert_eq!(s.tv_category.as_deref(), Some("tv-sonarr"));
    }
}
