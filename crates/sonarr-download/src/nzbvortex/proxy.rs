//! Upstream `NzbVortexProxy`: the `/api` endpoints, the nonce / SHA-256
//! login and the session id kept per client.

use std::sync::Mutex;

use base64::Engine as _;
use reqwest::multipart::{Form, Part};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::NzbVortexSettings;
use crate::common::net::{build_base_url, combine_url_path};
use crate::common::new_guid_n;
use crate::DownloadClientError;

/// Upstream `NzbVortexStateType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NzbVortexState {
    #[default]
    Waiting,
    Downloading,
    WaitingForSave,
    Saving,
    Saved,
    PasswordRequest,
    QuaedForProcessing,
    UserWaitForProcessing,
    Checking,
    Repairing,
    Joining,
    WaitForFurtherProcessing,
    Joining2,
    WaitForUncompress,
    Uncompressing,
    WaitForCleanup,
    CleaningUp,
    CleanedUp,
    MovingToCompleted,
    MoveCompleted,
    Done,
    UncompressFailed,
    CheckFailedDataCorrupt,
    MoveFailed,
    BadlyEncoded,
    /// A value this version does not know.
    Other(i64),
}

impl NzbVortexState {
    fn from_i64(value: i64) -> Self {
        use NzbVortexState::*;
        const ALL: [NzbVortexState; 25] = [
            Waiting,
            Downloading,
            WaitingForSave,
            Saving,
            Saved,
            PasswordRequest,
            QuaedForProcessing,
            UserWaitForProcessing,
            Checking,
            Repairing,
            Joining,
            WaitForFurtherProcessing,
            Joining2,
            WaitForUncompress,
            Uncompressing,
            WaitForCleanup,
            CleaningUp,
            CleanedUp,
            MovingToCompleted,
            MoveCompleted,
            Done,
            UncompressFailed,
            CheckFailedDataCorrupt,
            MoveFailed,
            BadlyEncoded,
        ];
        usize::try_from(value)
            .ok()
            .and_then(|i| ALL.get(i).copied())
            .unwrap_or(Other(value))
    }
}

impl<'de> Deserialize<'de> for NzbVortexState {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        Ok(match value {
            Value::Number(n) => Self::from_i64(n.as_i64().unwrap_or(-1)),
            Value::String(s) => s.parse().map(Self::from_i64).unwrap_or(Self::Other(-1)),
            _ => Self::Waiting,
        })
    }
}

/// Upstream `NzbVortexQueueItem` (keys matched case-insensitively, as
/// Newtonsoft does: the response keys are lower-cased before parsing).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NzbVortexQueueItem {
    pub id: i32,
    #[serde(rename = "uititle")]
    pub ui_title: String,
    #[serde(rename = "destinationpath")]
    pub destination_path: Option<String>,
    #[serde(rename = "ispaused")]
    pub is_paused: bool,
    pub state: NzbVortexState,
    #[serde(rename = "downloadedsize")]
    pub downloaded_size: i64,
    #[serde(rename = "totaldownloadsize")]
    pub total_download_size: i64,
    #[serde(rename = "adduuid")]
    pub add_uuid: Option<String>,
    #[serde(rename = "groupname")]
    pub group_name: Option<String>,
}

/// Upstream `NzbVortexFile`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NzbVortexFile {
    pub id: i32,
    #[serde(rename = "filename")]
    pub file_name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct NzbVortexGroup {
    #[serde(rename = "groupname")]
    pub group_name: String,
}

/// Upstream `NzbVortexResultType` (`NzbVortexResultTypeConverter`:
/// underscores dropped, case ignored, unknown = `Ok`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ResultType {
    #[default]
    Ok,
    NotLoggedIn,
    UnknownCommand,
}

fn result_type(value: &Value) -> ResultType {
    let text = value
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .replace('_', "")
        .to_ascii_lowercase();
    match text.as_str() {
        "notloggedin" => ResultType::NotLoggedIn,
        "unknowncommand" => ResultType::UnknownCommand,
        _ => ResultType::Ok,
    }
}

