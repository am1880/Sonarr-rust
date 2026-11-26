//! Shared torrent-client behaviour, ported from upstream
//! `Download/TorrentClientBase.cs`: magnet vs. torrent-file preference,
//! fetching `.torrent` files (with redirect-to-magnet handling) and info-hash
//! calculation, plus small helpers both torrent clients in this crate need
//! (C#-style versions, base URLs, validation failures).
//!
//! Used by the qBittorrent and Transmission modules.

use std::cmp::Ordering;
use std::fmt;

use async_trait::async_trait;
use reqwest::StatusCode;
use sha1::{Digest, Sha1};

use crate::common::torrent::info_hash_from_magnet;
use crate::{DownloadClientError, RemoteRelease};

/// A failed check from a client's `validate()` (upstream
/// `NzbDroneValidationFailure`). Warnings do not make the test fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationFailure {
    /// Settings field the failure refers to (camelCase upstream field name
    /// such as `"tvCategory"`, `"host"`), empty for general failures.
    pub property_name: String,
    pub message: String,
    pub detailed_description: Option<String>,
    pub is_warning: bool,
}

impl ValidationFailure {
    pub(crate) fn error(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            message: message.into(),
            detailed_description: None,
            is_warning: false,
        }
    }

    pub(crate) fn warning(property: &str, message: impl Into<String>) -> Self {
        Self {
            is_warning: true,
            ..Self::error(property, message)
        }
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detailed_description = Some(detail.into());
        self
    }
}

/// Turns validation failures into the trait's `test()` result: `Ok` unless
/// there is at least one non-warning failure.
pub(crate) fn failures_to_result(
    failures: &[ValidationFailure],
) -> Result<(), DownloadClientError> {
    let errors: Vec<String> = failures
        .iter()
        .filter(|f| !f.is_warning)
        .map(|f| match &f.detailed_description {
            Some(detail) => format!("{} ({detail})", f.message),
            None => f.message.clone(),
        })
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(DownloadClientError::Other(errors.join("; ")))
    }
}

/// A `System.Version`-like version: up to four numeric components, missing
/// components compare as 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Version {
    parts: [u32; 4],
    len: usize,
}

impl Version {
    pub const fn new(major: u32, minor: u32, build: u32) -> Self {
        Self {
            parts: [major, minor, build, 0],
            len: 3,
        }
    }

    pub const fn new2(major: u32, minor: u32) -> Self {
        Self {
            parts: [major, minor, 0, 0],
            len: 2,
        }
    }

    /// Parses `"2.8.19"`-style strings (2 to 4 numeric components; a single
    /// component is accepted too).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let mut parts = [0u32; 4];
        let mut len = 0;
        for piece in s.split('.') {
            if len == 4 {
                return None;
            }
            parts[len] = piece.trim().parse().ok()?;
            len += 1;
        }
        Some(Self { parts, len })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts.cmp(&other.parts)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.len.max(1);
        let parts: Vec<String> = self.parts[..len].iter().map(u32::to_string).collect();
        f.write_str(&parts.join("."))
    }
}

/// Upstream `HttpRequestBuilder.BuildBaseUrl`, without a trailing slash.
pub(crate) fn base_url(use_ssl: bool, host: &str, port: u16, url_base: Option<&str>) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let host = host.trim();
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let url_base = url_base
        .map(|b| b.trim().trim_matches('/'))
        .filter(|b| !b.is_empty())
        .map(|b| format!("/{b}"))
        .unwrap_or_default();
    format!("{scheme}://{host}:{port}{url_base}")
}

