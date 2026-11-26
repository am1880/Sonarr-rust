//! URL helpers: textual URL combination ported from upstream `HttpUri`
//! (`base + relative`, `CombinePath`, `AddQueryParam`) and .NET's
//! `Uri.EscapeDataString`. Kept textual (no normalisation or re-encoding) so
//! URLs come out exactly as upstream produces them.

use std::sync::LazyLock;

use regex::Regex;

use crate::IndexerError;

static URI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:(?<scheme>[a-z]+):)?(?://(?<host>[-_A-Z0-9.]+|\[[A-F0-9:.]+\])(?::(?<port>[0-9]{1,5}))?)?(?<path>(?:(?:^|/+)[^/?#\r\n]+)+/*|/+)?(?:\?(?<query>[^#\r\n]*))?(?:\#(?<fragment>.*))?$",
    )
    .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HttpUri {
    full: String,
    scheme: String,
    host: String,
    port: Option<u32>,
    path: String,
    query: String,
    fragment: String,
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

impl HttpUri {
    fn parse(uri: &str) -> Result<HttpUri, IndexerError> {
        let caps = URI
            .captures(uri)
            .ok_or_else(|| IndexerError::Other("url didn't match expected pattern".into()))?;
        let group = |name: &str| caps.name(name).map(|m| m.as_str().to_string());
        let scheme = group("scheme");
        let host = group("host");
        let path = group("path");
        if scheme.is_some() && host.is_none() && path.is_some() {
            return Err(IndexerError::Other(
                "url didn't match expected pattern".into(),
            ));
        }
        let port = match group("port") {
            Some(p) => Some(
                p.parse::<u32>()
                    .map_err(|_| IndexerError::Other("invalid port".into()))?,
            ),
            None => None,
        };
        Ok(HttpUri {
            full: uri.to_string(),
            scheme: scheme.unwrap_or_default(),
            host: host.unwrap_or_default(),
            port,
            path: path.unwrap_or_default(),
            query: group("query").unwrap_or_default(),
            fragment: group("fragment").unwrap_or_default(),
        })
    }

    fn build(
        scheme: &str,
        host: &str,
        port: Option<u32>,
        path: &str,
        query: &str,
        fragment: &str,
    ) -> String {
        let mut b = String::new();
        if !blank(scheme) {
            b.push_str(scheme);
            b.push(':');
        }
        if !blank(host) {
            b.push_str("//");
            b.push_str(host);
            if let Some(port) = port {
                b.push(':');
                b.push_str(&port.to_string());
            }
        }
        if !blank(path) {
            if !blank(host) || path.starts_with('/') {
                b.push('/');
            }
            b.push_str(path.trim_start_matches('/'));
        }
        if !blank(query) {
            b.push('?');
            b.push_str(query);
        }
        if !blank(fragment) {
            b.push('#');
            b.push_str(fragment);
        }
        b
    }
}

fn combine_relative_path(base: &str, relative: &str) -> String {
    if blank(relative) {
        return base.to_string();
    }
    if relative.starts_with('/') {
        return relative.to_string();
    }
    match base.rfind('/') {
        Some(i) => format!("{}/{}", &base[..i], relative),
        None => relative.to_string(),
    }
}

/// Resolves `relative` against `base` the way upstream `HttpUri + HttpUri`
/// does: absolute URLs (anything with a scheme, e.g. `magnet:`) are
/// returned unchanged.
pub fn combine_url(base: &str, relative: &str) -> Result<String, IndexerError> {
    let base = HttpUri::parse(base)?;
    let rel = HttpUri::parse(relative)?;

    if !blank(&rel.scheme) {
        return Ok(rel.full);
    }
    if !blank(&rel.host) {
        return Ok(HttpUri::build(
            &base.scheme,
            &rel.host,
            rel.port,
            &rel.path,
            &rel.query,
            &rel.fragment,
        ));
    }
    if !blank(&rel.path) {
        return Ok(HttpUri::build(
            &base.scheme,
            &base.host,
            base.port,
            &combine_relative_path(&base.path, &rel.path),
            &rel.query,
            &rel.fragment,
        ));
    }
    Ok(HttpUri::build(
        &base.scheme,
        &base.host,
        base.port,
        &base.path,
        &rel.query,
        &rel.fragment,
    ))
}

/// .NET `Uri.EscapeDataString`: percent-encodes everything except RFC 3986
/// unreserved characters.
pub fn escape_data_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Upstream `HttpUri.CombinePath(base, path).AddQueryParam(..)...`: joins
/// `path` to `base_url` with exactly one `/` and appends the escaped query
/// parameters.
pub fn build_url(base_url: &str, path: &str, query: &[(&str, &str)]) -> String {
    let mut url = if path.trim().is_empty() {
        base_url.to_string()
    } else {
        format!(
            "{}/{}",
            base_url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    };
    let mut sep = if url.contains('?') { '&' } else { '?' };
    for (k, v) in query {
        url.push(sep);
        url.push_str(&escape_data_string(k));
        url.push('=');
        url.push_str(&escape_data_string(v));
        sep = '&';
    }
    url
}

static HAS_SCHEME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z][A-Za-z0-9+.\-]*:")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Whether `value` starts with a URI scheme (`http:`, `magnet:`, ...).
pub fn has_scheme(value: &str) -> bool {
    HAS_SCHEME.is_match(value)
}

/// Approximates .NET's `Uri.IsWellFormedUriString(url, UriKind.Absolute)`.
pub fn is_well_formed_absolute_uri(value: &str) -> bool {
    !value.is_empty() && !value.contains(' ') && has_scheme(value) && url::Url::parse(value).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_like_upstream() {
        let base = "http://my.indexer.com/api?q=My+Favourite+Show";
        assert_eq!(
            combine_url(base, "details/123#comments").unwrap(),
            "http://my.indexer.com/details/123#comments"
        );
        assert_eq!(
            combine_url(base, "getnzb/123.nzb&i=782&r=123").unwrap(),
            "http://my.indexer.com/getnzb/123.nzb&i=782&r=123"
        );
        assert_eq!(
            combine_url(base, "/x/y?z=1").unwrap(),
            "http://my.indexer.com/x/y?z=1"
        );
        assert_eq!(
            combine_url(base, "//cdn.example.com/a").unwrap(),
            "http://cdn.example.com/a"
        );
        let magnet = "magnet:?xt=urn:btih:ABC&tr=udp://tracker:6969/announce";
        assert_eq!(combine_url(base, magnet).unwrap(), magnet);
        let abs = "https://other.org/t/[VTV]-(x).torrent?title=a b";
        assert_eq!(combine_url(base, abs).unwrap(), abs);
        assert_eq!(
            combine_url("http://host:8080/a/b", "c").unwrap(),
            "http://host:8080/a/c"
        );
    }

    #[test]
    fn escapes_like_dotnet() {
        assert_eq!(escape_data_string("Series Title"), "Series%20Title");
        assert_eq!(escape_data_string("a&b=c/d~e"), "a%26b%3Dc%2Fd~e");
        assert_eq!(escape_data_string("é"), "%C3%A9");
    }

    #[test]
    fn builds_urls() {
        assert_eq!(
            build_url("https://hdbits.org/", "/details.php", &[("id", "1")]),
            "https://hdbits.org/details.php?id=1"
        );
        assert_eq!(
            build_url(
                "https://filelist.io",
                "download.php",
                &[("id", "1"), ("passkey", "a b")]
            ),
            "https://filelist.io/download.php?id=1&passkey=a%20b"
        );
    }

    #[test]
    fn well_formed_uris() {
        assert!(is_well_formed_absolute_uri("http://x/a.torrent"));
        assert!(is_well_formed_absolute_uri("magnet:?xt=urn:btih:abc"));
        assert!(!is_well_formed_absolute_uri("/relative"));
        assert!(!is_well_formed_absolute_uri("http://x/a b"));
    }
}
