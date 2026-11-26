//! Download Station task models (upstream `DownloadStationTask`,
//! `DownloadStation2Task`, `DownloadStationTaskStatus`).

use std::collections::HashMap;

use serde_json::Value;

/// Upstream `DownloadStationTaskStatus`. The discriminants are the Task API
/// v2 integer codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DownloadStationTaskStatus {
    #[default]
    Unknown,
    Waiting,
    Downloading,
    Paused,
    Finishing,
    Finished,
    HashChecking,
    Seeding,
    FilehostingWaiting,
    Extracting,
    Error,
    CaptchaNeeded,
    /// An integer code outside the known range (upstream casts it to an
    /// undefined enum value, which maps to `Downloading`).
    Undefined(i64),
}

const ALL: [DownloadStationTaskStatus; 12] = [
    DownloadStationTaskStatus::Unknown,
    DownloadStationTaskStatus::Waiting,
    DownloadStationTaskStatus::Downloading,
    DownloadStationTaskStatus::Paused,
    DownloadStationTaskStatus::Finishing,
    DownloadStationTaskStatus::Finished,
    DownloadStationTaskStatus::HashChecking,
    DownloadStationTaskStatus::Seeding,
    DownloadStationTaskStatus::FilehostingWaiting,
    DownloadStationTaskStatus::Extracting,
    DownloadStationTaskStatus::Error,
    DownloadStationTaskStatus::CaptchaNeeded,
];

impl DownloadStationTaskStatus {
    /// From a Task API v2 integer code.
    pub fn from_code(code: i64) -> Self {
        usize::try_from(code)
            .ok()
            .and_then(|i| ALL.get(i).copied())
            .unwrap_or(Self::Undefined(code))
    }

    /// The underscore form used by Task API v1 (`"filehosting_waiting"`).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown | Self::Undefined(_) => "unknown",
            Self::Waiting => "waiting",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Finishing => "finishing",
            Self::Finished => "finished",
            Self::HashChecking => "hash_checking",
            Self::Seeding => "seeding",
            Self::FilehostingWaiting => "filehosting_waiting",
            Self::Extracting => "extracting",
            Self::Error => "error",
            Self::CaptchaNeeded => "captcha_needed",
        }
    }

    /// Upstream `UnderscoreStringEnumConverter` with `Unknown` fallback:
    /// underscores removed, case-insensitive; numeric strings are codes.
    pub fn parse(value: &str) -> Self {
        let cleaned: String = value.chars().filter(|c| *c != '_').collect();
        if let Ok(code) = cleaned.trim().parse::<i64>() {
            return Self::from_code(code);
        }
        ALL.iter()
            .copied()
            .find(|s| {
                let name: String = s.as_str().chars().filter(|c| *c != '_').collect();
                name.eq_ignore_ascii_case(&cleaned)
            })
            .unwrap_or(Self::Unknown)
    }

    pub(crate) fn from_json(value: Option<&Value>) -> Self {
        match value {
            Some(Value::String(s)) => Self::parse(s),
            Some(Value::Number(n)) => n.as_i64().map(Self::from_code).unwrap_or_default(),
            _ => Self::Unknown,
        }
    }
}

/// A Download Station task (upstream `DownloadStationTask`, with
/// `Additional.Detail` / `Additional.Transfer` flattened).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DownloadStationTask {
    pub username: String,
    pub id: String,
    pub title: String,
    pub size: i64,
    /// `BT`, `NZB`, `http`, `ftp`, `eMule` or `https`.
    pub task_type: String,
    pub status_extra: Option<HashMap<String, String>>,
    pub status: DownloadStationTaskStatus,
    pub detail: HashMap<String, String>,
    pub transfer: HashMap<String, String>,
}

/// JSON scalar to string, as Newtonsoft does for `Dictionary<string, string>`.
pub(crate) fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.to_string()),
        other => Some(other.to_string()),
    }
}

