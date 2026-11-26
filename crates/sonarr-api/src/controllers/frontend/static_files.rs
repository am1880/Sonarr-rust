//! Static UI serving: upstream v4 `Sonarr.Http/Frontend/StaticResourceController`
//! and its `IMapHttpRequestsToDisk` mappers (`IndexHtmlMapper`,
//! `LoginHtmlMapper`, `StaticResourceMapper`, `FaviconMapper`,
//! `RobotsTxtMapper`, `ManifestMapper`, `BrowserConfig`) with
//! `HtmlMapperBase` / `UrlBaseReplacementResourceMapperBase` rewriting and
//! `CacheBreakerProvider` hashes. Media covers, log files and backups are
//! served by their own controllers.

use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use md5::{Digest, Md5};
use regex::Regex;

use super::context::Frontend;
use crate::config::ApiConfig;
use crate::middleware::disable_cache;

/// The disk mappers, in the order they are tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapper {
    Login,
    Index,
    Static,
    Favicon,
    Robots,
    Manifest,
    BrowserConfig,
}

const MAPPERS: [Mapper; 7] = [
    Mapper::Login,
    Mapper::Index,
    Mapper::Static,
    Mapper::Favicon,
    Mapper::Robots,
    Mapper::Manifest,
    Mapper::BrowserConfig,
];

impl Mapper {
    /// `CanHandle(resourceUrl)` of each upstream mapper.
    pub fn can_handle(self, url: &str) -> bool {
        let lower = url.to_lowercase();
        match self {
            Mapper::Login => url.starts_with("/login"),
            Mapper::Index => {
                !lower.starts_with("/content")
                    && !lower.starts_with("/mediacover")
                    && !lower.contains('.')
                    && !lower.starts_with("/login")
            }
            Mapper::Static => {
                if lower.starts_with("/content/manifest")
                    || lower.starts_with("/content/browserconfig")
                {
                    return false;
                }
                lower.starts_with("/content")
                    || lower.ends_with(".js")
                    || lower.ends_with(".map")
                    || lower.ends_with(".css")
                    || (lower.ends_with(".ico") && lower != "/favicon.ico")
                    || lower.ends_with(".swf")
                    || lower.ends_with("oauth.html")
            }
            Mapper::Favicon => url == "/favicon.ico",
            Mapper::Robots => url == "/robots.txt",
            Mapper::Manifest => url.starts_with("/Content/manifest"),
            Mapper::BrowserConfig => url.starts_with("/Content/browserconfig"),
        }
    }

    /// `MapPath`, relative to the UI folder.
    fn relative_path(self, url: &str, is_debug: bool) -> String {
        match self {
            Mapper::Login => "login.html".into(),
            Mapper::Index => "index.html".into(),
            Mapper::Static => url.trim_matches('/').to_string(),
            Mapper::Favicon => format!(
                "Content/Images/Icons/{}",
                if is_debug {
                    "favicon-debug.ico"
                } else {
                    "favicon.ico"
                }
            ),
            Mapper::Robots => "Content/robots.txt".into(),
            Mapper::Manifest => "Content/manifest.json".into(),
            Mapper::BrowserConfig => "Content/browserconfig.xml".into(),
        }
    }

    /// `Map`: the file under `folder`, or `None` when it would escape it.
    pub fn map(self, folder: &Path, url: &str, is_debug: bool) -> Option<PathBuf> {
        join_within(folder, &self.relative_path(url, is_debug))
    }
}

/// The mapper for `url` (upstream's `SingleOrDefault(m => m.CanHandle)`;
/// the mappers do not overlap except for odd paths such as `/login.js`,
/// where the first wins).
pub fn select(url: &str) -> Option<Mapper> {
    MAPPERS.into_iter().find(|m| m.can_handle(url))
}

/// `Path.GetFullPath(Path.Combine(folder, rel))` must stay inside `folder`.
pub fn join_within(folder: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = folder.to_path_buf();
    let mut depth = 0usize;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(c) => {
                out.push(c);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (depth > 0).then_some(out)
}

/// `StaticResourceController.InvalidPathRegex`:
/// `([\/\\]|%2f|%5c)\.\.|\.\.([\/\\]|%2f|%5c)`, case-insensitive.
pub fn is_invalid_path(path: &str) -> bool {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)([/\\]|%2f|%5c)\.\.|\.\.([/\\]|%2f|%5c)").ok())
        .as_ref()
        .is_none_or(|re| re.is_match(path))
}

