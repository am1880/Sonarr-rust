//! Fetching a release's `.nzb` / `.torrent` through its indexer (upstream
//! `IIndexer.GetDownloadRequest` plus the fetch in `UsenetClientBase` /
//! `TorrentClientBase.DownloadFromWebUrl`).
//!
//! The request comes from [`Indexer::download_request`](crate::Indexer::download_request)
//! (the link, plus whatever the indexer needs, e.g. Torrent RSS cookies),
//! and [`HttpIndexerBase::download`] executes it:
//!
//! - `Accept: application/x-bittorrent` for torrent indexers;
//! - redirects followed by hand (up to 10): a redirect to a `magnet:` link
//!   is returned as [`ReleaseDownload::Magnet`], a redirect without a
//!   `Location` fails with upstream's message; the indexer's cookies and
//!   credentials only follow redirects on the same host;
//! - 5xx / 408 retried twice (3 s, then 6 s), as upstream's `RetryStrategy`;
//! - 404 / 410 → [`IndexerError::ReleaseUnavailable`], 429 →
//!   [`IndexerError::RequestLimitReached`] with `Retry-After`, other error
//!   statuses → [`IndexerError::HttpStatus`];
//! - the bytes are checked: a torrent must be a bencoded dictionary with an
//!   `info` dictionary, an NZB must have an `nzb` root with a `file` (an
//!   nZEDb `<error code=".." description=".."/>` is reported as such):
//!   [`IndexerError::InvalidRelease`] with upstream's "Invalid torrent file" /
//!   "Invalid NZB: ..." messages.
//!
//! URLs never appear in errors or logs unredacted.

use std::time::Duration;

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use reqwest::header::{ACCEPT, CONTENT_TYPE, COOKIE, LOCATION, RETRY_AFTER};
use reqwest::StatusCode;

use super::fetch::parse_retry_after;
use super::redact::redact;
use super::request::{HttpMethod, IndexerRequest};
use crate::{DownloadProtocol, IndexerError};

/// Upstream `TorrentClientBase`: `request.Headers.Accept`.
pub const ACCEPT_TORRENT: &str = "application/x-bittorrent";

const MAX_REDIRECTS: usize = 10;

/// What [`Indexer::download`](crate::Indexer::download) fetched.
#[derive(Clone, PartialEq, Eq)]
pub enum ReleaseDownload {
    /// The `.nzb` / `.torrent` file. Pass it to the download client as
    /// `RemoteRelease::file_content`.
    File(Vec<u8>),
    /// The indexer redirected to this magnet link (torrents only). Pass it
    /// as the release's magnet link (and no file content).
    Magnet(String),
}

impl std::fmt::Debug for ReleaseDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReleaseDownload::File(bytes) => write!(f, "File({} bytes)", bytes.len()),
            ReleaseDownload::Magnet(link) => write!(f, "Magnet({})", redact(link)),
        }
    }
}

/// Upstream's `RetryStrategy` for release downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadRetry {
    /// First delay; doubled for every further retry.
    pub delay: Duration,
    pub max_retries: u32,
}

impl Default for DownloadRetry {
    fn default() -> Self {
        Self {
            delay: Duration::from_secs(3),
            max_retries: 2,
        }
    }
}

fn is_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

fn should_retry(status: StatusCode) -> bool {
    status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT
}

fn what(protocol: DownloadProtocol) -> &'static str {
    match protocol {
        DownloadProtocol::Torrent => "torrent",
        _ => "nzb",
    }
}

/// Builds one attempt of `request` against `url` (credentials only while
/// on the original host).
fn build(
    client: &reqwest::Client,
    request: &IndexerRequest,
    url: &url::Url,
    same_host: bool,
    protocol: DownloadProtocol,
) -> reqwest::RequestBuilder {
    let mut builder = match request.method {
        HttpMethod::Post if same_host => client.post(url.clone()),
        _ => client.get(url.clone()),
    };
    match (&request.accept, protocol) {
        (Some(accept), _) => builder = builder.header(ACCEPT, accept),
        (None, DownloadProtocol::Torrent) => builder = builder.header(ACCEPT, ACCEPT_TORRENT),
        (None, _) => {}
    }
    if same_host {
        if let Some((user, pass)) = &request.basic_auth {
            builder = builder.basic_auth(user, Some(pass));
        }
        if !request.cookies.is_empty() {
            let cookie = request
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            builder = builder.header(COOKIE, cookie);
        }
        if request.method == HttpMethod::Post {
            if let Some(content_type) = &request.content_type {
                builder = builder.header(CONTENT_TYPE, content_type);
            }
            if let Some(body) = &request.body {
                builder = builder.body(body.clone());
            }
        }
    }
    builder
}

