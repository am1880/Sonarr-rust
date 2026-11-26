//! rTorrent XML-RPC proxy (`RTorrentProxy.cs`).

use reqwest::header;

use super::torrent_base::build_base_url;
use super::xmlrpc::{decode_response, encode_call, Param, Response, Value};
use super::{RTorrentPriority, RTorrentSettings};
use crate::DownloadClientError;

/// A torrent as returned by `d.multicall2` (`RTorrentTorrent.cs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RTorrentTorrent {
    pub name: Option<String>,
    pub hash: Option<String>,
    pub path: Option<String>,
    pub category: Option<String>,
    pub total_size: i64,
    pub remaining_size: i64,
    pub down_rate: i64,
    /// Ratio in permille.
    pub ratio: i64,
    pub is_open: bool,
    pub is_active: bool,
    pub is_finished: bool,
    /// Unix timestamp.
    pub finished_time: i64,
}

impl RTorrentTorrent {
    fn from_value(value: &Value) -> Self {
        let data = value.as_array().unwrap_or_default();
        let get = |i: usize| data.get(i).unwrap_or(&Value::Nil);
        let string = |i: usize| get(i).as_string().map(str::to_string);

        Self {
            name: string(0),
            hash: string(1),
            path: string(2),
            category: string(3).map(|c| url_decode(&c)),
            total_size: get(4).as_i64(),
            remaining_size: get(5).as_i64(),
            down_rate: get(6).as_i64(),
            ratio: get(7).as_i64(),
            is_open: get(8).as_i64() != 0,
            is_active: get(9).as_i64() != 0,
            is_finished: get(10).as_i64() != 0,
            finished_time: get(11).as_i64(),
        }
    }
}

/// `HttpUtility.UrlDecode`: `+` is a space, `%XX` is a byte.
fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes
                    .get(i + 1..i + 3)
                    .and_then(|h| std::str::from_utf8(h).ok())
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) struct RTorrentProxy {
    http: reqwest::Client,
    url: String,
    username: Option<String>,
    password: Option<String>,
}

impl RTorrentProxy {
    pub(crate) fn new(settings: &RTorrentSettings) -> Result<Self, DownloadClientError> {
        Ok(Self {
            http: crate::common::http_client()?,
            url: build_base_url(
                settings.use_ssl,
                &settings.host,
                settings.port,
                settings.url_base.as_deref(),
            ),
            username: settings.username.clone().filter(|u| !u.trim().is_empty()),
            password: settings.password.clone(),
        })
    }

