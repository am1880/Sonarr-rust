//! SABnzbd API response models (upstream `SabnzbdQueue`, `SabnzbdHistory`,
//! `SabnzbdConfig`, `Responses/*` and `JsonConverters/*`).
//!
//! SABnzbd is loose with JSON types (numbers as strings, booleans as 0/1,
//! single-item arrays as plain strings), so the fields are deserialised
//! leniently.

use std::time::Duration;

use serde::de::{self, Deserializer};
use serde::Deserialize;
use serde_json::Value;

/// Job status (`SabnzbdDownloadStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SabnzbdDownloadStatus {
    Grabbing,
    #[default]
    Queued,
    Paused,
    Checking,
    Downloading,
    QuickCheck,
    Verifying,
    Repairing,
    /// Fetching additional blocks.
    Fetching,
    Extracting,
    Moving,
    /// Running a post-processing script.
    Running,
    Completed,
    Failed,
    Deleted,
    Propagating,
    /// A status this port does not know; handled like an in-progress job.
    Unknown,
}

impl SabnzbdDownloadStatus {
    /// Parses a status name, ignoring case (as Json.NET does for enums).
    pub fn parse(value: &str) -> Self {
        const ALL: [(&str, SabnzbdDownloadStatus); 16] = [
            ("grabbing", SabnzbdDownloadStatus::Grabbing),
            ("queued", SabnzbdDownloadStatus::Queued),
            ("paused", SabnzbdDownloadStatus::Paused),
            ("checking", SabnzbdDownloadStatus::Checking),
            ("downloading", SabnzbdDownloadStatus::Downloading),
            ("quickcheck", SabnzbdDownloadStatus::QuickCheck),
            ("verifying", SabnzbdDownloadStatus::Verifying),
            ("repairing", SabnzbdDownloadStatus::Repairing),
            ("fetching", SabnzbdDownloadStatus::Fetching),
            ("extracting", SabnzbdDownloadStatus::Extracting),
            ("moving", SabnzbdDownloadStatus::Moving),
            ("running", SabnzbdDownloadStatus::Running),
            ("completed", SabnzbdDownloadStatus::Completed),
            ("failed", SabnzbdDownloadStatus::Failed),
            ("deleted", SabnzbdDownloadStatus::Deleted),
            ("propagating", SabnzbdDownloadStatus::Propagating),
        ];
        let lower = value.trim().to_ascii_lowercase();
        ALL.iter()
            .find(|(name, _)| *name == lower)
            .map(|(_, status)| *status)
            .unwrap_or(SabnzbdDownloadStatus::Unknown)
    }
}

impl<'de> Deserialize<'de> for SabnzbdDownloadStatus {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<Value>::deserialize(d)? {
            Some(Value::String(s)) => Self::parse(&s),
            _ => Self::Unknown,
        })
    }
}

/// Job priority (`SabnzbdPriority`); also the values of the
/// `recentTvPriority` / `olderTvPriority` settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum SabnzbdPriority {
    Default = -100,
    Paused = -2,
    Low = -1,
    #[default]
    Normal = 0,
    High = 1,
    Force = 2,
}

impl SabnzbdPriority {
    /// `Enum.TryParse` semantics: a (case-sensitive) name or a number;
    /// anything else is `Normal` (the enum's zero value).
    pub fn parse(value: &str) -> Self {
        let value = value.trim();
        match value {
            "Default" => return Self::Default,
            "Paused" => return Self::Paused,
            "Low" => return Self::Low,
            "Normal" => return Self::Normal,
            "High" => return Self::High,
            "Force" => return Self::Force,
            _ => {}
        }
        match value.parse::<i32>() {
            Ok(-100) => Self::Default,
            Ok(-2) => Self::Paused,
            Ok(-1) => Self::Low,
            Ok(1) => Self::High,
            Ok(2) => Self::Force,
            _ => Self::Normal,
        }
    }
}

impl<'de> Deserialize<'de> for SabnzbdPriority {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<Value>::deserialize(d)? {
            Some(Value::String(s)) => Self::parse(&s),
            Some(Value::Number(n)) => Self::parse(&n.to_string()),
            _ => Self::Normal,
        })
    }
}

