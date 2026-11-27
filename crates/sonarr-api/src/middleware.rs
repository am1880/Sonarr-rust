//! Request pipeline matching upstream `Startup.Configure`:
//! forwarded headers → URL base (`UsePathBase` + `UrlBaseMiddleware`) →
//! `StartingUpMiddleware` → `VersionMiddleware` (`X-Application-Version`)
//! → `CacheHeaderMiddleware` / `IfModifiedMiddleware`.
//!
//! ASP.NET routing is case-insensitive and ignores a trailing slash; the
//! router here registers lowercase routes, so API paths are lowercased
//! (and a trailing slash dropped) before routing. Handlers that need a
//! path segment in its original case read [`RequestContext::path`].

use std::net::SocketAddr;
use std::time::Instant;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::net::ClientInfo;
use crate::state::AppState;

/// Per-request facts computed before routing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestContext {
    /// The matched URL base (`Request.PathBase`), `""` when none.
    pub path_base: String,
    /// Path after the URL base, in its original case (`Request.Path`).
    pub path: String,
    /// The raw query string, without `?`.
    pub query: Option<String>,
    /// A URL base is configured but the request is outside it; upstream
    /// answers 307 to `{urlBase}{path}{query}` after authorization.
    pub outside_url_base: bool,
    /// `Request.IsApiRequest()`: the path starts with the `/api` segment.
    pub is_api: bool,
}

impl RequestContext {
    /// `{path}{?query}` as upstream concatenates them.
    pub fn path_and_query(&self) -> String {
        match &self.query {
            Some(q) if !q.is_empty() => format!("{}?{q}", self.path),
            _ => self.path.clone(),
        }
    }
}

/// `PathString.StartsWithSegments(prefix, OrdinalIgnoreCase)`; returns the
/// remainder.
pub fn strip_segments<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if path.len() < prefix.len() || !path.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, rest) = path.split_at(prefix.len());
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The outermost middleware: resolves the client, applies the URL base,
/// normalises API paths for routing and adds upstream's response headers.
pub async fn prepare_request(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let config = state.config();

    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr);
    let mut client = ClientInfo::resolve(peer, req.headers(), &config.trusted_networks);
    // The TLS listener tags its requests; a forwarded scheme still wins.
    let over_tls =
        req.extensions().get::<axum::http::uri::Scheme>() == Some(&axum::http::uri::Scheme::HTTPS);
    if over_tls && !req.headers().contains_key("x-forwarded-proto") {
        client.scheme = "https".to_string();
    }

    let original_path = req.uri().path().to_string();
    let query = req.uri().query().map(str::to_string);
    let (path_base, path, outside_url_base) = if config.url_base.is_empty() {
        (String::new(), original_path.clone(), false)
    } else {
        match strip_segments(&original_path, &config.url_base) {
            Some(rest) => (
                original_path[..config.url_base.len()].to_string(),
                if rest.is_empty() {
                    "/".to_string()
                } else {
                    rest.to_string()
                },
                false,
            ),
            None => (String::new(), original_path.clone(), true),
        }
    };
    let is_api = strip_segments(&path, "/api").is_some();

    let mut routed = if is_api {
        path.to_ascii_lowercase()
    } else {
        path.clone()
    };
    if is_api && routed.len() > 1 && routed.ends_with('/') {
        routed.pop();
    }
    if req.method() == Method::PUT && is_put_by_id_base(&routed) {
        // `[RestPutById]` is `{id:int?}`: without a route id the resource id
        // comes from the body (the UI saves settings with `PUT /config/host`).
        let (parts, body) = req.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, PUT_BODY_LIMIT).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let id = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.get("id").and_then(serde_json::Value::as_i64))
            .unwrap_or(0);
        routed = format!("{routed}/{id}");
        req = Request::from_parts(parts, axum::body::Body::from(bytes));
    }
    if let Some(uri) = rebuild_uri(req.uri(), &routed) {
        *req.uri_mut() = uri;
    }

    let ctx = RequestContext {
        path_base,
        path,
        query,
        outside_url_base,
        is_api,
    };
    let method = req.method().clone();
    let cacheable = is_cacheable(&ctx, config.is_production);
    req.extensions_mut().insert(client);
    req.extensions_mut().insert(ctx.clone());

    tracing::trace!("Req: [{method}] {}", ctx.path);

    let mut res = if state.is_starting() {
        starting_up_response(ctx.is_api)
    } else if cacheable && req.headers().contains_key("IfModifiedSince") {
        // Upstream checks the (misspelt) `IfModifiedSince` header literally.
        not_modified(&ctx, &config.build_time)
    } else {
        next.run(req).await
    };

    let headers = res.headers_mut();
    if ctx.is_api {
        if let Ok(v) = HeaderValue::from_str(&config.version) {
            headers.insert("X-Application-Version", v);
        }
    }
    // Upstream sets these before the handler runs, so a handler's own
    // cache headers (e.g. `DisableCache()` for HTML pages) win.
    if method != Method::OPTIONS && !headers.contains_key(header::CACHE_CONTROL) {
        if cacheable {
            enable_cache(headers, &config.build_time);
        } else {
            disable_cache(headers);
        }
    }

    if ctx.is_api {
        tracing::debug!(
            "[{method}] {}: {} ({} ms)",
            ctx.path,
            res.status().as_u16(),
            started.elapsed().as_millis()
        );
    }
    res
}

/// Bodies buffered for an id-less `PUT` (ASP.NET's default request limit).
const PUT_BODY_LIMIT: usize = 30_000_000;

