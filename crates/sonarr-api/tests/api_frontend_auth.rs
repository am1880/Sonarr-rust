//! Forms login / logout and session cookies (upstream v4
//! `AuthenticationController`, cookie options of `AddAppAuthentication`).

mod api_frontend_support;

use api_frontend_support::*;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use pretty_assertions::assert_eq;
use sonarr_api::resources::AuthenticationType;
use sonarr_core::services::auth::{SessionTicket, UserService};

fn forms(url_base: &str) -> sonarr_api::ApiConfig {
    sonarr_api::ApiConfig {
        authentication_method: AuthenticationType::Forms,
        url_base: url_base.into(),
        ..config()
    }
}

fn login(uri: &str, form: &str) -> Request<Body> {
    Request::post(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(form.to_string()))
        .unwrap()
}

fn with_cookie(uri: &str, cookie: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn cookie_pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_string()
}

async fn with_user(url_base: &str) -> TestApp {
    let t = app(forms(url_base), true).await;
    UserService::new(&t.db)
        .add("Admin", "s3cret")
        .await
        .unwrap();
    t
}

#[tokio::test]
async fn failed_login_redirects_back_with_login_failed() {
    let t = with_user("").await;
    let r = send(
        &t.router,
        login(
            "/login?returnUrl=/series",
            "username=admin&password=wrong&rememberMe=on",
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert_eq!(
        r.header("location"),
        Some("/login?returnUrl=%2Fseries&loginFailed=true")
    );
    assert!(r.set_cookies().is_empty());

    // Unknown user / empty fields fail the same way.
    for form in ["username=nobody&password=s3cret", "username=&password=", ""] {
        let r = send(&t.router, login("/login", form)).await;
        assert_eq!(
            r.header("location"),
            Some("/login?returnUrl=&loginFailed=true"),
            "{form}"
        );
    }
}

/// The sign-in page sends the password only; the single account's name
/// is filled in by the server.
#[tokio::test]
async fn login_with_the_password_only_uses_the_single_account() {
    let t = with_user("").await;
    for form in ["password=wrong", "username=&password=wrong", "password="] {
        let r = send(&t.router, login("/login", form)).await;
        assert_eq!(
            r.header("location"),
            Some("/login?returnUrl=&loginFailed=true"),
            "{form}"
        );
        assert!(r.set_cookies().is_empty(), "{form}");
    }
    for form in ["password=s3cret", "username=&password=s3cret"] {
        let r = send(&t.router, login("/login?returnUrl=%2Fseries", form)).await;
        assert_eq!(r.header("location"), Some("/series"), "{form}");
        assert_eq!(r.set_cookies().len(), 1, "{form}");
    }
    // A wrong username is still refused, as on upstream's page.
    let r = send(
        &t.router,
        login("/login", "username=nobody&password=s3cret"),
    )
    .await;
    assert_eq!(
        r.header("location"),
        Some("/login?returnUrl=&loginFailed=true")
    );
}

#[tokio::test]
async fn login_sets_cookie_and_grants_ui_access_until_logout() {
    let t = with_user("").await;
    assert_eq!(send(&t.router, get("/")).await.status, StatusCode::FOUND);

    let r = send(
        &t.router,
        login(
            "/login?returnUrl=%2Fseries",
            "username=ADMIN&password=s3cret",
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert_eq!(r.header("location"), Some("/series"));
    let cookies = r.set_cookies();
    assert_eq!(cookies.len(), 1);
    let set = &cookies[0];
    assert!(set.starts_with("SonarrAuth="), "{set}");
    assert!(set.ends_with("; path=/; samesite=lax; httponly"), "{set}");
    assert!(
        !set.contains("expires"),
        "not persistent without rememberMe: {set}"
    );

    let cookie = cookie_pair(set);
    let page = send(&t.router, with_cookie("/series", &cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page.header("content-type"), Some("text/html"));
    // initialize.json (UI policy) accepts the session too.
    let init = send(&t.router, with_cookie("/initialize.json", &cookie)).await;
    assert_eq!(init.status, StatusCode::OK);
    // A UI session does not grant API access.
    let api = send(&t.router, with_cookie("/api/v3/system/status", &cookie)).await;
    assert_eq!(api.status, StatusCode::UNAUTHORIZED);

    // Tampered or foreign cookies are rejected.
    let tampered = format!("{cookie}x");
    assert_eq!(
        send(&t.router, with_cookie("/", &tampered)).await.status,
        StatusCode::FOUND
    );
    assert_eq!(
        send(
            &t.router,
            with_cookie("/", "SonarrAuth=CfDJ8upstream-data-protection")
        )
        .await
        .status,
        StatusCode::FOUND
    );

    // Logout clears the cookie and redirects to the root.
    let out = send(&t.router, with_cookie("/logout", &cookie)).await;
    assert_eq!(out.status, StatusCode::FOUND);
    assert_eq!(out.header("location"), Some("/"));
    let cleared = &out.set_cookies()[0];
    assert!(
        cleared.starts_with("SonarrAuth=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/"),
        "{cleared}"
    );
}

#[tokio::test]
async fn remember_me_makes_a_persistent_cookie_and_url_base_scopes_it() {
    let t = with_user("/tv").await;
    let r = send(
        &t.router,
        login("/tv/login", "username=admin&password=s3cret&rememberMe=on"),
    )
    .await;
    assert_eq!(r.header("location"), Some("/tv/"));
    let set = &r.set_cookies()[0];
    assert!(set.contains("; expires="), "{set}");
    assert!(set.contains("; path=/tv;"), "{set}");

    // returnUrl handling (v4 `Login`).
    for (ret, expected) in [
        ("/tv/series", "/tv/series"),
        ("/series", "/tv/series"),
        ("https://evil.example/", "/tv/"),
        ("//evil.example/", "/tv/"),
    ] {
        let r = send(
            &t.router,
            login(
                &format!(
                    "/tv/login?returnUrl={}",
                    sonarr_api::auth::percent_encode(ret)
                ),
                "username=admin&password=s3cret",
            ),
        )
        .await;
        assert_eq!(r.header("location"), Some(expected), "{ret}");
    }
    let out = send(&t.router, get("/tv/logout")).await;
    assert_eq!(out.header("location"), Some("/tv/"));
}

#[tokio::test]
async fn https_requests_get_secure_cookies() {
    let t = with_user("").await;
    let req = Request::post("/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("X-Forwarded-For", "203.0.113.9")
        .header("X-Forwarded-Proto", "https")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            5000,
        ))))
        .body(Body::from("username=admin&password=s3cret"))
        .unwrap();
    let r = send(&t.router, req).await;
    assert!(
        r.set_cookies()[0].contains("; secure;"),
        "{:?}",
        r.set_cookies()
    );
}

#[tokio::test]
async fn login_is_refused_when_authentication_is_none() {
    let mut c = forms("");
    c.authentication_method = AuthenticationType::None;
    let t = app(c, true).await;
    UserService::new(&t.db)
        .add("admin", "s3cret")
        .await
        .unwrap();
    let r = send(&t.router, login("/login", "username=admin&password=s3cret")).await;
    assert_eq!(
        r.header("location"),
        Some("/login?returnUrl=&loginFailed=true")
    );
}

#[tokio::test]
async fn sessions_slide_and_expire() {
    let t = with_user("").await;
    let codec = t.sessions.codec();
    let now = Utc::now();

    // Past half of the 7 days: still valid, re-issued on the next page.
    let old = SessionTicket::new("admin", "id", true, now - Duration::days(4));
    let cookie = format!("SonarrAuth={}", codec.encode(&old));
    let r = send(&t.router, with_cookie("/", &cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    let renewed = r.set_cookies();
    assert_eq!(renewed.len(), 1, "sliding renewal");
    assert!(renewed[0].contains("; expires="));

    // Fresh: no renewal.
    let fresh = SessionTicket::new("admin", "id", false, now);
    let r = send(
        &t.router,
        with_cookie("/", &format!("SonarrAuth={}", codec.encode(&fresh))),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.set_cookies().is_empty());

    // Expired.
    let expired = SessionTicket::new("admin", "id", true, now - Duration::days(8));
    let r = send(
        &t.router,
        with_cookie("/", &format!("SonarrAuth={}", codec.encode(&expired))),
    )
    .await;
    assert_eq!(r.status, StatusCode::FOUND);
}

/// v4 still has `BasicAuthenticationHandler`: the UI asks the browser for
/// credentials (401 + `WWW-Authenticate`) instead of showing the login page.
#[tokio::test]
async fn basic_authentication_challenges_and_accepts_user_credentials() {
    let t = app(
        sonarr_api::ApiConfig {
            authentication_method: AuthenticationType::Basic,
            ..config()
        },
        true,
    )
    .await;
    UserService::new(&t.db)
        .add("Admin", "s3cret")
        .await
        .unwrap();
    let basic = |creds: &str| {
        use base64::Engine as _;
        Request::get("/")
            .header(
                header::AUTHORIZATION,
                format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(creds)
                ),
            )
            .body(Body::empty())
            .unwrap()
    };

    let r = send(&t.router, get("/")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.header("www-authenticate"), Some("Basic realm=\"Sonarr\""));
    assert_eq!(r.header("location"), None);
    let r = send(&t.router, get("/series/some-show")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    let r = send(&t.router, basic("admin:wrong")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = send(&t.router, basic("admin:s3cret")).await;
    assert_eq!(r.status, StatusCode::OK);

    // The API still wants the API key, not Basic credentials.
    let r = send(
        &t.router,
        Request::get("/api/v3/system/status")
            .header(header::AUTHORIZATION, "Basic YWRtaW46czNjcmV0")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