/// Parses SABnzbd's `timeleft` (`SabnzbdQueueTimeConverter`):
/// `h:m:s` or `d:h:m:s`.
pub fn parse_time_left(value: &str) -> Result<Duration, String> {
    let parts: Result<Vec<u64>, _> = value.split(':').map(|p| p.trim().parse::<u64>()).collect();
    let parts = parts.map_err(|_| format!("Invalid time format: {value}"))?;
    let secs = match parts.as_slice() {
        [d, h, m, s] => ((d * 24 + h) * 60 + m) * 60 + s,
        [h, m, s] => (h * 60 + m) * 60 + s,
        _ => {
            return Err(format!(
                "Expected either 0:0:0:0 or 0:0:0 format, but received: {value}"
            ))
        }
    };
    Ok(Duration::from_secs(secs))
}

fn de_time_left<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(Duration::ZERO),
        Some(Value::String(s)) => parse_time_left(&s).map_err(de::Error::custom),
        Some(other) => parse_time_left(&other.to_string()).map_err(de::Error::custom),
    }
}

pub(crate) fn value_to_string(value: Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s),
        Value::Bool(b) => Some(if b { "True" } else { "False" }.to_string()),
        other => Some(other.to_string()),
    }
}

pub(crate) fn de_opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?.and_then(value_to_string))
}

fn de_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(0.0),
        Some(Value::Number(n)) => Ok(n.as_f64().unwrap_or_default()),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().map_err(de::Error::custom),
        Some(other) => Err(de::Error::custom(format!("expected a number, got {other}"))),
    }
}

fn de_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    de_f64(d).map(|v| v as i64)
}

fn de_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Bool(b)) => b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(s)) => {
            let s = s.trim().to_ascii_lowercase();
            s == "true" || s == "yes" || s.parse::<f64>().is_ok_and(|v| v != 0.0)
        }
        _ => false,
    })
}

/// A string array that may be sent as a single plain string
/// (`SabnzbdStringArrayConverter`). `null` (or absent) is `None`.
fn de_opt_string_array<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(vec![s]),
        Some(Value::Array(items)) => Some(items.into_iter().filter_map(value_to_string).collect()),
        Some(other) => return Err(de::Error::custom(format!("expected array, got {other}"))),
    })
}

/// `date_categories` uses `SabnzbdStringArrayConverter` in upstream, which
/// turns an explicit `null` into `[null]`; that never matches a category
/// (but is not "empty"), modelled here as `[""]`.
fn de_date_categories<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    // A missing field never reaches this function (container default).
    Ok(match Value::deserialize(d)? {
        Value::Null => Some(vec![String::new()]),
        Value::String(s) => Some(vec![s]),
        Value::Array(items) => Some(items.into_iter().filter_map(value_to_string).collect()),
        other => return Err(de::Error::custom(format!("expected array, got {other}"))),
    })
}

fn de_vec<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// `mode=queue` (`SabnzbdQueue`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdQueue {
    /// Removed in SABnzbd 2.0.0, see `mode=fullstatus`.
    #[serde(rename = "my_home", deserialize_with = "de_opt_string")]
    pub default_root_folder: Option<String>,
    #[serde(deserialize_with = "de_bool")]
    pub paused: bool,
    #[serde(rename = "slots", deserialize_with = "de_vec")]
    pub items: Vec<SabnzbdQueueItem>,
}

/// A queue slot (`SabnzbdQueueItem`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdQueueItem {
    pub status: SabnzbdDownloadStatus,
    #[serde(deserialize_with = "de_i64")]
    pub index: i64,
    #[serde(deserialize_with = "de_time_left")]
    pub timeleft: Duration,
    /// Megabytes.
    #[serde(rename = "mb", deserialize_with = "de_f64")]
    pub size: f64,
    #[serde(rename = "filename", deserialize_with = "de_opt_string")]
    pub title: Option<String>,
    pub priority: SabnzbdPriority,
    #[serde(rename = "cat", deserialize_with = "de_opt_string")]
    pub category: Option<String>,
    /// Megabytes.
    #[serde(rename = "mbleft", deserialize_with = "de_f64")]
    pub sizeleft: f64,
    #[serde(deserialize_with = "de_f64")]
    pub percentage: f64,
    #[serde(rename = "nzo_id", deserialize_with = "de_opt_string")]
    pub id: Option<String>,
}

/// `mode=history` (`SabnzbdHistory`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdHistory {
    #[serde(deserialize_with = "de_bool")]
    pub paused: bool,
    #[serde(rename = "slots", deserialize_with = "de_vec")]
    pub items: Vec<SabnzbdHistoryItem>,
}

