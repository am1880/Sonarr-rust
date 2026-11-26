//! Small helpers shared by the Plex, Emby, Kodi, Pushover, Gotify, ntfy,
//! Apprise, Notifiarr and Pushbullet notifications: lenient settings
//! deserialisation, upstream validation rules and HTTP status checks.

use std::net::IpAddr;

use serde::{Deserialize, Deserializer};

use crate::NotifyError;

/// Deserialises `null` as the type's default (upstream stores nullable
/// strings / lists in settings JSON).
pub(crate) fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Whether `s` is null-or-whitespace in upstream terms.
pub(crate) fn is_blank(s: &str) -> bool {
    s.trim().is_empty()
}

/// Upstream `ValidHost`: a host name or IP address, without scheme.
pub(crate) fn is_valid_host(host: &str) -> bool {
    if is_blank(host) {
        return false;
    }
    if host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return true;
    }
    let address = host.trim_start_matches('[').trim_end_matches(']');
    match address.parse::<IpAddr>() {
        Ok(_) => address == host || address.contains(':'),
        Err(_) => false,
    }
}

/// Upstream `IsValidUrl`: an absolute, well-formed URL without surrounding
/// spaces.
pub(crate) fn is_valid_url(url: &str) -> bool {
    if is_blank(url) || url.starts_with(' ') || url.ends_with(' ') {
        return false;
    }
    url::Url::parse(url).is_ok()
}

/// Upstream `ValidUrlBase`: must not be a full URL.
pub(crate) fn is_valid_url_base(url_base: &str) -> bool {
    let lower = url_base.to_ascii_lowercase();
    let rest = lower.strip_prefix('/').unwrap_or(&lower);
    let after_scheme = rest
        .strip_prefix("http://")
        .or_else(|| rest.strip_prefix("https://"));
    match after_scheme {
        Some(host) => !host
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'),
        None => true,
    }
}

/// Upstream `ToUrlHost`: brackets IPv6 addresses.
pub(crate) fn to_url_host(host: &str) -> String {
    if is_blank(host) || !host.contains(':') || (host.starts_with('[') && host.ends_with(']')) {
        host.to_string()
    } else {
        format!("[{host}]")
    }
}

/// Upstream `HttpRequestBuilder.BuildBaseUrl`.
pub(crate) fn build_base_url(use_ssl: bool, host: &str, port: i32, url_base: &str) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let url_base = if !is_blank(url_base) && !url_base.starts_with('/') {
        format!("/{url_base}")
    } else {
        url_base.to_string()
    };
    format!("{scheme}://{}:{port}{url_base}", to_url_host(host))
}

/// Collects upstream-style validation failures.
#[derive(Debug, Default)]
pub(crate) struct Validation {
    failures: Vec<String>,
}

impl Validation {
    pub(crate) fn check(&mut self, ok: bool, field: &str, message: &str) {
        if !ok {
            self.failures.push(format!("{field}: {message}"));
        }
    }

    pub(crate) fn finish(self) -> Result<(), NotifyError> {
        if self.failures.is_empty() {
            Ok(())
        } else {
            Err(NotifyError::InvalidConfig(self.failures.join("; ")))
        }
    }
}

/// Maps a transport error, dropping the URL (which can carry tokens).
pub(crate) fn transport(err: reqwest::Error) -> NotifyError {
    NotifyError::Http(err.without_url())
}

/// Upstream `HttpException` message, without the URL.
pub(crate) fn http_failure_message(method: &str, status: u16) -> String {
    let reason = reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("Unknown");
    format!("HTTP request failed: [{status}:{reason}] [{method}]")
}

/// Sends `request`, turning non-success statuses into
/// [`NotifyError::HttpStatus`] carrying the response body.
pub(crate) async fn send(request: reqwest::RequestBuilder) -> Result<String, NotifyError> {
    let response = request.send().await.map_err(transport)?;
    let status = response.status();
    let body = response.text().await.map_err(transport)?;
    if status.is_success() {
        Ok(body)
    } else {
        Err(NotifyError::HttpStatus {
            status: status.as_u16(),
            message: body,
        })
    }
}

