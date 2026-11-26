//! Crate-private helpers shared by the Flood, Aria2, Download Station and
//! Hadouken clients: the behaviour of upstream `TorrentClientBase` /
//! `UsenetClientBase` (fetching the `.torrent` / `.nzb`, following magnet
//! redirects, computing the info hash), plus small `OsPath`, URL and
//! file-name helpers.
//!
//! These live here (rather than in `common`) because this module's owner
//! does not own `common`; they are candidates for moving there.

use std::net::IpAddr;

use async_trait::async_trait;
use reqwest::{header, StatusCode};
use sha1::{Digest, Sha1};
use tracing::debug;

use crate::common::torrent::info_hash_from_magnet;
use crate::{DownloadClientError, DownloadClientItem, RemoteRelease};

// ---------------------------------------------------------------------------
// Hosts and URLs
// ---------------------------------------------------------------------------

/// Upstream `StringExtensions.IsLocalhostAddress`.
pub(crate) fn is_localhost(host: &str) -> bool {
    let host = host.trim();
    if host.is_empty() {
        return false;
    }
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// Upstream `StringExtensions.ToUrlHost`: brackets bare IPv6 addresses.
pub(crate) fn to_url_host(host: &str) -> String {
    if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Upstream `HttpRequestBuilder.BuildBaseUrl`.
pub(crate) fn build_base_url(
    use_ssl: bool,
    host: &str,
    port: u16,
    url_base: Option<&str>,
) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let url_base = match url_base.map(str::trim) {
        Some(base) if !base.is_empty() && !base.starts_with('/') => format!("/{base}"),
        Some(base) if !base.is_empty() => base.to_string(),
        _ => String::new(),
    };
    format!("{scheme}://{}:{port}{url_base}", to_url_host(host))
}

/// Upstream `HttpUri.CombinePath`.
pub(crate) fn combine_url_path(base: &str, relative: &str) -> String {
    if relative.trim().is_empty() {
        return base.to_string();
    }
    if base.trim().is_empty() {
        return relative.to_string();
    }
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        relative.trim_start_matches('/')
    )
}

// ---------------------------------------------------------------------------
// OsPath-like helpers
// ---------------------------------------------------------------------------

fn is_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    if path.starts_with("\\\\") {
        return true;
    }
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return true;
    }
    path.contains('\\') && !path.contains('/')
}

fn is_rooted(path: &str) -> bool {
    path.starts_with('/') || path.starts_with('\\') || {
        let b = path.as_bytes();
        b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    }
}

/// Upstream `OsPath + OsPath`: joins a relative path onto `left`; a rooted
/// `right` replaces `left`, an empty one leaves it unchanged.
pub(crate) fn path_join(left: &str, right: &str) -> String {
    if right.is_empty() {
        return left.to_string();
    }
    if left.is_empty() || is_rooted(right) {
        return right.to_string();
    }
    if is_windows_path(left) || is_windows_path(right) {
        format!(
            "{}\\{}",
            left.trim_end_matches('\\'),
            right.trim_start_matches('\\')
        )
    } else {
        format!("{}/{}", left.trim_end_matches('/'), right)
    }
}

/// Path fragments (separators `/` and `\`, empty segments dropped).
pub(crate) fn path_fragments(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).filter(|s| !s.is_empty()).collect()
}

/// Upstream `OsPath.Contains`: whether `child` is `parent` or below it.
pub(crate) fn path_contains(parent: &str, child: &str) -> bool {
    if !is_rooted(parent) || !is_rooted(child) {
        return false;
    }
    let windows = is_windows_path(parent) || is_windows_path(child);
    let left = path_fragments(parent);
    let right = path_fragments(child);
    if right.len() < left.len() {
        return false;
    }
    left.iter().zip(right.iter()).all(|(l, r)| {
        if windows {
            l.eq_ignore_ascii_case(r)
        } else {
            l == r
        }
    })
}

