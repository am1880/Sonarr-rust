//! Deluge Web UI JSON-RPC proxy (`DelugeProxy.cs`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use reqwest::{header, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Map, Value};

use super::DelugeSettings;
use crate::rtorrent::torrent_base::{build_base_url, non_blank};
use crate::{DownloadClientError, TorrentSeedConfiguration};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

const REQUIRED_PROPERTIES: &[&str] = &[
    "hash",
    "name",
    "state",
    "progress",
    "eta",
    "message",
    "is_finished",
    "save_path",
    "total_size",
    "total_done",
    "time_added",
    "active_time",
    "ratio",
    "is_auto_managed",
    "stop_at_ratio",
    "remove_at_ratio",
    "stop_ratio",
];

fn lenient_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(b)),
        _ => 0.0,
    })
}

fn lenient_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    })
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Bool(b) => b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    })
}

/// A torrent from `web.update_ui` (`DelugeTorrent.cs`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct DelugeTorrent {
    pub hash: Option<String>,
    pub name: Option<String>,
    pub state: Option<String>,
    #[serde(deserialize_with = "lenient_f64")]
    pub progress: f64,
    #[serde(deserialize_with = "lenient_f64")]
    pub eta: f64,
    pub message: Option<String>,
    #[serde(deserialize_with = "lenient_bool")]
    pub is_finished: bool,
    #[serde(rename = "save_path")]
    pub download_path: Option<String>,
    #[serde(rename = "total_size", deserialize_with = "lenient_i64")]
    pub size: i64,
    #[serde(rename = "total_done", deserialize_with = "lenient_i64")]
    pub bytes_downloaded: i64,
    #[serde(rename = "time_added", deserialize_with = "lenient_f64")]
    pub date_added: f64,
    #[serde(rename = "active_time", deserialize_with = "lenient_i64")]
    pub seconds_downloading: i64,
    #[serde(deserialize_with = "lenient_f64")]
    pub ratio: f64,
    #[serde(deserialize_with = "lenient_bool")]
    pub is_auto_managed: bool,
    #[serde(deserialize_with = "lenient_bool")]
    pub stop_at_ratio: bool,
    #[serde(deserialize_with = "lenient_bool")]
    pub remove_at_ratio: bool,
    #[serde(deserialize_with = "lenient_f64")]
    pub stop_ratio: f64,
}

