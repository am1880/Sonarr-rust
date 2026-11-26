//! qBittorrent Web API payloads (`QBittorrentTorrent.cs`,
//! `QBittorrentPreferences.cs`, `QBittorrentLabel.cs`).

use serde::{Deserialize, Deserializer};

/// Action qBittorrent takes when a torrent reaches its share limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QBittorrentMaxRatioAction {
    #[default]
    Pause,
    Remove,
    EnableSuperSeeding,
    DeleteFiles,
}

impl<'de> Deserialize<'de> for QBittorrentMaxRatioAction {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match i64::deserialize(d)? {
            1 => Self::Remove,
            2 => Self::EnableSuperSeeding,
            3 => Self::DeleteFiles,
            _ => Self::Pause,
        })
    }
}

/// Global settings from `/api/v2/app/preferences` (or `/query/preferences`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct QBittorrentPreferences {
    #[serde(deserialize_with = "null_to_default")]
    pub save_path: String,
    pub max_ratio_enabled: bool,
    pub max_ratio: f32,
    pub max_seeding_time_enabled: bool,
    /// Minutes.
    pub max_seeding_time: i64,
    pub max_inactive_seeding_time_enabled: bool,
    /// Minutes.
    pub max_inactive_seeding_time: i64,
    #[serde(rename = "max_ratio_act")]
    pub max_ratio_action: QBittorrentMaxRatioAction,
    pub queueing_enabled: bool,
    #[serde(rename = "dht")]
    pub dht_enabled: bool,
}

impl Default for QBittorrentPreferences {
    fn default() -> Self {
        Self {
            save_path: String::new(),
            max_ratio_enabled: false,
            max_ratio: 0.0,
            max_seeding_time_enabled: false,
            max_seeding_time: 0,
            max_inactive_seeding_time_enabled: false,
            max_inactive_seeding_time: 0,
            max_ratio_action: QBittorrentMaxRatioAction::Pause,
            queueing_enabled: true,
            dht_enabled: false,
        }
    }
}

/// A torrent from `/api/v2/torrents/info` (or `/query/torrents`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct QBittorrentTorrent {
    #[serde(deserialize_with = "null_to_default")]
    pub hash: String,
    #[serde(deserialize_with = "null_to_default")]
    pub name: String,
    pub size: i64,
    pub progress: f64,
    /// Seconds. qBittorrent has been seen to send values beyond `u64`.
    #[serde(deserialize_with = "big_int")]
    pub eta: i128,
    #[serde(deserialize_with = "null_to_default")]
    pub state: String,
    pub label: Option<String>,
    pub category: Option<String>,
    pub save_path: Option<String>,
    /// qBittorrent 5.0+ (API 2.11.2); empty when there is no root folder.
    pub root_path: Option<String>,
    pub content_path: Option<String>,
    pub ratio: f32,
    /// -2 = use global, -1 = unlimited.
    pub ratio_limit: f32,
    /// Seconds; not provided by the list API.
    pub seeding_time: Option<i64>,
    /// Minutes; -2 = use global, -1 = unlimited.
    pub seeding_time_limit: i64,
    /// Minutes; -2 = use global, -1 = unlimited.
    pub inactive_seeding_time_limit: i64,
    /// Unix seconds of the last chunk up/download.
    pub last_activity: i64,
}

impl Default for QBittorrentTorrent {
    fn default() -> Self {
        Self {
            hash: String::new(),
            name: String::new(),
            size: 0,
            progress: 0.0,
            eta: 0,
            state: String::new(),
            label: None,
            category: None,
            save_path: None,
            root_path: None,
            content_path: None,
            ratio: 0.0,
            ratio_limit: -2.0,
            seeding_time: None,
            seeding_time_limit: -2,
            inactive_seeding_time_limit: -2,
            last_activity: 0,
        }
    }
}

/// `/api/v2/torrents/properties` (or `/query/propertiesGeneral/{hash}`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct QBittorrentTorrentProperties {
    pub hash: Option<String>,
    pub save_path: Option<String>,
    /// Seconds.
    pub seeding_time: i64,
}

/// One entry of `/api/v2/torrents/files`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct QBittorrentTorrentFile {
    #[serde(deserialize_with = "null_to_default")]
    pub name: String,
}

/// A category from `/api/v2/torrents/categories`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QBittorrentLabel {
    pub name: Option<String>,
    pub save_path: Option<String>,
}

fn null_to_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

fn big_int<'de, D: Deserializer<'de>>(d: D) -> Result<i128, D::Error> {
    let value = Option::<serde_json::Number>::deserialize(d)?;
    Ok(match value {
        None => 0,
        Some(n) => {
            if let Some(i) = n.as_i64() {
                i128::from(i)
            } else if let Some(u) = n.as_u64() {
                i128::from(u)
            } else {
                // Saturating float-to-int conversion.
                n.as_f64().map(|f| f as i128).unwrap_or(0)
            }
        }
    })
}