/// API resources whose update is `[RestPutById]` (`PUT {base}/{id:int?}`).
const PUT_BY_ID_BASES: &[&str] = &[
    "autotagging",
    "config/downloadclient",
    "config/host",
    "config/importlist",
    "config/indexer",
    "config/mediamanagement",
    "config/naming",
    "config/ui",
    "customfilter",
    "customformat",
    "delayprofile",
    "downloadclient",
    "episode",
    "episodefile",
    "importlist",
    "importlistexclusion",
    "indexer",
    "metadata",
    "notification",
    "qualitydefinition",
    "qualityprofile",
    "releaseprofile",
    "remotepathmapping",
    "series",
    "tag",
];

/// `routed` is the lowercased path with no trailing slash.
fn is_put_by_id_base(routed: &str) -> bool {
    routed
        .strip_prefix("/api/v3/")
        .is_some_and(|rest| PUT_BY_ID_BASES.contains(&rest))
}

fn rebuild_uri(uri: &Uri, path: &str) -> Option<Uri> {
    let pq = match uri.query() {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(pq.parse().ok()?);
    Uri::from_parts(parts).ok()
}

fn starting_up_response(is_api: bool) -> Response {
    const MESSAGE: &str = "Sonarr is starting up, please try again later";
    if is_api {
        let body = serde_json::json!({ "errorMessage": MESSAGE }).to_string();
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response()
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain")],
            MESSAGE,
        )
            .into_response()
    }
}

fn not_modified(ctx: &RequestContext, build_time: &chrono::DateTime<chrono::Utc>) -> Response {
    let mime = mime_for_path(&ctx.path);
    let mut res = (StatusCode::NOT_MODIFIED, [(header::CONTENT_TYPE, mime)]).into_response();
    enable_cache(res.headers_mut(), build_time);
    res
}

fn mime_for_path(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain",
        Some("xml") => "text/xml",
        Some("map") => "application/json",
        _ => "application/octet-stream",
    }
}

/// `CacheableSpecification.IsCacheable`.
pub fn is_cacheable(ctx: &RequestContext, is_production: bool) -> bool {
    if !is_production {
        return false;
    }
    let query = crate::query::QueryParams::parse(ctx.query.as_deref());
    if query.contains("h") {
        return true;
    }
    let path = ctx.path.as_str();
    let starts = |p: &str| strip_segments(path, p).is_some();
    if starts("/api")
        || starts("/signalr")
        || starts("/login")
        || starts("/logout")
        || starts("/loggedout")
        || starts("/reset-password")
        || starts("/MediaCover")
    {
        return false;
    }
    if path.ends_with("/index.js") || path.ends_with("/initialize.json") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("/feed") {
        return false;
    }
    if (lower.starts_with("/logfile") || lower.starts_with("/updatelogfile"))
        && lower.ends_with(".txt")
    {
        return false;
    }
    true
}

/// `HeaderDictionary.DisableCache()`.
pub fn disable_cache(headers: &mut HeaderMap) {
    headers.remove(header::LAST_MODIFIED);
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store"),
    );
    headers.insert(header::EXPIRES, HeaderValue::from_static("-1"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
}

/// `HeaderDictionary.EnableCache()`: one year, `Last-Modified` = build time.
pub fn enable_cache(headers: &mut HeaderMap, build_time: &chrono::DateTime<chrono::Utc>) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("max-age=31536000, public"),
    );
    let rfc1123 = build_time.format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    if let Ok(v) = HeaderValue::from_str(&rfc1123) {
        headers.insert(header::LAST_MODIFIED, v);
    }
}

/// Route-layer middleware: upstream's `UrlBaseMiddleware`, which runs
/// after authorization and redirects requests made outside the URL base.
pub async fn redirect_outside_url_base(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    match req.extensions().get::<RequestContext>() {
        Some(ctx) if ctx.outside_url_base => {
            let location = format!("{}{}", state.config().url_base, ctx.path_and_query());
            url_base_redirect(&location)
        }
        _ => next.run(req).await,
    }
}

/// 307 with a `Location` header.
pub fn url_base_redirect(location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(v) => {
            let mut res = StatusCode::TEMPORARY_REDIRECT.into_response();
            res.headers_mut().insert(header::LOCATION, v);
            res
        }
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(path: &str, query: Option<&str>) -> RequestContext {
        RequestContext {
            path_base: String::new(),
            path: path.into(),
            query: query.map(str::to_string),
            outside_url_base: false,
            is_api: strip_segments(path, "/api").is_some(),
        }
    }

    #[test]
    fn segments() {
        assert_eq!(strip_segments("/sonarr/api", "/sonarr"), Some("/api"));
        assert_eq!(strip_segments("/SONARR", "/sonarr"), Some(""));
        assert_eq!(strip_segments("/sonarrx/api", "/sonarr"), None);
        assert_eq!(strip_segments("/api", "/api"), Some(""));
        assert_eq!(strip_segments("/apis", "/api"), None);
    }

    // Port of upstream `CacheableSpecificationFixture`.
    #[test]
    fn cacheable_paths() {
        for (path, query, expected) in [
            ("/api/v3/series", None, false),
            ("/signalr/messages", None, false),
            ("/login", None, false),
            ("/MediaCover/1/poster.jpg", None, false),
            ("/MediaCover/1/poster.jpg", Some("h=abc"), true),
            ("/initialize.json", None, false),
            ("/index.js", None, false),
            ("/feed/v3/calendar/sonarr.ics", None, false),
            ("/logfile/sonarr.txt", None, false),
            ("/Content/styles.css", None, true),
            ("/", None, true),
        ] {
            assert_eq!(
                is_cacheable(&ctx(path, query), true),
                expected,
                "{path} {query:?}"
            );
        }
        assert!(!is_cacheable(&ctx("/Content/styles.css", None), false));
    }
}
