//! HTTP send / status helpers shared by the HTTP-based notifications
//! (upstream `HttpClient` / `HttpException` behaviour).
//!
//! Errors never carry the request URL: notification URLs often embed
//! tokens or webhook secrets.

use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::Serialize;

use crate::NotifyError;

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

/// Posts a JSON body (`Accept` / `Content-Type: application/json`) and maps
/// non-success statuses to [`NotifyError::HttpStatus`].
pub(crate) async fn post_json<T: Serialize + ?Sized>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
) -> Result<reqwest::Response, NotifyError> {
    let body = serde_json::to_vec(body).map_err(|e| NotifyError::Other(e.to_string()))?;
    let response = client
        .post(url)
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(transport)?;
    check_status(response).await
}

/// Turns a non-2xx response into [`NotifyError::HttpStatus`] carrying the
/// body.
pub(crate) async fn check_status(
    response: reqwest::Response,
) -> Result<reqwest::Response, NotifyError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = response.text().await.unwrap_or_default();
    Err(NotifyError::HttpStatus {
        status: status.as_u16(),
        message,
    })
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

/// Upstream `ToUrlHost`: brackets IPv6 addresses.
pub(crate) fn to_url_host(host: &str) -> String {
    if host.trim().is_empty()
        || !host.contains(':')
        || (host.starts_with('[') && host.ends_with(']'))
    {
        host.to_string()
    } else {
        format!("[{host}]")
    }
}

/// Upstream `HttpRequestBuilder.BuildBaseUrl`.
pub(crate) fn build_base_url(use_ssl: bool, host: &str, port: i32, url_base: &str) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let url_base = if !url_base.trim().is_empty() && !url_base.starts_with('/') {
        format!("/{url_base}")
    } else {
        url_base.to_string()
    };
    format!("{scheme}://{}:{port}{url_base}", to_url_host(host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_urls() {
        assert_eq!(
            build_base_url(false, "::1", 8080, "jsonrpc"),
            "http://[::1]:8080/jsonrpc"
        );
        assert_eq!(build_base_url(true, "kodi", 443, ""), "https://kodi:443");
    }

    #[test]
    fn failure_messages() {
        assert_eq!(
            http_failure_message("POST", 404),
            "HTTP request failed: [404:Not Found] [POST]"
        );
    }
}
