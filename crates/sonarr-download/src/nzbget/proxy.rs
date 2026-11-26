//! NZBGet JSON-RPC API (`NzbgetProxy`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::models::{
    JsonRpcResponse, NzbgetConfigItem, NzbgetGlobalStatus, NzbgetHistoryItem, NzbgetQueueItem,
};
use super::settings::NzbgetSettings;
use crate::common::net::{build_base_url, combine_url_path as combine_path, map_http_error};
use crate::common::new_guid_n as new_drone_id;
use crate::DownloadClientError;

const NAME: &str = "NzbGet";
const VERSION_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Low-level NZBGet JSON-RPC client.
#[derive(Debug)]
pub struct NzbgetProxy {
    client: reqwest::Client,
    settings: NzbgetSettings,
    version_cache: Mutex<Option<(String, Instant)>>,
}

impl NzbgetProxy {
    pub fn new(client: reqwest::Client, settings: NzbgetSettings) -> Self {
        Self {
            client,
            settings,
            version_cache: Mutex::new(None),
        }
    }

    pub fn settings(&self) -> &NzbgetSettings {
        &self.settings
    }

    /// `http(s)://host:port/urlBase[/relative]`.
    pub fn base_url(&self, relative_path: Option<&str>) -> String {
        let s = &self.settings;
        let base = build_base_url(
            s.use_ssl,
            &s.host,
            s.port,
            s.url_base.as_deref(),
        );
        match relative_path {
            Some(rel) => combine_path(&base, rel),
            None => base,
        }
    }