/// Lower-cases every object key (Newtonsoft matches properties
/// case-insensitively).
fn lowercase_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), lowercase_keys(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(lowercase_keys).collect()),
        other => other,
    }
}

fn parse<T: DeserializeOwned>(value: Value, body: &str) -> Result<T, DownloadClientError> {
    serde_json::from_value(value).map_err(|e| {
        DownloadClientError::Other(format!(
            "NzbVortex response could not be processed {e}: {body}"
        ))
    })
}

/// Upstream `NzbVortexProxy`.
pub struct NzbVortexProxy {
    http: reqwest::Client,
    base_url: Option<String>,
    /// Upstream `_authSessionIdCache`: the session id for base URL + key.
    session: Mutex<Option<(String, String)>>,
}

impl NzbVortexProxy {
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

    /// `https://host:port[/urlBase]/api` (upstream always uses HTTPS).
    fn base(&self, s: &NzbVortexSettings) -> String {
        match &self.base_url {
            Some(base) => base.clone(),
            None => combine_url_path(
                &build_base_url(true, &s.host, s.port, s.url_base.as_deref()),
                "api",
            ),
        }
    }

    fn url(&self, s: &NzbVortexSettings, resource: &str) -> String {
        format!("{}/{resource}", self.base(s).trim_end_matches('/'))
    }

    fn api_key(s: &NzbVortexSettings) -> &str {
        s.api_key.as_deref().unwrap_or_default()
    }

    fn cached_session(&self, key: &str) -> Option<String> {
        let guard = self.session.lock().ok()?;
        guard
            .as_ref()
            .filter(|(k, _)| k == key)
            .map(|(_, id)| id.clone())
    }

    fn store_session(&self, value: Option<(String, String)>) {
        if let Ok(mut guard) = self.session.lock() {
            *guard = value;
        }
    }

    /// Upstream `AuthenticateClient`: a nonce, then
    /// `login?nonce&cnonce&hash=base64(sha256("nonce:cnonce:apikey"))`.
    async fn session_id(
        &self,
        s: &NzbVortexSettings,
        reauthenticate: bool,
    ) -> Result<String, DownloadClientError> {
        let key = format!("{}:{}", self.base(s), Self::api_key(s));
        if !reauthenticate {
            if let Some(id) = self.cached_session(&key) {
                return Ok(id);
            }
        }
        self.store_session(None);

        let nonce_body = self.get_raw(&self.url(s, "auth/nonce"), &[]).await?;
        let nonce_value = lowercase_keys(serde_json::from_str(&nonce_body).map_err(|e| {
            DownloadClientError::Other(format!(
                "NzbVortex response could not be processed {e}: {nonce_body}"
            ))
        })?);
        let nonce = nonce_value
            .get("authnonce")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let cnonce = guid();
        let digest = Sha256::digest(format!("{nonce}:{cnonce}:{}", Self::api_key(s)).as_bytes());
        let hash = base64::engine::general_purpose::STANDARD.encode(digest);

        let auth_body = self
            .get_raw(
                &self.url(s, "auth/login"),
                &[("nonce", nonce), ("cnonce", cnonce), ("hash", hash)],
            )
            .await?;
        let auth = lowercase_keys(serde_json::from_str(&auth_body).map_err(|e| {
            DownloadClientError::Other(format!(
                "NzbVortex response could not be processed {e}: {auth_body}"
            ))
        })?);
        let login = auth
            .get("loginresult")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .replace('_', "");
        if login.eq_ignore_ascii_case("failed") {
            return Err(DownloadClientError::Auth(
                "Authentication failed, check your API Key".into(),
            ));
        }
        let session = auth
            .get("sessionid")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.store_session(Some((key, session.clone())));
        Ok(session)
    }

