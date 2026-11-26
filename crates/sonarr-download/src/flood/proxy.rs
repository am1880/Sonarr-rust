//! Flood REST proxy with cookie authentication (upstream `FloodProxy`).

use std::collections::BTreeMap;
use std::sync::Mutex;

use reqwest::{header, Method, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};

use super::FloodSettings;
use crate::download_station::support;
use crate::DownloadClientError;

/// A torrent from `GET /api/torrents` (upstream `Flood.Types.Torrent`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FloodTorrent {
    pub bytes_done: i64,
    pub directory: String,
    pub eta: i64,
    pub message: Option<String>,
    pub name: String,
    pub ratio: f64,
    pub size_bytes: i64,
    pub status: Vec<String>,
    pub tags: Vec<String>,
    /// Unix seconds; added in Flood 4.5.
    pub date_finished: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TorrentListSummary {
    torrents: BTreeMap<String, FloodTorrent>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct TorrentContent {
    path: String,
}

/// Upstream `FloodClientSettings`.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct FloodClientSettings {
    pub directory_default: Option<String>,
}

pub(super) struct FloodProxy {
    http: reqwest::Client,
    /// Cached auth cookies (`name=value; ...`), keyed by `url:username`.
    auth_cookie: Mutex<Option<(String, String)>>,
}

fn base_url(settings: &FloodSettings) -> String {
    format!(
        "{}{}:{}/{}",
        if settings.use_ssl {
            "https://"
        } else {
            "http://"
        },
        support::to_url_host(&settings.host),
        settings.port,
        settings.url_base.as_deref().unwrap_or("")
    )
}

fn cache_key(settings: &FloodSettings) -> String {
    format!("{}:{}", base_url(settings), settings.username)
}

fn connect_error() -> DownloadClientError {
    DownloadClientError::Unavailable(
        "Unable to connect to Flood, please check your settings".into(),
    )
}