/// The status of an [`NotifyError::HttpStatus`] error.
pub(crate) fn status_of(err: &NotifyError) -> Option<u16> {
    match err {
        NotifyError::HttpStatus { status, .. } => Some(*status),
        _ => None,
    }
}

/// Whether `err` is a connection failure (upstream `SocketException`).
pub(crate) fn is_connect_error(err: &NotifyError) -> bool {
    matches!(err, NotifyError::Http(e) if e.is_connect() || e.is_timeout())
}

/// Upstream exception message for `err`, as used in test failures.
pub(crate) fn error_message(err: &NotifyError, method: &str) -> String {
    match err {
        NotifyError::HttpStatus { status, .. } => http_failure_message(method, *status),
        NotifyError::Auth(m) | NotifyError::InvalidConfig(m) | NotifyError::Other(m) => m.clone(),
        other => other.to_string(),
    }
}

/// `"The following issue is now resolved: ..."` (upstream health restored
/// message).
pub(crate) fn health_restored_message(message: &str) -> String {
    format!("The following issue is now resolved: {message}")
}

/// Shared title strings (upstream `NotificationBase` constants).
pub(crate) mod titles {
    pub(crate) const EPISODE_GRABBED: &str = "Episode Grabbed";
    pub(crate) const EPISODE_DOWNLOADED: &str = "Episode Downloaded";
    pub(crate) const IMPORT_COMPLETE: &str = "Import Complete";
    pub(crate) const EPISODE_DELETED: &str = "Episode Deleted";
    pub(crate) const SERIES_ADDED: &str = "Series Added";
    pub(crate) const SERIES_DELETED: &str = "Series Deleted";
    pub(crate) const HEALTH_ISSUE: &str = "Health Check Failure";
    pub(crate) const HEALTH_RESTORED: &str = "Health Check Restored";
    pub(crate) const APPLICATION_UPDATE: &str = "Application Updated";
    pub(crate) const MANUAL_INTERACTION_REQUIRED: &str = "Manual Interaction";

    pub(crate) const EPISODE_GRABBED_BRANDED: &str = "Sonarr - Episode Grabbed";
    pub(crate) const EPISODE_DOWNLOADED_BRANDED: &str = "Sonarr - Episode Downloaded";
    pub(crate) const IMPORT_COMPLETE_BRANDED: &str = "Sonarr - Import Complete";
    pub(crate) const EPISODE_DELETED_BRANDED: &str = "Sonarr - Episode Deleted";
    pub(crate) const SERIES_ADDED_BRANDED: &str = "Sonarr - Series Added";
    pub(crate) const SERIES_DELETED_BRANDED: &str = "Sonarr - Series Deleted";
    pub(crate) const HEALTH_ISSUE_BRANDED: &str = "Sonarr - Health Check Failure";
    pub(crate) const HEALTH_RESTORED_BRANDED: &str = "Sonarr - Health Check Restored";
    pub(crate) const APPLICATION_UPDATE_BRANDED: &str = "Sonarr - Application Updated";
    pub(crate) const MANUAL_INTERACTION_REQUIRED_BRANDED: &str = "Sonarr - Manual Interaction";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert!(is_valid_host("localhost"));
        assert!(is_valid_host("192.168.1.2"));
        assert!(is_valid_host("::1"));
        assert!(is_valid_host("[::1]"));
        assert!(!is_valid_host("http://localhost"));
        assert!(!is_valid_host(""));
    }

    #[test]
    fn url_bases() {
        assert!(is_valid_url_base(""));
        assert!(is_valid_url_base("/jsonrpc"));
        assert!(!is_valid_url_base("http://host"));
        assert!(!is_valid_url_base("/https://host"));
    }

    #[test]
    fn base_urls() {
        assert_eq!(
            build_base_url(false, "::1", 8080, "jsonrpc"),
            "http://[::1]:8080/jsonrpc"
        );
        assert_eq!(build_base_url(true, "kodi", 443, ""), "https://kodi:443");
    }
}
