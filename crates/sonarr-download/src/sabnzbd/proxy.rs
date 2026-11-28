//! SABnzbd HTTP API (`SabnzbdProxy`).

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::models::{
    SabnzbdAddResponse, SabnzbdConfig, SabnzbdFullStatus, SabnzbdHistory, SabnzbdJsonError,
    SabnzbdQueue, SabnzbdRetryResponse,
};
use super::settings::SabnzbdSettings;
use crate::common::net::{build_base_url, combine_url_path as combine_path, map_http_error};
use crate::DownloadClientError;

const NAME: &str = "SABnzbd";

/// Low-level SABnzbd API client.
#[derive(Debug, Clone)]
pub struct SabnzbdProxy {
    client: reqwest::Client,
    settings: SabnzbdSettings,
}

type Params = Vec<(&'static str, String)>;

impl SabnzbdProxy {
    pub fn new(client: reqwest::Client, settings: SabnzbdSettings) -> Self {
        Self { client, settings }
    }

    pub fn settings(&self) -> &SabnzbdSettings {
        &self.settings
    }

    /// `http(s)://host:port/urlBase[/relative]`.
    pub fn base_url(&self, relative_path: Option<&str>) -> String {
        let s = &self.settings;
        let base = build_base_url(s.use_ssl, &s.host, s.port, s.url_base.as_deref());
        match relative_path {
            Some(rel) => combine_path(&base, rel),
            None => base,
        }
    }

    fn query(&self, mode: &str, params: Params) -> Params {
        let mut query: Params = vec![("mode", mode.to_string())];
        query.extend(params);
        let s = &self.settings;
        match s.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
            Some(key) => query.push(("apikey", key.to_string())),
            None => {
                query.push(("ma_username", s.username.clone().unwrap_or_default()));
                query.push(("ma_password", s.password.clone().unwrap_or_default()));
            }
        }
        query.push(("output", "json".to_string()));
        query
    }

    async fn execute(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<String, DownloadClientError> {
        tracing::debug!("SABnzbd request: {}", self.base_url(Some("api")));
        let response = request
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| map_http_error(NAME, e))?;
        let status = response.status();
        let content = response.text().await.map_err(|e| map_http_error(NAME, e))?;
        if !status.is_success() {
            // SABnzbd 4+ answers a wrong or missing API key with
            // `403 API Key Incorrect` / `API Key Required` (older versions
            // used 200); surface it so the test reports the API key, as
            // upstream intends, instead of a bare HTTP error.
            let body = content.trim();
            let lower = body.to_ascii_lowercase();
            if lower.contains("api key incorrect") || lower.contains("api key required") {
                return Err(error_response(body));
            }
            return Err(DownloadClientError::Other(format!(
                "Unable to connect to SABnzbd, HTTP {}",
                status.as_u16()
            )));
        }
        Ok(content)
    }

    async fn get(&self, mode: &str, params: Params) -> Result<String, DownloadClientError> {
        let request = self
            .client
            .get(self.base_url(Some("api")))
            .query(&self.query(mode, params));
        self.execute(request).await
    }

    /// Raw request + `CheckForError`.
    async fn process(&self, mode: &str, params: Params) -> Result<String, DownloadClientError> {
        let content = self.get(mode, params).await?;
        check_for_error(&content)?;
        Ok(content)
    }

    /// Typed request whose response carries the error envelope.
    async fn process_typed<T: DeserializeOwned>(
        &self,
        mode: &str,
        params: Params,
        key: &str,
    ) -> Result<T, DownloadClientError> {
        let content = self.get(mode, params).await?;
        let value: Value = match serde_json::from_str(&content) {
            Ok(v) => v,
            Err(e) => {
                check_for_error(&content)?;
                return Err(DownloadClientError::Parse(e.to_string()));
            }
        };
        if let Some(err) = SabnzbdJsonError::from_value(&value) {
            if err.failed() {
                return Err(error_response(err.error.as_deref().unwrap_or("")));
            }
        }
        let inner = value.get(key).cloned().unwrap_or(Value::Null);
        let inner = if inner.is_null() {
            Value::Object(Default::default())
        } else {
            inner
        };
        serde_json::from_value(inner).map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    /// `mode=addfile`: uploads an NZB.
    pub async fn download_nzb(
        &self,
        nzb_data: &[u8],
        filename: &str,
        category: &str,
        priority: i32,
    ) -> Result<SabnzbdAddResponse, DownloadClientError> {
        let _ = category; // upstream always sends the configured category
        let query = self.query(
            "addfile",
            vec![
                ("cat", self.settings.category().to_string()),
                ("priority", priority.to_string()),
            ],
        );
        let part = reqwest::multipart::Part::bytes(nzb_data.to_vec())
            .file_name(filename.to_string())
            .mime_str("application/x-nzb")
            .map_err(|e| DownloadClientError::Other(e.without_url().to_string()))?;
        let form = reqwest::multipart::Form::new().part("name", part);
        let request = self
            .client
            .post(self.base_url(Some("api")))
            .query(&query)
            .multipart(form);
        let content = self.execute(request).await?;
        check_for_error(&content)?;
        Ok(
            serde_json::from_str::<SabnzbdAddResponse>(&content).unwrap_or(SabnzbdAddResponse {
                status: true,
                ids: Vec::new(),
            }),
        )
    }

    /// `mode=addurl`: lets SABnzbd fetch the NZB itself.
    pub async fn download_nzb_by_url(
        &self,
        url: &str,
        title: &str,
        priority: i32,
    ) -> Result<SabnzbdAddResponse, DownloadClientError> {
        let content = self
            .process(
                "addurl",
                vec![
                    ("name", url.to_string()),
                    ("nzbname", title.to_string()),
                    ("cat", self.settings.category().to_string()),
                    ("priority", priority.to_string()),
                ],
            )
            .await?;
        Ok(
            serde_json::from_str::<SabnzbdAddResponse>(&content).unwrap_or(SabnzbdAddResponse {
                status: true,
                ids: Vec::new(),
            }),
        )
    }

    /// `mode=queue&name=delete`.
    pub async fn remove_from_queue(
        &self,
        id: &str,
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.process(
            "queue",
            vec![
                ("name", "delete".to_string()),
                ("del_files", u8::from(delete_data).to_string()),
                ("value", id.to_string()),
            ],
        )
        .await
        .map(|_| ())
    }

    /// `mode=history&name=delete`.
    pub async fn remove_from_history(
        &self,
        id: &str,
        delete_data: bool,
        delete_permanently: bool,
    ) -> Result<(), DownloadClientError> {
        self.process(
            "history",
            vec![
                ("name", "delete".to_string()),
                ("del_files", u8::from(delete_data).to_string()),
                ("value", id.to_string()),
                (
                    "archive",
                    if delete_permanently { "0" } else { "1" }.to_string(),
                ),
            ],
        )
        .await
        .map(|_| ())
    }

    /// `mode=version`; `None` when the response has no version.
    pub async fn get_version(&self) -> Result<Option<String>, DownloadClientError> {
        let content = self.process("version", vec![]).await?;
        Ok(serde_json::from_str::<Value>(&content)
            .ok()
            .and_then(|v| v.get("version").cloned())
            .and_then(super::models::value_to_string))
    }

    /// `mode=get_config`.
    pub async fn get_config(&self) -> Result<SabnzbdConfig, DownloadClientError> {
        let content = self.process("get_config", vec![]).await?;
        let value: Value = serde_json::from_str(&content)
            .map_err(|e| DownloadClientError::Parse(e.to_string()))?;
        let config = value.get("config").cloned().unwrap_or(Value::Null);
        if config.is_null() {
            return Err(DownloadClientError::Parse(
                "SABnzbd config response has no config".to_string(),
            ));
        }
        serde_json::from_value(config).map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    /// `mode=fullstatus&skip_dashboard=1` (SABnzbd 2.0.0+).
    pub async fn get_full_status(&self) -> Result<SabnzbdFullStatus, DownloadClientError> {
        let content = self
            .process("fullstatus", vec![("skip_dashboard", "1".to_string())])
            .await?;
        let value: Value = serde_json::from_str(&content)
            .map_err(|e| DownloadClientError::Parse(e.to_string()))?;
        let status = value.get("status").cloned().unwrap_or(Value::Null);
        if status.is_null() || !status.is_object() {
            return Ok(SabnzbdFullStatus::default());
        }
        serde_json::from_value(status).map_err(|e| DownloadClientError::Parse(e.to_string()))
    }

    fn list_params(&self, start: u32, limit: u32) -> Params {
        let mut params: Params = vec![("start", start.to_string()), ("limit", limit.to_string())];
        let category = self.settings.category();
        if !category.trim().is_empty() {
            params.push(("category", category.to_string()));
        }
        params
    }

    /// `mode=queue`.
    pub async fn get_queue(
        &self,
        start: u32,
        limit: u32,
    ) -> Result<SabnzbdQueue, DownloadClientError> {
        self.process_typed("queue", self.list_params(start, limit), "queue")
            .await
    }

    /// `mode=history`.
    pub async fn get_history(
        &self,
        start: u32,
        limit: u32,
    ) -> Result<SabnzbdHistory, DownloadClientError> {
        self.process_typed("history", self.list_params(start, limit), "history")
            .await
    }

    /// `mode=retry`; returns the new job id, if any.
    pub async fn retry_download(&self, id: &str) -> Result<Option<String>, DownloadClientError> {
        let content = self
            .process("retry", vec![("value", id.to_string())])
            .await?;
        Ok(serde_json::from_str::<SabnzbdRetryResponse>(&content)
            .ok()
            .and_then(|r| r.id))
    }
}

fn error_response(error: &str) -> DownloadClientError {
    let message = format!("Error response received from SABnzbd: {error}");
    let lower = error.to_ascii_lowercase();
    if lower.contains("api key incorrect") || lower.contains("api key required") {
        DownloadClientError::Auth(message)
    } else {
        DownloadClientError::Other(message)
    }
}

/// Upstream `CheckForError`.
pub(crate) fn check_for_error(content: &str) -> Result<(), DownloadClientError> {
    let result = SabnzbdJsonError::from_content(content);
    if result.failed() {
        return Err(error_response(result.error.as_deref().unwrap_or("")));
    }
    Ok(())
}