/// A history slot (`SabnzbdHistoryItem`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdHistoryItem {
    #[serde(rename = "fail_message", deserialize_with = "de_opt_string")]
    pub fail_message: Option<String>,
    /// Bytes.
    #[serde(rename = "bytes", deserialize_with = "de_i64")]
    pub size: i64,
    #[serde(deserialize_with = "de_opt_string")]
    pub category: Option<String>,
    #[serde(rename = "nzb_name", deserialize_with = "de_opt_string")]
    pub nzb_name: Option<String>,
    #[serde(rename = "download_time", deserialize_with = "de_i64")]
    pub download_time: i64,
    #[serde(deserialize_with = "de_opt_string")]
    pub storage: Option<String>,
    pub status: SabnzbdDownloadStatus,
    #[serde(rename = "nzo_id", deserialize_with = "de_opt_string")]
    pub id: Option<String>,
    #[serde(rename = "name", deserialize_with = "de_opt_string")]
    pub title: Option<String>,
}

/// `mode=get_config` (`SabnzbdConfig`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdConfig {
    #[serde(deserialize_with = "de_misc")]
    pub misc: SabnzbdConfigMisc,
    #[serde(deserialize_with = "de_vec")]
    pub categories: Vec<SabnzbdCategory>,
    #[serde(deserialize_with = "de_vec")]
    pub servers: Vec<Value>,
    #[serde(deserialize_with = "de_vec")]
    pub sorters: Vec<SabnzbdSorter>,
}

fn de_misc<'de, D: Deserializer<'de>>(d: D) -> Result<SabnzbdConfigMisc, D::Error> {
    Ok(Option::<SabnzbdConfigMisc>::deserialize(d)?.unwrap_or_default())
}

/// The `misc` section of the config (`SabnzbdConfigMisc`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdConfigMisc {
    #[serde(deserialize_with = "de_opt_string")]
    pub complete_dir: Option<String>,
    #[serde(deserialize_with = "de_opt_string_array")]
    pub tv_categories: Option<Vec<String>>,
    #[serde(deserialize_with = "de_bool")]
    pub enable_tv_sorting: bool,
    #[serde(deserialize_with = "de_opt_string_array")]
    pub movie_categories: Option<Vec<String>>,
    #[serde(deserialize_with = "de_bool")]
    pub enable_movie_sorting: bool,
    #[serde(deserialize_with = "de_date_categories")]
    pub date_categories: Option<Vec<String>>,
    #[serde(deserialize_with = "de_bool")]
    pub enable_date_sorting: bool,
    #[serde(deserialize_with = "de_bool")]
    pub pre_check: bool,
    #[serde(deserialize_with = "de_opt_string")]
    pub history_retention: Option<String>,
    #[serde(deserialize_with = "de_opt_string")]
    pub history_retention_option: Option<String>,
    #[serde(deserialize_with = "de_i64")]
    pub history_retention_number: i64,
}

/// A category (`SabnzbdCategory`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdCategory {
    #[serde(deserialize_with = "de_i64")]
    pub priority: i64,
    #[serde(deserialize_with = "de_opt_string")]
    pub pp: Option<String>,
    #[serde(deserialize_with = "de_opt_string")]
    pub name: Option<String>,
    #[serde(deserialize_with = "de_opt_string")]
    pub script: Option<String>,
    #[serde(deserialize_with = "de_opt_string")]
    pub dir: Option<String>,
}

/// A sorter (SABnzbd 4.1+, `SabnzbdSorter`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdSorter {
    #[serde(deserialize_with = "de_opt_string")]
    pub name: Option<String>,
    #[serde(deserialize_with = "de_i64")]
    pub order: i64,
    #[serde(deserialize_with = "de_opt_string")]
    pub min_size: Option<String>,
    #[serde(deserialize_with = "de_opt_string")]
    pub multipart_label: Option<String>,
    #[serde(deserialize_with = "de_opt_string")]
    pub sort_string: Option<String>,
    #[serde(deserialize_with = "de_opt_string_array")]
    pub sort_cats: Option<Vec<String>>,
    #[serde(deserialize_with = "de_vec")]
    pub sort_type: Vec<Value>,
    #[serde(deserialize_with = "de_bool")]
    pub is_active: bool,
}

/// `mode=fullstatus` (`SabnzbdFullStatus`, SABnzbd 2.0.0+).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdFullStatus {
    /// The already resolved complete directory.
    #[serde(rename = "completedir", deserialize_with = "de_opt_string")]
    pub complete_dir: Option<String>,
}

/// `mode=addfile` / `mode=addurl` response (`SabnzbdAddResponse`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdAddResponse {
    #[serde(deserialize_with = "de_bool")]
    pub status: bool,
    #[serde(rename = "nzo_ids", deserialize_with = "de_vec")]
    pub ids: Vec<String>,
}

