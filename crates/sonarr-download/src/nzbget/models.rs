//! NZBGet JSON-RPC models (upstream `Nzbget*Item`, `NzbgetGlobalStatus`,
//! `ErrorModel`, ...).

use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Priorities (`NzbgetPriority`); the values of the `recentTvPriority` /
/// `olderTvPriority` settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum NzbgetPriority {
    VeryLow = -100,
    Low = -50,
    Normal = 0,
    High = 50,
    VeryHigh = 100,
    Force = 900,
}

fn de_vec<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// A post-processing parameter (`NzbgetParameter`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct NzbgetParameter {
    pub name: String,
    pub value: Value,
}

impl NzbgetParameter {
    /// The value as a string (`Value as string` / `Value.ToString()`).
    pub fn value_string(&self) -> Option<String> {
        match &self.value {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        }
    }
}

/// `status` result (`NzbgetGlobalStatus`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct NzbgetGlobalStatus {
    pub remaining_size_lo: u32,
    pub remaining_size_hi: u32,
    pub downloaded_size_lo: u32,
    pub downloaded_size_hi: u32,
    pub download_rate: i64,
    pub average_download_rate: i64,
    pub download_limit: i64,
    pub download_paused: bool,
}

/// A `listgroups` entry (`NzbgetQueueItem`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct NzbgetQueueItem {
    #[serde(rename = "NZBID")]
    pub nzb_id: i32,
    #[serde(rename = "FirstID")]
    pub first_id: i32,
    #[serde(rename = "LastID")]
    pub last_id: i32,
    #[serde(rename = "NZBName")]
    pub nzb_name: Option<String>,
    pub category: Option<String>,
    pub file_size_lo: u32,
    pub file_size_hi: u32,
    pub remaining_size_lo: u32,
    pub remaining_size_hi: u32,
    pub paused_size_lo: u32,
    pub paused_size_hi: u32,
    pub min_priority: i32,
    pub max_priority: i32,
    pub active_downloads: i32,
    #[serde(deserialize_with = "de_vec")]
    pub parameters: Vec<NzbgetParameter>,
}

/// A `history` entry (`NzbgetHistoryItem`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct NzbgetHistoryItem {
    #[serde(rename = "ID")]
    pub id: i32,
    pub name: Option<String>,
    pub category: Option<String>,
    pub file_size_lo: u32,
    pub file_size_hi: u32,
    pub par_status: Option<String>,
    pub unpack_status: Option<String>,
    pub move_status: Option<String>,
    pub script_status: Option<String>,
    pub delete_status: Option<String>,
    pub mark_status: Option<String>,
    pub dest_dir: Option<String>,
    pub final_dir: Option<String>,
    #[serde(deserialize_with = "de_vec")]
    pub parameters: Vec<NzbgetParameter>,
}

/// A `config` entry (`NzbgetConfigItem`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct NzbgetConfigItem {
    pub name: String,
    pub value: Option<String>,
}

/// A category from the config (`NzbgetCategory`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NzbgetCategory {
    pub name: String,
    pub dest_dir: String,
    pub unpack: bool,
    pub def_script: Option<String>,
    pub aliases: Option<String>,
}

/// JSON-RPC error (`ErrorModel`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct NzbgetErrorModel {
    #[serde(alias = "Name")]
    pub name: Option<String>,
    #[serde(alias = "Code")]
    pub code: i64,
    #[serde(alias = "Message")]
    pub message: Option<String>,
}

impl std::fmt::Display for NzbgetErrorModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Name: {}, Code: {}, Message: {}",
            self.name.as_deref().unwrap_or(""),
            self.code,
            self.message.as_deref().unwrap_or("")
        )
    }
}

/// JSON-RPC response envelope.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct JsonRpcResponse {
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub error: Option<NzbgetErrorModel>,
}
