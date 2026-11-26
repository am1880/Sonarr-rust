//! qBittorrent Web API access: the v1 (`/command`, `/query`) and v2
//! (`/api/v2/...`) APIs, cookie / API-key authentication and API version
//! detection (upstream `QBittorrentProxyV1.cs`, `QBittorrentProxyV2.cs`,
//! `QBittorrentProxySelector.cs`).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;

use super::models::{
    QBittorrentLabel, QBittorrentPreferences, QBittorrentTorrent, QBittorrentTorrentFile,
    QBittorrentTorrentProperties,
};
use super::settings::{QBittorrentContentLayout, QBittorrentSettings, QBittorrentState};
use crate::common::net::{build_base_url, combine_url_path};
use crate::Version;
use crate::{DownloadClientError, TorrentSeedConfiguration};

const PROXY_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
pub(crate) const SEEDING_TIME_CACHE_TTL: Duration = Duration::from_secs(5 * 60);

/// Which qBittorrent Web API a server speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApiKind {
    V1,
    V2,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SeedingTimeEntry {
    pub(crate) last_fetched: Instant,
    pub(crate) seeding_time: i64,
    pub(crate) expires: Instant,
}

/// State qBittorrent clients keep between calls: the detected API version,
/// login cookies and fetched seeding times (upstream's `ICached` caches).
///
/// Every [`super::QBittorrent`] gets its own cache by default; share one
/// `Arc<QBittorrentCache>` between instances (see
/// [`super::QBittorrent::with_cache`]) to keep it across re-creations.
#[derive(Debug, Default)]
pub struct QBittorrentCache {
    proxies: Mutex<HashMap<String, (ApiKind, Version, Instant)>>,
    cookies: Mutex<HashMap<String, String>>,
    pub(crate) seeding_time: Mutex<HashMap<String, SeedingTimeEntry>>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// HTTP status of a failed request, if the error came from one.
pub(crate) fn error_status(e: &DownloadClientError) -> Option<StatusCode> {
    match e {
        DownloadClientError::Http(e) => e.status(),
        _ => None,
    }
}

fn transport_error(e: reqwest::Error) -> DownloadClientError {
    if e.is_connect() || e.is_timeout() {
        DownloadClientError::Unavailable(format!(
            "Failed to connect to qBittorrent, please check your settings. ({e})"
        ))
    } else {
        DownloadClientError::Http(e)
    }
}

/// A request description; rebuilt for each attempt so it can be re-sent
/// after re-authenticating.
struct Req {
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    form: Vec<(String, String)>,
    file: Option<(String, Vec<u8>)>,
}

impl Req {
    fn get(path: impl Into<String>) -> Self {
        Self {
            method: Method::GET,
            path: path.into(),
            query: Vec::new(),
            form: Vec::new(),
            file: None,
        }
    }

    fn post(path: impl Into<String>) -> Self {
        Self {
            method: Method::POST,
            ..Self::get(path)
        }
    }

    fn query(mut self, key: &str, value: impl Into<String>) -> Self {
        self.query.push((key.to_string(), value.into()));
        self
    }

    fn form(mut self, key: &str, value: impl ToString) -> Self {
        self.form.push((key.to_string(), value.to_string()));
        self
    }

    fn add_form(&mut self, key: &str, value: impl ToString) {
        self.form.push((key.to_string(), value.to_string()));
    }

    fn file(mut self, filename: &str, content: &[u8]) -> Self {
        self.file = Some((filename.to_string(), content.to_vec()));
        self
    }
}

/// A qBittorrent API client for one settings object.
pub(crate) struct Proxy<'a> {
    pub(crate) kind: ApiKind,
    http: &'a reqwest::Client,
    settings: &'a QBittorrentSettings,
    cache: &'a QBittorrentCache,
}

impl<'a> Proxy<'a> {
    pub(crate) fn new(
        kind: ApiKind,
        http: &'a reqwest::Client,
        settings: &'a QBittorrentSettings,
        cache: &'a QBittorrentCache,
    ) -> Self {
        Self {
            kind,
            http,
            settings,
            cache,
        }
    }

