//! Shared torrent-client plumbing for the Deluge, rTorrent and uTorrent
//! modules: the download flow of upstream `TorrentClientBase` (magnet vs.
//! `.torrent` URL, redirect handling), `.torrent` info-hash computation
//! (bencode + SHA-1), and small URL / path helpers.
//!
//! This lives here (rather than in `common`) only because of module
//! ownership; it is `pub(crate)` and could move to `common::torrent`.

use std::net::IpAddr;

use async_trait::async_trait;
use reqwest::{header, StatusCode};
use sha1::{Digest, Sha1};
use url::Url;

use crate::common::torrent::info_hash_from_magnet;
use crate::{DownloadClientError, RemoteRelease};

/// Maximum number of HTTP redirects followed when fetching a `.torrent`.
const MAX_REDIRECTS: usize = 5;

/// Maximum bencode nesting depth accepted when hashing a `.torrent`.
const MAX_BENCODE_DEPTH: usize = 256;

/// The client-specific half of upstream `TorrentClientBase`.
#[async_trait]
pub(crate) trait TorrentAdder: Send + Sync {
    /// Adds a magnet link; `hash` is the upper-case hex info hash parsed
    /// from it. Returns the download id.
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<String, DownloadClientError>;

    /// Adds a `.torrent` file; `hash` is the upper-case hex info hash of its
    /// `info` dictionary. Returns the download id.
    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: Vec<u8>,
    ) -> Result<String, DownloadClientError>;
}

