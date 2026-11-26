//! Hadouken JSON-RPC proxy (upstream `HadoukenProxy`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::error;

use super::HadoukenSettings;
use crate::download_station::support;
use crate::DownloadClientError;

/// Upstream `HadoukenTorrentState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HadoukenTorrentState {
    #[default]
    Unknown,
    QueuedForChecking,
    CheckingFiles,
    DownloadingMetadata,
    Downloading,
    Finished,
    Seeding,
    Allocating,
    CheckingResumeData,
    Paused,
}

impl HadoukenTorrentState {
    /// Upstream `HadoukenProxy.ParseState` (state bit flags).
    pub fn from_flags(state: i64) -> Self {
        if state & 1 == 1 {
            Self::Downloading
        } else if state & 2 == 2 {
            Self::CheckingFiles
        } else if state & 32 == 32 {
            Self::Paused
        } else if state & 64 == 64 {
            Self::QueuedForChecking
        } else {
            Self::Unknown
        }
    }
}

/// A torrent from `webui.list` (upstream `HadoukenTorrent`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HadoukenTorrent {
    pub info_hash: String,
    pub progress: f64,
    pub name: String,
    pub label: String,
    pub save_path: String,
    pub state: HadoukenTorrentState,
    pub is_finished: bool,
    pub total_size: i64,
    pub downloaded_bytes: i64,
    pub uploaded_bytes: i64,
    pub download_rate: i64,
    pub error: String,
}

/// Upstream `HadoukenSystemInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct HadoukenSystemInfo {
    pub commitish: Option<String>,
    pub branch: Option<String>,
    pub versions: HashMap<String, String>,
}

#[derive(Deserialize)]
struct JsonRpcResponse {
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TorrentListResponse {
    torrents: Option<Vec<Vec<Value>>>,
}

pub(super) struct HadoukenProxy {
    http: reqwest::Client,
    next_id: AtomicU64,
}

fn value_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn value_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Null => Some(0),
        _ => None,
    }
}

fn value_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Null => Some(0.0),
        _ => None,
    }
}

/// Upstream `HadoukenProxy.MapTorrent`; `None` when the row is malformed.
pub(super) fn map_torrent(item: &[Value]) -> Option<HadoukenTorrent> {
    if item.len() < 27 {
        return None;
    }
    let progress = value_f64(item.get(4))?;
    Some(HadoukenTorrent {
        info_hash: value_string(item.first()),
        state: HadoukenTorrentState::from_flags(value_i64(item.get(1))?),
        name: value_string(item.get(2)),
        total_size: value_i64(item.get(3))?,
        progress,
        downloaded_bytes: value_i64(item.get(5))?,
        uploaded_bytes: value_i64(item.get(6))?,
        download_rate: value_i64(item.get(9))?,
        label: value_string(item.get(11)),
        error: value_string(item.get(21)),
        save_path: value_string(item.get(26)),
        is_finished: progress >= 1000.0,
    })
}

