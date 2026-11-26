//! Static UI serving (upstream `StaticResourceController` + mappers).

mod api_frontend_support;

use api_frontend_support::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use pretty_assertions::assert_eq;
use sonarr_api::resources::AuthenticationType;

fn none_auth() -> sonarr_api::ApiConfig {
    sonarr_api::ApiConfig {
        authentication_method: AuthenticationType::None,
        ..config()
    }
}

#[tokio::test]
async fn index_is_served_for_spa_paths_without_cache() {
    let t = app(none_auth(), true).await;
    for path in [
        "/",
        "/series",
        "/series/the-office",
        "/settings/mediamanagement",
    ] {
        let r = send(&t.router, get(path)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.header("content-type"), Some("text/html"));
        assert_eq!(r.header("cache-control"), Some("no-cache, no-store"));
        assert_eq!(r.header("pragma"), Some("no-cache"));
        assert!(r.text().contains("window.Sonarr = { urlBase: '' }"));
    }
}

#[tokio::test]
async fn html_rewriting_adds_hashes_and_honours_no_hash() {
    let t = app(none_auth(), true).await;
    let html = send(&t.router, get("/")).await.text();
    // md5("body{}") = base64 without padding.
    assert!(html.contains(r#"href="/Content/styles.css?h="#), "{html}");
    assert!(html.contains(r#"href="/Content/manifest.json?h="#));
    // `data-no-hash` assets keep their URL (and the marker is consumed).
    assert!(html.contains(r#"<script src="/index-abc.js">"#), "{html}");
    assert!(html.contains(r#"href="/favicon.ico"/>"#), "{html}");
    let hash = html
        .split("styles.css?h=")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(!hash.ends_with('='));
    assert_eq!(hash.len(), 22);
}

#[tokio::test]
async fn url_base_is_written_into_html_and_manifest() {
    let mut c = none_auth();
    c.url_base = "/sonarr".into();
    c.instance_name = "Sonarr 4K".into();
    let t = app(c, true).await;
    let html = send(&t.router, get("/sonarr/")).await.text();
    assert!(html.contains("urlBase: '/sonarr'"), "{html}");
    assert!(html.contains(r#"href="/sonarr/Content/styles.css?h="#));
    assert!(html.contains(r#"src="/sonarr/index-abc.js""#));

    let m = send(&t.router, get("/sonarr/Content/manifest.json")).await;
    assert_eq!(m.status, StatusCode::OK);
    assert_eq!(m.header("content-type"), Some("application/json"));
    assert_eq!(m.text(), r#"{"name":"Sonarr 4K","start_url":"/sonarr/"}"#);
    let b = send(&t.router, get("/sonarr/content/browserconfig.xml")).await;
    assert_eq!(b.text(), r#"<browserconfig src="/sonarr/x.png"/>"#);
    assert_eq!(b.header("content-type"), Some("text/xml"));

    // Outside the URL base: redirected into it.
    let r = send(&t.router, get("/series")).await;
    assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(r.header("location"), Some("/sonarr/series"));
}

#[tokio::test]
async fn static_files_types_and_cache_headers() {
    let t = app(none_auth(), true).await;
    for (path, mime, body) in [
        ("/index-abc.js", "text/javascript", "console.log('app');"),
        ("/Content/styles.css", "text/css", "body{}"),
        ("/content/Images/logo.svg", "image/svg+xml", "<svg/>"),
        (
            "/robots.txt",
            "text/plain; charset=utf-8",
            "User-agent: *\nDisallow: /",
        ),
    ] {
        let r = send(&t.router, get(path)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.header("content-type"), Some(mime), "{path}");
        assert_eq!(r.text(), body, "{path}");
        assert_eq!(
            r.header("cache-control"),
            Some("max-age=31536000, public"),
            "{path}"
        );
    }
    // Debug builds serve the debug favicon, as upstream's `BuildInfo.IsDebug`.
    let fav = send(&t.router, get("/favicon.ico")).await;
    assert_eq!(fav.header("content-type"), Some("image/x-icon"));
    let expected = if config().is_debug {
        "debug-ico"
    } else {
        "ico"
    };
    assert_eq!(fav.text(), expected);

    // Missing files and unmapped extensions are bare 404s.
    for path in [
        "/missing.js",
        "/Content/nope.css",
        "/foo.txt",
        "/x.LICENSE.txt",
    ] {
        assert_eq!(
            send(&t.router, get(path)).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}

#[tokio::test]
async fn path_traversal_is_rejected() {
    let t = app(none_auth(), true).await;
    std::fs::write(t._dir.path().join("secret.css"), "secret").unwrap();
    for path in [
        "/Content/..%2f..%2fsecret.css",
        "/Content/%2e%2e/%2e%2e/secret.css",
        "/..%5csecret.css",
        "/Content/..%2F..%2Fsecret.css",
        "/%2e%2e/secret.css",
    ] {
        let r = send(&t.router, get(path)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
        assert!(!r.text().contains("secret"), "{path}");
    }
}

#[tokio::test]
async fn api_and_feed_paths_are_not_served_by_the_catch_all() {
    let t = app(none_auth(), true).await;
    for path in [
        "/api/v3/nope",
        "/api/nope",
        "/feed/v3/calendar.ics",
        "/API/v3/x",
    ] {
        let r = send(&t.router, get(path)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
        assert!(r.body.is_empty(), "{path}");
    }
    // Non-GET on a page path.
    let r = send(
        &t.router,
        Request::post("/series").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn missing_ui_gives_a_clear_plain_text_404() {
    let t = app(none_auth(), false).await;
    let r = send(&t.router, get("/")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
    assert!(r.text().contains("web UI is not installed"), "{}", r.text());
    assert!(r.text().contains("SONARR_UI_FOLDER"));
    // The API keeps working.
    let r = send(
        &t.router,
        Request::get("/api/v3/system/status")
            .header("X-Api-Key", KEY)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        send(&t.router, get("/index-abc.js")).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn forms_auth_protects_pages_but_not_login_assets() {
    let c = sonarr_api::ApiConfig {
        authentication_method: AuthenticationType::Forms,
        ..config()
    };
    let t = app(c, true).await;
    let r = send(&t.router, get("/series?x=1")).await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert_eq!(
        r.header("location"),
        Some("/login?returnUrl=%2Fseries%3Fx%3D1")
    );
    // Bundles outside /Content are under the UI policy too (as upstream).
    assert_eq!(
        send(&t.router, get("/index-abc.js")).await.status,
        StatusCode::FOUND
    );
    // XHR gets 401.
    let r = send(
        &t.router,
        Request::get("/")
            .header("X-Requested-With", "XMLHttpRequest")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // The login page and /Content are anonymous.
    let login = send(&t.router, get("/login")).await;
    assert_eq!(login.status, StatusCode::OK);
    assert_eq!(login.header("cache-control"), Some("no-cache, no-store"));
    assert!(login.text().contains(r#"data-theme="auto""#));
    assert!(login.text().contains(r#"src="/Content/Images/logo.svg?h="#));
    assert_eq!(send(&t.router, get("/Login")).await.status, StatusCode::OK);
    assert_eq!(
        send(&t.router, get("/Content/styles.css")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        send(&t.router, get("/CONTENT/styles.css")).await.status,
        StatusCode::OK
    );
}
