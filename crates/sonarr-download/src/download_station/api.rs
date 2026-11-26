//! Synology DiskStation Web API transport (upstream `DiskStationProxyBase`
//! and the `Proxies/*` classes): API info discovery, SID login with session
//! caching, request building, error-code messages, and the Download
//! Station / FileStation / DSM calls the clients use.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::multipart::{Form, Part};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::Value;
use sha1::{Digest, Sha1};
use tracing::{debug, error, trace, warn};

use super::task::{value_to_string, DownloadStationTask};
use super::DownloadStationSettings;
use crate::common::os_path::OsPath;
use crate::DownloadClientError;

/// Upstream `DiskStationApi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiskStationApi {
    Info,
    Auth,
    DownloadStationInfo,
    DownloadStationTask,
    DownloadStation2Task,
    FileStationList,
    DsmInfo,
}

impl DiskStationApi {
    /// The Synology API name.
    pub fn api_name(&self) -> &'static str {
        match self {
            Self::Info => "SYNO.API.Info",
            Self::Auth => "SYNO.API.Auth",
            Self::DownloadStationInfo => "SYNO.DownloadStation.Info",
            Self::DownloadStationTask => "SYNO.DownloadStation.Task",
            Self::DownloadStation2Task => "SYNO.DownloadStation2.Task",
            Self::FileStationList => "SYNO.FileStation.List",
            Self::DsmInfo => "SYNO.DSM.Info",
        }
    }
}

/// Upstream `DiskStationApiInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskStationApiInfo {
    pub api: DiskStationApi,
    pub name: String,
    pub path: String,
    pub min_version: i32,
    pub max_version: i32,
    pub needs_authentication: bool,
}

#[derive(Deserialize)]
struct RawApiInfo {
    #[serde(default, alias = "MaxVersion", rename = "maxVersion")]
    max_version: i32,
    #[serde(default, alias = "MinVersion", rename = "minVersion")]
    min_version: i32,
    #[serde(default, alias = "Path")]
    path: String,
}

fn info_api() -> DiskStationApiInfo {
    DiskStationApiInfo {
        api: DiskStationApi::Info,
        name: DiskStationApi::Info.api_name().to_string(),
        path: "query.cgi".to_string(),
        min_version: 1,
        max_version: 1,
        needs_authentication: false,
    }
}

const COMMON_MESSAGES: &[(i64, &str)] = &[
    (100, "Unknown error"),
    (101, "Invalid parameter"),
    (102, "The requested API does not exist"),
    (103, "The requested method does not exist"),
    (
        104,
        "The requested version does not support the functionality",
    ),
    (105, "The logged in session does not have permission"),
    (106, "Session timeout"),
    (107, "Session interrupted by duplicate login"),
    (119, "SID not found"),
];

const AUTH_MESSAGES: &[(i64, &str)] = &[
    (400, "No such account or incorrect password"),
    (401, "Disabled account"),
    (402, "Denied permission"),
    (403, "2-step authentication code required"),
    (404, "Failed to authenticate 2-step authentication code"),
    (
        406,
        "Enforce to authenticate with 2-factor authentication code",
    ),
    (407, "Blocked IP source"),
    (408, "Expired password cannot change"),
    (409, "Expired password"),
    (410, "Password must be changed"),
];

const DOWNLOAD_STATION_TASK_MESSAGES: &[(i64, &str)] = &[
    (400, "File upload failed"),
    (401, "Max number of tasks reached"),
    (402, "Destination denied"),
    (403, "Destination does not exist"),
    (404, "Invalid task id"),
    (405, "Invalid task action"),
    (406, "No default destination"),
    (407, "Set destination failed"),
    (408, "File does not exist"),
];

const FILE_STATION_MESSAGES: &[(i64, &str)] = &[
    (
        160,
        "Permission denied. Give your user access to FileStation.",
    ),
    (400, "Invalid parameter of file operation"),
    (401, "Unknown error of file operation"),
    (402, "System is too busy"),
    (403, "Invalid user does this file operation"),
    (404, "Invalid group does this file operation"),
    (405, "Invalid user and group does this file operation"),
    (
        406,
        "Can’t get user/group information from the account server",
    ),
    (407, "Operation not permitted"),
    (408, "No such file or directory"),
    (409, "Non-supported file system"),
    (
        410,
        "Failed to connect internet-based file system (ex: CIFS)",
    ),
    (411, "Read-only file system"),
    (412, "Filename too long in the non-encrypted file system"),
    (413, "Filename too long in the encrypted file system"),
    (414, "File already exists"),
    (415, "Disk quota exceeded"),
    (416, "No space left on device"),
    (417, "Input/output error"),
    (418, "Illegal name or path"),
    (419, "Illegal file name"),
    (420, "Illegal file name on FAT file system"),
    (421, "Device or resource busy"),
    (599, "No such task of the file operation"),
];