impl FloodProxy {
    pub(super) fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            auth_cookie: Mutex::new(None),
        }
    }

    fn api_url(settings: &FloodSettings, resource: &str) -> String {
        support::combine_url_path(
            &support::combine_url_path(&base_url(settings), "/api"),
            resource,
        )
    }

    fn cached_cookie(&self, key: &str) -> Option<String> {
        let guard = self.auth_cookie.lock().ok()?;
        guard
            .as_ref()
            .filter(|(k, _)| k == key)
            .map(|(_, c)| c.clone())
    }

    fn set_cookie(&self, value: Option<(String, String)>) {
        if let Ok(mut guard) = self.auth_cookie.lock() {
            *guard = value;
        }
    }

    async fn send(
        &self,
        settings: &FloodSettings,
        method: Method,
        resource: &str,
        body: Option<Value>,
        cookie: Option<&str>,
    ) -> Result<reqwest::Response, DownloadClientError> {
        let mut request = self
            .http
            .request(method, Self::api_url(settings, resource))
            .basic_auth(&settings.username, Some(&settings.password))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(cookie) = cookie.filter(|c| !c.is_empty()) {
            request = request.header(header::COOKIE, cookie);
        }
        if let Some(body) = body {
            request = request.body(body.to_string());
        }

        let response = request.send().await.map_err(|_| connect_error())?;
        let status = response.status();
        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            self.set_cookie(None);
            return Err(DownloadClientError::Auth(
                "Failed to authenticate with Flood.".into(),
            ));
        }
        if !status.is_success() {
            return Err(connect_error());
        }
        Ok(response)
    }

    /// Upstream `AuthAuthenticate`: logs in and caches the session cookies.
    async fn authenticate(&self, settings: &FloodSettings) -> Result<String, DownloadClientError> {
        let key = cache_key(settings);
        if let Some(cookie) = self.cached_cookie(&key) {
            return Ok(cookie);
        }

        let body = json!({ "username": settings.username, "password": settings.password });
        let response = self
            .send(
                settings,
                Method::POST,
                "/auth/authenticate",
                Some(body),
                None,
            )
            .await?;
        let cookie = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        self.set_cookie(Some((key, cookie.clone())));
        Ok(cookie)
    }

    async fn call(
        &self,
        settings: &FloodSettings,
        method: Method,
        resource: &str,
        body: Option<Value>,
    ) -> Result<reqwest::Response, DownloadClientError> {
        let cookie = self.authenticate(settings).await?;
        self.send(settings, method, resource, body, Some(&cookie))
            .await
    }

    async fn call_json<T: serde::de::DeserializeOwned>(
        &self,
        settings: &FloodSettings,
        resource: &str,
    ) -> Result<T, DownloadClientError> {
        let text = self
            .call(settings, Method::GET, resource, None)
            .await?
            .text()
            .await
            .map_err(|_| connect_error())?;
        serde_json::from_str(&text).map_err(|e| DownloadClientError::Parse(format!("Flood: {e}")))
    }

    pub(super) async fn auth_verify(
        &self,
        settings: &FloodSettings,
    ) -> Result<(), DownloadClientError> {
        self.call(settings, Method::GET, "/auth/verify", None)
            .await?;
        Ok(())
    }

    fn add_body(settings: &FloodSettings, key: &str, value: &str, tags: &[String]) -> Value {
        let mut body = json!({ key: [value], "tags": tags });
        if let Some(destination) = &settings.destination {
            body["destination"] = json!(destination);
        }
        if settings.start_on_add {
            body["start"] = json!(true);
        }
        body
    }

    pub(super) async fn add_torrent_by_url(
        &self,
        url: &str,
        tags: &[String],
        settings: &FloodSettings,
    ) -> Result<(), DownloadClientError> {
        let body = Self::add_body(settings, "urls", url, tags);
        self.call(settings, Method::POST, "/torrents/add-urls", Some(body))
            .await?;
        Ok(())
    }

    pub(super) async fn add_torrent_by_file(
        &self,
        file_base64: &str,
        tags: &[String],
        settings: &FloodSettings,
    ) -> Result<(), DownloadClientError> {
        let body = Self::add_body(settings, "files", file_base64, tags);
        self.call(settings, Method::POST, "/torrents/add-files", Some(body))
            .await?;
        Ok(())
    }

    pub(super) async fn delete_torrent(
        &self,
        hash: &str,
        delete_data: bool,
        settings: &FloodSettings,
    ) -> Result<(), DownloadClientError> {
        let body = json!({ "hashes": [hash], "deleteData": delete_data });
        self.call(settings, Method::POST, "/torrents/delete", Some(body))
            .await?;
        Ok(())
    }

    pub(super) async fn get_torrents(
        &self,
        settings: &FloodSettings,
    ) -> Result<BTreeMap<String, FloodTorrent>, DownloadClientError> {
        let summary: TorrentListSummary = self.call_json(settings, "/torrents").await?;
        Ok(summary.torrents)
    }

    pub(super) async fn get_torrent_content_paths(
        &self,
        hash: &str,
        settings: &FloodSettings,
    ) -> Result<Vec<String>, DownloadClientError> {
        let contents: Vec<TorrentContent> = self
            .call_json(settings, &format!("/torrents/{hash}/contents"))
            .await?;
        Ok(contents.into_iter().map(|c| c.path).collect())
    }

    pub(super) async fn set_torrents_tags(
        &self,
        hash: &str,
        tags: &[String],
        settings: &FloodSettings,
    ) -> Result<(), DownloadClientError> {
        let body = json!({ "hashes": [hash], "tags": tags });
        self.call(settings, Method::PATCH, "/torrents/tags", Some(body))
            .await?;
        Ok(())
    }

    pub(super) async fn get_client_settings(
        &self,
        settings: &FloodSettings,
    ) -> Result<FloodClientSettings, DownloadClientError> {
        self.call_json(settings, "/client/settings").await
    }
}