    async fn execute(
        &self,
        method: &str,
        params: &[Param],
    ) -> Result<Vec<Value>, DownloadClientError> {
        tracing::debug!("Executing remote method: {method}");

        let body = encode_call(method, params);
        let mut request = self
            .http
            .post(&self.url)
            .header(header::CONTENT_TYPE, "text/xml")
            .body(body);

        if let Some(username) = &self.username {
            request = request.basic_auth(username, self.password.as_deref());
        }

        let response = request.send().await.map_err(|e| {
            DownloadClientError::Unavailable(format!(
                "Unable to connect to rTorrent: {}",
                e.without_url()
            ))
        })?;

        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(DownloadClientError::Auth(
                "Failed to authenticate with rTorrent.".to_string(),
            ));
        }
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "rTorrent returned HTTP {status}"
            )));
        }

        let text = response.text().await?;

        match decode_response(&text).map_err(DownloadClientError::Parse)? {
            Response::Fault { code, message } => Err(DownloadClientError::Other(format!(
                "rTorrent returned error code {code}: {message}"
            ))),
            Response::Params(values) => Ok(values),
        }
    }

    fn first(values: &[Value]) -> &Value {
        values.first().unwrap_or(&Value::Nil)
    }

    pub(crate) async fn get_version(&self) -> Result<String, DownloadClientError> {
        let values = self.execute("system.client_version", &[]).await?;
        Ok(values
            .iter()
            .find_map(Value::first_string)
            .unwrap_or("0.0.0")
            .to_string())
    }

    pub(crate) async fn get_torrents(&self) -> Result<Vec<RTorrentTorrent>, DownloadClientError> {
        let fields = [
            "",
            "",
            "d.name=",               // string
            "d.hash=",               // string
            "d.base_path=",          // string
            "d.custom1=",            // string (label)
            "d.size_bytes=",         // long
            "d.left_bytes=",         // long
            "d.down.rate=",          // long (in bytes / s)
            "d.ratio=",              // long
            "d.is_open=",            // long
            "d.is_active=",          // long
            "d.complete=",           // long
            "d.timestamp.finished=", // long (unix timestamp)
        ];
        let params: Vec<Param> = fields.iter().map(|f| Param::from(*f)).collect();

        let values = self.execute("d.multicall2", &params).await?;

        Ok(Self::first(&values)
            .as_array()
            .unwrap_or_default()
            .iter()
            .map(RTorrentTorrent::from_value)
            .collect())
    }

    fn commands(label: Option<&str>, priority: i32, directory: Option<&str>) -> Vec<Param> {
        let mut result = Vec::new();
        if let Some(label) = label {
            result.push(Param::String(format!("d.custom1.set={label}")));
        }
        if priority != RTorrentPriority::Normal as i32 {
            result.push(Param::String(format!("d.priority.set={priority}")));
        }
        if let Some(directory) = directory {
            result.push(Param::String(format!("d.directory.set={directory}")));
        }
        result
    }

    pub(crate) async fn add_torrent_from_url(
        &self,
        torrent_url: &str,
        label: Option<&str>,
        priority: i32,
        directory: Option<&str>,
        add_stopped: bool,
    ) -> Result<(), DownloadClientError> {
        let mut params = vec![Param::from(""), Param::from(torrent_url)];
        params.extend(Self::commands(label, priority, directory));

        let method = if add_stopped {
            "load.normal"
        } else {
            "load.start"
        };
        let values = self.execute(method, &params).await?;

        if Self::first(&values).as_i64() != 0 {
            return Err(DownloadClientError::Rejected(
                "Could not add torrent to rTorrent".to_string(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn add_torrent_from_file(
        &self,
        file_name: &str,
        file_content: Vec<u8>,
        label: Option<&str>,
        priority: i32,
        directory: Option<&str>,
        add_stopped: bool,
    ) -> Result<(), DownloadClientError> {
        let mut params = vec![Param::from(""), Param::Base64(file_content)];
        params.extend(Self::commands(label, priority, directory));

        let method = if add_stopped {
            "load.raw"
        } else {
            "load.raw_start"
        };
        let values = self.execute(method, &params).await?;

        if Self::first(&values).as_i64() != 0 {
            return Err(DownloadClientError::Rejected(format!(
                "Could not add torrent: {file_name}."
            )));
        }
        Ok(())
    }

    pub(crate) async fn set_torrent_label(
        &self,
        hash: &str,
        label: &str,
    ) -> Result<(), DownloadClientError> {
        let values = self
            .execute("d.custom1.set", &[Param::from(hash), Param::from(label)])
            .await?;

        if Self::first(&values).as_string() != Some(label) {
            return Err(DownloadClientError::Other(format!(
                "Could not set label to {label} for torrent: {hash}."
            )));
        }
        Ok(())
    }

    pub(crate) async fn push_torrent_unique_view(
        &self,
        hash: &str,
        view: &str,
    ) -> Result<(), DownloadClientError> {
        let values = self
            .execute(
                "d.views.push_back_unique",
                &[Param::from(hash), Param::from(view)],
            )
            .await?;

        if Self::first(&values).as_i64() != 0 {
            return Err(DownloadClientError::Other(format!(
                "Could not push unique view {view} for torrent: {hash}."
            )));
        }
        Ok(())
    }

    pub(crate) async fn remove_torrent(&self, hash: &str) -> Result<(), DownloadClientError> {
        let values = self.execute("d.erase", &[Param::from(hash)]).await?;

        if Self::first(&values).as_i64() != 0 {
            return Err(DownloadClientError::Other(format!(
                "Could not remove torrent: {hash}."
            )));
        }
        Ok(())
    }

    pub(crate) async fn has_hash_torrent(&self, hash: &str) -> bool {
        match self.execute("d.name", &[Param::from(hash)]).await {
            Ok(values) => match Self::first(&values).as_string() {
                Some(name) => name != format!("{hash}.meta"),
                None => false,
            },
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_url_encoded_labels() {
        assert_eq!(url_decode("tv%2Dsonarr"), "tv-sonarr");
        assert_eq!(url_decode("my+label"), "my label");
        assert_eq!(url_decode("100%"), "100%");
        assert_eq!(url_decode("plain"), "plain");
    }
}
