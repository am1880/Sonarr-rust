//! uTorrent Web UI proxy (`UTorrentProxy.cs`): `token.html` authentication
//! with a session cookie, and the `/gui/` action API.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use reqwest::{header, multipart, StatusCode};
use serde::Deserialize;
use serde_json::Value;

use super::{UTorrentSettings, UTorrentState};
use crate::rtorrent::torrent_base::build_base_url;
use crate::{DownloadClientError, TorrentSeedConfiguration};

static TOKEN_REGEX: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?is)<div[^>]*>\s*([^<]*?)\s*</div>").ok());

/// Torrent status bit flags (`UTorrentTorrentStatus.cs`).
pub mod torrent_status {
    pub const STARTED: u32 = 1;
    pub const CHECKING: u32 = 2;
    pub const START_AFTER_CHECK: u32 = 4;
    pub const CHECKED: u32 = 8;
    pub const ERROR: u32 = 16;
    pub const PAUSED: u32 = 32;
    pub const QUEUED: u32 = 64;
    pub const LOADED: u32 = 128;
}

/// A torrent row from `list=1` (`UTorrentTorrent.cs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UTorrentTorrent {
    pub hash: String,
    /// [`torrent_status`] bit flags.
    pub status: u32,
    pub name: String,
    pub size: i64,
    /// 0.0 – 1.0.
    pub progress: f64,
    pub downloaded: i64,
    pub uploaded: i64,
    pub ratio: f64,
    pub upload_speed: i64,
    pub download_speed: i64,
    /// Seconds; -1 when unknown.
    pub eta: i64,
    pub label: String,
    pub peers_connected: i64,
    pub peers_in_swarm: i64,
    pub seeds_connected: i64,
    pub seeds_in_swarm: i64,
    pub availability: f64,
    pub torrent_queue_order: i64,
    pub remaining: i64,
    pub download_url: Option<String>,
    pub root_download_path: Option<String>,
}

impl UTorrentTorrent {
    pub fn has_status(&self, flag: u32) -> bool {
        self.status & flag != 0
    }

    /// Parses a positional row (upstream `UTorrentTorrentJsonConverter`).
    pub(crate) fn from_row(row: &[Value]) -> Self {
        let int = |i: usize| -> i64 {
            row.get(i)
                .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
                .unwrap_or(0)
        };
        let string =
            |i: usize| -> Option<String> { row.get(i).and_then(Value::as_str).map(str::to_string) };

        Self {
            hash: string(0).unwrap_or_default(),
            status: u32::try_from(int(1)).unwrap_or(0),
            name: string(2).unwrap_or_default(),
            size: int(3),
            progress: int(4) as f64 / 1000.0,
            downloaded: int(5),
            uploaded: int(6),
            ratio: int(7) as f64 / 1000.0,
            upload_speed: int(8),
            download_speed: int(9),
            eta: int(10),
            label: string(11).unwrap_or_default(),
            peers_connected: int(12),
            peers_in_swarm: int(13),
            seeds_connected: int(14),
            seeds_in_swarm: int(15),
            availability: int(16) as f64 / 65536.0,
            torrent_queue_order: int(17),
            remaining: int(18),
            // Builds before 25406 don't return the remaining columns.
            download_url: string(19),
            root_download_path: string(26),
        }
    }
}

fn lenient_cache_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawResponse {
    build: i64,
    torrents: Option<Vec<Vec<Value>>>,
    torrentp: Option<Vec<Vec<Value>>>,
    torrentm: Option<Vec<String>>,
    #[serde(deserialize_with = "lenient_cache_id")]
    torrentc: Option<String>,
    settings: Option<Vec<Vec<Value>>>,
}

/// A `/gui/` response (`UTorrentResponse.cs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct UTorrentResponse {
    pub build: i64,
    pub torrents: Option<Vec<UTorrentTorrent>>,
    pub torrents_changed: Vec<UTorrentTorrent>,
    pub torrents_removed: Vec<String>,
    pub cache_number: Option<String>,
    pub settings: Vec<Vec<Value>>,
}

impl From<RawResponse> for UTorrentResponse {
    fn from(raw: RawResponse) -> Self {
        let rows = |rows: Vec<Vec<Value>>| -> Vec<UTorrentTorrent> {
            rows.iter().map(|r| UTorrentTorrent::from_row(r)).collect()
        };
        Self {
            build: raw.build,
            torrents: raw.torrents.map(rows),
            torrents_changed: raw.torrentp.map(rows).unwrap_or_default(),
            torrents_removed: raw.torrentm.unwrap_or_default(),
            cache_number: raw.torrentc,
            settings: raw.settings.unwrap_or_default(),
        }
    }
}

#[derive(Clone)]
struct Session {
    cookies: Option<String>,
    token: String,
}

pub(crate) struct UTorrentProxy {
    http: reqwest::Client,
    gui_url: String,
    username: String,
    password: String,
    /// Session cookie + token from `token.html` (never logged).
    session: Mutex<Option<Session>>,
}