/// `mode=retry` response (`SabnzbdRetryResponse`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SabnzbdRetryResponse {
    #[serde(deserialize_with = "de_bool")]
    pub status: bool,
    #[serde(rename = "nzo_id", deserialize_with = "de_opt_string")]
    pub id: Option<String>,
}

/// The error envelope every SABnzbd response may carry (`SabnzbdJsonError`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SabnzbdJsonError {
    pub status: Option<String>,
    pub error: Option<String>,
}

impl SabnzbdJsonError {
    /// `status` is `"false"` (any case).
    pub fn failed(&self) -> bool {
        self.status
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("false"))
    }

    /// Reads the envelope from a parsed JSON object, if it is one.
    pub fn from_value(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        Some(Self {
            status: obj.get("status").cloned().and_then(value_to_string),
            error: obj.get("error").cloned().and_then(value_to_string),
        })
    }

    /// Upstream `CheckForError`: JSON envelope, or a plain-text
    /// `error: ...` response.
    pub fn from_content(content: &str) -> Self {
        if let Ok(value) = serde_json::from_str::<Value>(content) {
            if let Some(err) = Self::from_value(&value) {
                return err;
            }
        }
        let error = Some(content.replace("error: ", ""));
        let failed = content
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("error"));
        Self {
            status: Some(if failed { "false" } else { "true" }.to_string()),
            error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue_item(time: &str) -> Result<SabnzbdQueueItem, serde_json::Error> {
        serde_json::from_str(&format!("{{ \"timeleft\": \"{time}\" }}"))
    }

    // SabnzbdQueueTimeConverterFixture
    #[test]
    fn valid_time_formats_should_be_parsed_correctly() {
        for (time, secs) in [
            ("0:0:0", 0),
            ("0:1:59", 119),
            ("0:59:59", 3599),
            ("1:0:0", 3600),
            ("1:0:0:1", 24 * 3600 + 1),
            ("40:12:14", 40 * 3600 + 12 * 60 + 14),
            ("1:16:12:14", 40 * 3600 + 12 * 60 + 14),
        ] {
            let item = queue_item(time).expect(time);
            assert_eq!(item.timeleft, Duration::from_secs(secs), "{time}");
        }
    }

    #[test]
    fn invalid_time_formats_should_throw_an_exception() {
        for time in ["1", "0:1", "0:0:0:0:1"] {
            assert!(queue_item(time).is_err(), "{time}");
        }
    }

    #[test]
    fn should_support_pre_1_1_0rc4_format() {
        let item = queue_item("40:12:14").expect("parse");
        assert_eq!(item.timeleft, Duration::from_secs(40 * 3600 + 12 * 60 + 14));
    }

    #[test]
    fn lenient_fields() {
        let item: SabnzbdQueueItem = serde_json::from_value(serde_json::json!({
            "status": "downloading", "mb": "1000.50", "mbleft": 10, "priority": "Force",
            "cat": "tv", "nzo_id": "SABnzbd_nzo_1", "filename": "x", "index": 0, "percentage": "12"
        }))
        .expect("parse");
        assert_eq!(item.status, SabnzbdDownloadStatus::Downloading);
        assert_eq!(item.priority, SabnzbdPriority::Force);
        assert!((item.size - 1000.5).abs() < f64::EPSILON);

        let misc: SabnzbdConfigMisc = serde_json::from_value(serde_json::json!({
            "enable_tv_sorting": 1, "tv_categories": "tv", "date_categories": null, "pre_check": "0"
        }))
        .expect("parse");
        assert!(misc.enable_tv_sorting);
        assert_eq!(misc.tv_categories, Some(vec!["tv".to_string()]));
        assert_eq!(misc.date_categories, Some(vec![String::new()]));
        assert!(!misc.pre_check);

        assert_eq!(SabnzbdPriority::parse("2"), SabnzbdPriority::Force);
        assert_eq!(SabnzbdPriority::parse("bogus"), SabnzbdPriority::Normal);
    }

    #[test]
    fn json_error_detection() {
        assert!(SabnzbdJsonError::from_content(
            r#"{"status": false, "error": "API Key Incorrect"}"#
        )
        .failed());
        assert!(!SabnzbdJsonError::from_content(r#"{"status": true}"#).failed());
        let plain = SabnzbdJsonError::from_content("error: API Key Required");
        assert!(plain.failed());
        assert_eq!(plain.error.as_deref(), Some("API Key Required"));
        assert!(!SabnzbdJsonError::from_content("ok\nSABnzbd_nzo_1").failed());
    }
}