/// Builds the HTTP client used to fetch `.torrent` files: redirects are not
/// followed automatically so magnet redirects can be detected.
pub(crate) fn fetch_client() -> Result<reqwest::Client, DownloadClientError> {
    Ok(crate::common::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// Upstream `TorrentClientBase.Download` (with `PreferTorrentFile = false`).
pub(crate) async fn download_torrent<A: TorrentAdder + ?Sized>(
    adder: &A,
    fetch_http: &reqwest::Client,
    release: &RemoteRelease,
) -> Result<String, DownloadClientError> {
    let mut magnet_url: Option<&str> = None;
    let mut torrent_url: Option<&str> = None;

    match release.download_url.as_deref() {
        Some(url) if !url.trim().is_empty() && url.starts_with("magnet:") => magnet_url = Some(url),
        Some(url) if !url.trim().is_empty() => torrent_url = Some(url),
        _ => {}
    }

    if let Some(magnet) = release.magnet_url.as_deref() {
        if !magnet.trim().is_empty() {
            magnet_url = Some(magnet);
        }
    }

    if let Some(magnet) = magnet_url {
        return download_from_magnet_url(adder, release, magnet).await;
    }

    if let Some(url) = torrent_url {
        return download_from_web_url(adder, fetch_http, release, url).await;
    }

    if let Some(content) = &release.file_content {
        return add_torrent_file(adder, release, content.clone()).await;
    }

    Err(DownloadClientError::Rejected(format!(
        "release '{}' has no download url",
        release.title
    )))
}

async fn download_from_magnet_url<A: TorrentAdder + ?Sized>(
    adder: &A,
    release: &RemoteRelease,
    magnet_url: &str,
) -> Result<String, DownloadClientError> {
    let hash = info_hash_from_magnet(magnet_url).map_err(|e| {
        DownloadClientError::Rejected(format!(
            "Failed to parse magnetlink for episode '{}': {e}",
            release.title
        ))
    })?;

    let actual_hash = adder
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

async fn download_from_web_url<A: TorrentAdder + ?Sized>(
    adder: &A,
    fetch_http: &reqwest::Client,
    release: &RemoteRelease,
    torrent_url: &str,
) -> Result<String, DownloadClientError> {
    // The caller may already have fetched the file.
    if let Some(content) = &release.file_content {
        return add_torrent_file(adder, release, content.clone()).await;
    }

    let mut url = Url::parse(torrent_url)
        .map_err(|e| DownloadClientError::Rejected(format!("invalid torrent url: {e}")))?;

    for _ in 0..=MAX_REDIRECTS {
        let response = fetch_http
            .get(url.clone())
            .header(header::ACCEPT, "application/x-bittorrent")
            .send()
            .await
            .map_err(|e| {
                DownloadClientError::Rejected(format!(
                    "Downloading torrent failed: {}",
                    e.without_url()
                ))
            })?;

        let status = response.status();

        if matches!(
            status,
            StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
        ) {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .ok_or_else(|| {
                    DownloadClientError::Rejected(
                        "Downloading torrent failed: remote website tried to redirect without providing a location."
                            .to_string(),
                    )
                })?;

            tracing::trace!("Torrent request is being redirected");

            if location.starts_with("magnet:") {
                return download_from_magnet_url(adder, release, &location).await;
            }

            url = url.join(&location).map_err(|e| {
                DownloadClientError::Rejected(format!("Downloading torrent failed: {e}"))
            })?;
            continue;
        }

        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            tracing::error!(
                "Downloading torrent file for episode '{}' failed since it no longer exists",
                release.title
            );
            return Err(DownloadClientError::Rejected(
                "Downloading torrent failed: release no longer exists".to_string(),
            ));
        }

        if status == StatusCode::TOO_MANY_REQUESTS {
            tracing::error!("API Grab Limit reached for '{}'", release.title);
            return Err(DownloadClientError::Rejected(
                "Downloading torrent failed: API grab limit reached".to_string(),
            ));
        }

        if !status.is_success() {
            return Err(DownloadClientError::Rejected(format!(
                "Downloading torrent failed: HTTP {status}"
            )));
        }

        let bytes = response.bytes().await.map_err(|e| {
            DownloadClientError::Rejected(format!(
                "Downloading torrent failed: {}",
                e.without_url()
            ))
        })?;

        tracing::debug!(
            "Downloading torrent for episode '{}' finished ({} bytes)",
            release.title,
            bytes.len()
        );

        return add_torrent_file(adder, release, bytes.to_vec()).await;
    }

    Err(DownloadClientError::Rejected(
        "Downloading torrent failed: too many redirects".to_string(),
    ))
}

async fn add_torrent_file<A: TorrentAdder + ?Sized>(
    adder: &A,
    release: &RemoteRelease,
    content: Vec<u8>,
) -> Result<String, DownloadClientError> {
    let filename = format!("{}.torrent", clean_file_name(&release.title));
    let hash = info_hash_from_torrent_file(&content)?;

    let actual_hash = adder
        .add_from_torrent_file(release, &hash, &filename, content)
        .await?;

    if !actual_hash.is_empty() && actual_hash != hash {
        tracing::debug!(
            "Download client did not return the expected InfoHash for '{}', Sonarr could potentially lose track of the download in progress.",
            release.title
        );
    }

    Ok(actual_hash)
}

/// Computes the upper-case hex SHA-1 info hash of a `.torrent` file (the
/// hash of the raw bencoded `info` dictionary).
pub(crate) fn info_hash_from_torrent_file(data: &[u8]) -> Result<String, DownloadClientError> {
    let invalid = || DownloadClientError::Rejected("Invalid torrent file".to_string());

    if data.first() != Some(&b'd') {
        return Err(invalid());
    }

    let mut pos = 1;
    while pos < data.len() && data[pos] != b'e' {
        let (_, key_end) = bencode_string(data, pos).ok_or_else(invalid)?;
        let value_start = key_end;
        let value_end = bencode_skip(data, value_start, 0).ok_or_else(invalid)?;

        if bencode_str_value(data, pos) == Some(b"info".as_slice()) {
            if data.get(value_start) != Some(&b'd') {
                return Err(invalid());
            }
            let digest = Sha1::digest(&data[value_start..value_end]);
            return Ok(digest.iter().map(|b| format!("{b:02X}")).collect());
        }

        pos = value_end;
    }

    Err(invalid())
}

/// The payload of the bencoded string at `pos`.
fn bencode_str_value(data: &[u8], pos: usize) -> Option<&[u8]> {
    let colon = pos + data.get(pos..)?.iter().position(|&b| b == b':')?;
    let len: usize = std::str::from_utf8(data.get(pos..colon)?)
        .ok()?
        .parse()
        .ok()?;
    data.get(colon + 1..colon + 1 + len)
}

/// Returns `(start, end)` of the bencoded string at `pos`, where `start` is
/// the start of the length prefix and `end` is one past the payload.
fn bencode_string(data: &[u8], pos: usize) -> Option<(usize, usize)> {
    let payload = bencode_str_value(data, pos)?;
    let colon = pos + data.get(pos..)?.iter().position(|&b| b == b':')?;
    Some((pos, colon + 1 + payload.len()))
}

/// Returns the position one past the bencoded value starting at `pos`.
fn bencode_skip(data: &[u8], pos: usize, depth: usize) -> Option<usize> {
    if depth > MAX_BENCODE_DEPTH {
        return None;
    }

    match *data.get(pos)? {
        b'i' => {
            let end = pos + data.get(pos..)?.iter().position(|&b| b == b'e')?;
            Some(end + 1)
        }
        b'l' => {
            let mut p = pos + 1;
            while *data.get(p)? != b'e' {
                p = bencode_skip(data, p, depth + 1)?;
            }
            Some(p + 1)
        }
        b'd' => {
            let mut p = pos + 1;
            while *data.get(p)? != b'e' {
                let (_, key_end) = bencode_string(data, p)?;
                p = bencode_skip(data, key_end, depth + 1)?;
            }
            Some(p + 1)
        }
        b'0'..=b'9' => bencode_string(data, pos).map(|(_, end)| end),
        _ => None,
    }
}

/// Approximation of upstream `FileNameBuilder.CleanFileName`: strips
/// characters that are invalid in file names.
pub(crate) fn clean_file_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            ':' => out.push('-'),
            '\\' | '/' => out.push('+'),
            '<' | '>' | '"' | '|' | '?' | '*' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Upstream `HttpRequestBuilder.BuildBaseUrl`.
pub(crate) fn build_base_url(
    use_ssl: bool,
    host: &str,
    port: u16,
    url_base: Option<&str>,
) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let url_base = match url_base.map(str::trim) {
        Some(b) if !b.is_empty() && !b.starts_with('/') => format!("/{b}"),
        Some(b) => b.to_string(),
        None => String::new(),
    };
    format!("{scheme}://{host}:{port}{url_base}")
}

/// Upstream `StringExtensions.IsLocalhostAddress`.
pub(crate) fn is_localhost(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return false;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// `Some(trimmed)` when the value is not null or whitespace.
pub(crate) fn non_blank(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

fn is_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.contains('\\') || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// Upstream `OsPath + string`: joins a child onto a path with the path's
/// own separator style.
pub(crate) fn join_os_path(base: &str, child: &str) -> String {
    if base.is_empty() {
        return child.to_string();
    }
    let sep = if is_windows_path(base) { '\\' } else { '/' };
    let trimmed = base.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        // Root path, e.g. "/".
        return format!("{sep}{child}");
    }
    format!("{trimmed}{sep}{child}")
}

/// Upstream `OsPath.FileName`: the last path component.
pub(crate) fn os_path_file_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// Upstream `DownloadClientBase.DeleteItemData`: deletes the item's output
/// path (folder or file), logging rather than failing on errors.
pub(crate) async fn delete_item_data(title: &str, output_path: Option<&str>) {
    let Some(path) = output_path.filter(|p| !p.is_empty()) else {
        tracing::trace!("[{title}] Doesn't have an outputPath, skipping delete data.");
        return;
    };

    let result = match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_dir() => {
            tracing::debug!("[{title}] Deleting folder '{path}'.");
            tokio::fs::remove_dir_all(path).await
        }
        Ok(_) => {
            tracing::debug!("[{title}] Deleting file '{path}'.");
            tokio::fs::remove_file(path).await
        }
        Err(_) => {
            tracing::trace!("[{title}] File or folder '{path}' doesn't exist, skipping cleanup.");
            Ok(())
        }
    };

    if let Err(e) = result {
        tracing::warn!("[{title}] Error occurred while trying to delete data from '{path}': {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_info_dictionary() {
        let info = b"d6:lengthi1e4:name1:a12:piece lengthi16384e6:pieces0:e";
        let mut torrent = b"d8:announce3:foo4:info".to_vec();
        torrent.extend_from_slice(info);
        torrent.push(b'e');

        let expected: String = Sha1::digest(info)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();

        assert_eq!(info_hash_from_torrent_file(&torrent).unwrap(), expected);
    }

    #[test]
    fn rejects_invalid_torrent() {
        assert!(info_hash_from_torrent_file(b"").is_err());
        assert!(info_hash_from_torrent_file(&[0u8; 1000]).is_err());
        assert!(info_hash_from_torrent_file(b"d8:announce3:fooe").is_err());
        assert!(info_hash_from_torrent_file(b"d4:infod").is_err());
    }

    #[test]
    fn builds_base_urls() {
        assert_eq!(
            build_base_url(false, "localhost", 8112, None),
            "http://localhost:8112"
        );
        assert_eq!(
            build_base_url(true, "::1", 80, Some("RPC2")),
            "https://[::1]:80/RPC2"
        );
        assert_eq!(
            build_base_url(false, "h", 1, Some("/base")),
            "http://h:1/base"
        );
    }

    #[test]
    fn detects_localhost() {
        assert!(is_localhost("localhost"));
        assert!(is_localhost("127.0.0.1"));
        assert!(is_localhost("::1"));
        assert!(!is_localhost("192.168.1.2"));
        assert!(!is_localhost(""));
    }

    #[test]
    fn joins_paths() {
        assert_eq!(join_os_path("somepath", "name"), "somepath/name");
        assert_eq!(join_os_path("/downloads/", "name"), "/downloads/name");
        assert_eq!(join_os_path("D:", "name"), "D:\\name");
        assert_eq!(join_os_path("C:\\dl\\", "name"), "C:\\dl\\name");
        assert_eq!(os_path_file_name("/a/b/name"), "name");
        assert_eq!(os_path_file_name("C:\\a\\name\\"), "name");
    }
}