/// Upstream `OsPath - OsPath` (`left - right`): `left` relative to `right`.
pub(crate) fn path_relative(left: &str, right: &str) -> String {
    let lf = path_fragments(left);
    let rf = path_fragments(right);
    let mut i = 0;
    while i < lf.len() && i < rf.len() && lf[i] == rf[i] {
        i += 1;
    }
    if i == 0 {
        return right.to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(std::iter::repeat_n("..", rf.len() - i));
    parts.extend(lf[i..].iter().copied());
    let sep = if is_windows_path(left) || is_windows_path(right) {
        "\\"
    } else {
        "/"
    };
    let mut out = parts.join(sep);
    if (left.ends_with('/') || left.ends_with('\\')) && !out.is_empty() {
        out.push_str(sep);
    }
    out
}

/// Upstream `List<string>.GetLongestCommonPath`.
pub(crate) fn longest_common_path(paths: &[String]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let first_chars: Vec<char> = first.chars().collect();
    let mut length = first_chars.len();
    for path in &paths[1..] {
        let chars: Vec<char> = path.chars().collect();
        length = length.min(chars.len());
        for idx in 0..length {
            if chars[idx] != first_chars[idx] {
                length = idx;
                break;
            }
        }
    }
    let prefix: String = first_chars[..length].iter().collect();
    match prefix.rfind(['/', '\\']) {
        Some(idx) => prefix[..idx].to_string(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------
// File names
// ---------------------------------------------------------------------------

/// Upstream `FileNameBuilder.CleanFileName(name)` with the default naming
/// config (replace illegal characters, smart colon replacement).
pub(crate) fn clean_file_name(name: &str) -> String {
    let mut result = name.replace(": ", " - ").replace(':', "-");
    const BAD: [&str; 8] = ["\\", "/", "<", ">", "?", "*", "|", "\""];
    const GOOD: [&str; 8] = ["+", "+", "", "", "!", "-", "", ""];
    for (bad, good) in BAD.iter().zip(GOOD.iter()) {
        result = result.replace(bad, good);
    }
    result
        .trim_start_matches([' ', '.'])
        .trim_end_matches(' ')
        .to_string()
}

/// `Path.GetFileNameWithoutExtension`.
pub(crate) fn file_name_without_extension(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(idx) => &base[..idx],
        None => base,
    }
}

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

/// Parses a dotted version (`"1.34.0"`) into numeric components, like
/// `System.Version` (missing components are treated as 0 when comparing).
pub(crate) fn parse_version(version: &str) -> Option<Vec<u64>> {
    let parts: Option<Vec<u64>> = version
        .trim()
        .split('.')
        .map(|p| p.trim().parse::<u64>().ok())
        .collect();
    parts.filter(|p| p.len() >= 2)
}

/// `a < b` for dotted versions.
pub(crate) fn version_lt(a: &[u64], b: &[u64]) -> bool {
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x < y;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Torrent files
// ---------------------------------------------------------------------------

/// Returns the byte length of the bencoded value starting at `pos`.
fn bencode_value_end(data: &[u8], pos: usize) -> Option<usize> {
    match *data.get(pos)? {
        b'i' => {
            let end = data[pos..].iter().position(|&b| b == b'e')?;
            Some(pos + end + 1)
        }
        b'l' | b'd' => {
            let mut cur = pos + 1;
            while *data.get(cur)? != b'e' {
                cur = bencode_value_end(data, cur)?;
            }
            Some(cur + 1)
        }
        b'0'..=b'9' => {
            let colon = data[pos..].iter().position(|&b| b == b':')? + pos;
            let len: usize = std::str::from_utf8(&data[pos..colon]).ok()?.parse().ok()?;
            let end = colon.checked_add(1)?.checked_add(len)?;
            (end <= data.len()).then_some(end)
        }
        _ => None,
    }
}

fn bencode_string(data: &[u8], pos: usize) -> Option<(&[u8], usize)> {
    let colon = data.get(pos..)?.iter().position(|&b| b == b':')? + pos;
    let len: usize = std::str::from_utf8(&data[pos..colon]).ok()?.parse().ok()?;
    let start = colon + 1;
    let end = start.checked_add(len)?;
    Some((data.get(start..end)?, end))
}

/// Computes the upper-case hex v1 info hash (SHA-1 of the bencoded `info`
/// dictionary) of a `.torrent` file (upstream
/// `TorrentFileInfoReader.GetHashFromTorrentFile`).
pub(crate) fn torrent_info_hash(data: &[u8]) -> Result<String, DownloadClientError> {
    let invalid = || DownloadClientError::Rejected("Invalid torrent file".to_string());
    if data.first() != Some(&b'd') {
        return Err(invalid());
    }
    let mut cur = 1;
    while data.get(cur).copied().ok_or_else(invalid)? != b'e' {
        let (key, value_start) = bencode_string(data, cur).ok_or_else(invalid)?;
        let value_end = bencode_value_end(data, value_start).ok_or_else(invalid)?;
        if key == b"info" {
            let digest = Sha1::digest(&data[value_start..value_end]);
            return Ok(digest.iter().map(|b| format!("{b:02X}")).collect());
        }
        cur = value_end;
    }
    Err(invalid())
}

// ---------------------------------------------------------------------------
// TorrentClientBase
// ---------------------------------------------------------------------------

/// The provider half of upstream `TorrentClientBase`: how a client adds a
/// magnet link or a `.torrent` file. Each returns the client's download id,
/// or `None` to use the expected info hash.
#[async_trait]
pub(crate) trait TorrentAdder: Send + Sync {
    /// Upstream `PreferTorrentFile`.
    fn prefer_torrent_file(&self) -> bool {
        false
    }

    async fn add_from_magnet(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet: &str,
    ) -> Result<Option<String>, DownloadClientError>;

    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        content: &[u8],
    ) -> Result<Option<String>, DownloadClientError>;
}

/// Builds the HTTP client used to fetch `.torrent` files: no automatic
/// redirects, so magnet redirects can be detected.
pub(crate) fn torrent_fetch_client() -> Result<reqwest::Client, DownloadClientError> {
    Ok(crate::common::client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.trim().is_empty())
}

/// Upstream `TorrentClientBase.Download`.
pub(crate) async fn download_torrent<A: TorrentAdder + ?Sized>(
    adder: &A,
    http: &reqwest::Client,
    release: &RemoteRelease,
) -> Result<String, DownloadClientError> {
    let download_url = non_empty(release.download_url.as_deref());
    let mut magnet_url = None;
    let mut torrent_url = None;
    match download_url {
        Some(url) if url.starts_with("magnet:") => magnet_url = Some(url),
        other => torrent_url = other,
    }
    if let Some(magnet) = non_empty(release.magnet_url.as_deref()) {
        magnet_url = Some(magnet);
    }
    let have_file = release.file_content.is_some() || torrent_url.is_some();

    if adder.prefer_torrent_file() && have_file {
        match download_from_web(adder, http, release, torrent_url).await {
            Ok(id) => return Ok(id),
            Err(e) if magnet_url.is_none() => return Err(e),
            Err(e) => debug!("Torrent download failed, trying magnet. ({e})"),
        }
    }

    if let Some(magnet) = magnet_url {
        return download_from_magnet(adder, release, magnet).await;
    }

    if have_file {
        return download_from_web(adder, http, release, torrent_url).await;
    }

    Err(DownloadClientError::Rejected(format!(
        "Release '{}' has no download url",
        release.title
    )))
}

async fn download_from_magnet<A: TorrentAdder + ?Sized>(
    adder: &A,
    release: &RemoteRelease,
    magnet: &str,
) -> Result<String, DownloadClientError> {
    let hash = info_hash_from_magnet(magnet).map_err(|e| {
        DownloadClientError::Rejected(format!(
            "Failed to parse magnetlink for episode '{}': '{magnet}' ({e})",
            release.title
        ))
    })?;
    let actual = adder.add_from_magnet(release, &hash, magnet).await?;
    Ok(finish_hash(&hash, actual))
}

fn finish_hash(expected: &str, actual: Option<String>) -> String {
    match actual {
        Some(actual) if !actual.trim().is_empty() => {
            if actual != expected {
                debug!(
                    "Download client did not return the expected InfoHash '{expected}', Sonarr could potentially lose track of the download in progress."
                );
            }
            actual
        }
        _ => expected.to_string(),
    }
}

async fn download_from_web<A: TorrentAdder + ?Sized>(
    adder: &A,
    http: &reqwest::Client,
    release: &RemoteRelease,
    torrent_url: Option<&str>,
) -> Result<String, DownloadClientError> {
    let content = match (&release.file_content, torrent_url) {
        (Some(content), _) => content.clone(),
        (None, Some(url)) => match fetch_torrent(http, release, url).await? {
            Fetched::File(bytes) => bytes,
            Fetched::Magnet(magnet) => return download_from_magnet(adder, release, &magnet).await,
        },
        (None, None) => {
            return Err(DownloadClientError::Rejected(format!(
                "Release '{}' has no download url",
                release.title
            )))
        }
    };

    let filename = format!("{}.torrent", clean_file_name(&release.title));
    let hash = torrent_info_hash(&content)?;
    let actual = adder
        .add_from_torrent_file(release, &hash, &filename, &content)
        .await?;
    Ok(finish_hash(&hash, actual))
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
    let mut current = url::Url::parse(url).map_err(|e| {
        DownloadClientError::Rejected(format!("Invalid torrent url for '{}': {e}", release.title))
    })?;

    for _ in 0..10 {
        let response = http
            .get(current.clone())
            .header(header::ACCEPT, "application/x-bittorrent")
            .send()
            .await
            .map_err(|e| {
                DownloadClientError::Rejected(format!(
                    "Downloading torrent failed for '{}': {e}",
                    release.title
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
                        "Remote website tried to redirect without providing a location."
                            .to_string(),
                    )
                })?;
            if location.starts_with("magnet:") {
                return Ok(Fetched::Magnet(location));
            }
            current = current.join(&location).map_err(|e| {
                DownloadClientError::Rejected(format!("Invalid redirect location: {e}"))
            })?;
            continue;
        }

        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            return Err(DownloadClientError::Rejected(format!(
                "Downloading torrent failed: torrent file for '{}' no longer exists",
                release.title
            )));
        }
        if !status.is_success() {
            return Err(DownloadClientError::Rejected(format!(
                "Downloading torrent failed for '{}': HTTP {status}",
                release.title
            )));
        }

        let bytes = response.bytes().await.map_err(|e| {
            DownloadClientError::Rejected(format!(
                "Downloading torrent failed for '{}': {e}",
                release.title
            ))
        })?;
        debug!(
            "Downloading torrent for episode '{}' finished ({} bytes)",
            release.title,
            bytes.len()
        );
        return Ok(Fetched::File(bytes.to_vec()));
    }

    Err(DownloadClientError::Rejected(format!(
        "Downloading torrent failed for '{}': too many redirects",
        release.title
    )))
}

// ---------------------------------------------------------------------------
// UsenetClientBase
// ---------------------------------------------------------------------------

/// Upstream `UsenetClientBase.Download` (fetch half): returns the `.nzb`
/// file name and contents.
pub(crate) async fn fetch_nzb(
    http: &reqwest::Client,
    release: &RemoteRelease,
) -> Result<(String, Vec<u8>), DownloadClientError> {
    let filename = format!("{}.nzb", clean_file_name(&release.title));

    let data = match &release.file_content {
        Some(content) => content.clone(),
        None => {
            let url = non_empty(release.download_url.as_deref()).ok_or_else(|| {
                DownloadClientError::Rejected(format!(
                    "Release '{}' has no download url",
                    release.title
                ))
            })?;
            let response = http.get(url).send().await.map_err(|e| {
                DownloadClientError::Rejected(format!(
                    "Downloading nzb failed for '{}': {e}",
                    release.title
                ))
            })?;
            let status = response.status();
            if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
                return Err(DownloadClientError::Rejected(format!(
                    "Downloading nzb failed: nzb for '{}' no longer exists",
                    release.title
                )));
            }
            if !status.is_success() {
                return Err(DownloadClientError::Rejected(format!(
                    "Downloading nzb failed for '{}': HTTP {status}",
                    release.title
                )));
            }
            response
                .bytes()
                .await
                .map_err(|e| {
                    DownloadClientError::Rejected(format!(
                        "Downloading nzb failed for '{}': {e}",
                        release.title
                    ))
                })?
                .to_vec()
        }
    };

    validate_nzb(&filename, &data)?;
    Ok((filename, data))
}

/// A light version of upstream `NzbValidationService`: the document must
/// have an `nzb` root element containing at least one `file`.
fn validate_nzb(filename: &str, data: &[u8]) -> Result<(), DownloadClientError> {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_reader(data);
    let mut buf = Vec::new();
    let mut saw_root = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = e.local_name();
                let name = name.as_ref();
                if !saw_root {
                    if !name.eq_ignore_ascii_case(b"nzb") {
                        return Err(DownloadClientError::Rejected(format!(
                            "Invalid NZB: No Root element [{filename}]"
                        )));
                    }
                    saw_root = true;
                } else if name.eq_ignore_ascii_case(b"file") {
                    return Ok(());
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(DownloadClientError::Rejected(format!(
                    "Invalid NZB: Unable to parse [{filename}]: {e}"
                )))
            }
        }
        buf.clear();
    }
    Err(DownloadClientError::Rejected(if saw_root {
        format!("Invalid NZB: No files [{filename}]")
    } else {
        format!("Invalid NZB: No Root element [{filename}]")
    }))
}

