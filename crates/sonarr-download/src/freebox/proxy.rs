//! Upstream `FreeboxDownloadProxy`: the Freebox OS download API with the
//! challenge / HMAC-SHA1 session login.

use std::sync::Mutex;

use hmac::{Hmac, Mac};
use reqwest::header::CONTENT_TYPE;
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha1::Sha1;

use super::FreeboxDownloadSettings;
use crate::common::net::build_base_url;
use crate::DownloadClientError;

/// The ways a Freebox request fails (upstream's exception types).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FreeboxError {
    /// `DownloadClientUnavailableException`.
    Unavailable(String),
    /// `DownloadClientAuthenticationException`.
    Auth(String),
    /// `FreeboxDownloadException` (wrong API URL).
    ApiUrl(String),
    /// `DownloadClientException`.
    Other(String),
}

impl FreeboxError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unavailable(m) | Self::Auth(m) | Self::ApiUrl(m) | Self::Other(m) => m,
        }
    }
}

impl From<FreeboxError> for DownloadClientError {
    fn from(e: FreeboxError) -> Self {
        match e {
            FreeboxError::Unavailable(m) => DownloadClientError::Unavailable(m),
            FreeboxError::Auth(m) => DownloadClientError::Auth(m),
            FreeboxError::ApiUrl(m) | FreeboxError::Other(m) => DownloadClientError::Other(m),
        }
    }
}

type FbxResult<T> = Result<T, FreeboxError>;

/// Upstream `FreeboxDownloadTaskStatus` (`UnderscoreStringEnumConverter`,
/// unknown values -> `Unknown`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FreeboxTaskStatus {
    #[default]
    Unknown,
    Stopped,
    Queued,
    Starting,
    Downloading,
    Stopping,
    Error,
    Done,
    Checking,
    Repairing,
    Extracting,
    Seeding,
    Retry,
}

impl FreeboxTaskStatus {
    /// The .NET enum member name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Stopped => "Stopped",
            Self::Queued => "Queued",
            Self::Starting => "Starting",
            Self::Downloading => "Downloading",
            Self::Stopping => "Stopping",
            Self::Error => "Error",
            Self::Done => "Done",
            Self::Checking => "Checking",
            Self::Repairing => "Repairing",
            Self::Extracting => "Extracting",
            Self::Seeding => "Seeding",
            Self::Retry => "Retry",
        }
    }
}

impl<'de> Deserialize<'de> for FreeboxTaskStatus {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Option::<String>::deserialize(d)?.unwrap_or_default();
        let key = raw.replace('_', "").to_ascii_lowercase();
        Ok(match key.as_str() {
            "stopped" => Self::Stopped,
            "queued" => Self::Queued,
            "starting" => Self::Starting,
            "downloading" => Self::Downloading,
            "stopping" => Self::Stopping,
            "error" => Self::Error,
            "done" => Self::Done,
            "checking" => Self::Checking,
            "repairing" => Self::Repairing,
            "extracting" => Self::Extracting,
            "seeding" => Self::Seeding,
            "retry" => Self::Retry,
            _ => Self::Unknown,
        })
    }
}

/// Upstream `FreeboxDownloadTask` (the fields the client uses).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FreeboxTask {
    pub id: String,
    pub name: String,
    /// Base64 of the UTF-8 path.
    pub download_dir: Option<String>,
    pub status: FreeboxTaskStatus,
    pub eta: i64,
    pub error: Option<String>,
    #[serde(rename = "type")]
    pub task_type: String,
    pub stop_ratio: i64,
    pub size: i64,
    pub rx_pct: i64,
}

impl FreeboxTask {
    /// Upstream `DecodedDownloadDirectory`.
    pub fn decoded_download_directory(&self) -> Option<String> {
        self.download_dir.as_deref().map(decode_base64)
    }