/// Executes `request` with `client` (which must not follow redirects).
pub(crate) async fn download(
    client: &reqwest::Client,
    retry: DownloadRetry,
    request: &IndexerRequest,
    protocol: DownloadProtocol,
) -> Result<ReleaseDownload, IndexerError> {
    let kind = what(protocol);
    let original = url::Url::parse(request.url.trim()).map_err(|e| {
        IndexerError::Other(format!("Downloading {kind} failed: invalid url ({e})"))
    })?;
    let mut current = original.clone();
    tracing::debug!("Downloading {} from {}", kind, redact(current.as_str()));

    for _ in 0..=MAX_REDIRECTS {
        let same_host = current.host_str() == original.host_str()
            && current.port_or_known_default() == original.port_or_known_default();
        let mut attempt = 0;
        let response = loop {
            let response = build(client, request, &current, same_host, protocol)
                .send()
                .await
                .map_err(|e| {
                    let e = e.without_url();
                    tracing::warn!("Downloading {} failed: {}", kind, e);
                    IndexerError::Http(e)
                })?;
            let status = response.status();
            if should_retry(status) && attempt < retry.max_retries {
                let delay = retry.delay.saturating_mul(2u32.saturating_pow(attempt));
                tracing::info!(
                    "Request for {} failed with status {}. Retrying in {}s.",
                    redact(current.as_str()),
                    status.as_u16(),
                    delay.as_secs_f32()
                );
                attempt += 1;
                tokio::time::sleep(delay).await;
                continue;
            }
            break response;
        };

        let status = response.status();
        if is_redirect(status) {
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    IndexerError::Other(
                        "Remote website tried to redirect without providing a location."
                            .to_string(),
                    )
                })?;
            tracing::trace!(
                "{} request is being redirected to: {}",
                kind,
                redact(&location)
            );
            if location.starts_with("magnet:") {
                return Ok(ReleaseDownload::Magnet(location));
            }
            current = current.join(&location).map_err(|e| {
                IndexerError::Other(format!(
                    "Downloading {kind} failed: invalid redirect location ({e})"
                ))
            })?;
            continue;
        }

        if !status.is_success() {
            let code = status.as_u16();
            let reason = status.canonical_reason().unwrap_or("Unknown");
            let url = redact(current.as_str());
            return Err(match status {
                StatusCode::NOT_FOUND | StatusCode::GONE => {
                    tracing::error!(
                        "Downloading {kind} file failed since it no longer exists ({url})"
                    );
                    IndexerError::ReleaseUnavailable(format!(
                        "Downloading {kind} failed: HTTP request failed: [{code}:{reason}] [GET] at [{url}]"
                    ))
                }
                StatusCode::TOO_MANY_REQUESTS => {
                    tracing::error!("API Grab Limit reached for {url}");
                    IndexerError::RequestLimitReached {
                        retry_after: response
                            .headers()
                            .get(RETRY_AFTER)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| parse_retry_after(v, chrono::Utc::now())),
                    }
                }
                _ => {
                    tracing::error!("Downloading {kind} failed ({url}): HTTP {code}");
                    IndexerError::HttpStatus {
                        status: code,
                        message: format!(
                            "Downloading {kind} failed: HTTP request failed: [{code}:{reason}] [GET] at [{url}]"
                        ),
                    }
                }
            });
        }

        let bytes = response
            .bytes()
            .await
            .map_err(|e| IndexerError::Http(e.without_url()))?
            .to_vec();
        match protocol {
            DownloadProtocol::Torrent => validate_torrent(&bytes)?,
            _ => validate_nzb(&bytes)?,
        }
        tracing::debug!(
            "Downloading {} finished ({} bytes from {})",
            kind,
            bytes.len(),
            redact(current.as_str())
        );
        return Ok(ReleaseDownload::File(bytes));
    }

    Err(IndexerError::Other(format!(
        "Downloading {kind} failed: too many redirects"
    )))
}

/// Upstream's torrent check (MonoTorrent `Torrent.Load` in
/// `TorrentFileInfoReader`): a bencoded dictionary with an `info`
/// dictionary, nothing after it.
pub fn validate_torrent(data: &[u8]) -> Result<(), IndexerError> {
    let invalid = || IndexerError::InvalidRelease("Invalid torrent file".to_string());
    let mut parser = Bencode { data, pos: 0 };
    let has_info = parser.root_dict_has_info_dict().ok_or_else(invalid)?;
    if !has_info || parser.pos != data.len() {
        return Err(invalid());
    }
    Ok(())
}