fn lookup(table: &[(i64, &'static str)], code: i64) -> Option<&'static str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, m)| *m)
}

/// Upstream `DiskStationError`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskStationError {
    pub code: i64,
}

impl DiskStationError {
    /// Codes that invalidate the cached session.
    pub fn is_session_error(&self) -> bool {
        matches!(self.code, 105 | 106 | 107 | 119)
    }

    /// The error message for `code`, per API (upstream `GetMessage`).
    pub fn message(&self, api: DiskStationApi) -> String {
        let specific = match api {
            DiskStationApi::Auth => lookup(AUTH_MESSAGES, self.code),
            DiskStationApi::DownloadStationTask | DiskStationApi::DownloadStation2Task => {
                lookup(DOWNLOAD_STATION_TASK_MESSAGES, self.code)
            }
            DiskStationApi::FileStationList => lookup(FILE_STATION_MESSAGES, self.code),
            _ => None,
        };
        specific
            .or_else(|| lookup(COMMON_MESSAGES, self.code))
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} - Unknown error", self.code))
    }
}

/// Upstream `FileStationListFileInfoResponse`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileStationFileInfo {
    pub is_dir: bool,
    pub name: String,
    pub path: String,
    pub additional: Option<HashMap<String, Value>>,
}

/// Which Download Station Task API a DiskStation supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskApiVersion {
    V1,
    V2,
}

