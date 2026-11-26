//! Textual URL combination, ported from upstream `HttpUri` (`base +
//! relative`). Kept textual (no normalisation or re-encoding) so feed URLs
//! come out exactly as upstream produces them.

use std::sync::LazyLock;

use regex::Regex;

use super::RssError;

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
    fn parse(uri: &str) -> Result<HttpUri, RssError> {
        let caps = URI
            .captures(uri)
            .ok_or_else(|| RssError::InvalidUrl("url didn't match expected pattern".into()))?;
        let group = |name: &str| caps.name(name).map(|m| m.as_str().to_string());
        let scheme = group("scheme");
        let host = group("host");
        let path = group("path");
        if scheme.is_some() && host.is_none() && path.is_some() {
            return Err(RssError::InvalidUrl(
                "url didn't match expected pattern".into(),
            ));
        }
        let port = match group("port") {
            Some(p) => Some(
                p.parse::<u32>()
                    .map_err(|_| RssError::InvalidUrl("invalid port".into()))?,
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
pub fn combine_url(base: &str, relative: &str) -> Result<String, RssError> {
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
}
