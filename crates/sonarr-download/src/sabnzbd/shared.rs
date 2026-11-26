//! Helpers shared by the Usenet clients (SABnzbd, NZBGet) and the
//! blackhole clients: upstream `UsenetClientBase` / `DownloadClientBase`
//! behaviour (NZB fetch and validation, file name cleaning, item data
//! deletion, test validation results) and URL helpers.
//!
//! These live here because the crate's `common` module is owned elsewhere;
//! they are crate-private.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::{DownloadClientError, DownloadClientItem, RemoteRelease};

/// One failed check from a client's `test()` (upstream FluentValidation
/// `ValidationFailure` / `NzbDroneValidationFailure`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationFailure {
    /// Settings field the failure refers to (e.g. `"TvCategory"`), or empty.
    pub property_name: String,
    pub message: String,
    pub detailed_description: Option<String>,
    pub info_link: Option<String>,
    /// Warnings do not make the test fail.
    pub is_warning: bool,
}

impl ValidationFailure {
    pub(crate) fn error(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            message: message.into(),
            ..Self::default()
        }
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detailed_description = Some(detail.into());
        self
    }

    pub(crate) fn link(mut self, link: impl Into<String>) -> Self {
        self.info_link = Some(link.into());
        self
    }

    pub(crate) fn warning(mut self) -> Self {
        self.is_warning = true;
        self
    }
}

/// Converts validation failures into the `test()` result: an error when any
/// failure is not a warning.
pub(crate) fn failures_to_result(
    failures: &[ValidationFailure],
) -> Result<(), DownloadClientError> {
    let errors: Vec<&str> = failures
        .iter()
        .filter(|f| !f.is_warning)
        .map(|f| f.message.as_str())
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(DownloadClientError::Other(errors.join("; ")))
    }
}

/// Upstream `FileNameBuilder.CleanFileName` with the default naming config
/// (illegal characters replaced, "smart" colon replacement).
pub(crate) fn clean_file_name(name: &str) -> String {
    let mut result = name.replace(": ", " - ").replace(':', "-");
    const REPLACEMENTS: [(&str, &str); 8] = [
        ("\\", "+"),
        ("/", "+"),
        ("<", ""),
        (">", ""),
        ("?", "!"),
        ("*", "-"),
        ("|", ""),
        ("\"", ""),
    ];
    for (bad, good) in REPLACEMENTS {
        result = result.replace(bad, good);
    }
    result
        .trim_start_matches([' ', '.'])
        .trim_end_matches(' ')
        .to_string()
}

/// Upstream `NzbValidationService.Validate`.
pub(crate) fn validate_nzb(filename: &str, content: &[u8]) -> Result<(), DownloadClientError> {
    let invalid = |msg: String| DownloadClientError::Rejected(format!("Invalid NZB: {msg}"));
    let unable = || invalid(format!("Unable to parse [{filename}]"));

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
                let name = String::from_utf8_lossy(local.as_ref()).into_owned();
                if !seen_root {
                    seen_root = true;
                    if name == "error" {
                        let mut code = None;
                        let mut description = None;
                        for attr in e.attributes().flatten() {
                            let value = attr
                                .unescape_value()
                                .map(|v| v.into_owned())
                                .unwrap_or_default();
                            match attr.key.local_name().as_ref() {
                                b"code" => code = Some(value),
                                b"description" => description = Some(value),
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
                            "Unexpected root element. Expected 'nzb' found '{name}' [{filename}]"
                        )));
                    }
                } else if depth == 1 && name == "file" {
                    return Ok(());
                }
                if !is_empty {
                    depth += 1;
                }
                if is_empty && depth == 0 {
                    // Empty root element: no files.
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
    Err(invalid(format!("No files [{filename}]")))
}

/// Maps a transport error for a download client request, stripping the URL
/// (which may carry an API key or credentials).
pub(crate) fn map_http_error(client_name: &str, err: reqwest::Error) -> DownloadClientError {
    let err = err.without_url();
    if err.is_connect() || err.is_timeout() {
        DownloadClientError::Unavailable(format!("Unable to connect to {client_name}, {err}"))
    } else {
        DownloadClientError::Http(err)
    }
}

/// Downloads a release file (`.nzb` / `.torrent`) from an indexer URL.
pub(crate) async fn fetch_release_file(
    client: &reqwest::Client,
    url: &str,
    accept: Option<&str>,
    what: &str,
) -> Result<reqwest::Response, DownloadClientError> {
    let mut request = client.get(url);
    if let Some(accept) = accept {
        request = request.header(reqwest::header::ACCEPT, accept);
    }
    let response = request
        .send()
        .await
        .map_err(|e| DownloadClientError::Http(e.without_url()))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Err(DownloadClientError::Rejected(format!(
            "Downloading {what} failed: release no longer exists (HTTP {})",
            status.as_u16()
        )));
    }
    if status.is_redirection() {
        return Ok(response);
    }
    if !status.is_success() {
        if status.as_u16() == 429 {
            tracing::error!("API Grab Limit reached while downloading {what}");
        }
        return Err(DownloadClientError::Rejected(format!(
            "Downloading {what} failed (HTTP {})",
            status.as_u16()
        )));
    }
    Ok(response)
}