impl HadoukenProxy {
    pub(super) fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            next_id: AtomicU64::new(1),
        }
    }

    pub(super) async fn get_system_info(
        &self,
        settings: &HadoukenSettings,
    ) -> Result<HadoukenSystemInfo, DownloadClientError> {
        self.request(settings, "core.getSystemInfo", vec![]).await
    }

    pub(super) async fn get_torrents(
        &self,
        settings: &HadoukenSettings,
    ) -> Result<Vec<HadoukenTorrent>, DownloadClientError> {
        let result: Option<TorrentListResponse> =
            self.request(settings, "webui.list", vec![]).await?;
        let rows = result.and_then(|r| r.torrents).unwrap_or_default();
        Ok(rows
            .iter()
            .filter_map(|row| {
                let mapped = map_torrent(row);
                if mapped.is_none() {
                    error!("Failed to map Hadouken torrent data.");
                }
                mapped
            })
            .collect())
    }

    pub(super) async fn get_config(
        &self,
        settings: &HadoukenSettings,
    ) -> Result<HashMap<String, Value>, DownloadClientError> {
        let result: Option<HashMap<String, Value>> =
            self.request(settings, "webui.getSettings", vec![]).await?;
        Ok(result.unwrap_or_default())
    }

    pub(super) async fn add_torrent_file(
        &self,
        settings: &HadoukenSettings,
        base64_content: &str,
    ) -> Result<String, DownloadClientError> {
        let result: Option<String> = self
            .request(
                settings,
                "webui.addTorrent",
                vec![
                    json!("file"),
                    json!(base64_content),
                    json!({ "label": settings.category }),
                ],
            )
            .await?;
        Ok(result.unwrap_or_default())
    }

    pub(super) async fn add_torrent_uri(
        &self,
        settings: &HadoukenSettings,
        url: &str,
    ) -> Result<(), DownloadClientError> {
        let _: Value = self
            .request(
                settings,
                "webui.addTorrent",
                vec![
                    json!("url"),
                    json!(url),
                    json!({ "label": settings.category }),
                ],
            )
            .await?;
        Ok(())
    }

    pub(super) async fn remove_torrent(
        &self,
        settings: &HadoukenSettings,
        id: &str,
    ) -> Result<(), DownloadClientError> {
        let _: Value = self
            .request(
                settings,
                "webui.perform",
                vec![json!("remove"), json!([id])],
            )
            .await?;
        Ok(())
    }

    pub(super) async fn remove_torrent_and_data(
        &self,
        settings: &HadoukenSettings,
        id: &str,
    ) -> Result<(), DownloadClientError> {
        let _: Value = self
            .request(
                settings,
                "webui.perform",
                vec![json!("removedata"), json!([id])],
            )
            .await?;
        Ok(())
    }

    async fn request<T: DeserializeOwned>(
        &self,
        settings: &HadoukenSettings,
        method: &str,
        params: Vec<Value>,
    ) -> Result<T, DownloadClientError> {
        let base = support::build_base_url(
            settings.use_ssl,
            &settings.host,
            settings.port,
            settings.url_base.as_deref(),
        );
        let url = support::combine_url_path(&base, "api");
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": id,
        });

        let response = self
            .http
            .post(&url)
            .basic_auth(&settings.username, Some(&settings.password))
            .header(
                reqwest::header::ACCEPT,
                "application/json-rpc, application/json",
            )
            .json(&body)
            .send()
            .await
            .map_err(|e| support::unavailable("Hadouken", e))?;

        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(DownloadClientError::Auth(
                "Unable to authenticate with Hadouken, please check your settings".into(),
            ));
        }
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Unable to connect to Hadouken, please check your settings (HTTP {status})"
            )));
        }

        let text = response.text().await?;
        let parsed: JsonRpcResponse = serde_json::from_str(&text)
            .map_err(|e| DownloadClientError::Parse(format!("Hadouken: {e}")))?;
        if !parsed.error.is_null() {
            return Err(DownloadClientError::Other(format!(
                "Error response received from Hadouken: {}",
                parsed.error
            )));
        }
        serde_json::from_value(parsed.result)
            .map_err(|e| DownloadClientError::Parse(format!("Hadouken: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_state_flags() {
        assert_eq!(
            HadoukenTorrentState::from_flags(1),
            HadoukenTorrentState::Downloading
        );
        assert_eq!(
            HadoukenTorrentState::from_flags(2),
            HadoukenTorrentState::CheckingFiles
        );
        assert_eq!(
            HadoukenTorrentState::from_flags(32),
            HadoukenTorrentState::Paused
        );
        assert_eq!(
            HadoukenTorrentState::from_flags(64),
            HadoukenTorrentState::QueuedForChecking
        );
        assert_eq!(
            HadoukenTorrentState::from_flags(33),
            HadoukenTorrentState::Downloading
        );
        assert_eq!(
            HadoukenTorrentState::from_flags(0),
            HadoukenTorrentState::Unknown
        );
    }

    #[test]
    fn maps_raw_row() {
        let mut row = vec![Value::Null; 27];
        row[0] = json!("abc");
        row[1] = json!(32);
        row[2] = json!("name");
        row[3] = json!(1000);
        row[4] = json!(1000.0);
        row[5] = json!(1000);
        row[6] = json!(10);
        row[9] = json!(0);
        row[11] = json!("sonarr-tv");
        row[21] = json!("");
        row[26] = json!("/downloads");
        let t = map_torrent(&row).unwrap();
        assert!(t.is_finished);
        assert_eq!(t.state, HadoukenTorrentState::Paused);
        assert_eq!(t.save_path, "/downloads");
        assert!(map_torrent(&row[..5]).is_none());
    }
}