/// Percent-decodes a path the way route values are decoded (`%2F` too).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// ASP.NET `FileExtensionContentTypeProvider` for the files the UI ships.
pub fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("html" | "htm") => "text/html",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("xml") => "text/xml",
        Some("txt") => "text/plain; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("webp") => "image/webp",
        Some("woff") => "application/font-woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "application/x-font-ttf",
        Some("otf") => "font/otf",
        Some("eot") => "application/vnd.ms-fontobject",
        Some("swf") => "application/x-shockwave-flash",
        _ => "application/octet-stream",
    }
}

fn html_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:(?P<attribute>href|src)=")(?P<path>.*?(?P<extension>css|js|png|ico|ics|svg|json))(?:")(?:\s(?P<nohash>data-no-hash))?"#,
        )
        .ok()
    })
    .as_ref()
}

/// .NET `DateTime.UtcNow.Ticks`.
fn dotnet_ticks() -> i64 {
    let now = chrono::Utc::now();
    now.timestamp_micros() * 10 + 621_355_968_000_000_000
}

/// `CacheBreakerProvider.AddCacheBreakerToPath`.
pub async fn add_cache_breaker(folder: &Path, url: &str, config: &ApiConfig) -> String {
    if url.ends_with(".ics") || url.ends_with("main") {
        return url.to_string();
    }
    if !config.is_production {
        return format!("{url}?t={}", dotnet_ticks());
    }
    let Some(file) = select(url).and_then(|m| m.map(folder, url, config.is_debug)) else {
        return url.to_string();
    };
    match tokio::fs::read(&file).await {
        Ok(bytes) => {
            let hash = STANDARD.encode(Md5::digest(&bytes));
            format!("{url}?h={}", hash.trim_matches('='))
        }
        Err(_) => url.to_string(),
    }
}

/// `HtmlMapperBase.GetHtmlText`: prefixes the URL base to every
/// `href`/`src` asset (adding cache breakers unless `data-no-hash`) and
/// replaces `__URL_BASE__`.
pub async fn rewrite_html(text: &str, folder: &Path, config: &ApiConfig) -> String {
    let url_base = &config.url_base;
    let Some(re) = html_regex() else {
        return text.replace("__URL_BASE__", url_base);
    };
    let mut out = String::with_capacity(text.len() + 256);
    let mut last = 0;
    for caps in re.captures_iter(text) {
        let (Some(whole), Some(attr), Some(path)) =
            (caps.get(0), caps.name("attribute"), caps.name("path"))
        else {
            continue;
        };
        let url = if caps.name("nohash").is_some() {
            path.as_str().to_string()
        } else {
            add_cache_breaker(folder, path.as_str(), config).await
        };
        out.push_str(&text[last..whole.start()]);
        out.push_str(&format!("{}=\"{url_base}{url}\"", attr.as_str()));
        last = whole.end();
    }
    out.push_str(&text[last..]);
    out.replace("__URL_BASE__", url_base)
}

/// The UI-not-installed answer for page requests.
fn ui_missing(folder: Option<&Path>) -> Response {
    let where_ = folder
        .map(|f| format!(" (looked in {})", f.display()))
        .unwrap_or_default();
    let body = format!(
        "Sonarr web UI is not installed{where_}.\n\n\
         The API is available under /api/v3. To serve the UI, put the built \
         frontend bundle in a folder named UI next to the sonarr binary, or \
         set SONARR_UI_FOLDER to its path (see frontend/README.md).\n"
    );
    let mut res = (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body,
    )
        .into_response();
    disable_cache(res.headers_mut());
    res
}

/// Generated text for a rewritten resource, cached in production.
async fn generated(
    frontend: &Frontend,
    mapper: Mapper,
    file: &Path,
    folder: &Path,
    config: &ApiConfig,
) -> Option<String> {
    let key = (file.to_path_buf(), config.url_base.clone());
    if config.is_production {
        let cached = match frontend.html_cache.lock() {
            Ok(c) => c.get(&key).cloned(),
            Err(p) => p.into_inner().get(&key).cloned(),
        };
        if let Some(text) = cached {
            return Some(text);
        }
    }
    let raw = tokio::fs::read_to_string(file).await.ok()?;
    let text = match mapper {
        Mapper::Index | Mapper::Login => rewrite_html(&raw, folder, config).await,
        Mapper::Manifest => raw
            .replace("__URL_BASE__", &config.url_base)
            .replace("__INSTANCE_NAME__", &config.instance_name),
        _ => raw.replace("__URL_BASE__", &config.url_base),
    };
    if config.is_production {
        match frontend.html_cache.lock() {
            Ok(mut c) => c.insert(key, text.clone()),
            Err(p) => p.into_inner().insert(key, text.clone()),
        };
    }
    Some(text)
}