impl UTorrentProxy {
    pub(crate) fn new(settings: &UTorrentSettings) -> Result<Self, DownloadClientError> {
        let base = build_base_url(
            settings.use_ssl,
            &settings.host,
            settings.port,
            settings.url_base.as_deref(),
        );
        Ok(Self {
            http: crate::common::client_builder()
                .cookie_store(false)
                .build()?,
            gui_url: format!("{}/gui/", base.trim_end_matches('/')),
            username: settings.username.clone().unwrap_or_default(),
            password: settings.password.clone().unwrap_or_default(),
            session: Mutex::new(None),
        })
    }

    fn cached_session(&self) -> Option<Session> {
        self.session.lock().ok().and_then(|s| s.clone())
    }

    fn set_session(&self, session: Option<Session>) {
        if let Ok(mut s) = self.session.lock() {
            *s = session;
        }
    }

    async fn authenticate(&self, reauthenticate: bool) -> Result<Session, DownloadClientError> {
        if !reauthenticate {
            if let Some(session) = self.cached_session() {
                return Ok(session);
            }
        }

        self.set_session(None);

        let response = self
            .http
            .get(format!("{}token.html", self.gui_url))
            .basic_auth(&self.username, Some(&self.password))
            .header(header::CACHE_CONTROL, "no-cache")
            .send()
            .await
            .map_err(|e| {
                DownloadClientError::Unavailable(format!(
                    "Unable to connect to uTorrent, please check your settings: {}",
                    e.without_url()
                ))
            })?;

        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            tracing::debug!("uTorrent authentication failed.");
            return Err(DownloadClientError::Auth(
                "Failed to authenticate with uTorrent.".to_string(),
            ));
        }
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Unable to connect to uTorrent, please check your settings (HTTP {status})"
            )));
        }

        let cookies = collect_cookies(response.headers());
        let body = response.text().await?;

        let token = TOKEN_REGEX
            .as_ref()
            .and_then(|re| re.captures(&body))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                DownloadClientError::Parse(
                    "uTorrent token.html did not contain a token".to_string(),
                )
            })?;

        tracing::debug!("uTorrent authentication succeeded.");

        let session = Session { cookies, token };
        self.set_session(Some(session.clone()));
        Ok(session)
    }

    async fn send(
        &self,
        session: &Session,
        params: &[(&str, String)],
        upload: Option<(&str, &[u8])>,
    ) -> Result<reqwest::Response, DownloadClientError> {
        let mut url = url::Url::parse(&self.gui_url)
            .map_err(|e| DownloadClientError::Other(format!("invalid uTorrent url: {e}")))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("token", &session.token);
            for (k, v) in params {
                query.append_pair(k, v);
            }
        }

        let mut request = match upload {
            Some((file_name, content)) => {
                let part = multipart::Part::bytes(content.to_vec())
                    .file_name(file_name.to_string())
                    .mime_str("application/octet-stream")?;
                self.http
                    .post(url)
                    .multipart(multipart::Form::new().part("torrent_file", part))
            }
            None => self.http.get(url),
        };

        request = request
            .basic_auth(&self.username, Some(&self.password))
            .header(header::CACHE_CONTROL, "no-cache")
            .header(header::ACCEPT, "application/json");

        if let Some(cookies) = &session.cookies {
            request = request.header(header::COOKIE, cookies);
        }

        request.send().await.map_err(|e| {
            DownloadClientError::Unavailable(format!(
                "Unable to connect to uTorrent, please check your settings: {}",
                e.without_url()
            ))
        })
    }

    /// Upstream `ProcessRequest`: re-authenticates once on 400 / 401.
    async fn process(
        &self,
        params: &[(&str, String)],
        upload: Option<(&str, &[u8])>,
    ) -> Result<UTorrentResponse, DownloadClientError> {
        let session = self.authenticate(false).await?;
        let mut response = self.send(&session, params, upload).await?;

        if matches!(
            response.status(),
            StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED
        ) {
            tracing::debug!("Authentication required, logging in.");
            let session = self.authenticate(true).await?;
            response = self.send(&session, params, upload).await?;
        }

        let status = response.status();
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Unable to connect to uTorrent, please check your settings (HTTP {status})"
            )));
        }

        let text = response.text().await?;
        let raw: RawResponse = serde_json::from_str(&text)
            .map_err(|e| DownloadClientError::Parse(format!("invalid uTorrent response: {e}")))?;
        Ok(raw.into())
    }

    pub(crate) async fn get_version(&self) -> Result<i64, DownloadClientError> {
        let result = self
            .process(&[("action", "getsettings".to_string())], None)
            .await?;
        Ok(result.build)
    }

    pub(crate) async fn get_config(&self) -> Result<HashMap<String, String>, DownloadClientError> {
        let result = self
            .process(&[("action", "getsettings".to_string())], None)
            .await?;

        let value_string = |v: &Value| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };

        Ok(result
            .settings
            .iter()
            .filter(|item| item.len() >= 3)
            .map(|item| (value_string(&item[0]), value_string(&item[2])))
            .collect())
    }

    pub(crate) async fn get_torrents(
        &self,
        cache_id: Option<&str>,
    ) -> Result<UTorrentResponse, DownloadClientError> {
        let mut params = vec![("list", "1".to_string())];
        if let Some(cid) = cache_id.filter(|c| !c.trim().is_empty()) {
            params.push(("cid", cid.to_string()));
        }
        self.process(&params, None).await
    }

    pub(crate) async fn add_torrent_from_url(
        &self,
        torrent_url: &str,
    ) -> Result<(), DownloadClientError> {
        self.process(
            &[
                ("action", "add-url".to_string()),
                ("s", torrent_url.to_string()),
            ],
            None,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn add_torrent_from_file(
        &self,
        file_name: &str,
        file_content: &[u8],
    ) -> Result<(), DownloadClientError> {
        self.process(
            &[("action", "add-file".to_string()), ("path", String::new())],
            Some((file_name, file_content)),
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn set_torrent_seeding_configuration(
        &self,
        hash: &str,
        seed_configuration: Option<&TorrentSeedConfiguration>,
    ) -> Result<(), DownloadClientError> {
        let Some(seed_configuration) = seed_configuration else {
            return Ok(());
        };

        let mut params = vec![
            ("action", "setprops".to_string()),
            ("hash", hash.to_string()),
            ("s", "seed_override".to_string()),
            ("v", "1".to_string()),
        ];

        if let Some(ratio) = seed_configuration.ratio {
            params.push(("s", "seed_ratio".to_string()));
            params.push(("v", ((ratio * 1000.0).round() as i32).to_string()));
        }

        if let Some(seed_time) = seed_configuration.seed_time {
            params.push(("s", "seed_time".to_string()));
            params.push(("v", (seed_time.as_secs_f64().round() as i32).to_string()));
        }

        self.process(&params, None).await.map(|_| ())
    }

    pub(crate) async fn remove_torrent(
        &self,
        hash: &str,
        remove_data: bool,
    ) -> Result<(), DownloadClientError> {
        let action = if remove_data { "removedata" } else { "remove" };
        self.process(
            &[("action", action.to_string()), ("hash", hash.to_string())],
            None,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn set_torrent_label(
        &self,
        hash: &str,
        label: &str,
    ) -> Result<(), DownloadClientError> {
        self.process(
            &[
                ("action", "setprops".to_string()),
                ("hash", hash.to_string()),
                ("s", "label".to_string()),
                ("v", label.to_string()),
            ],
            None,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn remove_torrent_label(
        &self,
        hash: &str,
        label: &str,
    ) -> Result<(), DownloadClientError> {
        self.process(
            &[
                ("action", "setprops".to_string()),
                ("hash", hash.to_string()),
                ("s", "label".to_string()),
                ("v", label.to_string()),
                ("s", "label".to_string()),
                ("v", String::new()),
            ],
            None,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn move_torrent_to_top_in_queue(
        &self,
        hash: &str,
    ) -> Result<(), DownloadClientError> {
        self.process(
            &[
                ("action", "queuetop".to_string()),
                ("hash", hash.to_string()),
            ],
            None,
        )
        .await
        .map(|_| ())
    }

    pub(crate) async fn set_state(
        &self,
        hash: &str,
        state: UTorrentState,
    ) -> Result<(), DownloadClientError> {
        self.process(
            &[
                ("action", state.action().to_string()),
                ("hash", hash.to_string()),
            ],
            None,
        )
        .await
        .map(|_| ())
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_torrent_row() {
        let row = json!([
            "HASH",
            201,
            "Name",
            1000,
            900,
            900,
            50,
            55,
            1,
            2,
            10,
            "tv",
            1,
            2,
            3,
            4,
            65536,
            1,
            100,
            "http://url",
            "",
            "",
            "",
            1,
            0,
            "",
            "/downloads",
            0,
            0,
            "extra"
        ]);
        let t = UTorrentTorrent::from_row(row.as_array().unwrap());
        assert_eq!(t.hash, "HASH");
        assert_eq!(t.status, 201);
        assert!((t.progress - 0.9).abs() < 1e-9);
        assert!((t.ratio - 0.055).abs() < 1e-9);
        assert!((t.availability - 1.0).abs() < 1e-9);
        assert_eq!(t.remaining, 100);
        assert_eq!(t.label, "tv");
        assert_eq!(t.root_download_path.as_deref(), Some("/downloads"));
    }

    #[test]
    fn parses_old_build_row() {
        let row =
            json!(["HASH", 1, "Name", 1000, 0, 0, 0, 0, 0, 0, -1, "", 0, 0, 0, 0, 0, 0, 1000]);
        let t = UTorrentTorrent::from_row(row.as_array().unwrap());
        assert_eq!(t.eta, -1);
        assert_eq!(t.download_url, None);
        assert_eq!(t.root_download_path, None);
    }
}