    fn base_url(&self) -> String {
        build_base_url(
            self.settings.use_ssl,
            &self.settings.host,
            self.settings.port,
            self.settings.url_base.as_deref(),
        )
    }

    fn build(
        &self,
        req: &Req,
        cookie: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, DownloadClientError> {
        let url = combine_url_path(&self.base_url(), &req.path);
        let mut builder = self.http.request(req.method.clone(), url);
        if !req.query.is_empty() {
            builder = builder.query(&req.query);
        }

        match (self.kind, self.settings.api_key()) {
            (ApiKind::V2, Some(api_key)) => {
                builder = builder.bearer_auth(api_key);
            }
            _ if self.settings.has_username_or_password() => {
                builder = builder.basic_auth(
                    self.settings.username().unwrap_or_default(),
                    Some(self.settings.password().unwrap_or_default()),
                );
            }
            _ => {}
        }

        if let Some(cookie) = cookie.filter(|c| !c.is_empty()) {
            builder = builder.header(reqwest::header::COOKIE, cookie);
        }

        if let Some((filename, content)) = &req.file {
            let part = reqwest::multipart::Part::bytes(content.clone())
                .file_name(filename.clone())
                .mime_str("application/x-bittorrent")
                .map_err(DownloadClientError::Http)?;
            let mut form = reqwest::multipart::Form::new().part("torrents", part);
            for (k, v) in &req.form {
                form = form.text(k.clone(), v.clone());
            }
            builder = builder.multipart(form);
        } else if req.method == Method::POST {
            builder = builder.form(&req.form);
        }

        Ok(builder)
    }

    async fn send(
        &self,
        req: &Req,
        cookie: Option<&str>,
    ) -> Result<reqwest::Response, DownloadClientError> {
        self.build(req, cookie)?
            .send()
            .await
            .map_err(transport_error)
    }

    async fn into_text(response: reqwest::Response) -> Result<String, DownloadClientError> {
        let response = response
            .error_for_status()
            .map_err(DownloadClientError::Http)?;
        response.text().await.map_err(DownloadClientError::Http)
    }

    /// Upstream `ProcessRequest`.
    async fn process(&self, req: Req) -> Result<String, DownloadClientError> {
        if self.kind == ApiKind::V2 && self.settings.api_key().is_some() {
            let response = self.send(&req, None).await?;
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                tracing::debug!("qbitTorrent authentication failed.");
                return Err(DownloadClientError::Auth(
                    "Failed to authenticate with qBittorrent.".to_string(),
                ));
            }
            return Self::into_text(response).await;
        }

        let cookie = self.authenticate(false).await?;
        let mut response = self.send(&req, cookie.as_deref()).await?;
        if response.status() == StatusCode::FORBIDDEN {
            tracing::debug!("Authentication required, logging in.");
            let cookie = self.authenticate(true).await?;
            response = self.send(&req, cookie.as_deref()).await?;
        }
        Self::into_text(response).await
    }