/// Upstream `UsenetClientBase.Download` up to `AddFromNzbFile`: returns the
/// cleaned `<title>.nzb` file name and the validated NZB content, using
/// `release.file_content` when present and downloading `download_url`
/// otherwise.
pub(crate) async fn get_nzb(
    client: &reqwest::Client,
    release: &RemoteRelease,
) -> Result<(String, Vec<u8>), DownloadClientError> {
    let filename = format!("{}.nzb", clean_file_name(&release.title));

    let content = match &release.file_content {
        Some(content) => content.clone(),
        None => {
            let url = release
                .download_url
                .as_deref()
                .filter(|u| !u.trim().is_empty())
                .ok_or_else(|| {
                    DownloadClientError::Rejected("Release has no download URL".to_string())
                })?;
            let response = fetch_release_file(client, url, None, "nzb").await?;
            let bytes = response
                .bytes()
                .await
                .map_err(|e| DownloadClientError::Http(e.without_url()))?;
            tracing::debug!(
                "Downloaded nzb for episode '{}' finished ({} bytes)",
                release.title,
                bytes.len()
            );
            bytes.to_vec()
        }
    };

    validate_nzb(&filename, &content)?;
    tracing::info!("Adding report [{}] to the queue.", release.title);
    Ok((filename, content))
}

/// Upstream `DownloadClientBase.DeleteItemData`: deletes the item's output
/// folder or file. Failures are logged, not returned.
pub(crate) async fn delete_item_data(item: &DownloadClientItem) {
    let Some(path) = item.output_path.as_deref().filter(|p| !p.trim().is_empty()) else {
        tracing::trace!(
            "[{}] Doesn't have an outputPath, skipping delete data.",
            item.title
        );
        return;
    };

    let result = match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_dir() => {
            tracing::debug!("[{}] Deleting folder '{}'.", item.title, path);
            tokio::fs::remove_dir_all(path).await
        }
        Ok(_) => {
            tracing::debug!("[{}] Deleting file '{}'.", item.title, path);
            tokio::fs::remove_file(path).await
        }
        Err(_) => {
            tracing::trace!(
                "[{}] File or folder '{}' doesn't exist, skipping cleanup.",
                item.title,
                path
            );
            Ok(())
        }
    };

    if let Err(e) = result {
        tracing::warn!(
            "[{}] Error occurred while trying to delete data from '{}': {}",
            item.title,
            path,
            e
        );
    }
}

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

/// Upstream `HttpRequestBuilder.BuildBaseUrl`.
pub(crate) fn build_base_url(use_ssl: bool, host: &str, port: u16, url_base: &str) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let host = if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let url_base = url_base.trim();
    let url_base = if !url_base.is_empty() && !url_base.starts_with('/') {
        format!("/{url_base}")
    } else {
        url_base.to_string()
    };
    format!("{scheme}://{host}:{port}{url_base}")
}

/// Upstream `HttpUri.CombinePath`.
pub(crate) fn combine_path(base: &str, relative: &str) -> String {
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

/// A random 32-character hex id (upstream `Guid.NewGuid()` without dashes).
pub(crate) fn new_drone_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut out = String::with_capacity(32);
    for part in 0u8..2 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(count);
        hasher.write_u128(nanos);
        hasher.write_u8(part);
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

/// Whether `values` contains `value` exactly.
pub(crate) fn contains(values: &[&str], value: Option<&str>) -> bool {
    value.is_some_and(|v| values.contains(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_file_name_matches_upstream() {
        assert_eq!(
            clean_file_name("[ TOWN ]-[ http://www.town.ag ]-[ ANIME ]-[Usenet Provider >> http://www.ssl- <<] - [Commie] Aldnoah Zero 18 [234C8FC7]"),
            "[ TOWN ]-[ http-++www.town.ag ]-[ ANIME ]-[Usenet Provider  http-++www.ssl- ] - [Commie] Aldnoah Zero 18 [234C8FC7]"
        );
        assert_eq!(
            clean_file_name("Saturday Night Live - S38E08 - Jeremy Renner/Maroon 5 [SDTV]"),
            "Saturday Night Live - S38E08 - Jeremy Renner+Maroon 5 [SDTV]"
        );
        assert_eq!(clean_file_name("Title: Sub"), "Title - Sub");
    }

    #[test]
    fn validate_nzb_cases() {
        let ok = br#"<?xml version="1.0"?><!DOCTYPE nzb><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><head/><file subject="x"><segments/></file></nzb>"#;
        assert!(validate_nzb("a.nzb", ok).is_ok());
        assert!(validate_nzb("a.nzb", b"<nzb></nzb>").is_err());
        assert!(validate_nzb("a.nzb", b"<nzb/>").is_err());
        assert!(validate_nzb("a.nzb", b"").is_err());
        assert!(validate_nzb("a.nzb", b"<html><file/></html>").is_err());
        let err = validate_nzb("a.nzb", br#"<error code="100" description="Bad key"/>"#);
        assert!(
            matches!(err, Err(DownloadClientError::Rejected(m)) if m.contains("100 - Bad key"))
        );
        assert!(validate_nzb("a.nzb", b"<nzb><head><file/></head></nzb>").is_err());
    }

    #[test]
    fn localhost_and_urls() {
        assert!(is_localhost("127.0.0.1"));
        assert!(is_localhost("localhost"));
        assert!(is_localhost("[::1]"));
        assert!(!is_localhost("192.168.1.2"));
        assert_eq!(
            build_base_url(false, "::1", 8080, "sab"),
            "http://[::1]:8080/sab"
        );
        assert_eq!(
            combine_path("http://h:1/sab/", "/api"),
            "http://h:1/sab/api"
        );
        let a = new_drone_id();
        assert_eq!(a.len(), 32);
        assert_ne!(a, new_drone_id());
    }
}