/// `StaticResourceController.MapResource(path)`.
pub async fn map_resource(frontend: Option<&Frontend>, config: &ApiConfig, path: &str) -> Response {
    let path = format!("/{}", path.trim_start_matches('/'));
    let decoded = percent_decode(&path);
    if is_invalid_path(&path) || is_invalid_path(&decoded) || decoded.contains('\0') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(mapper) = select(&decoded) else {
        tracing::warn!(target: "sonarr::StaticResourceController", "Couldn't find handler for {decoded}");
        return StatusCode::NOT_FOUND.into_response();
    };
    let folder = frontend.and_then(Frontend::ui_folder);
    let is_page = matches!(mapper, Mapper::Index | Mapper::Login);
    let (Some(frontend), Some(folder)) = (frontend, folder) else {
        return if is_page {
            ui_missing(folder)
        } else {
            StatusCode::NOT_FOUND.into_response()
        };
    };
    let Some(file) = mapper.map(folder, &decoded, config.is_debug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let is_file = tokio::fs::metadata(&file)
        .await
        .map(|m| m.is_file())
        .unwrap_or(false);
    if !is_file {
        if is_page {
            return ui_missing(Some(folder));
        }
        tracing::warn!(target: "sonarr::StaticResourceMapper", "File {} not found", file.display());
        return StatusCode::NOT_FOUND.into_response();
    }

    let mime = content_type(&file);
    let body = match mapper {
        Mapper::Static | Mapper::Favicon | Mapper::Robots => match tokio::fs::read(&file).await {
            Ok(bytes) => Body::from(bytes),
            Err(_) => return StatusCode::NOT_FOUND.into_response(),
        },
        _ => match generated(frontend, mapper, &file, folder, config).await {
            Some(mut text) => {
                if mapper == Mapper::Login {
                    text = text.replace("_THEME_", &config.theme);
                }
                Body::from(text)
            }
            None => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    let mut res = Response::new(body);
    res.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if mime == "text/html" {
        disable_cache(res.headers_mut());
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapper_selection() {
        assert_eq!(select("/"), Some(Mapper::Index));
        assert_eq!(select("/series/the-office"), Some(Mapper::Index));
        assert_eq!(select("/login"), Some(Mapper::Login));
        assert_eq!(select("/index-abc.js"), Some(Mapper::Static));
        assert_eq!(select("/Content/styles.css"), Some(Mapper::Static));
        assert_eq!(select("/Content/Images/logo.svg"), Some(Mapper::Static));
        assert_eq!(select("/Content/manifest.json"), Some(Mapper::Manifest));
        assert_eq!(
            select("/Content/browserconfig.xml"),
            Some(Mapper::BrowserConfig)
        );
        assert_eq!(select("/favicon.ico"), Some(Mapper::Favicon));
        assert_eq!(select("/robots.txt"), Some(Mapper::Robots));
        assert_eq!(select("/MediaCover/1/poster.jpg"), None);
        assert_eq!(select("/foo.txt"), None);
        assert_eq!(select("/931-x.js.LICENSE.txt"), None);
    }

    #[test]
    fn traversal() {
        for p in [
            "/../etc/passwd",
            "/Content/..%2f..%2fetc",
            "/a%5C..",
            "/a\\..\\b",
        ] {
            assert!(is_invalid_path(p), "{p}");
        }
        assert!(!is_invalid_path("/Content/a..b.css"));
        let root = Path::new("/ui");
        assert_eq!(join_within(root, "a/../b"), Some(PathBuf::from("/ui/b")));
        assert_eq!(join_within(root, "../x"), None);
        assert_eq!(join_within(root, "a/../../x"), None);
        assert_eq!(join_within(root, ""), None);
        assert_eq!(percent_decode("/a%20b%2F..%zz"), "/a b/..%zz");
    }

    #[test]
    fn mime_types() {
        assert_eq!(content_type(Path::new("a.js")), "text/javascript");
        assert_eq!(content_type(Path::new("a.map")), "application/octet-stream");
        assert_eq!(content_type(Path::new("a.HTML")), "text/html");
        assert_eq!(
            content_type(Path::new("robots.txt")),
            "text/plain; charset=utf-8"
        );
    }
}