/// Upstream `IsLocalhostAddress`.
pub(crate) fn is_localhost(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

pub(crate) fn non_blank(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

/// HTTP client used by the torrent clients: no cookie store (auth cookies
/// and session ids are managed explicitly) and no automatic redirects.
pub(crate) fn http_client() -> Result<reqwest::Client, DownloadClientError> {
    crate::common::client_builder()
        .cookie_store(false)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(DownloadClientError::Http)
}

/// Upstream `FileNameBuilder.CleanFileName` with the default naming config
/// (illegal characters replaced, "smart" colon replacement).
pub(crate) fn clean_file_name(name: &str) -> String {
    const BAD: [&str; 8] = ["\\", "/", "<", ">", "?", "*", "|", "\""];
    const GOOD: [&str; 8] = ["+", "+", "", "", "!", "-", "", ""];
    let mut result = name.replace(": ", " - ").replace(':', "-");
    for (bad, good) in BAD.iter().zip(GOOD.iter()) {
        result = result.replace(bad, good);
    }
    result
        .trim_start_matches([' ', '.'])
        .trim_end_matches(' ')
        .to_string()
}

/// Computes the upper-case hex v1 info hash (SHA-1 of the bencoded `info`
/// dictionary) of a `.torrent` file.
pub fn info_hash_from_torrent_file(data: &[u8]) -> Result<String, DownloadClientError> {
    let invalid = || DownloadClientError::Rejected("invalid torrent file".to_string());
    let (start, end) = find_info_span(data).ok_or_else(invalid)?;
    let digest = Sha1::digest(&data[start..end]);
    Ok(digest.iter().map(|b| format!("{b:02X}")).collect())
}

/// Returns the byte range of the value of the top-level `info` key.
fn find_info_span(data: &[u8]) -> Option<(usize, usize)> {
    if data.first() != Some(&b'd') {
        return None;
    }
    let mut pos = 1;
    while *data.get(pos)? != b'e' {
        let (key, after_key) = parse_bytes(data, pos)?;
        let value_end = skip_value(data, after_key, 0)?;
        if key == b"info" {
            return Some((after_key, value_end));
        }
        pos = value_end;
    }
    None
}

/// Parses a bencoded byte string at `pos`; returns it and the next position.
fn parse_bytes(data: &[u8], pos: usize) -> Option<(&[u8], usize)> {
    let colon = pos + data.get(pos..)?.iter().position(|&b| b == b':')?;
    let len: usize = std::str::from_utf8(&data[pos..colon]).ok()?.parse().ok()?;
    let start = colon + 1;
    let end = start.checked_add(len)?;
    Some((data.get(start..end)?, end))
}

/// Skips one bencoded value at `pos`, returning the position after it.
fn skip_value(data: &[u8], pos: usize, depth: usize) -> Option<usize> {
    if depth > 256 {
        return None;
    }
    match *data.get(pos)? {
        b'i' => {
            let end = pos + data.get(pos..)?.iter().position(|&b| b == b'e')?;
            Some(end + 1)
        }
        b'l' | b'd' => {
            let mut p = pos + 1;
            while *data.get(p)? != b'e' {
                p = skip_value(data, p, depth + 1)?;
            }
            Some(p + 1)
        }
        b'0'..=b'9' => parse_bytes(data, pos).map(|(_, end)| end),
        _ => None,
    }
}

/// Error from a client's add operation.
#[derive(Debug)]
pub(crate) enum AddError {
    /// Upstream `NotSupportedException`: the client cannot take this magnet
    /// link (the base falls back to the torrent file, if there is one).
    MagnetNotSupported(String),
    Client(DownloadClientError),
}

impl From<DownloadClientError> for AddError {
    fn from(e: DownloadClientError) -> Self {
        AddError::Client(e)
    }
}

impl From<AddError> for DownloadClientError {
    fn from(e: AddError) -> Self {
        match e {
            AddError::MagnetNotSupported(msg) => DownloadClientError::Rejected(format!(
                "Magnet not supported by download client. ({msg})"
            )),
            AddError::Client(e) => e,
        }
    }
}

/// The two client-specific halves of upstream `TorrentClientBase.Download`.
#[async_trait]
pub(crate) trait TorrentAdder: Send + Sync {
    /// Upstream `PreferTorrentFile`.
    fn prefer_torrent_file(&self) -> bool {
        false
    }

    fn http(&self) -> &reqwest::Client;

    /// Adds a magnet link; returns the hash to report.
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<String, AddError>;

    /// Adds a `.torrent` file; returns the hash to report.
    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: &[u8],
    ) -> Result<String, AddError>;
}

/// Upstream `TorrentClientBase.Download`.
pub(crate) async fn download<A: TorrentAdder + ?Sized>(
    client: &A,
    release: &RemoteRelease,
) -> Result<String, DownloadClientError> {
    let download_url = release
        .download_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());

    let mut magnet_url = None;
    let mut torrent_url = None;
    match download_url {
        Some(url) if url.starts_with("magnet:") => magnet_url = Some(url.to_string()),
        other => torrent_url = other.map(str::to_string),
    }
    if let Some(magnet) = release
        .magnet_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        magnet_url = Some(magnet.to_string());
    }
    // A pre-fetched torrent file counts as a torrent source even without a URL.
    let has_torrent = torrent_url.is_some() || release.file_content.is_some();

    if client.prefer_torrent_file() {
        if has_torrent {
            match download_from_web_url(client, release, torrent_url.as_deref()).await {
                Ok(hash) => return Ok(hash),
                Err(e)
                    if magnet_url.is_some() && !matches!(e, DownloadClientError::Rejected(_)) =>
                {
                    tracing::debug!("Torrent download failed, trying magnet. ({e})");
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(magnet) = &magnet_url {
            return download_from_magnet_url(client, release, magnet)
                .await
                .map_err(Into::into);
        }
    } else {
        if let Some(magnet) = &magnet_url {
            match download_from_magnet_url(client, release, magnet).await {
                Ok(hash) => return Ok(hash),
                Err(AddError::MagnetNotSupported(msg)) if has_torrent => {
                    tracing::debug!(
                        "Magnet not supported by download client, trying torrent. ({msg})"
                    );
                }
                Err(e) => return Err(e.into()),
            }
        }
        if has_torrent {
            return download_from_web_url(client, release, torrent_url.as_deref()).await;
        }
    }

    Err(DownloadClientError::Rejected(format!(
        "Release '{}' has no download url or magnet link",
        release.title
    )))
}

const MAX_REDIRECTS: usize = 10;

async fn download_from_web_url<A: TorrentAdder + ?Sized>(
    client: &A,
    release: &RemoteRelease,
    torrent_url: Option<&str>,
) -> Result<String, DownloadClientError> {
    let torrent_file = match (&release.file_content, torrent_url) {
        (Some(content), _) => content.clone(),
        (None, Some(url)) => match fetch_torrent(client.http(), release, url).await? {
            Fetched::File(bytes) => bytes,
            Fetched::Magnet(magnet) => {
                return download_from_magnet_url(client, release, &magnet)
                    .await
                    .map_err(Into::into);
            }
        },
        (None, None) => {
            return Err(DownloadClientError::Rejected(
                "Release has no torrent url".to_string(),
            ))
        }
    };

    let filename = format!("{}.torrent", clean_file_name(&release.title));
    let hash = info_hash_from_torrent_file(&torrent_file)?;

    let actual_hash = client
        .add_from_torrent_file(release, &hash, &filename, &torrent_file)
        .await?;

    if !actual_hash.is_empty() && actual_hash != hash {
        tracing::debug!(
            "Download client did not return the expected InfoHash for '{}', Sonarr could potentially lose track of the download in progress.",
            release.title
        );
    }

    Ok(actual_hash)
}

enum Fetched {
    File(Vec<u8>),
    Magnet(String),
}

async fn fetch_torrent(
    http: &reqwest::Client,
    release: &RemoteRelease,
    url: &str,
) -> Result<Fetched, DownloadClientError> {
    let mut url = url::Url::parse(url)
        .map_err(|e| DownloadClientError::Rejected(format!("Invalid torrent url: {e}")))?;

    for _ in 0..=MAX_REDIRECTS {
        let response = http
            .get(url.clone())
            .header(reqwest::header::ACCEPT, "application/x-bittorrent")
            .send()
            .await
            .map_err(|e| {
                tracing::error!(
                    "Downloading torrent file for episode '{}' failed: {e}",
                    release.title
                );
                DownloadClientError::Other(format!("Downloading torrent failed: {e}"))
            })?;

        let status = response.status();
        if matches!(
            status,
            StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
        ) {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .ok_or_else(|| {
                    DownloadClientError::Other(
                        "Remote website tried to redirect without providing a location."
                            .to_string(),
                    )
                })?;
            tracing::trace!("Torrent request is being redirected");
            if location.starts_with("magnet:") {
                return Ok(Fetched::Magnet(location));
            }
            url = url.join(&location).map_err(|e| {
                DownloadClientError::Other(format!("Invalid redirect location: {e}"))
            })?;
            continue;
        }

        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            tracing::error!(
                "Downloading torrent file for episode '{}' failed since it no longer exists",
                release.title
            );
            return Err(DownloadClientError::Rejected(format!(
                "Downloading torrent failed: release no longer exists ({status})"
            )));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            tracing::error!("API Grab Limit reached for release '{}'", release.title);
        }
        if !status.is_success() {
            return Err(DownloadClientError::Other(format!(
                "Downloading torrent failed: {status}"
            )));
        }

        let bytes = response.bytes().await?.to_vec();
        tracing::debug!(
            "Downloading torrent for episode '{}' finished ({} bytes)",
            release.title,
            bytes.len()
        );
        return Ok(Fetched::File(bytes));
    }

    Err(DownloadClientError::Other(
        "Downloading torrent failed: too many redirects".to_string(),
    ))
}

async fn download_from_magnet_url<A: TorrentAdder + ?Sized>(
    client: &A,
    release: &RemoteRelease,
    magnet_url: &str,
) -> Result<String, AddError> {
    let hash = info_hash_from_magnet(magnet_url).map_err(|e| {
        AddError::Client(DownloadClientError::Rejected(format!(
            "Failed to parse magnetlink for episode '{}': '{magnet_url}' ({e})",
            release.title
        )))
    })?;

    let actual_hash = client
        .add_from_magnet_link(release, &hash, magnet_url)
        .await?;

    if !actual_hash.is_empty() && actual_hash != hash {
        tracing::debug!(
            "Download client did not return the expected InfoHash for '{}', Sonarr could potentially lose track of the download in progress.",
            release.title
        );
    }

    Ok(actual_hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compares_like_system_version() {
        let v = Version::parse("2.8.19").unwrap();
        assert!(v > Version::new(2, 8, 1));
        assert!(v < Version::new(2, 9, 2));
        assert_eq!(Version::parse("2.0").unwrap(), Version::new2(2, 0));
        assert_eq!(Version::parse("2.0").unwrap().to_string(), "2.0");
        assert!(Version::parse("abc").is_none());
    }

    #[test]
    fn hashes_torrent_info_dict() {
        // d4:infod4:name1:aee -> info value is "d4:name1:ae"
        let data = b"d8:announce3:foo4:infod4:name1:aee";
        let expected: String = Sha1::digest(b"d4:name1:ae")
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        assert_eq!(info_hash_from_torrent_file(data).unwrap(), expected);
        assert!(info_hash_from_torrent_file(b"not a torrent").is_err());
        assert!(info_hash_from_torrent_file(&[0u8; 1000]).is_err());
    }

    #[test]
    fn cleans_file_names() {
        assert_eq!(clean_file_name("Show: Name/1?"), "Show - Name+1!");
        assert_eq!(clean_file_name(" .Show"), "Show");
    }

    #[test]
    fn builds_base_urls() {
        assert_eq!(
            base_url(false, "127.0.0.1", 9091, Some("/transmission/")),
            "http://127.0.0.1:9091/transmission"
        );
        assert_eq!(base_url(true, "::1", 8080, None), "https://[::1]:8080");
    }
}