/// A minimal strict bencode walker.
struct Bencode<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bencode<'_> {
    const MAX_DEPTH: usize = 64;

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn number_until(&mut self, end: u8) -> Option<i64> {
        let start = self.pos;
        let len = self.data[start..].iter().position(|b| *b == end)?;
        let text = std::str::from_utf8(&self.data[start..start + len]).ok()?;
        self.pos = start + len + 1;
        text.parse().ok()
    }

    fn string(&mut self) -> Option<&[u8]> {
        let len = usize::try_from(self.number_until(b':')?).ok()?;
        let start = self.pos;
        let end = start.checked_add(len)?;
        let bytes = self.data.get(start..end)?;
        self.pos = end;
        Some(bytes)
    }

    /// Skips one value; `Some(true)` when it was a dictionary.
    fn value(&mut self, depth: usize) -> Option<bool> {
        if depth > Self::MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            b'i' => {
                self.pos += 1;
                self.number_until(b'e')?;
                Some(false)
            }
            b'l' => {
                self.pos += 1;
                while self.peek()? != b'e' {
                    self.value(depth + 1)?;
                }
                self.pos += 1;
                Some(false)
            }
            b'd' => {
                self.pos += 1;
                while self.peek()? != b'e' {
                    self.string()?;
                    self.value(depth + 1)?;
                }
                self.pos += 1;
                Some(true)
            }
            b'0'..=b'9' => self.string().map(|_| false),
            _ => None,
        }
    }

    fn root_dict_has_info_dict(&mut self) -> Option<bool> {
        if self.peek()? != b'd' {
            return None;
        }
        self.pos += 1;
        let mut has_info = false;
        while self.peek()? != b'e' {
            let key = self.string()?;
            let is_info = key == b"info";
            let is_dict = self.value(1)?;
            has_info |= is_info && is_dict;
        }
        self.pos += 1;
        Some(has_info)
    }
}

/// Upstream `NzbValidationService.Validate` (without the file name, which
/// the indexer does not know): an `nzb` root with at least one `file`.
pub fn validate_nzb(content: &[u8]) -> Result<(), IndexerError> {
    let invalid = |msg: String| IndexerError::InvalidRelease(format!("Invalid NZB: {msg}"));
    let unable = || invalid("Unable to parse".to_string());

    let mut reader = Reader::from_reader(content);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut seen_root = false;

    loop {
        let event = reader.read_event_into(&mut buf).map_err(|_| unable())?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_empty = matches!(event, Event::Empty(_));
                let local = e.local_name();
                let name = local.as_ref().to_string();
                if !seen_root {
                    seen_root = true;
                    if name == "error" {
                        let mut code = None;
                        let mut description = None;
                        for attr in e.attributes().flatten() {
                            let value = attr
                                .normalized_value(XmlVersion::Implicit1_0)
                                .map(|v| v.into_owned())
                                .unwrap_or_default();
                            match attr.key.local_name().as_ref() {
                                "code" => code = Some(value),
                                "description" => description = Some(value),
                                _ => {}
                            }
                        }
                        if let (Some(code), Some(description)) = (code, description) {
                            return Err(invalid(format!(
                                "Contains indexer error: {code} - {description}"
                            )));
                        }
                    }
                    if name != "nzb" {
                        return Err(invalid(format!(
                            "Unexpected root element. Expected 'nzb' found '{name}'"
                        )));
                    }
                } else if depth == 1 && name == "file" {
                    return Ok(());
                }
                if !is_empty {
                    depth += 1;
                } else if depth == 0 {
                    break;
                }
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if !seen_root {
        return Err(unable());
    }
    Err(invalid("No files".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torrent_validation() {
        assert!(validate_torrent(b"d4:infod4:name1:aee").is_ok());
        assert!(validate_torrent(b"d8:announce3:url4:infod6:lengthi5e4:name1:aee").is_ok());
        for bad in [
            &b""[..],
            b"<html>login</html>",
            b"d4:info3:abce",
            b"d8:announce3:urle",
            b"d4:infod4:name1:aee trailing",
            b"d4:infod4:name9:aee",
            b"l4:infoe",
        ] {
            assert!(
                matches!(validate_torrent(bad), Err(IndexerError::InvalidRelease(ref m)) if m == "Invalid torrent file"),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn nzb_validation() {
        assert!(validate_nzb(br#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><head/><file subject="x"/></nzb>"#).is_ok());
        let msg = |r: Result<(), IndexerError>| r.unwrap_err().to_string();
        assert_eq!(msg(validate_nzb(b"<nzb></nzb>")), "Invalid NZB: No files");
        assert_eq!(msg(validate_nzb(b"")), "Invalid NZB: Unable to parse");
        assert_eq!(
            msg(validate_nzb(b"<html><body/></html>")),
            "Invalid NZB: Unexpected root element. Expected 'nzb' found 'html'"
        );
        assert_eq!(
            msg(validate_nzb(
                br#"<error code="100" description="Incorrect user credentials"/>"#
            )),
            "Invalid NZB: Contains indexer error: 100 - Incorrect user credentials"
        );
    }
}