    async fn process_json<T: DeserializeOwned>(&self, req: Req) -> Result<T, DownloadClientError> {
        let text = self.process(req).await?;
        serde_json::from_str(&text).map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    /// Logs in (if credentials are set) and returns the cookie header to
    /// send; upstream `AuthenticateClient`.
    async fn authenticate(
        &self,
        reauthenticate: bool,
    ) -> Result<Option<String>, DownloadClientError> {
        let (Some(username), Some(password)) = (self.settings.username(), self.settings.password())
        else {
            if reauthenticate && self.kind == ApiKind::V2 {
                return Err(DownloadClientError::Auth(
                    "Failed to authenticate with qBittorrent.".to_string(),
                ));
            }
            return Ok(None);
        };

        let auth_key = match self.kind {
            ApiKind::V2 => format!("{}:{username}:{password}", self.base_url()),
            ApiKind::V1 => format!("{}:{password}", self.base_url()),
        };

        if !reauthenticate {
            if let Some(cookie) = lock(&self.cache.cookies).get(&auth_key) {
                return Ok(Some(cookie.clone()));
            }
        }
        lock(&self.cache.cookies).remove(&auth_key);

        let login_path = match self.kind {
            ApiKind::V2 => "/api/v2/auth/login",
            ApiKind::V1 => "/login",
        };
        let req = Req::post(login_path)
            .form("username", username)
            .form("password", password);

        let response = self.build(&req, None)?.send().await.map_err(|e| {
            DownloadClientError::Unavailable(format!(
                "Failed to connect to qBittorrent, please check your settings. ({e})"
            ))
        })?;

        let status = response.status();
        if !status.is_success() {
            tracing::debug!("qbitTorrent authentication failed.");
            let is_auth = match self.kind {
                ApiKind::V2 => {
                    status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN
                }
                ApiKind::V1 => status == StatusCode::FORBIDDEN,
            };
            if is_auth {
                return Err(DownloadClientError::Auth(
                    "Failed to authenticate with qBittorrent.".to_string(),
                ));
            }
            return Err(response
                .error_for_status()
                .err()
                .map(DownloadClientError::Http)
                .unwrap_or_else(|| {
                    DownloadClientError::Other(
                        "Failed to connect to qBittorrent, please check your settings.".to_string(),
                    )
                }));
        }

        let cookie = response
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next())
            .map(str::trim)
            .filter(|pair| pair.contains('='))
            .collect::<Vec<_>>()
            .join("; ");

        let body = response.text().await.map_err(DownloadClientError::Http)?;
        let failed = match self.kind {
            ApiKind::V2 => !body.trim().is_empty() && body != "Ok.",
            ApiKind::V1 => body != "Ok.",
        };
        if failed {
            // qBittorrent returns "Fails." on a bad login.
            tracing::debug!("qbitTorrent authentication failed.");
            return Err(DownloadClientError::Auth(
                "Failed to authenticate with qBittorrent.".to_string(),
            ));
        }

        tracing::debug!("qBittorrent authentication succeeded.");
        lock(&self.cache.cookies).insert(auth_key, cookie.clone());
        Ok(Some(cookie))
    }