impl TaskApiVersion {
    fn api(self) -> DiskStationApi {
        match self {
            Self::V1 => DiskStationApi::DownloadStationTask,
            Self::V2 => DiskStationApi::DownloadStation2Task,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Get,
    Post,
}

struct Upload<'a> {
    field: &'a str,
    filename: &'a str,
    data: &'a [u8],
}

struct Cached<T> {
    value: T,
    expires: Instant,
}

impl<T: Clone> Cached<T> {
    fn get(&self) -> Option<T> {
        (Instant::now() < self.expires).then(|| self.value.clone())
    }
}

fn cache_get<K: std::hash::Hash + Eq, T: Clone>(
    map: &Mutex<HashMap<K, Cached<T>>>,
    key: &K,
) -> Option<T> {
    map.lock().ok()?.get(key).and_then(Cached::get)
}

fn cache_set<K: std::hash::Hash + Eq, T>(
    map: &Mutex<HashMap<K, Cached<T>>>,
    key: K,
    value: T,
    ttl: Duration,
) {
    if let Ok(mut m) = map.lock() {
        m.insert(
            key,
            Cached {
                value,
                expires: Instant::now() + ttl,
            },
        );
    }
}

fn cache_remove<K: std::hash::Hash + Eq, T>(map: &Mutex<HashMap<K, Cached<T>>>, key: &K) {
    if let Ok(mut m) = map.lock() {
        m.remove(key);
    }
}

const API_INFO_TTL: Duration = Duration::from_secs(60 * 60);
const SESSION_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const SERIAL_TTL: Duration = Duration::from_secs(5 * 60);
const SHARED_FOLDER_TTL: Duration = Duration::from_secs(60 * 60);
const TASK_API_TTL: Duration = Duration::from_secs(10 * 60);

/// Transport errors never include the URL: it may carry the password
/// (login) or the session id.
fn transport_error(err: reqwest::Error) -> DownloadClientError {
    DownloadClientError::Unavailable(format!(
        "Unable to connect to Diskstation, please check your settings ({})",
        err.without_url()
    ))
}

/// The DiskStation API client with its caches (upstream's API info, session,
/// serial number, shared folder and task-proxy caches).
pub struct DiskStation {
    http: reqwest::Client,
    api_infos: Mutex<HashMap<DiskStationApi, Cached<DiskStationApiInfo>>>,
    sessions: Mutex<HashMap<(), Cached<String>>>,
    serials: Mutex<HashMap<(), Cached<String>>>,
    shared_folders: Mutex<HashMap<String, Cached<(String, String)>>>,
    task_api: Mutex<HashMap<(), Cached<TaskApiVersion>>>,
}

impl DiskStation {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            api_infos: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            serials: Mutex::new(HashMap::new()),
            shared_folders: Mutex::new(HashMap::new()),
            task_api: Mutex::new(HashMap::new()),
        }
    }

    /// Drops the cached session id, forcing a new login on the next call.
    pub fn clear_session(&self) {
        cache_remove(&self.sessions, &());
    }

    // -- API info --------------------------------------------------------

    async fn update_api_info(
        &self,
        settings: &DownloadStationSettings,
        api: DiskStationApi,
    ) -> Result<(), DownloadClientError> {
        let names = [DiskStationApi::Auth, api];
        let query = names.map(|a| a.api_name()).join(",");
        let data = self
            .request_with_info(
                settings,
                &info_api(),
                "query",
                1,
                Verb::Get,
                vec![("query".into(), query)],
                None,
                "get api info",
            )
            .await?;
        let map: HashMap<String, RawApiInfo> = serde_json::from_value(data)
            .map_err(|e| DownloadClientError::Parse(format!("Diskstation api info: {e}")))?;
        for (name, raw) in map {
            if let Some(api) = names.iter().find(|a| a.api_name() == name) {
                let info = DiskStationApiInfo {
                    api: *api,
                    name,
                    path: raw.path.trim_start_matches(['/', '\\']).to_string(),
                    min_version: raw.min_version,
                    max_version: raw.max_version,
                    needs_authentication: *api != DiskStationApi::Auth,
                };
                cache_set(&self.api_infos, *api, info, API_INFO_TTL);
            }
        }
        Ok(())
    }

    /// Upstream `GetApiInfo`: `Ok(None)` only for a missing Task API v2.
    pub async fn api_info(
        &self,
        settings: &DownloadStationSettings,
        api: DiskStationApi,
    ) -> Result<Option<DiskStationApiInfo>, DownloadClientError> {
        if api == DiskStationApi::Info {
            return Ok(Some(info_api()));
        }
        if let Some(info) = cache_get(&self.api_infos, &api) {
            return Ok(Some(info));
        }
        self.update_api_info(settings, api).await?;
        match cache_get(&self.api_infos, &api) {
            Some(info) => Ok(Some(info)),
            None if api == DiskStationApi::DownloadStation2Task => {
                warn!(
                    "Info of {api:?} not found on {}:{}",
                    settings.host, settings.port
                );
                Ok(None)
            }
            None => Err(DownloadClientError::Other(format!(
                "Info of {api:?} not found on {}:{}",
                settings.host, settings.port
            ))),
        }
    }

    async fn required_api_info(
        &self,
        settings: &DownloadStationSettings,
        api: DiskStationApi,
    ) -> Result<DiskStationApiInfo, DownloadClientError> {
        self.api_info(settings, api).await?.ok_or_else(|| {
            DownloadClientError::Other(format!(
                "Info of {api:?} not found on {}:{}",
                settings.host, settings.port
            ))
        })
    }

    // -- Auth ------------------------------------------------------------

    async fn session_id(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<String, DownloadClientError> {
        if let Some(sid) = cache_get(&self.sessions, &()) {
            return Ok(sid);
        }
        let auth = self
            .required_api_info(settings, DiskStationApi::Auth)
            .await?;
        let version = if auth.max_version >= 7 { 6 } else { 2 };
        let data = self
            .request_with_info(
                settings,
                &auth,
                "login",
                version,
                Verb::Get,
                vec![
                    ("account".into(), settings.username.clone()),
                    ("passwd".into(), settings.password.clone()),
                    ("format".into(), "sid".into()),
                    ("session".into(), "DownloadStation".into()),
                ],
                None,
                "login",
            )
            .await?;
        let sid = data
            .get("sid")
            .or_else(|| data.get("SId"))
            .and_then(value_to_string)
            .ok_or_else(|| {
                DownloadClientError::Auth("Diskstation login returned no session id".into())
            })?;
        cache_set(&self.sessions, (), sid.clone(), SESSION_TTL);
        Ok(sid)
    }

    // -- Requests --------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    async fn request(
        &self,
        settings: &DownloadStationSettings,
        api: DiskStationApi,
        method: &str,
        version: i32,
        verb: Verb,
        params: Vec<(String, String)>,
        upload: Option<Upload<'_>>,
        operation: &str,
    ) -> Result<Value, DownloadClientError> {
        let info = self.required_api_info(settings, api).await?;
        self.request_with_info(
            settings, &info, method, version, verb, params, upload, operation,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn request_with_info(
        &self,
        settings: &DownloadStationSettings,
        info: &DiskStationApiInfo,
        method: &str,
        version: i32,
        verb: Verb,
        params: Vec<(String, String)>,
        upload: Option<Upload<'_>>,
        operation: &str,
    ) -> Result<Value, DownloadClientError> {
        if version < info.min_version || version > info.max_version {
            return Err(DownloadClientError::Other(format!(
                "{} version {version} is not supported (supported: {}-{})",
                info.name, info.min_version, info.max_version
            )));
        }

        let sid = if info.needs_authentication {
            // Boxed: login itself goes through this function.
            Some(Box::pin(self.session_id(settings)).await?)
        } else {
            None
        };

        let url = format!(
            "{}/webapi/{}",
            crate::common::net::build_base_url(
                settings.use_ssl,
                &settings.host,
                settings.port,
                None
            ),
            info.path
        );

        let base = vec![
            ("api".to_string(), info.name.clone()),
            ("version".to_string(), version.to_string()),
            ("method".to_string(), method.to_string()),
        ];

        let request = match verb {
            Verb::Get => {
                let mut query: Vec<(String, String)> = Vec::new();
                if let Some(sid) = &sid {
                    query.push(("_sid".into(), sid.clone()));
                }
                query.extend(base);
                query.extend(params);
                self.http.get(&url).query(&query)
            }
            Verb::Post => {
                let mut form = Form::new();
                let mut builder = self.http.post(&url);
                if let Some(sid) = &sid {
                    if info.api == DiskStationApi::DownloadStation2Task {
                        builder = builder.query(&[("_sid", sid.as_str())]);
                    } else {
                        form = form.text("_sid", sid.clone());
                    }
                }
                for (k, v) in base.into_iter().chain(params) {
                    form = form.text(k, v);
                }
                if let Some(upload) = upload {
                    form = form.part(
                        upload.field.to_string(),
                        Part::bytes(upload.data.to_vec()).file_name(upload.filename.to_string()),
                    );
                }
                builder.multipart(form)
            }
        };

        let response = request.send().await.map_err(transport_error)?;
        debug!("Trying to {operation}");

        let status = response.status();
        if status != StatusCode::OK {
            return Err(DownloadClientError::Other(format!(
                "Failed to {operation}: Diskstation returned HTTP {status}"
            )));
        }
        let text = response.text().await.map_err(transport_error)?;
        let body: Value = serde_json::from_str(&text)
            .map_err(|e| DownloadClientError::Parse(format!("Diskstation response: {e}")))?;

        if body.get("success").and_then(Value::as_bool) == Some(true) {
            return Ok(body.get("data").cloned().unwrap_or(Value::Null));
        }

        let code = body
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let error = DiskStationError { code };
        let msg = format!("Failed to {operation}. Reason: {}", error.message(info.api));
        error!("{msg}");

        if error.is_session_error() {
            self.clear_session();
            if code == 105 {
                return Err(DownloadClientError::Auth(msg));
            }
        }
        if info.api == DiskStationApi::Auth {
            return Err(DownloadClientError::Auth(msg));
        }
        Err(DownloadClientError::Other(msg))
    }

    // -- DSM info / serial number ---------------------------------------

    /// Upstream `DSMInfoProxy.GetSerialNumber`.
    pub async fn get_serial_number(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<String, DownloadClientError> {
        let info = self
            .required_api_info(settings, DiskStationApi::DsmInfo)
            .await?;
        let data = self
            .request_with_info(
                settings,
                &info,
                "getinfo",
                info.min_version,
                Verb::Get,
                vec![],
                None,
                "get serial number",
            )
            .await?;
        data.get("serial").and_then(value_to_string).ok_or_else(|| {
            DownloadClientError::Parse("Diskstation returned no serial number".into())
        })
    }

    /// Upstream `SerialNumberProvider.GetSerialNumber`: the SHA-1 of the
    /// serial number as upper-case hex, cached for 5 minutes.
    pub async fn hashed_serial_number(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<String, DownloadClientError> {
        if let Some(serial) = cache_get(&self.serials, &()) {
            return Ok(serial);
        }
        match self.get_serial_number(settings).await {
            Ok(serial) => {
                let hashed = hash_serial_number(&serial);
                cache_set(&self.serials, (), hashed.clone(), SERIAL_TTL);
                Ok(hashed)
            }
            Err(e) => {
                warn!(
                    "Could not get the serial number from Download Station {}:{}: {e}",
                    settings.host, settings.port
                );
                Err(e)
            }
        }
    }

    // -- Download Station info ------------------------------------------

    /// Upstream `DownloadStationInfoProxy.GetConfig`.
    pub async fn get_config(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<serde_json::Map<String, Value>, DownloadClientError> {
        let data = self
            .request(
                settings,
                DiskStationApi::DownloadStationInfo,
                "getConfig",
                1,
                Verb::Get,
                vec![],
                None,
                "get config",
            )
            .await?;
        Ok(data.as_object().cloned().unwrap_or_default())
    }

    // -- FileStation ----------------------------------------------------

    /// Upstream `FileStationProxy.GetInfoFileOrDirectory`.
    pub async fn get_info_file_or_directory(
        &self,
        settings: &DownloadStationSettings,
        path: &str,
    ) -> Result<FileStationFileInfo, DownloadClientError> {
        let data = self
            .request(
                settings,
                DiskStationApi::FileStationList,
                "getinfo",
                2,
                Verb::Get,
                vec![
                    ("path".into(), Value::from(vec![path]).to_string()),
                    ("additional".into(), "[\"real_path\"]".into()),
                ],
                None,
                &format!("get info of {path}"),
            )
            .await?;
        let file = data
            .get("files")
            .and_then(Value::as_array)
            .and_then(|f| f.first())
            .ok_or_else(|| DownloadClientError::Parse(format!("No file info for {path}")))?;
        let s = |name: &str| file.get(name).and_then(value_to_string).unwrap_or_default();
        Ok(FileStationFileInfo {
            is_dir: file
                .get("isdir")
                .or_else(|| file.get("isDir"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            name: s("name"),
            path: s("path"),
            additional: file
                .get("additional")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        })
    }

    /// Upstream `SharedFolderResolver.RemapToFullPath`: maps a shared folder
    /// path (`/video/Series`) to its physical path (`/volume1/video/Series`).
    pub async fn remap_to_full_path(
        &self,
        settings: &DownloadStationSettings,
        shared_folder_path: &str,
        serial_number: &str,
    ) -> Result<String, DownloadClientError> {
        let shared_folder = match shared_folder_path.get(1..).and_then(|s| s.find('/')) {
            Some(idx) => shared_folder_path[..idx + 1].to_string(),
            None => shared_folder_path.to_string(),
        };
        let key = format!("{serial_number}:{shared_folder}");

        let (folder, physical) = match cache_get(&self.shared_folders, &key) {
            Some(mapping) => mapping,
            None => {
                let mapping = self
                    .get_shared_folder_mapping(settings, &shared_folder)
                    .await
                    .inspect_err(|e| {
                        warn!(
                            "Failed to get shared folder {shared_folder} from Disk Station {}:{}: {e}",
                            settings.host, settings.port
                        )
                    })?;
                cache_set(
                    &self.shared_folders,
                    key,
                    mapping.clone(),
                    SHARED_FOLDER_TTL,
                );
                mapping
            }
        };

        let shared_folder_path = OsPath::new(shared_folder_path);
        let folder = OsPath::new(&folder);
        // Upstream `mapping.PhysicalPath + (sharedFolderPath - mapping.SharedFolder)`.
        let relative = shared_folder_path.relative_to(&folder).unwrap_or(folder);
        Ok(OsPath::new(&physical).join(&relative).into_string())
    }

    /// Upstream `FileStationProxy.GetSharedFolderMapping`: `(shared, physical)`.
    async fn get_shared_folder_mapping(
        &self,
        settings: &DownloadStationSettings,
        shared_folder: &str,
    ) -> Result<(String, String), DownloadClientError> {
        let info = self
            .get_info_file_or_directory(settings, shared_folder)
            .await?;
        let physical = info
            .additional
            .as_ref()
            .and_then(|a| a.get("real_path"))
            .and_then(value_to_string)
            .ok_or_else(|| {
                DownloadClientError::Other(format!("Shared folder {shared_folder} not found"))
            })?;
        Ok((shared_folder.to_string(), physical))
    }

    // -- Task API --------------------------------------------------------

    /// Upstream `DownloadStationTaskProxySelector.GetProxy` (cached 10 min).
    pub async fn task_api(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<TaskApiVersion, DownloadClientError> {
        if let Some(v) = cache_get(&self.task_api, &()) {
            return Ok(v);
        }
        let version = if self
            .api_info(settings, DiskStationApi::DownloadStation2Task)
            .await?
            .is_some()
        {
            trace!("Using DownloadStation Task API v2");
            TaskApiVersion::V2
        } else if self
            .api_info(settings, DiskStationApi::DownloadStationTask)
            .await?
            .is_some()
        {
            trace!("Using DownloadStation Task API v1");
            TaskApiVersion::V1
        } else {
            return Err(DownloadClientError::Other(
                "Unable to determine DownloadStations Task API version".into(),
            ));
        };
        cache_set(&self.task_api, (), version, TASK_API_TTL);
        Ok(version)
    }

    /// The selected Task API's info (upstream `DsTaskProxy.GetApiInfo`).
    pub async fn task_api_info(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<DiskStationApiInfo, DownloadClientError> {
        let version = self.task_api(settings).await?;
        self.required_api_info(settings, version.api()).await
    }

    /// Upstream `IDownloadStationTaskProxy.GetTasks`: errors are logged and
    /// yield an empty list, as upstream does.
    pub async fn get_tasks(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<Vec<DownloadStationTask>, DownloadClientError> {
        let version = self.task_api(settings).await?;
        let result = match version {
            TaskApiVersion::V1 => self.get_tasks_v1(settings).await,
            TaskApiVersion::V2 => self.get_tasks_v2(settings).await,
        };
        match result {
            Ok(tasks) => Ok(tasks),
            Err(e) => {
                error!("Failed to get Download Station tasks: {e}");
                Ok(Vec::new())
            }
        }
    }

    async fn get_tasks_v1(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<Vec<DownloadStationTask>, DownloadClientError> {
        let data = self
            .request(
                settings,
                DiskStationApi::DownloadStationTask,
                "list",
                1,
                Verb::Get,
                vec![("additional".into(), "detail,transfer".into())],
                None,
                "get tasks",
            )
            .await?;
        Ok(data
            .get("tasks")
            .and_then(Value::as_array)
            .map(|tasks| {
                tasks
                    .iter()
                    .filter_map(DownloadStationTask::from_json)
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn get_tasks_v2(
        &self,
        settings: &DownloadStationSettings,
    ) -> Result<Vec<DownloadStationTask>, DownloadClientError> {
        let detail = self
            .request(
                settings,
                DiskStationApi::DownloadStation2Task,
                "list",
                1,
                Verb::Get,
                vec![("additional".into(), "detail".into())],
                None,
                "get tasks with additional detail",
            )
            .await?;
        let total = detail.get("total").and_then(Value::as_i64).unwrap_or(0);
        if total <= 0 {
            return Ok(Vec::new());
        }

        // Upstream adds a second `additional` parameter to the same request.
        let transfer = self
            .request(
                settings,
                DiskStationApi::DownloadStation2Task,
                "list",
                1,
                Verb::Get,
                vec![
                    ("additional".into(), "detail".into()),
                    ("additional".into(), "transfer".into()),
                ],
                None,
                "get tasks with additional transfer",
            )
            .await?;

        let parse = |v: &Value| -> Vec<DownloadStationTask> {
            v.get("task")
                .and_then(Value::as_array)
                .map(|t| {
                    t.iter()
                        .filter_map(DownloadStationTask::from_json)
                        .collect()
                })
                .unwrap_or_default()
        };
        let transfers = parse(&transfer);
        let mut result = Vec::new();
        for mut task in parse(&detail) {
            let t = transfers.iter().find(|t| t.id == task.id).ok_or_else(|| {
                DownloadClientError::Parse(format!("No transfer info for task {}", task.id))
            })?;
            task.transfer = t.transfer.clone();
            task.status_extra = None;
            result.push(task);
        }
        Ok(result)
    }

    pub async fn add_task_from_url(
        &self,
        settings: &DownloadStationSettings,
        url: &str,
        download_directory: Option<&str>,
    ) -> Result<(), DownloadClientError> {
        let dir = download_directory.filter(|d| !d.trim().is_empty());
        let version = self.task_api(settings).await?;
        let (api, api_version, mut params) = match version {
            TaskApiVersion::V1 => (
                DiskStationApi::DownloadStationTask,
                3,
                vec![("uri".to_string(), url.to_string())],
            ),
            TaskApiVersion::V2 => (
                DiskStationApi::DownloadStation2Task,
                2,
                vec![
                    ("type".to_string(), "url".to_string()),
                    ("url".to_string(), url.to_string()),
                    ("create_list".to_string(), "false".to_string()),
                ],
            ),
        };
        if let Some(dir) = dir {
            params.push(("destination".into(), dir.to_string()));
        }
        self.request(
            settings,
            api,
            "create",
            api_version,
            Verb::Get,
            params,
            None,
            "add task from url",
        )
        .await?;
        Ok(())
    }

    pub async fn add_task_from_data(
        &self,
        settings: &DownloadStationSettings,
        data: &[u8],
        filename: &str,
        download_directory: Option<&str>,
    ) -> Result<(), DownloadClientError> {
        let dir = download_directory.filter(|d| !d.trim().is_empty());
        let version = self.task_api(settings).await?;
        let operation = format!("add task from data {filename}");
        match version {
            TaskApiVersion::V1 => {
                let mut params = Vec::new();
                if let Some(dir) = dir {
                    params.push(("destination".to_string(), dir.to_string()));
                }
                self.request(
                    settings,
                    DiskStationApi::DownloadStationTask,
                    "create",
                    2,
                    Verb::Post,
                    params,
                    Some(Upload {
                        field: "file",
                        filename,
                        data,
                    }),
                    &operation,
                )
                .await?;
            }
            TaskApiVersion::V2 => {
                let mut params = vec![
                    ("type".to_string(), "\"file\"".to_string()),
                    ("file".to_string(), "[\"fileData\"]".to_string()),
                    ("create_list".to_string(), "false".to_string()),
                ];
                if let Some(dir) = dir {
                    params.push(("destination".to_string(), format!("\"{dir}\"")));
                }
                self.request(
                    settings,
                    DiskStationApi::DownloadStation2Task,
                    "create",
                    2,
                    Verb::Post,
                    params,
                    Some(Upload {
                        field: "fileData",
                        filename,
                        data,
                    }),
                    &operation,
                )
                .await?;
            }
        }
        Ok(())
    }

    pub async fn remove_task(
        &self,
        settings: &DownloadStationSettings,
        task_id: &str,
    ) -> Result<(), DownloadClientError> {
        let version = self.task_api(settings).await?;
        let (api, api_version) = match version {
            TaskApiVersion::V1 => (DiskStationApi::DownloadStationTask, 1),
            TaskApiVersion::V2 => (DiskStationApi::DownloadStation2Task, 2),
        };
        self.request(
            settings,
            api,
            "delete",
            api_version,
            Verb::Get,
            vec![
                ("id".into(), task_id.to_string()),
                ("force_complete".into(), "false".into()),
            ],
            None,
            &format!("remove item {task_id}"),
        )
        .await?;
        Ok(())
    }
}

/// Upper-case hex SHA-1 of a serial number (upstream
/// `HashConverter.GetHash(serial).ToHexString()`).
pub fn hash_serial_number(serial: &str) -> String {
    Sha1::digest(serial.as_bytes())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_hash_is_stable() {
        // SerialNumberProviderFixture.should_return_hashedserialnumber
        assert_eq!(
            hash_serial_number("serial"),
            "50DE66B735D30738618568294742FCF1DFA52A47"
        );
    }

    #[test]
    fn error_messages_per_api() {
        let e = DiskStationError { code: 400 };
        assert_eq!(
            e.message(DiskStationApi::Auth),
            "No such account or incorrect password"
        );
        assert_eq!(
            e.message(DiskStationApi::DownloadStation2Task),
            "File upload failed"
        );
        assert_eq!(
            e.message(DiskStationApi::FileStationList),
            "Invalid parameter of file operation"
        );
        assert_eq!(e.message(DiskStationApi::DsmInfo), "400 - Unknown error");
        assert_eq!(
            DiskStationError { code: 160 }.message(DiskStationApi::FileStationList),
            "Permission denied. Give your user access to FileStation."
        );
        assert_eq!(
            DiskStationError { code: 106 }.message(DiskStationApi::Auth),
            "Session timeout"
        );
        assert!(DiskStationError { code: 119 }.is_session_error());
        assert!(!DiskStationError { code: 400 }.is_session_error());
    }
}