    async fn process_request<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Vec<Value>,
    ) -> Result<T, DownloadClientError> {
        let id = new_drone_id();
        let body = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": &id[..8],
        });

        let mut request = self
            .client
            .post(self.base_url(Some("jsonrpc")))
            .header(
                reqwest::header::ACCEPT,
                "application/json-rpc, application/json",
            )
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string());

        let username = self.settings.username.clone().unwrap_or_default();
        let password = self.settings.password.clone().unwrap_or_default();
        if !username.is_empty() || !password.is_empty() {
            request = request.basic_auth(username, Some(password));
        }

        tracing::debug!("NZBGet request: {method}");
        let response = request.send().await.map_err(|e| map_http_error(NAME, e))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(DownloadClientError::Auth(
                "Authentication failed for NzbGet, please check your settings".to_string(),
            ));
        }
        let content = response.text().await.map_err(|e| map_http_error(NAME, e))?;
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Unable to connect to NzbGet. HTTP {}",
                status.as_u16()
            )));
        }

        let result: JsonRpcResponse = serde_json::from_str(&content)
            .map_err(|e| DownloadClientError::Parse(e.to_string()))?;
        if let Some(error) = result.error {
            return Err(DownloadClientError::Other(format!(
                "Error response received from nzbget: {error}"
            )));
        }
        serde_json::from_value(result.result).map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    async fn has_version(&self, minimum: i64) -> Result<bool, DownloadClientError> {
        let cached = self
            .version_cache
            .lock()
            .ok()
            .and_then(|c| c.clone())
            .filter(|(_, at)| at.elapsed() < VERSION_CACHE_TTL)
            .map(|(v, _)| v);
        let version = match cached {
            Some(v) => v,
            None => self.get_version().await?,
        };
        let major = version
            .split(['.', '-'])
            .next()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .ok_or_else(|| {
                DownloadClientError::Parse(format!("Invalid NZBGet version: {version}"))
            })?;
        Ok(major >= minimum)
    }

    /// `append`: adds an NZB and tags it with a `drone` parameter. Returns
    /// the drone id, or `None` when NZBGet rejected it.
    pub async fn download_nzb(
        &self,
        nzb_data: &[u8],
        title: &str,
        category: &str,
        priority: i32,
        add_paused: bool,
    ) -> Result<Option<String>, DownloadClientError> {
        let content = base64::engine::general_purpose::STANDARD.encode(nzb_data);

        if self.has_version(16).await? {
            let drone_id = new_drone_id();
            let response: i64 = self
                .process_request(
                    "append",
                    vec![
                        json!(title),
                        json!(content),
                        json!(category),
                        json!(priority),
                        json!(false),
                        json!(add_paused),
                        json!(""),
                        json!(0),
                        json!("all"),
                        json!(["drone", drone_id]),
                    ],
                )
                .await?;
            if response <= 0 {
                return Ok(None);
            }
            return Ok(Some(drone_id));
        }

        if self.has_version(13).await? {
            let response: i64 = self
                .process_request(
                    "append",
                    vec![
                        json!(title),
                        json!(content),
                        json!(category),
                        json!(priority),
                        json!(false),
                        json!(false),
                        json!(""),
                        json!(0),
                        json!("all"),
                    ],
                )
                .await?;
            if response <= 0 {
                return Ok(None);
            }
            let queue = self.get_queue().await?;
            let Some(item) = queue.iter().find(|q| i64::from(q.nzb_id) == response) else {
                return Ok(None);
            };
            return Ok(Some(self.set_drone_parameter(item.nzb_id).await?));
        }

        // NZBGet 12
        let response: bool = self
            .process_request(
                "append",
                vec![
                    json!(title),
                    json!(category),
                    json!(priority),
                    json!(false),
                    json!(content),
                ],
            )
            .await?;
        if !response {
            return Ok(None);
        }
        let name = title.strip_suffix(".nzb").unwrap_or(title);
        let queue = self.get_queue().await?;
        let Some(item) = queue.iter().find(|q| q.nzb_name.as_deref() == Some(name)) else {
            return Ok(None);
        };
        Ok(Some(self.set_drone_parameter(item.last_id).await?))
    }

    async fn set_drone_parameter(&self, id: i32) -> Result<String, DownloadClientError> {
        let drone_id = new_drone_id();
        if self
            .edit_queue("GroupSetParameter", 0, &format!("drone={drone_id}"), id)
            .await?
        {
            tracing::debug!("Nzbget download drone parameter set to: {drone_id}");
        }
        Ok(drone_id)
    }

    /// `status`.
    pub async fn get_global_status(&self) -> Result<NzbgetGlobalStatus, DownloadClientError> {
        self.process_request("status", vec![]).await
    }

    /// `listgroups`.
    pub async fn get_queue(&self) -> Result<Vec<NzbgetQueueItem>, DownloadClientError> {
        let items: Option<Vec<NzbgetQueueItem>> =
            self.process_request("listgroups", vec![]).await?;
        Ok(items.unwrap_or_default())
    }

    /// `history`.
    pub async fn get_history(&self) -> Result<Vec<NzbgetHistoryItem>, DownloadClientError> {
        let items: Option<Vec<NzbgetHistoryItem>> = self.process_request("history", vec![]).await?;
        Ok(items.unwrap_or_default())
    }

    /// `version` (cached for a day).
    pub async fn get_version(&self) -> Result<String, DownloadClientError> {
        let version: String = self.process_request("version", vec![]).await?;
        if let Ok(mut cache) = self.version_cache.lock() {
            *cache = Some((version.clone(), Instant::now()));
        }
        Ok(version)
    }

    /// `config`, as a name → value map.
    pub async fn get_config(&self) -> Result<HashMap<String, String>, DownloadClientError> {
        let items: Option<Vec<NzbgetConfigItem>> = self.process_request("config", vec![]).await?;
        Ok(items
            .unwrap_or_default()
            .into_iter()
            .map(|i| (i.name, i.value.unwrap_or_default()))
            .collect())
    }

    /// Removes a job from the queue or history by drone id (or NZBID for
    /// downloads not grabbed by Sonarr).
    pub async fn remove_item(&self, id: &str) -> Result<(), DownloadClientError> {
        let queue = self.get_queue().await?;
        let history = self.get_history().await?;

        let has_drone = |params: &[super::models::NzbgetParameter]| {
            params
                .iter()
                .any(|p| p.name == "drone" && p.value.as_str() == Some(id))
        };

        let (queue_item, history_item) = match id.parse::<i32>() {
            Ok(nzb_id) if id.len() < 10 => (
                queue.iter().find(|q| q.nzb_id == nzb_id),
                history.iter().find(|h| h.id == nzb_id),
            ),
            _ => (
                queue.iter().find(|q| has_drone(&q.parameters)),
                history.iter().find(|h| has_drone(&h.parameters)),
            ),
        };

        if let Some(item) = queue_item {
            if !self
                .edit_queue("GroupFinalDelete", 0, "", item.nzb_id)
                .await?
            {
                tracing::warn!(
                    "Failed to remove item from nzbget queue, {} [{}]",
                    item.nzb_name.as_deref().unwrap_or(""),
                    item.nzb_id
                );
            }
        } else if let Some(item) = history_item {
            if !self.edit_queue("HistoryDelete", 0, "", item.id).await? {
                tracing::warn!(
                    "Failed to remove item from nzbget history, {} [{}]",
                    item.name.as_deref().unwrap_or(""),
                    item.id
                );
            }
        } else {
            tracing::warn!("Unable to remove item from nzbget, Unknown ID: {id}");
        }
        Ok(())
    }

    /// Moves a history item back to the queue (`HistoryRedownload`).
    pub async fn retry_download(&self, id: &str) -> Result<(), DownloadClientError> {
        let history = self.get_history().await?;
        let item = history.iter().find(|h| {
            h.parameters
                .iter()
                .any(|p| p.name == "drone" && p.value.as_str() == Some(id))
        });
        let Some(item) = item else {
            tracing::warn!("Unable to return item to queue, Unknown ID: {id}");
            return Ok(());
        };
        if !self.edit_queue("HistoryRedownload", 0, "", item.id).await? {
            tracing::warn!(
                "Failed to return item to queue from history, {} [{}]",
                item.name.as_deref().unwrap_or(""),
                item.id
            );
        }
        Ok(())
    }

    /// `editqueue`.
    pub async fn edit_queue(
        &self,
        command: &str,
        offset: i32,
        edit_text: &str,
        id: i32,
    ) -> Result<bool, DownloadClientError> {
        self.process_request(
            "editqueue",
            vec![json!(command), json!(offset), json!(edit_text), json!(id)],
        )
        .await
    }
}