    /// Upstream `FreeboxDownloadTask.GetErrorDescription`.
    pub fn error_description(&self) -> String {
        let error = self.error.as_deref().unwrap_or_default();
        let known = match error {
            "internal" => "Internal error.",
            "disk_full" => "The disk is full.",
            "unknown" => "Unknown error.",
            "parse_error" => "Parse error.",
            "unknown_host" => "Unknown host.",
            "timeout" => "Timeout.",
            "bad_authentication" => "Invalid credentials.",
            "connection_refused" => "Remote host refused connection.",
            "bt_tracker_error" => "Unable to announce on tracker.",
            "bt_missing_files" => "Missing torrent files.",
            "bt_file_error" => "Error accessing torrent files.",
            "missing_ctx_file" => "Error accessing task context file.",
            "nzb_no_group" => "Cannot find the requested group on server.",
            "nzb_not_found" => "Article not fount on the server.",
            "nzb_invalid_crc" => "Invalid article CRC.",
            "nzb_invalid_size" => "Invalid article size.",
            "nzb_invalid_filename" => "Invalid filename.",
            "nzb_open_failed" => "Error opening.",
            "nzb_write_failed" => "Error writing.",
            "nzb_missing_size" => "Missing article size.",
            "nzb_decode_error" => "Article decoding error.",
            "nzb_missing_segments" => "Missing article segments.",
            "nzb_error" => "Other nzb error.",
            "nzb_authentication_required" => "Nzb server need authentication.",
            _ => return format!("{error} - Unknown error"),
        };
        known.to_string()
    }
}

/// Upstream `FreeboxResponse<T>.GetErrorDescription`.
fn response_error_description(code: &str) -> String {
    let known = match code {
        "invalid_request" => "Your request is invalid.",
        "invalid_api_version" => "Invalid API base url or unknown API version.",
        "internal_error" => "Internal error.",
        "auth_required" => "Invalid session token, or no session token sent.",
        "invalid_token" => "The app token you are trying to use is invalid or has been revoked.",
        "pending_token" => {
            "The app token you are trying to use has not been validated by user yet."
        }
        "insufficient_rights" => "Your app permissions does not allow accessing this API.",
        "denied_from_external_ip" => "You are trying to get an app_token from a remote IP.",
        "ratelimited" => "Too many auth error have been made from your IP.",
        "new_apps_denied" => "New application token request has been disabled.",
        "apps_denied" => "API access from apps has been disabled.",
        "task_not_found" => "No task was found with the given id.",
        "invalid_operation" => "Attempt to perform an invalid operation.",
        "invalid_file" => "Error with the download file (invalid format ?).",
        "invalid_url" => "URL is invalid.",
        "not_implemented" => "Method not implemented.",
        "out_of_memory" => "No more memory available to perform the requested action.",
        "invalid_task_type" => "The task type is invalid.",
        "hibernating" => "The downloader is hibernating.",
        "need_bt_stopped_done" => {
            "This action is only valid for Bittorrent task in stopped or done state."
        }
        "bt_tracker_not_found" => "Attempt to access an invalid tracker object.",
        "too_many_tasks" => "Too many tasks.",
        "invalid_address" => "Invalid peer address.",
        "port_conflict" => "Port conflict when setting config.",
        "invalid_priority" => "Invalid priority.",
        "ctx_file_error" => "Failed to initialize task context file (need to check disk).",
        "exists" => "Same task already exists.",
        "port_outside_range" => "Incoming port is not available for this customer.",
        _ => return format!("{code} - Unknown error"),
    };
    known.to_string()
}

/// Upstream `EncodeBase64` (UTF-8).
pub(crate) fn encode_base64(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
}