pub(crate) fn string_map(value: Option<&Value>) -> Option<HashMap<String, String>> {
    let obj = value?.as_object()?;
    Some(
        obj.iter()
            .filter_map(|(k, v)| value_to_string(v).map(|v| (k.clone(), v)))
            .collect(),
    )
}

fn field<'a>(obj: &'a serde_json::Map<String, Value>, name: &str) -> Option<&'a Value> {
    obj.get(name).or_else(|| {
        obj.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

impl DownloadStationTask {
    /// Parses a task object (v1 or v2 shape).
    pub fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let s = |name: &str| {
            field(obj, name)
                .and_then(value_to_string)
                .unwrap_or_default()
        };
        let additional = field(obj, "additional").and_then(Value::as_object);
        let size = match field(obj, "size") {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            Some(Value::String(v)) => v.trim().parse().unwrap_or(0),
            _ => 0,
        };
        Some(Self {
            username: s("username"),
            id: s("id"),
            title: s("title"),
            size,
            task_type: s("type"),
            status_extra: string_map(field(obj, "status_extra")),
            status: DownloadStationTaskStatus::from_json(field(obj, "status")),
            detail: string_map(additional.and_then(|a| field(a, "detail"))).unwrap_or_default(),
            transfer: string_map(additional.and_then(|a| field(a, "transfer"))).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // DownloadStationsTaskStatusJsonConverterFixture
    #[test]
    fn should_parse_enum_correctly() {
        for (value, expected) in [
            ("captcha_needed", DownloadStationTaskStatus::CaptchaNeeded),
            (
                "filehosting_waiting",
                DownloadStationTaskStatus::FilehostingWaiting,
            ),
            ("hash_checking", DownloadStationTaskStatus::HashChecking),
            ("error", DownloadStationTaskStatus::Error),
            ("downloading", DownloadStationTaskStatus::Downloading),
        ] {
            let task = DownloadStationTask::from_json(&json!({ "Status": value })).unwrap();
            assert_eq!(task.status, expected, "{value}");
        }
    }

    #[test]
    fn should_serialize_enum_correctly() {
        for (expected, value) in [
            ("captcha_needed", DownloadStationTaskStatus::CaptchaNeeded),
            (
                "filehosting_waiting",
                DownloadStationTaskStatus::FilehostingWaiting,
            ),
            ("hash_checking", DownloadStationTaskStatus::HashChecking),
            ("error", DownloadStationTaskStatus::Error),
            ("downloading", DownloadStationTaskStatus::Downloading),
        ] {
            assert_eq!(value.as_str(), expected);
        }
    }

    #[test]
    fn should_return_unknown_if_unknown_enum_value() {
        let task =
            DownloadStationTask::from_json(&json!({ "Status": "some_unknown_value" })).unwrap();
        assert_eq!(task.status, DownloadStationTaskStatus::Unknown);
    }

    #[test]
    fn parses_v2_codes_and_task_shape() {
        assert_eq!(
            DownloadStationTaskStatus::from_code(5),
            DownloadStationTaskStatus::Finished
        );
        assert_eq!(
            DownloadStationTaskStatus::from_code(101),
            DownloadStationTaskStatus::Undefined(101)
        );
        let task = DownloadStationTask::from_json(&json!({
            "id": "dbid_1", "title": "t", "size": 1000, "type": "bt", "status": 2,
            "additional": {
                "detail": { "destination": "shared/folder", "uri": "magnet:?x" },
                "transfer": { "size_downloaded": 100, "speed_download": 5 }
            }
        }))
        .unwrap();
        assert_eq!(task.status, DownloadStationTaskStatus::Downloading);
        assert_eq!(
            task.transfer.get("size_downloaded").map(String::as_str),
            Some("100")
        );
        assert_eq!(
            task.detail.get("destination").map(String::as_str),
            Some("shared/folder")
        );
    }
}
