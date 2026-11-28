//! Transmission RPC access (upstream `TransmissionProxy.cs`): JSON-RPC over
//! `POST {urlBase}/rpc` with the `X-Transmission-Session-Id` handshake
//! (409 Conflict) and HTTP basic auth.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::models::{TransmissionConfig, TransmissionTorrent};
use super::settings::TransmissionSettings;
use crate::common::net::{build_base_url, combine_url_path};
use crate::{DownloadClientError, TorrentSeedConfiguration};

const SESSION_HEADER: &str = "X-Transmission-Session-Id";
const VERSION_CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

const TORRENT_FIELDS: &[&str] = &[
    "id",
    "hashString",
    "name",
    "downloadDir",
    "totalSize",
    "leftUntilDone",
    "isFinished",
    "eta",
    "status",
    "secondsDownloading",
    "secondsSeeding",
    "errorString",
    "uploadedEver",
    "downloadedEver",
    "seedRatioLimit",
    "seedRatioMode",
    "seedIdleLimit",
    "seedIdleMode",
    "fileCount",
    "file-count",
    "labels",
];

/// State Transmission clients keep between calls: RPC session ids and the
/// reported client version (upstream's `ICached` caches).
///
/// Every client gets its own cache by default; share one
/// `Arc<TransmissionCache>` between instances to keep it across
/// re-creations.
#[derive(Debug, Default)]
pub struct TransmissionCache {
    session_ids: Mutex<HashMap<String, String>>,
    versions: Mutex<HashMap<String, (String, Instant)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Deserialize)]
struct RpcResponse {
    result: Option<String>,
    #[serde(default)]
    arguments: Map<String, Value>,
}

pub(crate) struct Proxy<'a> {
    pub(crate) http: &'a reqwest::Client,
    pub(crate) settings: &'a TransmissionSettings,
    pub(crate) cache: &'a TransmissionCache,
}

fn unavailable(e: reqwest::Error) -> DownloadClientError {
    DownloadClientError::Unavailable(format!(
        "Unable to connect to Transmission, please check your settings ({e})"
    ))
}