// ---------------------------------------------------------------------------
// DownloadClientBase
// ---------------------------------------------------------------------------

/// Upstream `DownloadClientBase.DeleteItemData`: deletes the item's output
/// folder or file; failures are logged, not returned.
pub(crate) async fn delete_item_data(item: &DownloadClientItem) {
    let Some(path) = item.output_path.as_deref().filter(|p| !p.is_empty()) else {
        debug!(
            "[{}] Doesn't have an outputPath, skipping delete data.",
            item.title
        );
        return;
    };
    let result = match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_dir() => tokio::fs::remove_dir_all(path).await,
        Ok(_) => tokio::fs::remove_file(path).await,
        Err(_) => {
            debug!(
                "[{}] File or folder '{path}' doesn't exist, skipping cleanup.",
                item.title
            );
            return;
        }
    };
    if let Err(e) = result {
        tracing::warn!(
            "[{}] Error occurred while trying to delete data from '{path}': {e}",
            item.title
        );
    }
}

/// Maps a transport error into the client-unavailable error upstream
/// raises for connection failures.
pub(crate) fn unavailable(client: &str, err: reqwest::Error) -> DownloadClientError {
    // Without the URL: it may carry credentials.
    DownloadClientError::Unavailable(format!(
        "Unable to connect to {client}, please check your settings ({})",
        err.without_url()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localhost_detection() {
        assert!(is_localhost("localhost"));
        assert!(is_localhost("127.0.0.1"));
        assert!(is_localhost("::1"));
        assert!(is_localhost("[::1]"));
        assert!(!is_localhost("192.168.1.2"));
        assert!(!is_localhost(""));
    }

    #[test]
    fn base_url() {
        assert_eq!(
            build_base_url(false, "localhost", 7070, None),
            "http://localhost:7070"
        );
        assert_eq!(
            build_base_url(true, "::1", 1, Some("hadouken")),
            "https://[::1]:1/hadouken"
        );
        assert_eq!(
            combine_url_path("http://h:1/base/", "/api"),
            "http://h:1/base/api"
        );
    }

    #[test]
    fn paths() {
        assert_eq!(
            path_join("/mnt/sdb1/mydata", "title"),
            "/mnt/sdb1/mydata/title"
        );
        assert_eq!(
            path_join("C:\\Downloads\\", "a.mkv"),
            "C:\\Downloads\\a.mkv"
        );
        assert_eq!(path_join("/a", "/b"), "/b");
        assert_eq!(path_join("/a", ""), "/a");
        assert!(path_contains("/shared/folder", "/shared/folder/sub"));
        assert!(!path_contains("/shared/folder/sub", "/shared/folder"));
        assert!(!path_contains("/video/Series", "/shared/folder"));
        assert_eq!(path_relative("/myFolder/sub", "/myFolder"), "sub");
        assert_eq!(path_relative("/myFolder", "/myFolder"), "");
        assert_eq!(
            longest_common_path(&[
                "/downloads/show/a.mkv".to_string(),
                "/downloads/show/b.nfo".to_string()
            ]),
            "/downloads/show"
        );
    }

    #[test]
    fn clean_names() {
        assert_eq!(clean_file_name("Show: Title?"), "Show - Title!");
        assert_eq!(clean_file_name(". a/b*c "), "a+b-c");
        assert_eq!(file_name_without_extension("a.b.torrent"), "a.b");
    }

    #[test]
    fn versions() {
        let v = parse_version("1.33.1").unwrap();
        assert!(version_lt(&v, &parse_version("1.34.0").unwrap()));
        assert!(!version_lt(
            &parse_version("1.34.0").unwrap(),
            &parse_version("1.34").unwrap()
        ));
        assert!(parse_version("abc").is_none());
    }

    #[test]
    fn info_hash_of_torrent() {
        let info = b"d6:lengthi1e4:name1:a12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaae";
        let mut torrent = b"d8:announce3:foo4:info".to_vec();
        torrent.extend_from_slice(info);
        torrent.push(b'e');
        let expected: String = Sha1::digest(info)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        assert_eq!(torrent_info_hash(&torrent).unwrap(), expected);
        assert!(torrent_info_hash(b"not a torrent").is_err());
        assert!(torrent_info_hash(&[0u8; 1000]).is_err());
    }

    #[test]
    fn nzb_validation() {
        assert!(validate_nzb(
            "a.nzb",
            b"<?xml version=\"1.0\"?><nzb><file subject=\"x\"/></nzb>"
        )
        .is_ok());
        assert!(validate_nzb("a.nzb", b"<nzb></nzb>").is_err());
        assert!(validate_nzb("a.nzb", b"<html></html>").is_err());
        assert!(validate_nzb("a.nzb", b"").is_err());
    }
}