    /// Upstream `IsApiSupported`: probes the version endpoint without
    /// logging in.
    pub(crate) async fn is_api_supported(&self) -> Result<bool, DownloadClientError> {
        let path = match self.kind {
            ApiKind::V2 => "/api/v2/app/webapiVersion",
            ApiKind::V1 => "/version/api",
        };
        let response = self
            .send(&Req::get(path), None)
            .await
            .map_err(|e| match e {
                DownloadClientError::Unavailable(m) => DownloadClientError::Unavailable(m),
                other => DownloadClientError::Other(format!(
                    "Failed to connect to qBittorrent, check your settings. ({other})"
                )),
            })?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if status == StatusCode::FORBIDDEN {
            return Ok(true);
        }
        if self.kind == ApiKind::V2 && status == StatusCode::UNAUTHORIZED {
            return Err(DownloadClientError::Other(
                "Failed to connect to qBittorrent. Check your settings and qBittorrent configuration."
                    .to_string(),
            ));
        }
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Failed to connect to qBittorrent, check your settings. ({status})"
            )));
        }
        Ok(true)
    }

    pub(crate) async fn get_api_version(&self) -> Result<Version, DownloadClientError> {
        let (path, prefix) = match self.kind {
            ApiKind::V2 => ("/api/v2/app/webapiVersion", ""),
            ApiKind::V1 => ("/version/api", "1."),
        };
        let text = self.process(Req::get(path)).await?;
        let raw = format!("{prefix}{}", text.trim());
        Version::parse(&raw).ok_or_else(|| {
            DownloadClientError::Parse(format!("invalid qBittorrent API version '{raw}'"))
        })
    }

    pub(crate) async fn get_config(&self) -> Result<QBittorrentPreferences, DownloadClientError> {
        let path = match self.kind {
            ApiKind::V2 => "/api/v2/app/preferences",
            ApiKind::V1 => "/query/preferences",
        };
        self.process_json(Req::get(path)).await
    }

    pub(crate) async fn get_torrents(
        &self,
    ) -> Result<Vec<QBittorrentTorrent>, DownloadClientError> {
        let mut req = match self.kind {
            ApiKind::V2 => Req::get("/api/v2/torrents/info"),
            ApiKind::V1 => Req::get("/query/torrents"),
        };
        if let Some(category) = self.settings.tv_category() {
            if self.kind == ApiKind::V1 {
                req = req.query("label", category);
            }
            req = req.query("category", category);
        }
        self.process_json(req).await
    }

    fn properties_req(&self, hash: &str) -> Req {
        match self.kind {
            ApiKind::V2 => Req::get("/api/v2/torrents/properties").query("hash", hash),
            ApiKind::V1 => Req::get(format!("/query/propertiesGeneral/{hash}")),
        }
    }

    pub(crate) async fn is_torrent_loaded(&self, hash: &str) -> bool {
        self.process(self.properties_req(hash)).await.is_ok()
    }

    pub(crate) async fn get_torrent_properties(
        &self,
        hash: &str,
    ) -> Result<QBittorrentTorrentProperties, DownloadClientError> {
        self.process_json(self.properties_req(hash)).await
    }

    pub(crate) async fn get_torrent_files(
        &self,
        hash: &str,
    ) -> Result<Vec<QBittorrentTorrentFile>, DownloadClientError> {
        let req = match self.kind {
            ApiKind::V2 => Req::get("/api/v2/torrents/files").query("hash", hash),
            ApiKind::V1 => Req::get(format!("/query/propertiesFiles/{hash}")),
        };
        self.process_json(req).await
    }

    pub(crate) async fn add_torrent_from_url(
        &self,
        torrent_url: &str,
        seed: Option<&TorrentSeedConfiguration>,
    ) -> Result<(), DownloadClientError> {
        let req = match self.kind {
            ApiKind::V2 => Req::post("/api/v2/torrents/add"),
            ApiKind::V1 => Req::post("/command/download"),
        }
        .form("urls", torrent_url);
        self.add_torrent(req, seed, "Download client failed to add torrent by url")
            .await
    }

    pub(crate) async fn add_torrent_from_file(
        &self,
        file_name: &str,
        file_content: &[u8],
        seed: Option<&TorrentSeedConfiguration>,
    ) -> Result<(), DownloadClientError> {
        let req = match self.kind {
            ApiKind::V2 => Req::post("/api/v2/torrents/add"),
            ApiKind::V1 => Req::post("/command/upload"),
        }
        .file(file_name, file_content);
        self.add_torrent(req, seed, "Download client failed to add torrent")
            .await
    }

    async fn add_torrent(
        &self,
        mut req: Req,
        seed: Option<&TorrentSeedConfiguration>,
        failure: &str,
    ) -> Result<(), DownloadClientError> {
        match self.kind {
            ApiKind::V2 => {
                self.add_download_form_parameters(&mut req).await?;
                if let Some(seed) = seed {
                    self.add_seeding_form_parameters(&mut req, seed, false)
                        .await?;
                }
            }
            ApiKind::V1 => {
                if let Some(category) = self.settings.tv_category() {
                    req.add_form("category", category);
                }
                // ForceStart is handled by a separate API call.
                match self.settings.initial_state() {
                    Some(QBittorrentState::Start) => req.add_form("paused", false),
                    Some(QBittorrentState::Stop) => req.add_form("paused", true),
                    _ => {}
                }
            }
        }

        let result = self.process(req).await?;
        // Older versions return nothing, so this cannot check for "Ok.".
        if result == "Fails." {
            return Err(DownloadClientError::Other(failure.to_string()));
        }
        Ok(())
    }

    async fn add_download_form_parameters(&self, req: &mut Req) -> Result<(), DownloadClientError> {
        if let Some(category) = self.settings.tv_category() {
            req.add_form("category", category);
        }

        // Avoid an extraneous API version check if the initial state is ForceStart.
        let state = self.settings.initial_state();
        if matches!(
            state,
            Some(QBittorrentState::Start | QBittorrentState::Stop)
        ) {
            let name = if self.get_api_version().await? >= Version::new(2, 11, 0) {
                "stopped"
            } else {
                "paused"
            };
            // ForceStart is handled by a separate API call.
            req.add_form(name, state == Some(QBittorrentState::Stop));
        }

        if self.settings.sequential_order {
            req.add_form("sequentialDownload", true);
        }
        if self.settings.first_and_last {
            req.add_form("firstLastPiecePrio", true);
        }
        if self.settings.content_layout == QBittorrentContentLayout::Original as i32 {
            req.add_form("contentLayout", "Original");
        } else if self.settings.content_layout == QBittorrentContentLayout::Subfolder as i32 {
            req.add_form("contentLayout", "Subfolder");
        }
        Ok(())
    }

    async fn add_seeding_form_parameters(
        &self,
        req: &mut Req,
        seed: &TorrentSeedConfiguration,
        always: bool,
    ) -> Result<(), DownloadClientError> {
        let ratio_limit = seed.ratio.unwrap_or(-2.0);
        let seeding_time_limit = seed
            .seed_time
            .map(|t| (t.as_secs() / 60) as i64)
            .unwrap_or(-2);

        if seed.ratio.is_some() || always {
            req.add_form("ratioLimit", ratio_limit);
        }
        if seed.seed_time.is_some() || always {
            let name = self.seeding_time_limit_parameter_name().await?;
            req.add_form(name, seeding_time_limit);
        }
        Ok(())
    }

    async fn seeding_time_limit_parameter_name(&self) -> Result<&'static str, DownloadClientError> {
        if !self.settings.inactive_seed_time() {
            return Ok("seedingTimeLimit");
        }
        // inactiveSeedingTimeLimit was added in API v2.9.2 (qBittorrent 4.6.0).
        if self.get_api_version().await? >= Version::new(2, 9, 2) {
            return Ok("inactiveSeedingTimeLimit");
        }
        tracing::warn!(
            "Inactive seed time requires qBittorrent 4.6.0 or later, sending seed time as total seeding time instead"
        );
        Ok("seedingTimeLimit")
    }

    pub(crate) async fn remove_torrent(
        &self,
        hash: &str,
        remove_data: bool,
    ) -> Result<(), DownloadClientError> {
        let req = match self.kind {
            ApiKind::V2 => {
                let req = Req::post("/api/v2/torrents/delete").form("hashes", hash);
                if remove_data {
                    req.form("deleteFiles", "true")
                } else {
                    req
                }
            }
            ApiKind::V1 => Req::post(if remove_data {
                "/command/deletePerm"
            } else {
                "/command/delete"
            })
            .form("hashes", hash),
        };
        self.process(req).await.map(|_| ())
    }

    pub(crate) async fn set_torrent_label(
        &self,
        hash: &str,
        label: &str,
    ) -> Result<(), DownloadClientError> {
        match self.kind {
            ApiKind::V2 => {
                let req = Req::post("/api/v2/torrents/setCategory")
                    .form("hashes", hash)
                    .form("category", label);
                self.process(req).await.map(|_| ())
            }
            ApiKind::V1 => {
                let req = Req::post("/command/setCategory")
                    .form("hashes", hash)
                    .form("category", label);
                match self.process(req).await {
                    Ok(_) => Ok(()),
                    // qBittorrent < 3.3.5 only has setLabel.
                    Err(e) if error_status(&e) == Some(StatusCode::NOT_FOUND) => {
                        let req = Req::post("/command/setLabel")
                            .form("hashes", hash)
                            .form("label", label);
                        self.process(req).await.map(|_| ())
                    }
                    // Upstream ignores other failures here.
                    Err(_) => Ok(()),
                }
            }
        }
    }

    pub(crate) async fn add_label(&self, label: &str) -> Result<(), DownloadClientError> {
        let req = match self.kind {
            ApiKind::V2 => Req::post("/api/v2/torrents/createCategory"),
            ApiKind::V1 => Req::post("/command/addCategory"),
        }
        .form("category", label);
        self.process(req).await.map(|_| ())
    }

    pub(crate) async fn get_labels(
        &self,
    ) -> Result<HashMap<String, QBittorrentLabel>, DownloadClientError> {
        match self.kind {
            ApiKind::V2 => {
                self.process_json(Req::get("/api/v2/torrents/categories"))
                    .await
            }
            ApiKind::V1 => Err(DownloadClientError::Other(
                "qBittorrent api v1 does not support getting all torrent categories".to_string(),
            )),
        }
    }

    pub(crate) async fn set_torrent_seeding_configuration(
        &self,
        hash: &str,
        seed: &TorrentSeedConfiguration,
    ) -> Result<(), DownloadClientError> {
        if self.kind == ApiKind::V1 {
            // Not supported on API v1.
            return Ok(());
        }
        let mut req = Req::post("/api/v2/torrents/setShareLimits").form("hashes", hash);
        self.add_seeding_form_parameters(&mut req, seed, true)
            .await?;
        match self.process(req).await {
            Ok(_) => Ok(()),
            // setShareLimits was added in API v2.0.1.
            Err(e) if error_status(&e) == Some(StatusCode::NOT_FOUND) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub(crate) async fn move_torrent_to_top_in_queue(
        &self,
        hash: &str,
    ) -> Result<(), DownloadClientError> {
        let (req, ignored) = match self.kind {
            // qBittorrent rejects prio commands with 409 (v2) / 403 (v1) when
            // torrent queueing is disabled.
            ApiKind::V2 => (Req::post("/api/v2/torrents/topPrio"), StatusCode::CONFLICT),
            ApiKind::V1 => (Req::post("/command/topPrio"), StatusCode::FORBIDDEN),
        };
        match self.process(req.form("hashes", hash)).await {
            Ok(_) => Ok(()),
            Err(e) if error_status(&e) == Some(ignored) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub(crate) async fn set_force_start(
        &self,
        hash: &str,
        enabled: bool,
    ) -> Result<(), DownloadClientError> {
        let req = match self.kind {
            ApiKind::V2 => Req::post("/api/v2/torrents/setForceStart"),
            ApiKind::V1 => Req::post("/command/setForceStart"),
        }
        .form("hashes", hash)
        .form("value", if enabled { "true" } else { "false" });
        self.process(req).await.map(|_| ())
    }

    pub(crate) async fn add_tags(
        &self,
        hash: &str,
        tags: &[String],
    ) -> Result<(), DownloadClientError> {
        if self.kind == ApiKind::V1 {
            // Not supported on API v1.
            return Ok(());
        }
        let req = Req::post("/api/v2/torrents/addTags")
            .form("hashes", hash)
            .form("tags", tags.join(","));
        self.process(req).await.map(|_| ())
    }
}

/// Upstream `QBittorrentProxySelector.GetProxy` / `GetApiVersion`: detects
/// (and caches for 10 minutes) which API the server speaks.
pub(crate) async fn select_proxy<'a>(
    http: &'a reqwest::Client,
    settings: &'a QBittorrentSettings,
    cache: &'a QBittorrentCache,
    force: bool,
) -> Result<(Proxy<'a>, Version), DownloadClientError> {
    let key = format!("{}_{}", settings.host, settings.port);
    if force {
        lock(&cache.proxies).remove(&key);
    } else if let Some((kind, version, at)) = lock(&cache.proxies).get(&key).copied() {
        if at.elapsed() < PROXY_CACHE_TTL {
            return Ok((Proxy::new(kind, http, settings, cache), version));
        }
    }

    for kind in [ApiKind::V2, ApiKind::V1] {
        let proxy = Proxy::new(kind, http, settings, cache);
        if proxy.is_api_supported().await? {
            tracing::trace!("Using qbitTorrent API {:?}", kind);
            let version = proxy.get_api_version().await?;
            lock(&cache.proxies).insert(key, (kind, version, Instant::now()));
            return Ok((proxy, version));
        }
    }

    Err(DownloadClientError::Other(
        "Unable to determine qBittorrent API version".to_string(),
    ))
}
