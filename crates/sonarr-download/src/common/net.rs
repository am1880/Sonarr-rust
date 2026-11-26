//! Host / URL helpers (upstream `HttpRequestBuilder.BuildBaseUrl`,
//! `HttpUri.CombinePath`, `StringExtensions.IsLocalhostAddress`,
//! `ToUrlHost`) and transport-error mapping.

use std::net::IpAddr;

use crate::DownloadClientError;

/// Upstream `StringExtensions.ToUrlHost`: brackets bare IPv6 addresses.
pub fn to_url_host(host: &str) -> String {
    let host = host.trim();
    if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// Upstream `StringExtensions.FromUrlHost`: strips IPv6 brackets.
pub fn from_url_host(host: &str) -> &str {
    let host = host.trim();
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// Upstream `HttpRequestBuilder.BuildBaseUrl`: `scheme://host:port[/urlBase]`
/// (the URL base gets a leading `/` when it lacks one; it is otherwise kept
/// as given, trailing slash included).
pub fn build_base_url(use_ssl: bool, host: &str, port: u16, url_base: Option<&str>) -> String {
    let scheme = if use_ssl { "https" } else { "http" };
    let url_base = match url_base.map(str::trim) {
        Some(base) if !base.is_empty() && !base.starts_with('/') => format!("/{base}"),
        Some(base) => base.to_string(),
        None => String::new(),
    };
    format!("{scheme}://{}:{port}{url_base}", to_url_host(host))
}

/// Upstream `HttpUri.CombinePath`: joins two URL paths with exactly one `/`.
pub fn combine_url_path(base: &str, relative: &str) -> String {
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

/// Upstream `StringExtensions.IsLocalhostAddress`.
pub fn is_localhost(host: &str) -> bool {
    let host = from_url_host(host);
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

/// `Some(value)` when the value is not null or whitespace (upstream
/// `IsNotNullOrWhiteSpace`).
pub fn non_blank(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

/// Maps a transport error from a request to the download client: connection
/// failures and timeouts become [`DownloadClientError::Unavailable`]
/// (upstream `DownloadClientUnavailableException`), anything else stays an
/// HTTP error. The URL is stripped: it may carry an API key or credentials.
pub fn map_http_error(client_name: &str, err: reqwest::Error) -> DownloadClientError {
    let err = err.without_url();
    if err.is_connect() || err.is_timeout() {
        DownloadClientError::Unavailable(format!(
            "Unable to connect to {client_name}, please check your settings ({err})"
        ))
    } else {
        DownloadClientError::Http(err)
    }
}

/// Maps any transport error to [`DownloadClientError::Unavailable`], the
/// way upstream proxies wrap a `WebException`.
pub fn unavailable(client_name: &str, err: reqwest::Error) -> DownloadClientError {
    DownloadClientError::Unavailable(format!(
        "Unable to connect to {client_name}, please check your settings ({})",
        err.without_url()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            build_base_url(false, "h", 1, Some("/base/")),
            "http://h:1/base/"
        );
        assert_eq!(build_base_url(false, "h", 1, Some("  ")), "http://h:1");
        assert_eq!(
            build_base_url(false, "[::1]", 1, None),
            "http://[::1]:1"
        );
    }

    #[test]
    fn combines_url_paths() {
        assert_eq!(
            combine_url_path("http://h:1/base/", "/api"),
            "http://h:1/base/api"
        );
        assert_eq!(combine_url_path("http://h:1", ""), "http://h:1");
        assert_eq!(combine_url_path("", "rpc"), "rpc");
    }

    #[test]
    fn detects_localhost() {
        assert!(is_localhost("localhost"));
        assert!(is_localhost("LocalHost"));
        assert!(is_localhost("127.0.0.1"));
        assert!(is_localhost("127.0.0.2"));
        assert!(is_localhost("::1"));
        assert!(is_localhost("[::1]"));
        assert!(!is_localhost("192.168.1.2"));
        assert!(!is_localhost(""));
        assert!(!is_localhost("  "));
    }

    #[test]
    fn non_blank_filters_whitespace() {
        assert_eq!(non_blank(&Some("a".into())), Some("a"));
        assert_eq!(non_blank(&Some(" ".into())), None);
        assert_eq!(non_blank(&None), None);
    }
}