    /// A GET outside `ProcessRequest`'s error mapping (the login requests).
    async fn get_raw(
        &self,
        url: &str,
        query: &[(&str, String)],
    ) -> Result<String, DownloadClientError> {
        let response = self
            .http
            .get(url)
            .query(query)
            .send()
            .await
            .map_err(unavailable)?;
        let status = response.status();
        let body = response.text().await.map_err(unavailable)?;
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "HTTP request failed: [{}] [GET]",
                status.as_u16()
            )));
        }
        Ok(body)
    }

    /// One request of upstream `ProcessRequest` (with `sessionid` when
    /// authenticated).
    async fn execute(
        &self,
        request: &Request<'_>,
        session: Option<&str>,
    ) -> Result<String, DownloadClientError> {
        let mut query: Vec<(&str, String)> = request.query.clone();
        if let Some(session) = session {
            query.push(("sessionid", session.to_string()));
        }
        let builder = match &request.upload {
            Some((filename, content)) => {
                let part = Part::bytes(content.to_vec())
                    .file_name(filename.to_string())
                    .mime_str("application/x-nzb")
                    .map_err(|e| DownloadClientError::Other(e.to_string()))?;
                self.http
                    .post(&request.url)
                    .query(&query)
                    .multipart(Form::new().part("name", part))
            }
            None => self.http.get(&request.url).query(&query),
        };
        let response = builder.send().await.map_err(unavailable)?;
        let status = response.status();
        let body = response.text().await.map_err(unavailable)?;
        if !status.is_success() {
            return Err(DownloadClientError::Other(
                "Unable to connect to NZBVortex, please check your settings".into(),
            ));
        }
        Ok(body)
    }

    /// Upstream `ProcessRequest<T>`: authenticates when needed and retries
    /// once after a `not logged in` answer.
    async fn process<T: DeserializeOwned>(
        &self,
        request: Request<'_>,
        authenticated: bool,
        s: &NzbVortexSettings,
    ) -> Result<T, DownloadClientError> {
        let session = if authenticated {
            Some(self.session_id(s, false).await?)
        } else {
            None
        };
        let body = self.execute(&request, session.as_deref()).await?;
        let mut value = lowercase_keys(serde_json::from_str(&body).map_err(|e| {
            DownloadClientError::Other(format!(
                "NzbVortex response could not be processed {e}: {body}"
            ))
        })?);
        if result_type(&value) == ResultType::NotLoggedIn {
            tracing::debug!("Not logged in response received, reauthenticating and retrying");
            let session = self.session_id(s, true).await?;
            let body = self.execute(&request, Some(&session)).await?;
            value = lowercase_keys(serde_json::from_str(&body).map_err(|e| {
                DownloadClientError::Other(format!(
                    "NzbVortex response could not be processed {e}: {body}"
                ))
            })?);
            if result_type(&value) == ResultType::NotLoggedIn {
                return Err(DownloadClientError::Other(
                    "Unable to connect to remain authenticated to NzbVortex".into(),
                ));
            }
            return parse(value, &body);
        }
        parse(value, &body)
    }

    /// Upstream `DownloadNzb`: the job's `add_uuid`.
    pub(crate) async fn download_nzb(
        &self,
        content: &[u8],
        filename: &str,
        priority: i32,
        s: &NzbVortexSettings,
    ) -> Result<Option<String>, DownloadClientError> {
        let mut query = vec![("priority", priority.to_string())];
        if let Some(group) = s.category() {
            query.push(("groupname", group.to_string()));
        }
        #[derive(Deserialize)]
        struct Added {
            add_uuid: Option<String>,
        }
        let added: Added = self
            .process(
                Request {
                    url: self.url(s, "nzb/add"),
                    query,
                    upload: Some((filename, content)),
                },
                true,
                s,
            )
            .await?;
        Ok(added.add_uuid)
    }

    /// Upstream `Remove`: `nzb/{id}/cancel` or `cancelDelete`.
    pub(crate) async fn remove(
        &self,
        id: i32,
        delete_data: bool,
        s: &NzbVortexSettings,
    ) -> Result<(), DownloadClientError> {
        let action = if delete_data {
            "cancelDelete"
        } else {
            "cancel"
        };
        let _: Value = self
            .process(
                Request::get(self.url(s, &format!("nzb/{id}/{action}"))),
                true,
                s,
            )
            .await?;
        Ok(())
    }

    /// Upstream `GetVersion`.
    pub(crate) async fn get_version(
        &self,
        s: &NzbVortexSettings,
    ) -> Result<Option<String>, DownloadClientError> {
        let v: Value = self
            .process(Request::get(self.url(s, "app/appversion")), false, s)
            .await?;
        Ok(v.get("version").and_then(Value::as_str).map(str::to_string))
    }

    /// Upstream `GetApiVersion`: the `apilevel` string.
    pub(crate) async fn get_api_version(
        &self,
        s: &NzbVortexSettings,
    ) -> Result<String, DownloadClientError> {
        let v: Value = self
            .process(Request::get(self.url(s, "app/apilevel")), false, s)
            .await?;
        Ok(match v.get("apilevel") {
            Some(Value::String(level)) => level.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        })
    }

    /// Upstream `GetGroups`.
    pub(crate) async fn get_groups(
        &self,
        s: &NzbVortexSettings,
    ) -> Result<Vec<NzbVortexGroup>, DownloadClientError> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Groups {
            groups: Option<Vec<NzbVortexGroup>>,
        }
        let g: Groups = self
            .process(Request::get(self.url(s, "group")), true, s)
            .await?;
        Ok(g.groups.unwrap_or_default())
    }

    /// Upstream `GetQueue(doneLimit)`.
    pub(crate) async fn get_queue(
        &self,
        done_limit: i32,
        s: &NzbVortexSettings,
    ) -> Result<Vec<NzbVortexQueueItem>, DownloadClientError> {
        let mut query = Vec::new();
        if let Some(group) = s.category() {
            query.push(("groupName", group.to_string()));
        }
        query.push(("limitDone", done_limit.to_string()));
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Queue {
            nzbs: Option<Vec<NzbVortexQueueItem>>,
        }
        let q: Queue = self
            .process(
                Request {
                    url: self.url(s, "nzb"),
                    query,
                    upload: None,
                },
                true,
                s,
            )
            .await?;
        Ok(q.nzbs.unwrap_or_default())
    }

    /// Upstream `GetFiles(id)`.
    pub(crate) async fn get_files(
        &self,
        id: i32,
        s: &NzbVortexSettings,
    ) -> Result<Vec<NzbVortexFile>, DownloadClientError> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Files {
            files: Option<Vec<NzbVortexFile>>,
        }
        let f: Files = self
            .process(Request::get(self.url(s, &format!("file/{id}"))), true, s)
            .await?;
        Ok(f.files.unwrap_or_default())
    }
}

struct Request<'a> {
    url: String,
    query: Vec<(&'static str, String)>,
    upload: Option<(&'a str, &'a [u8])>,
}

impl Request<'_> {
    fn get(url: String) -> Self {
        Self {
            url,
            query: Vec::new(),
            upload: None,
        }
    }
}

/// A transport failure (upstream `WebException` ->
/// `DownloadClientUnavailableException`); the URL, which carries the
/// session id, is dropped.
fn unavailable(e: reqwest::Error) -> DownloadClientError {
    let e = e.without_url();
    DownloadClientError::Unavailable(format!(
        "Unable to connect to NZBVortex, please check your settings ({e})"
    ))
}

/// .NET `Guid.NewGuid().ToString()` (`D` format).
fn guid() -> String {
    let n = new_guid_n();
    format!(
        "{}-{}-{}-{}-{}",
        &n[0..8],
        &n[8..12],
        &n[12..16],
        &n[16..20],
        &n[20..32]
    )
}