impl Proxy<'_> {
    fn base_url(&self) -> String {
        build_base_url(
            self.settings.use_ssl,
            &self.settings.host,
            self.settings.port,
            self.settings.url_base.as_deref(),
        )
    }

    fn rpc_url(&self) -> String {
        combine_url_path(&self.base_url(), "rpc")
    }

    fn with_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let username = self.settings.username.as_deref().unwrap_or_default();
        let password = self.settings.password.as_deref().unwrap_or_default();
        if username.is_empty() && password.is_empty() {
            builder
        } else {
            builder.basic_auth(username, Some(password))
        }
    }

    /// Upstream `AuthenticateClient`: obtains (and caches) the RPC session id.
    async fn session_id(&self, reauthenticate: bool) -> Result<String, DownloadClientError> {
        let key = format!(
            "{}:{}",
            self.base_url(),
            self.settings.password.as_deref().unwrap_or_default()
        );
        if !reauthenticate {
            if let Some(id) = lock(&self.cache.session_ids).get(&key) {
                return Ok(id.clone());
            }
        }
        lock(&self.cache.session_ids).remove(&key);

        let rpc_url = self.rpc_url();
        let response = self
            .with_auth(self.http.get(&rpc_url))
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(unavailable)?;

        // Upstream does not follow redirects here and reports the 301 that
        // Transmission sends for an unknown URL base; the shared HTTP client
        // follows redirects, so detect one by the final URL.
        if reqwest::Url::parse(&rpc_url).ok().as_ref() != Some(response.url()) {
            return Err(DownloadClientError::Other(format!(
                "Remote site redirected to {}",
                response.url().path()
            )));
        }

        let session_id = match response.status() {
            StatusCode::MOVED_PERMANENTLY => {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
                return Err(DownloadClientError::Other(format!(
                    "Remote site redirected to {location}"
                )));
            }
            StatusCode::FORBIDDEN => {
                return Err(DownloadClientError::Other(
                    "Failed to authenticate with Transmission. It may be necessary to add Sonarr's IP address to RPC whitelist.".to_string(),
                ));
            }
            StatusCode::CONFLICT => response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .ok_or_else(|| {
                    DownloadClientError::Other(
                        "Remote host did not return a Session Id.".to_string(),
                    )
                })?,
            _ => {
                return Err(DownloadClientError::Auth(
                    "Failed to authenticate with Transmission.".to_string(),
                ));
            }
        };

        tracing::debug!("Transmission authentication succeeded.");
        lock(&self.cache.session_ids).insert(key, session_id.clone());
        Ok(session_id)
    }

    async fn post(
        &self,
        body: &Value,
        session_id: &str,
    ) -> Result<reqwest::Response, DownloadClientError> {
        self.with_auth(self.http.post(self.rpc_url()))
            .header(reqwest::header::ACCEPT, "application/json")
            .header(SESSION_HEADER, session_id)
            .json(body)
            .send()
            .await
            .map_err(unavailable)
    }

    /// Upstream `ProcessRequest`.
    pub(crate) async fn process(
        &self,
        method: &str,
        arguments: Option<Value>,
    ) -> Result<Map<String, Value>, DownloadClientError> {
        let mut body = json!({ "method": method });
        if let Some(arguments) = arguments {
            body["arguments"] = arguments;
        }

        let session_id = self.session_id(false).await?;
        let mut response = self.post(&body, &session_id).await?;
        if response.status() == StatusCode::CONFLICT {
            let session_id = self.session_id(true).await?;
            response = self.post(&body, &session_id).await?;
        } else if response.status() == StatusCode::UNAUTHORIZED {
            return Err(DownloadClientError::Auth(
                "User authentication failed.".to_string(),
            ));
        }

        let text = response.text().await.map_err(DownloadClientError::Http)?;
        let parsed: RpcResponse = serde_json::from_str(&text)
            .map_err(|_| DownloadClientError::Other("Unexpected response".to_string()))?;
        match parsed.result.as_deref() {
            Some("success") => Ok(parsed.arguments),
            Some(other) => Err(DownloadClientError::Other(other.to_string())),
            None => Err(DownloadClientError::Other(
                "Unexpected response".to_string(),
            )),
        }
    }

    pub(crate) async fn get_torrents(
        &self,
        hash_strings: Option<&[String]>,
    ) -> Result<Vec<TransmissionTorrent>, DownloadClientError> {
        let mut arguments = json!({ "fields": TORRENT_FIELDS });
        if let Some(hashes) = hash_strings {
            arguments["ids"] = json!(hashes);
        }
        let mut result = self.process("torrent-get", Some(arguments)).await?;
        let torrents = result
            .remove("torrents")
            .unwrap_or(Value::Array(Vec::new()));
        serde_json::from_value(torrents).map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    fn add_arguments(&self, source: (&str, Value), download_directory: Option<&str>) -> Value {
        let mut arguments = Map::new();
        arguments.insert(source.0.to_string(), source.1);
        arguments.insert("paused".to_string(), json!(self.settings.add_paused));
        if let Some(dir) = download_directory.filter(|d| !d.trim().is_empty()) {
            arguments.insert("download-dir".to_string(), json!(dir));
        }
        if let Some(category) = self.settings.tv_category() {
            arguments.insert("labels".to_string(), json!([category]));
        }
        Value::Object(arguments)
    }

    pub(crate) async fn add_torrent_from_url(
        &self,
        torrent_url: &str,
        download_directory: Option<&str>,
    ) -> Result<(), DownloadClientError> {
        let arguments = self.add_arguments(("filename", json!(torrent_url)), download_directory);
        self.process("torrent-add", Some(arguments))
            .await
            .map(|_| ())
    }

    pub(crate) async fn add_torrent_from_data(
        &self,
        torrent_data: &[u8],
        download_directory: Option<&str>,
    ) -> Result<(), DownloadClientError> {
        let metainfo = base64::engine::general_purpose::STANDARD.encode(torrent_data);
        let arguments = self.add_arguments(("metainfo", json!(metainfo)), download_directory);
        self.process("torrent-add", Some(arguments))
            .await
            .map(|_| ())
    }

    pub(crate) async fn set_torrent_seeding_configuration(
        &self,
        hash: &str,
        seed: Option<&TorrentSeedConfiguration>,
    ) -> Result<(), DownloadClientError> {
        let Some(seed) = seed else {
            return Ok(());
        };
        let mut arguments = Map::new();
        if let Some(ratio) = seed.ratio {
            arguments.insert("seedRatioLimit".to_string(), json!(ratio));
            arguments.insert("seedRatioMode".to_string(), json!(1));
        }
        if let Some(seed_time) = seed.seed_time {
            let minutes = (seed_time.as_secs_f64() / 60.0).round_ties_even() as i64;
            arguments.insert("seedIdleLimit".to_string(), json!(minutes));
            arguments.insert("seedIdleMode".to_string(), json!(1));
        }
        // Avoid an extraneous request if no limits are to be set.
        if arguments.is_empty() {
            return Ok(());
        }
        arguments.insert("ids".to_string(), json!([hash]));
        self.process("torrent-set", Some(Value::Object(arguments)))
            .await
            .map(|_| ())
    }

    pub(crate) async fn get_config(&self) -> Result<TransmissionConfig, DownloadClientError> {
        let result = self.process("session-get", None).await?;
        serde_json::from_value(Value::Object(result))
            .map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    pub(crate) async fn get_protocol_version(&self) -> Result<String, DownloadClientError> {
        Ok(self.get_config().await?.rpc_version.unwrap_or_default())
    }

    pub(crate) async fn get_client_version(
        &self,
        force: bool,
    ) -> Result<String, DownloadClientError> {
        let key = format!(
            "version:{}:{}",
            self.base_url(),
            self.settings.password.as_deref().unwrap_or_default()
        );
        if force {
            lock(&self.cache.versions).remove(&key);
        } else if let Some((version, at)) = lock(&self.cache.versions).get(&key).cloned() {
            if at.elapsed() < VERSION_CACHE_TTL {
                return Ok(version);
            }
        }
        let version = self.get_config().await?.version.unwrap_or_default();
        lock(&self.cache.versions).insert(key, (version.clone(), Instant::now()));
        Ok(version)
    }

    pub(crate) async fn remove_torrent(
        &self,
        hash: &str,
        remove_data: bool,
    ) -> Result<(), DownloadClientError> {
        let arguments = json!({ "ids": [hash], "delete-local-data": remove_data });
        self.process("torrent-remove", Some(arguments))
            .await
            .map(|_| ())
    }

    pub(crate) async fn move_torrent_to_top_in_queue(
        &self,
        hash: &str,
    ) -> Result<(), DownloadClientError> {
        let arguments = json!({ "ids": [hash] });
        self.process("queue-move-top", Some(arguments))
            .await
            .map(|_| ())
    }

    pub(crate) async fn set_torrent_labels(
        &self,
        hash: &str,
        labels: &[String],
    ) -> Result<(), DownloadClientError> {
        let arguments = json!({ "ids": [hash], "labels": labels });
        self.process("torrent-set", Some(arguments))
            .await
            .map(|_| ())
    }
}
