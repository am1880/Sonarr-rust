//! rTorrent XML-RPC proxy (`RTorrentProxy.cs`).

use std::sync::Mutex;

use reqwest::{header, StatusCode};

use super::{RTorrentPriority, RTorrentSettings};
use crate::common::digest::{new_cnonce, DigestChallenge};
use crate::common::net::build_base_url;
use crate::common::xmlrpc::{decode_response, encode_call, Fault, Param, Response, Value};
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
        let string = |i: usize| get(i).non_blank_str().map(str::to_string);

        Self {
            name: string(0),
            hash: string(1),
            path: string(2),
            category: string(3).map(|c| url_decode(&c)),
            total_size: get(4).int_value(),
            remaining_size: get(5).int_value(),
            down_rate: get(6).int_value(),
            ratio: get(7).int_value(),
            is_open: get(8).int_value() != 0,
            is_active: get(9).int_value() != 0,
            is_finished: get(10).int_value() != 0,
            finished_time: get(11).int_value(),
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

/// A Digest challenge being answered, with its nonce count.
struct DigestState {
    challenge: DigestChallenge,
    nc: u32,
    cnonce: String,
}

pub(crate) struct RTorrentProxy {
    http: reqwest::Client,
    url: String,
    /// Path and query of `url`, the Digest `uri`.
    request_uri: String,
    username: Option<String>,
    password: Option<String>,
    /// The last Digest challenge the server sent (never logged).
    digest: Mutex<Option<DigestState>>,
}

impl RTorrentProxy {
    pub(crate) fn new(settings: &RTorrentSettings, http: reqwest::Client) -> Self {
        let url = build_base_url(
            settings.use_ssl,
            &settings.host,
            settings.port,
            settings.url_base.as_deref(),
        );
        let request_uri = url::Url::parse(&url)
            .map(|u| match u.query() {
                Some(q) => format!("{}?{q}", u.path()),
                None => u.path().to_string(),
            })
            .unwrap_or_else(|_| "/".to_string());
        Self {
            http,
            url,
            request_uri,
            username: settings.username.clone().filter(|u| !u.trim().is_empty()),
            password: settings.password.clone(),
            digest: Mutex::new(None),
        }
    }

    /// The next `Authorization: Digest` header for the cached challenge.
    fn digest_header(&self) -> Option<String> {
        let username = self.username.as_deref()?;
        let mut guard = self.digest.lock().ok()?;
        let state = guard.as_mut()?;
        state.nc = state.nc.wrapping_add(1);
        Some(state.challenge.authorization(
            username,
            self.password.as_deref().unwrap_or_default(),
            "POST",
            &self.request_uri,
            state.nc,
            &state.cnonce,
        ))
    }

    fn set_digest(&self, challenge: Option<DigestChallenge>) {
        if let Ok(mut guard) = self.digest.lock() {
            *guard = challenge.map(|challenge| DigestState {
                challenge,
                nc: 0,
                cnonce: new_cnonce(),
            });
        }
    }

    /// Sends one XML-RPC call. Credentials are sent as Basic auth unless
    /// the server asked for Digest auth (`401` with a Digest challenge), in
    /// which case the challenge is answered and remembered for later calls
    /// (upstream's `NetworkCredential` handles both schemes).
    async fn send(&self, body: &str) -> Result<reqwest::Response, DownloadClientError> {
        let mut digest = self.digest_header();
        let mut answered_challenge = false;
        loop {
            let mut request = self
                .http
                .post(&self.url)
                .header(header::CONTENT_TYPE, "text/xml")
                .body(body.to_string());
            match (&digest, &self.username) {
                (Some(authorization), _) => {
                    request = request.header(header::AUTHORIZATION, authorization);
                }
                (None, Some(username)) => {
                    request = request.basic_auth(username, self.password.as_deref());
                }
                (None, None) => {}
            }

            let response = request.send().await.map_err(|e| {
                DownloadClientError::Unavailable(format!(
                    "Unable to connect to rTorrent: {}",
                    e.without_url()
                ))
            })?;

            if response.status() == StatusCode::UNAUTHORIZED
                && self.username.is_some()
                && !answered_challenge
            {
                let challenge = DigestChallenge::from_headers(
                    response
                        .headers()
                        .get_all(header::WWW_AUTHENTICATE)
                        .iter()
                        .filter_map(|v| v.to_str().ok()),
                );
                if let Some(challenge) = challenge {
                    tracing::debug!("rTorrent requested Digest authentication");
                    self.set_digest(Some(challenge));
                    digest = self.digest_header();
                    answered_challenge = true;
                    continue;
                }
            }
            return Ok(response);
        }
    }

    async fn execute(
        &self,
        method: &str,
        params: &[Param],
    ) -> Result<Vec<Value>, DownloadClientError> {
        tracing::debug!("Executing remote method: {method}");

        let body = encode_call(method, params);
        let response = self.send(&body).await?;

        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            self.set_digest(None);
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

        match decode_response(&text)? {
            Response::Fault(Fault { code, message }) => Err(DownloadClientError::Other(format!(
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

        if Self::first(&values).int_value() != 0 {
            return Err(DownloadClientError::Rejected(
                "Could not add torrent to rTorrent".to_string(),
            ));
        }
        Ok(())
    }

    pub(crate) async fn add_torrent_from_file(
        &self,
        file_name: &str,
        file_content: &[u8],
        label: Option<&str>,
        priority: i32,
        directory: Option<&str>,
        add_stopped: bool,
    ) -> Result<(), DownloadClientError> {
        let mut params = vec![Param::from(""), Param::Base64(file_content.to_vec())];
        params.extend(Self::commands(label, priority, directory));

        let method = if add_stopped {
            "load.raw"
        } else {
            "load.raw_start"
        };
        let values = self.execute(method, &params).await?;

        if Self::first(&values).int_value() != 0 {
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

        if Self::first(&values).non_blank_str() != Some(label) {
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

        if Self::first(&values).int_value() != 0 {
            return Err(DownloadClientError::Other(format!(
                "Could not push unique view {view} for torrent: {hash}."
            )));
        }
        Ok(())
    }

    pub(crate) async fn remove_torrent(&self, hash: &str) -> Result<(), DownloadClientError> {
        let values = self.execute("d.erase", &[Param::from(hash)]).await?;

        if Self::first(&values).int_value() != 0 {
            return Err(DownloadClientError::Other(format!(
                "Could not remove torrent: {hash}."
            )));
        }
        Ok(())
    }

    pub(crate) async fn has_hash_torrent(&self, hash: &str) -> bool {
        match self.execute("d.name", &[Param::from(hash)]).await {
            Ok(values) => match Self::first(&values).non_blank_str() {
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
