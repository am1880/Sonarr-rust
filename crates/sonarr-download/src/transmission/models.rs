//! Transmission RPC payloads (`TransmissionTorrent.cs`,
//! `TransmissionConfig.cs`, `TransmissionTorrentStatus.cs`).

use serde::{Deserialize, Deserializer};

/// Torrent status (`TransmissionTorrentStatus.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransmissionTorrentStatus {
    #[default]
    Stopped,
    CheckWait,
    Check,
    Queued,
    Downloading,
    SeedingWait,
    Seeding,
    /// A value this port does not know.
    Unknown(i64),
}

impl TransmissionTorrentStatus {
    pub fn from_i64(value: i64) -> Self {
        match value {
            0 => Self::Stopped,
            1 => Self::CheckWait,
            2 => Self::Check,
            3 => Self::Queued,
            4 => Self::Downloading,
            5 => Self::SeedingWait,
            6 => Self::Seeding,
            other => Self::Unknown(other),
        }
    }
}

impl<'de> Deserialize<'de> for TransmissionTorrentStatus {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_i64(Option::<i64>::deserialize(d)?.unwrap_or(0)))
    }
}

/// A torrent from `torrent-get`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TransmissionTorrent {
    pub id: i64,
    #[serde(deserialize_with = "null_to_default")]
    pub hash_string: String,
    #[serde(deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(deserialize_with = "null_to_default")]
    pub download_dir: String,
    pub total_size: i64,
    pub left_until_done: i64,
    pub is_finished: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub labels: Vec<String>,
    /// Seconds (some versions report milliseconds; see the item mapping).
    pub eta: i64,
    pub status: TransmissionTorrentStatus,
    pub seconds_downloading: i64,
    pub seconds_seeding: i64,
    pub error_string: Option<String>,
    pub downloaded_ever: i64,
    pub uploaded_ever: i64,
    pub seed_ratio_limit: f64,
    pub seed_ratio_mode: i64,
    /// Minutes.
    pub seed_idle_limit: i64,
    pub seed_idle_mode: i64,
    #[serde(rename = "file-count")]
    pub transmission_file_count: Option<i64>,
    #[serde(rename = "fileCount")]
    pub vuze_file_count: Option<i64>,
}

impl TransmissionTorrent {
    pub fn file_count(&self) -> i64 {
        self.transmission_file_count
            .or(self.vuze_file_count)
            .unwrap_or(0)
    }
}

/// Session settings from `session-get`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct TransmissionConfig {
    #[serde(rename = "rpc-version", deserialize_with = "string_or_number")]
    pub rpc_version: Option<String>,
    pub version: Option<String>,
    #[serde(rename = "download-dir", deserialize_with = "null_to_default")]
    pub download_dir: String,
    #[serde(rename = "seedRatioLimit")]
    pub seed_ratio_limit: f64,
    #[serde(rename = "seedRatioLimited")]
    pub seed_ratio_limited: bool,
    /// Minutes.
    #[serde(rename = "idle-seeding-limit")]
    pub idle_seeding_limit: i64,
    #[serde(rename = "idle-seeding-limit-enabled")]
    pub idle_seeding_limit_enabled: bool,
}

fn null_to_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

fn string_or_number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => Some(s),
        Some(other) => Some(other.to_string()),
    })
}