/// Label plugin options (`DelugeLabel.cs`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct DelugeLabel {
    #[serde(deserialize_with = "lenient_bool")]
    pub apply_move_completed: bool,
    #[serde(deserialize_with = "lenient_bool")]
    pub move_completed: bool,
    pub move_completed_path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UpdateUiResult {
    torrents: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct DelugeError {
    message: Option<String>,
    code: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RpcResponse {
    result: Value,
    error: Option<DelugeError>,
}

impl RpcResponse {
    fn verify(self) -> Result<Value, DownloadClientError> {
        match self.error {
            Some(error) => Err(deluge_error(&error)),
            None => Ok(self.result),
        }
    }
}

fn deluge_error(error: &DelugeError) -> DownloadClientError {
    DownloadClientError::Other(format!(
        "{} (code {})",
        error.message.as_deref().unwrap_or_default(),
        error.code
    ))
}

fn from_result<T: DeserializeOwned>(value: Value) -> Result<T, DownloadClientError> {
    serde_json::from_value(value)
        .map_err(|e| DownloadClientError::Parse(format!("unexpected Deluge response: {e}")))
}

pub(crate) struct DelugeProxy {
    http: reqwest::Client,
    url: String,
    password: String,
    /// Session cookie header from `auth.login` (never logged).
    cookies: Mutex<Option<String>>,
    next_id: AtomicU64,
}

impl DelugeProxy {
    pub(crate) fn new(settings: &DelugeSettings) -> Result<Self, DownloadClientError> {
        let base = build_base_url(
            settings.use_ssl,
            &settings.host,
            settings.port,
            settings.url_base.as_deref(),
        );
        Ok(Self {
            // Cookies are managed explicitly so a re-login replaces them.
            http: crate::common::client_builder()
                .cookie_store(false)
                .build()?,
            url: format!("{}/json", base.trim_end_matches('/')),
            password: settings.password.clone(),
            cookies: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    fn cached_cookies(&self) -> Option<String> {
        self.cookies.lock().ok().and_then(|c| c.clone())
    }

    fn set_cookies(&self, value: Option<String>) {
        if let Ok(mut c) = self.cookies.lock() {
            *c = value;
        }
    }

    /// Sends one JSON-RPC call. Returns the raw response and its cookies.
    async fn send(
        &self,
        cookies: Option<&str>,
        method: &str,
        params: &[Value],
    ) -> Result<(RpcResponse, Option<String>), DownloadClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
            "id": format!("{id:08x}"),
        });

        let mut request = self
            .http
            .post(&self.url)
            .timeout(REQUEST_TIMEOUT)
            .header(header::ACCEPT, "application/json-rpc, application/json")
            .json(&body);

        if let Some(cookies) = cookies {
            request = request.header(header::COOKIE, cookies);
        }

        let response = request.send().await.map_err(|e| {
            if e.is_timeout() {
                // Treated like a broken daemon connection (code 2) below.
                DownloadClientError::Unavailable("Deluge request timed out".to_string())
            } else {
                DownloadClientError::Unavailable(format!(
                    "Unable to connect to Deluge, please check your settings: {}",
                    e.without_url()
                ))
            }
        })?;

        let status = response.status();
        if status == StatusCode::REQUEST_TIMEOUT {
            tracing::debug!(
                "Deluge timeout during request, daemon connection may have been broken. Attempting to reconnect."
            );
            return Ok((
                RpcResponse {
                    result: Value::Null,
                    error: Some(DelugeError {
                        message: None,
                        code: 2,
                    }),
                },
                None,
            ));
        }
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Unable to connect to Deluge, please check your settings (HTTP {status})"
            )));
        }

        let cookies = collect_cookies(response.headers());
        let text = response.text().await?;
        let parsed: RpcResponse = serde_json::from_str(&text)
            .map_err(|e| DownloadClientError::Parse(format!("invalid Deluge response: {e}")))?;

        Ok((parsed, cookies))
    }

    async fn authenticate(&self, reauthenticate: bool) -> Result<String, DownloadClientError> {
        if !reauthenticate {
            if let Some(cookies) = self.cached_cookies() {
                return Ok(cookies);
            }
        }

        self.set_cookies(None);

        let (response, cookies) = self
            .send(None, "auth.login", &[Value::String(self.password.clone())])
            .await?;

        if response.result != Value::Bool(true) {
            tracing::debug!("Deluge authentication failed.");
            return Err(DownloadClientError::Auth(
                "Failed to authenticate with Deluge.".to_string(),
            ));
        }

        tracing::debug!("Deluge authentication succeeded.");

        let cookies = cookies.unwrap_or_default();
        self.set_cookies(Some(cookies.clone()));

        self.connect_daemon(&cookies).await?;

        Ok(cookies)
    }

    async fn connect_daemon(&self, cookies: &str) -> Result<(), DownloadClientError> {
        let connected = self
            .send(Some(cookies), "web.connected", &[])
            .await?
            .0
            .verify()?;
        if connected == Value::Bool(true) {
            return Ok(());
        }

        let hosts = self
            .send(Some(cookies), "web.get_hosts", &[])
            .await?
            .0
            .verify()?;

        // Each host is [id, ip, port, status]; we want the 127.0.0.1 one.
        let connection = hosts.as_array().and_then(|hosts| {
            hosts.iter().find_map(|h| {
                let h = h.as_array()?;
                (h.get(1)?.as_str()? == "127.0.0.1").then(|| h.first().cloned())?
            })
        });

        if let Some(id) = connection {
            self.send(Some(cookies), "web.connect", &[id])
                .await?
                .0
                .verify()?;
            return Ok(());
        }

        Err(DownloadClientError::Other(
            "Failed to connect to Deluge daemon.".to_string(),
        ))
    }

    /// Upstream `ProcessRequest`: authenticates, calls, and re-authenticates
    /// once on error codes 1 / 2.
    async fn process(&self, method: &str, params: &[Value]) -> Result<Value, DownloadClientError> {
        let cookies = self.authenticate(false).await?;

        let (response, _) = self.send(Some(&cookies), method, params).await?;

        let Some(error) = response.error else {
            return Ok(response.result);
        };

        if error.code == 1 || error.code == 2 {
            let cookies = self.authenticate(true).await?;
            let (response, _) = self.send(Some(&cookies), method, params).await?;

            return match response.error {
                None => Ok(response.result),
                Some(error) => Err(DownloadClientError::Auth(error.message.unwrap_or_default())),
            };
        }

        Err(deluge_error(&error))
    }

    async fn process_as<T: DeserializeOwned>(
        &self,
        method: &str,
        params: &[Value],
    ) -> Result<T, DownloadClientError> {
        from_result(self.process(method, params).await?)
    }

    pub(crate) async fn get_methods(&self) -> Result<Vec<String>, DownloadClientError> {
        let methods: Option<Vec<String>> = self.process_as("system.listMethods", &[]).await?;
        Ok(methods.unwrap_or_default())
    }

    pub(crate) async fn get_version(&self) -> Result<String, DownloadClientError> {
        let methods = self.get_methods().await?;
        let method = if methods.iter().any(|m| m == "daemon.get_version") {
            "daemon.get_version"
        } else {
            "daemon.info"
        };
        let version: Option<String> = self.process_as(method, &[]).await?;
        Ok(version.unwrap_or_default())
    }

    pub(crate) async fn get_config(&self) -> Result<Map<String, Value>, DownloadClientError> {
        let config: Option<Map<String, Value>> = self.process_as("core.get_config", &[]).await?;
        Ok(config.unwrap_or_default())
    }

    async fn update_ui(&self, filter: Value) -> Result<Vec<DelugeTorrent>, DownloadClientError> {
        let result: Option<UpdateUiResult> = self
            .process_as("web.update_ui", &[json!(REQUIRED_PROPERTIES), filter])
            .await?;

        let torrents = result.and_then(|r| r.torrents).unwrap_or_default();
        torrents
            .into_iter()
            .map(|(_, t)| from_result::<DelugeTorrent>(t))
            .collect()
    }

    pub(crate) async fn get_torrents(&self) -> Result<Vec<DelugeTorrent>, DownloadClientError> {
        self.update_ui(json!({})).await
    }

    pub(crate) async fn get_torrents_by_label(
        &self,
        label: &str,
    ) -> Result<Vec<DelugeTorrent>, DownloadClientError> {
        self.update_ui(json!({ "label": label })).await
    }

    fn add_options(settings: &DelugeSettings) -> Value {
        let mut options = Map::new();
        options.insert("add_paused".into(), Value::Bool(settings.add_paused));
        options.insert("remove_at_ratio".into(), Value::Bool(false));

        if let Some(dir) = non_blank(&settings.download_directory) {
            options.insert("download_location".into(), Value::String(dir.to_string()));
        }
        if let Some(dir) = non_blank(&settings.completed_directory) {
            options.insert("move_completed_path".into(), Value::String(dir.to_string()));
            options.insert("move_completed".into(), Value::Bool(true));
        }

        Value::Object(options)
    }

    pub(crate) async fn add_torrent_from_magnet(
        &self,
        magnet_link: &str,
        settings: &DelugeSettings,
    ) -> Result<Option<String>, DownloadClientError> {
        self.process_as(
            "core.add_torrent_magnet",
            &[json!(magnet_link), Self::add_options(settings)],
        )
        .await
    }

    pub(crate) async fn add_torrent_from_file(
        &self,
        filename: &str,
        file_content: &[u8],
        settings: &DelugeSettings,
    ) -> Result<Option<String>, DownloadClientError> {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(file_content);
        self.process_as(
            "core.add_torrent_file",
            &[json!(filename), json!(encoded), Self::add_options(settings)],
        )
        .await
    }

    pub(crate) async fn remove_torrent(
        &self,
        hash: &str,
        remove_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.process("core.remove_torrent", &[json!(hash), json!(remove_data)])
            .await
            .map(|_| ())
    }

    pub(crate) async fn move_torrent_to_top_in_queue(
        &self,
        hash: &str,
    ) -> Result<(), DownloadClientError> {
        self.process("core.queue_top", &[json!([hash])])
            .await
            .map(|_| ())
    }

    pub(crate) async fn get_available_labels(&self) -> Result<Vec<String>, DownloadClientError> {
        let labels: Option<Vec<String>> = self.process_as("label.get_labels", &[]).await?;
        Ok(labels.unwrap_or_default())
    }

    pub(crate) async fn get_label_options(
        &self,
        label: Option<&str>,
    ) -> Result<Option<DelugeLabel>, DownloadClientError> {
        self.process_as("label.get_options", &[json!(label)]).await
    }

    pub(crate) async fn set_torrent_seeding_configuration(
        &self,
        hash: &str,
        seed_configuration: Option<&TorrentSeedConfiguration>,
    ) -> Result<(), DownloadClientError> {
        let Some(seed_configuration) = seed_configuration else {
            return Ok(());
        };

        let mut arguments = Map::new();
        if let Some(ratio) = seed_configuration.ratio {
            arguments.insert("stop_ratio".into(), json!(ratio));
            arguments.insert("stop_at_ratio".into(), json!(1));
        }

        self.process(
            "core.set_torrent_options",
            &[json!([hash]), Value::Object(arguments)],
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn add_label(&self, label: &str) -> Result<(), DownloadClientError> {
        self.process("label.add", &[json!(label)]).await.map(|_| ())
    }

    pub(crate) async fn set_torrent_label(
        &self,
        hash: &str,
        label: &str,
    ) -> Result<(), DownloadClientError> {
        self.process("label.set_torrent", &[json!(hash), json!(label)])
            .await
            .map(|_| ())
    }

    pub(crate) async fn reconnect_to_daemon(&self) -> Result<(), DownloadClientError> {
        self.process("web.disconnect", &[]).await?;
        let cookies = self.authenticate(false).await?;
        self.connect_daemon(&cookies).await
    }
}

/// Builds a `Cookie` header value from a response's `Set-Cookie` headers.
fn collect_cookies(headers: &header::HeaderMap) -> Option<String> {
    let pairs: Vec<String> = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .map(|v| v.trim().to_string())
        .filter(|v| v.contains('='))
        .collect();

    (!pairs.is_empty()).then(|| pairs.join("; "))
}