/// Upstream `DecodeBase64`; invalid input decodes to an empty path.
pub(crate) fn decode_base64(text: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// .NET `HttpUtility.UrlPathEncode`: spaces and non-ASCII characters of the
/// part before `?` percent-encoded, the rest kept.
pub(crate) fn url_path_encode(value: &str) -> String {
    let (path, rest) = match value.find('?') {
        Some(i) => value.split_at(i),
        None => (value, ""),
    };
    let mut out = String::with_capacity(value.len());
    for b in path.bytes() {
        if b == b' ' || !b.is_ascii() || b.is_ascii_control() {
            out.push_str(&format!("%{b:02x}"));
        } else {
            out.push(char::from(b));
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Envelope {
    success: bool,
    error_code: Option<String>,
    result: Value,
}

/// A request body.
pub(crate) enum Body<'a> {
    None,
    Json(Value),
    Form(Vec<(&'static str, String)>),
    Upload {
        file_name: &'a str,
        content: &'a [u8],
        fields: Vec<(&'static str, String)>,
    },
}

/// Upstream `FreeboxDownloadProxy`.
pub struct FreeboxProxy {
    http: reqwest::Client,
    base_url: Option<String>,
    /// Upstream `_authSessionTokenCache` (`host:appId:appToken` -> token).
    session: Mutex<Option<(String, String)>>,
}

impl FreeboxProxy {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: None,
            session: Mutex::new(None),
        }
    }

    pub(crate) fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    fn base(&self, s: &FreeboxDownloadSettings) -> String {
        match &self.base_url {
            Some(b) => b.clone(),
            None => build_base_url(s.use_ssl, &s.host, s.port, Some(&s.api_url)),
        }
    }

    fn url(&self, s: &FreeboxDownloadSettings, resource: &str) -> String {
        format!(
            "{}/{}",
            self.base(s).trim_end_matches('/'),
            resource.trim_start_matches('/')
        )
    }

    fn cache_key(s: &FreeboxDownloadSettings) -> String {
        format!("{}:{}:{}", s.host, s.app_id, s.app_token)
    }

    fn forget_session(&self) {
        if let Ok(mut g) = self.session.lock() {
            *g = None;
        }
    }

    /// Upstream `GetSessionToken`: `GET /login` for a challenge, then
    /// `POST /login/session` with `hex(hmac_sha1(app_token, challenge))`.
    async fn session_token(&self, s: &FreeboxDownloadSettings) -> FbxResult<String> {
        let key = Self::cache_key(s);
        if let Ok(g) = self.session.lock() {
            if let Some((k, token)) = g.as_ref() {
                if *k == key {
                    return Ok(token.clone());
                }
            }
        }
        self.forget_session();
        tracing::debug!(
            "Client needs a new Session Token to reach the API with App ID '{}'",
            s.app_id
        );

        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Login {
            challenge: Option<String>,
            session_token: Option<String>,
        }
        let login: Login = self
            .execute(Method::GET, &self.url(s, "/login"), None, Body::None)
            .await?;
        let challenge = login.challenge.unwrap_or_default();
        let password = hmac_sha1_hex(&s.app_token, &challenge);
        let session: Login = self
            .execute(
                Method::POST,
                &self.url(s, "/login/session"),
                None,
                Body::Json(json!({ "app_id": s.app_id, "password": password })),
            )
            .await?;
        let token = session.session_token.unwrap_or_default();
        if let Ok(mut g) = self.session.lock() {
            *g = Some((key, token.clone()));
        }
        tracing::debug!(
            "New Session Token stored in cache for App ID '{}', ready to reach API",
            s.app_id
        );
        Ok(token)
    }

    /// One request of upstream `ProcessRequest<T>`, with the
    /// `X-Fbx-App-Auth` header when `token` is given.
    async fn execute<T: DeserializeOwned>(
        &self,
        method: Method,
        url: &str,
        token: Option<&str>,
        body: Body<'_>,
    ) -> FbxResult<T> {
        let mut request = self.http.request(method, url);
        if let Some(token) = token {
            request = request.header("X-Fbx-App-Auth", token);
        }
        request = match body {
            Body::None => request.header(CONTENT_TYPE, "application/json"),
            Body::Json(v) => request
                .header(CONTENT_TYPE, "application/json")
                .body(v.to_string()),
            Body::Form(fields) => request.form(&fields),
            Body::Upload {
                file_name,
                content,
                fields,
            } => {
                let part = Part::bytes(content.to_vec())
                    .file_name(file_name.to_string())
                    .mime_str("multipart/form-data")
                    .map_err(|e| FreeboxError::Other(e.to_string()))?;
                let mut form = Form::new().part("download_file", part);
                for (k, v) in fields {
                    form = form.text(k, v);
                }
                request.multipart(form)
            }
        };
        let response = request.send().await.map_err(|e| {
            FreeboxError::Unavailable(format!(
                "Unable to reach Freebox API. Verify 'Host', 'Port' or 'Use SSL' settings. (Error: {})",
                e.without_url()
            ))
        })?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            self.forget_session();
            let envelope: Envelope = serde_json::from_str(&text).unwrap_or_default();
            let msg = format!(
                "Authentication to Freebox API failed. Reason: {}",
                response_error_description(envelope.error_code.as_deref().unwrap_or_default())
            );
            tracing::error!("{msg}");
            return Err(FreeboxError::Auth(msg));
        }
        if status == StatusCode::NOT_FOUND {
            return Err(FreeboxError::ApiUrl(
                "Unable to reach Freebox API. Verify 'API URL' setting for base URL and version."
                    .into(),
            ));
        }
        if status != StatusCode::OK {
            return Err(FreeboxError::Other(
                "Unable to connect to Freebox, please check your settings.".into(),
            ));
        }
        let envelope: Envelope = serde_json::from_str(&text)
            .map_err(|e| FreeboxError::Other(format!("Invalid Freebox API response: {e}")))?;
        if !envelope.success {
            let msg = format!(
                "Freebox API returned error: {}",
                response_error_description(envelope.error_code.as_deref().unwrap_or_default())
            );
            tracing::error!("{msg}");
            return Err(FreeboxError::Other(msg));
        }
        let result = if envelope.result.is_null() {
            Value::Object(Map::new())
        } else {
            envelope.result
        };
        serde_json::from_value(result)
            .map_err(|e| FreeboxError::Other(format!("Invalid Freebox API response: {e}")))
    }

    async fn authed<T: DeserializeOwned>(
        &self,
        s: &FreeboxDownloadSettings,
        method: Method,
        resource: &str,
        body: Body<'_>,
    ) -> FbxResult<T> {
        let token = self.session_token(s).await?;
        self.execute(method, &self.url(s, resource), Some(&token), body)
            .await
    }

    /// Upstream `Authenticate`.
    pub(crate) async fn authenticate(&self, s: &FreeboxDownloadSettings) -> FbxResult<()> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Login {
            logged_in: bool,
        }
        let login: Login = self.authed(s, Method::GET, "/login", Body::None).await?;
        if !login.logged_in {
            return Err(FreeboxError::Auth("Not logged".into()));
        }
        Ok(())
    }

    /// Upstream `AddTaskFromUrl`.
    pub(crate) async fn add_task_from_url(
        &self,
        url: &str,
        directory: &str,
        add_paused: bool,
        add_first: bool,
        seed_ratio: Option<f64>,
        s: &FreeboxDownloadSettings,
    ) -> FbxResult<String> {
        let mut fields = vec![("download_url", url_path_encode(url))];
        if !directory.trim().is_empty() {
            fields.push(("download_dir", directory.to_string()));
        }
        let task: FreeboxTask = self
            .authed(s, Method::POST, "/downloads/add", Body::Form(fields))
            .await?;
        self.set_torrent_settings(&task.id, add_paused, add_first, seed_ratio, s)
            .await?;
        Ok(task.id)
    }

    /// Upstream `AddTaskFromFile`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn add_task_from_file(
        &self,
        file_name: &str,
        content: &[u8],
        directory: &str,
        add_paused: bool,
        add_first: bool,
        seed_ratio: Option<f64>,
        s: &FreeboxDownloadSettings,
    ) -> FbxResult<String> {
        let mut fields = Vec::new();
        if !directory.trim().is_empty() {
            fields.push(("download_dir", directory.to_string()));
        }
        let task: FreeboxTask = self
            .authed(
                s,
                Method::POST,
                "/downloads/add",
                Body::Upload {
                    file_name,
                    content,
                    fields,
                },
            )
            .await?;
        self.set_torrent_settings(&task.id, add_paused, add_first, seed_ratio, s)
            .await?;
        Ok(task.id)
    }

    /// Upstream `SetTorrentSettings`: `PUT /downloads/{id}` with the status
    /// / queue position / stop ratio to change, if any.
    async fn set_torrent_settings(
        &self,
        id: &str,
        add_paused: bool,
        add_first: bool,
        seed_ratio: Option<f64>,
        s: &FreeboxDownloadSettings,
    ) -> FbxResult<()> {
        let mut body = Map::new();
        if add_paused {
            body.insert("status".into(), json!("stopped"));
        }
        if add_first {
            body.insert("queue_pos".into(), json!("1"));
        }
        if let Some(ratio) = seed_ratio {
            // 0 means unlimited seeding.
            body.insert("stop_ratio".into(), json!(ratio));
        }
        if body.is_empty() {
            return Ok(());
        }
        let _: Value = self
            .authed(
                s,
                Method::PUT,
                &format!("/downloads/{id}"),
                Body::Json(Value::Object(body)),
            )
            .await?;
        Ok(())
    }

    /// Upstream `DeleteTask`.
    pub(crate) async fn delete_task(
        &self,
        id: &str,
        delete_data: bool,
        s: &FreeboxDownloadSettings,
    ) -> FbxResult<()> {
        let mut resource = format!("/downloads/{id}");
        if delete_data {
            resource.push_str("/erase");
        }
        let _: Value = self
            .authed(s, Method::DELETE, &resource, Body::None)
            .await?;
        Ok(())
    }

    /// Upstream `GetDownloadConfiguration`: the decoded `download_dir`.
    pub(crate) async fn download_directory(
        &self,
        s: &FreeboxDownloadSettings,
    ) -> FbxResult<String> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Config {
            download_dir: Option<String>,
        }
        let c: Config = self
            .authed(s, Method::GET, "/downloads/config/", Body::None)
            .await?;
        Ok(c.download_dir
            .as_deref()
            .map(decode_base64)
            .unwrap_or_default())
    }

    /// Upstream `GetTasks`.
    pub(crate) async fn get_tasks(
        &self,
        s: &FreeboxDownloadSettings,
    ) -> FbxResult<Vec<FreeboxTask>> {
        let tasks: Option<Vec<FreeboxTask>> = self
            .authed(s, Method::GET, "/downloads/", Body::None)
            .await
            .or_else(|e| match e {
                // An empty list comes back as `"result": null` or no result.
                FreeboxError::Other(ref m) if m.starts_with("Invalid Freebox API response") => {
                    Ok(None)
                }
                other => Err(other),
            })?;
        Ok(tasks.unwrap_or_default())
    }
}

/// `BitConverter.ToString(HMACSHA1(appToken).ComputeHash(challenge))`,
/// lower-case, without dashes.
pub(crate) fn hmac_sha1_hex(key: &str, data: &str) -> String {
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(key.as_bytes()) else {
        return String::new();
    };
    mac.update(data.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(
            decode_base64(&encode_base64("/Disque dur/Téléchargements")),
            "/Disque dur/Téléchargements"
        );
        assert_eq!(
            url_path_encode("http://x/a b/é?q=a b"),
            "http://x/a%20b/%c3%a9?q=a b"
        );
        // RFC 2202 test case 2.
        assert_eq!(
            hmac_sha1_hex("Jefe", "what do ya want for nothing?"),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
        let task = FreeboxTask {
            error: Some("internal".into()),
            ..Default::default()
        };
        assert_eq!(task.error_description(), "Internal error.");
        assert_eq!(response_error_description("nope"), "nope - Unknown error");
    }
}
