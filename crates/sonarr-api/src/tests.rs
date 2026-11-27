//! Router tests (`tower::ServiceExt::oneshot`).

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::config::ApiConfig;
use crate::resources::{AuthenticationRequiredType, AuthenticationType, HealthCheckResult};
use crate::services::{HealthCheck, InMemoryHealth, ServiceError, SystemInfo, SystemInfoProvider};
use crate::state::AppState;

const KEY: &str = "0123456789abcdef0123456789abcdef";

fn config() -> ApiConfig {
    ApiConfig {
        api_key: KEY.into(),
        version: "4.0.15.2941".into(),
        ..Default::default()
    }
}

fn app_with(config: ApiConfig) -> Router {
    crate::router(AppState::new(config))
}

fn app() -> Router {
    app_with(config())
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&self.body)))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

async fn send(app: Router, req: Request<Body>) -> Reply {
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn get_with_key(uri: &str) -> Request<Body> {
    Request::get(uri)
        .header("X-Api-Key", KEY)
        .body(Body::empty())
        .unwrap()
}

fn from_peer(mut req: Request<Body>, peer: &str) -> Request<Body> {
    let addr: SocketAddr = peer.parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    req
}

// ---- ping -----------------------------------------------------------------------

#[tokio::test]
async fn ping_is_anonymous() {
    let r = send(app(), get("/ping")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json(), json!({"status": "OK"}));
    assert_eq!(
        r.header("content-type"),
        Some("application/json; charset=utf-8")
    );
}

#[tokio::test]
async fn ping_head_has_no_body() {
    let req = Request::head("/ping").body(Body::empty()).unwrap();
    let r = send(app(), req).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.is_empty());
}

struct FailingDb;

#[async_trait::async_trait]
impl SystemInfoProvider for FailingDb {
    async fn system_info(&self) -> Result<SystemInfo, ServiceError> {
        Err(ServiceError::Internal("db down".into()))
    }

    async fn ping(&self) -> Result<(), ServiceError> {
        Err(ServiceError::Internal("db down".into()))
    }
}

#[tokio::test]
async fn ping_reports_database_errors() {
    let app = crate::router(AppState::new(config()).with_system(Arc::new(FailingDb)));
    let r = send(app.clone(), get("/ping")).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(r.json(), json!({"status": "Error"}));

    // A failing service elsewhere is upstream's 500 error model.
    let r = send(app, get_with_key("/api/v3/system/status")).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        r.json(),
        json!({"message": "db down", "description": "db down"})
    );
}

// ---- API key ----------------------------------------------------------------------

#[tokio::test]
async fn api_requires_key() {
    let r = send(app(), get("/api/v3/system/status")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert!(
        r.body.is_empty(),
        "upstream's API-key challenge has no body"
    );

    let r = send(app(), get("/api")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn api_key_via_header() {
    let r = send(app(), get_with_key("/api/v3/system/status")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["appName"], "Sonarr");
}

#[tokio::test]
async fn api_key_via_query_parameter_any_case() {
    for q in ["apikey", "apiKey", "APIKEY"] {
        let r = send(app(), get(&format!("/api/v3/system/status?{q}={KEY}"))).await;
        assert_eq!(r.status, StatusCode::OK, "{q}");
    }
}

#[tokio::test]
async fn api_key_via_bearer() {
    let req = Request::get("/api/v3/system/status")
        .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(app(), req).await.status, StatusCode::OK);
}

#[tokio::test]
async fn wrong_or_shadowed_keys_are_rejected() {
    let req = Request::get("/api/v3/system/status")
        .header("X-Api-Key", "wrong")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(app(), req).await.status, StatusCode::UNAUTHORIZED);

    // An empty `apikey` query value wins over a valid header, as upstream.
    let req = Request::get("/api/v3/system/status?apikey=")
        .header("X-Api-Key", KEY)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(app(), req).await.status, StatusCode::UNAUTHORIZED);

    let req = Request::get("/api/v3/system/status")
        .header(header::AUTHORIZATION, "Bearer wrong")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(app(), req).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ui_cookie_auth_method_does_not_bypass_api_key() {
    // Even with auth disabled for the UI, the API still needs the key.
    let mut c = config();
    c.authentication_method = AuthenticationType::None;
    let r = send(app_with(c), get("/api/v3/health")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

// ---- routing conventions ------------------------------------------------------------

#[tokio::test]
async fn api_routes_ignore_case_and_trailing_slash() {
    let r = send(app(), get_with_key("/API/V3/System/Status/")).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn api_response_headers() {
    let r = send(app(), get_with_key("/api/v3/health")).await;
    assert_eq!(r.header("x-application-version"), Some("4.0.15.2941"));
    assert_eq!(r.header("cache-control"), Some("no-cache, no-store"));
    assert_eq!(r.header("pragma"), Some("no-cache"));
    assert_eq!(r.header("expires"), Some("-1"));

    // Non-API responses do not carry the version header.
    let r = send(app(), get("/ping")).await;
    assert_eq!(r.header("x-application-version"), None);
}

#[tokio::test]
async fn unknown_api_route_is_bare_404() {
    for req in [
        get("/api/v3/nope"),
        get_with_key("/api/v3/nope"),
        get_with_key("/api/v9/x"),
    ] {
        let r = send(app(), req).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND);
        assert!(r.body.is_empty());
    }
}

#[tokio::test]
async fn wrong_method_is_405() {
    let req = Request::delete("/api/v3/system/status")
        .header("X-Api-Key", KEY)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(app(), req).await.status,
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
async fn non_integer_id_is_404() {
    let r = send(app(), get_with_key("/api/v3/language/abc")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.body.is_empty());
}

#[tokio::test]
async fn cors_preflight_needs_no_key() {
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/v3/system/status")
        .header(header::ORIGIN, "http://example.com")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "x-api-key")
        .body(Body::empty())
        .unwrap();
    let r = send(app(), req).await;
    assert!(r.status.is_success(), "{}", r.status);
    assert_eq!(r.header("access-control-allow-origin"), Some("*"));

    let req = Request::get("/api/v3/health")
        .header("X-Api-Key", KEY)
        .header(header::ORIGIN, "http://example.com")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(app(), req).await.header("access-control-allow-origin"),
        Some("*")
    );
}

#[tokio::test]
async fn responses_are_gzipped_on_request() {
    let req = Request::get("/api/v3/localization")
        .header("X-Api-Key", KEY)
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Body::empty())
        .unwrap();
    let r = send(app(), req).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header("content-encoding"), Some("gzip"));
}

#[tokio::test]
async fn starting_up_is_503() {
    let state = AppState::new(config());
    state.set_starting(true);
    let app = crate::router(state.clone());
    let r = send(app.clone(), get_with_key("/api/v3/system/status")).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        r.json(),
        json!({"errorMessage": "Sonarr is starting up, please try again later"})
    );
    let r = send(app.clone(), get("/initialize.json")).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.header("content-type"), Some("text/plain"));

    state.set_starting(false);
    assert_eq!(send(app, get("/ping")).await.status, StatusCode::OK);
}

// ---- URL base -------------------------------------------------------------------------

fn url_base_app() -> Router {
    let mut c = config();
    c.url_base = crate::config::normalize_url_base("sonarr/");
    app_with(c)
}

#[tokio::test]
async fn url_base_serves_inside_and_redirects_outside() {
    let r = send(url_base_app(), get("/sonarr/ping")).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = send(
        url_base_app(),
        get(&format!("/SONARR/api/v3/system/status?apikey={KEY}")),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["urlBase"], "/sonarr");

    let r = send(url_base_app(), get("/ping")).await;
    assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(r.header("location"), Some("/sonarr/ping"));

    // Authorization runs before the redirect, as upstream.
    let r = send(url_base_app(), get("/api/v3/System/Status")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = send(
        url_base_app(),
        get(&format!("/api/v3/System/Status?apikey={KEY}")),
    )
    .await;
    assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        r.header("location"),
        Some(format!("/sonarr/api/v3/System/Status?apikey={KEY}").as_str())
    );

    // Similar prefixes are not the URL base: the frontend catch-all
    // redirects them into it.
    let r = send(url_base_app(), get("/sonarrx/ping")).await;
    assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(r.header("location"), Some("/sonarr/sonarrx/ping"));
    // Unknown API paths outside the base are a bare 404 (excluded from the
    // catch-all).
    let r = send(url_base_app(), get("/api/v3/nope")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let r = send(url_base_app(), get("/sonarr/initialize.json")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["apiRoot"], "/sonarr/api/v3");
}

// ---- initialize.json / UI policy -----------------------------------------------------

#[tokio::test]
async fn initialize_json_matches_upstream_layout() {
    let mut c = config();
    c.user_hash = "abcd1234".into();
    c.branch = "Main".into();
    let r = send(app_with(c.clone()), get("/initialize.json")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header("content-type"), Some("application/json"));
    let expected = format!(
        "{{\n  \"apiRoot\": \"/api/v3\",\n  \"apiKey\": \"{KEY}\",\n  \"release\": \"4.0.15.2941-Main\",\n  \"version\": \"4.0.15.2941\",\n  \"instanceName\": \"Sonarr\",\n  \"theme\": \"auto\",\n  \"branch\": \"main\",\n  \"analytics\": false,\n  \"userHash\": \"abcd1234\",\n  \"urlBase\": \"\",\n  \"isProduction\": true\n}}\n"
    );
    assert_eq!(String::from_utf8(r.body).unwrap(), expected);
    // Never cached.
    assert_eq!(
        r.headers.get("cache-control").unwrap(),
        "no-cache, no-store"
    );
}

fn forms_config(required: AuthenticationRequiredType) -> ApiConfig {
    let mut c = config();
    c.authentication_method = AuthenticationType::Forms;
    c.authentication_required = required;
    c
}

#[tokio::test]
async fn forms_auth_redirects_to_login() {
    let app = app_with(forms_config(AuthenticationRequiredType::Enabled));
    let req = Request::get("/initialize.json")
        .header(header::HOST, "nas:8989")
        .body(Body::empty())
        .unwrap();
    let r = send(app.clone(), from_peer(req, "127.0.0.1:50000")).await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert_eq!(
        r.header("location"),
        Some("http://nas:8989/login?returnUrl=%2Finitialize.json")
    );

    let req = Request::get("/initialize.json")
        .header("X-Requested-With", "XMLHttpRequest")
        .body(Body::empty())
        .unwrap();
    let r = send(app, req).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert!(r.header("location").is_some());
}

#[tokio::test]
async fn disabled_for_local_addresses_bypass() {
    let app = app_with(forms_config(
        AuthenticationRequiredType::DisabledForLocalAddresses,
    ));

    let r = send(
        app.clone(),
        from_peer(get("/initialize.json"), "192.168.1.10:40000"),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = send(
        app.clone(),
        from_peer(get("/initialize.json"), "[::ffff:10.0.0.3]:40000"),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);

    let r = send(
        app.clone(),
        from_peer(get("/initialize.json"), "8.8.8.8:40000"),
    )
    .await;
    assert_eq!(r.status, StatusCode::FOUND);

    // A reverse proxy on loopback forwarding a public client: not local.
    let req = Request::get("/initialize.json")
        .header("X-Forwarded-For", "203.0.113.7")
        .body(Body::empty())
        .unwrap();
    let r = send(app.clone(), from_peer(req, "127.0.0.1:40000")).await;
    assert_eq!(r.status, StatusCode::FOUND);

    // ... forwarding a LAN client: local.
    let req = Request::get("/initialize.json")
        .header("X-Forwarded-For", "192.168.1.50")
        .body(Body::empty())
        .unwrap();
    let r = send(app.clone(), from_peer(req, "127.0.0.1:40000")).await;
    assert_eq!(r.status, StatusCode::OK);

    // An untrusted peer sending X-Forwarded-For: client address unknown.
    let req = Request::get("/initialize.json")
        .header("X-Forwarded-For", "192.168.1.50")
        .body(Body::empty())
        .unwrap();
    let r = send(app.clone(), from_peer(req, "192.168.1.9:40000")).await;
    assert_eq!(r.status, StatusCode::FOUND);

    // No peer address at all: no bypass.
    let r = send(app, get("/initialize.json")).await;
    assert_eq!(r.status, StatusCode::FOUND);
}

#[tokio::test]
async fn trusted_network_proxy_is_honoured() {
    let mut c = forms_config(AuthenticationRequiredType::DisabledForLocalAddresses);
    c.trusted_networks = crate::net::IpNetwork::parse_list("172.18.0.0/16");
    let req = Request::get("/initialize.json")
        .header("X-Forwarded-For", "192.168.1.50")
        .body(Body::empty())
        .unwrap();
    let r = send(app_with(c), from_peer(req, "172.18.0.4:40000")).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn disabled_for_localhost_bypass() {
    let app = app_with(forms_config(
        AuthenticationRequiredType::DisabledForLocalhost,
    ));
    let r = send(
        app.clone(),
        from_peer(get("/initialize.json"), "127.0.0.1:1"),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = send(app, from_peer(get("/initialize.json"), "192.168.1.10:1")).await;
    assert_eq!(r.status, StatusCode::FOUND);
}

#[tokio::test]
async fn external_auth_is_open() {
    let mut c = config();
    c.authentication_method = AuthenticationType::External;
    let r = send(app_with(c), get("/initialize.json")).await;
    assert_eq!(r.status, StatusCode::OK);
}

// ---- endpoints ---------------------------------------------------------------------------

#[tokio::test]
async fn api_info() {
    let r = send(app(), get_with_key("/api")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json(), json!({"current": "v3", "deprecated": []}));
}

#[tokio::test]
async fn system_status_has_every_upstream_field() {
    let r = send(app(), get_with_key("/api/v3/system/status")).await;
    let v = r.json();
    let obj = v.as_object().unwrap();
    for field in [
        "appName",
        "instanceName",
        "version",
        "buildTime",
        "isDebug",
        "isProduction",
        "isAdmin",
        "isUserInteractive",
        "startupPath",
        "appData",
        "osName",
        "osVersion",
        "isNetCore",
        "isLinux",
        "isOsx",
        "isWindows",
        "isDocker",
        "isContainerized",
        "mode",
        "branch",
        "authentication",
        "migrationVersion",
        "urlBase",
        "runtimeVersion",
        "runtimeName",
        "startTime",
        "packageUpdateMechanism",
        "databaseType",
    ] {
        assert!(obj.contains_key(field), "missing {field}");
    }
    // Never set upstream, so omitted.
    assert!(!obj.contains_key("sqliteVersion"));
    assert_eq!(v["isNetCore"], true);
    assert_eq!(v["authentication"], "none");
    assert_eq!(v["databaseType"], "sqLite");
    assert_eq!(v["mode"], "console");
    assert_eq!(v["buildTime"], "1970-01-01T00:00:00Z");
}

#[tokio::test]
async fn health_lists_provider_results() {
    let r = send(app(), get_with_key("/api/v3/health")).await;
    assert_eq!(r.json(), json!([]));

    let health = Arc::new(InMemoryHealth::default());
    health.set(vec![HealthCheck {
        source: "IndexerStatusCheck".into(),
        kind: HealthCheckResult::Warning,
        message: "Indexers unavailable due to failures: x".into(),
        wiki_url: Some(
            "https://wiki.servarr.com/sonarr/system#indexers-are-unavailable-due-to-failures"
                .into(),
        ),
    }]);
    let app = crate::router(AppState::new(config()).with_health(health));
    let r = send(app, get_with_key("/api/v3/health")).await;
    assert_eq!(
        r.json(),
        json!([{
            "source": "IndexerStatusCheck",
            "type": "warning",
            "message": "Indexers unavailable due to failures: x",
            "wikiUrl": "https://wiki.servarr.com/sonarr/system#indexers-are-unavailable-due-to-failures"
        }])
    );
}

#[tokio::test]
async fn languages_in_upstream_order() {
    let r = send(app(), get_with_key("/api/v3/language")).await;
    let v = r.json();
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), sonarr_core::Language::all().len());
    assert_eq!(
        list[0],
        json!({"id": -2, "name": "Original", "nameLower": "original"})
    );
    assert_eq!(
        list[1],
        json!({"id": 0, "name": "Unknown", "nameLower": "unknown"})
    );
    assert_eq!(list[2]["name"], "Arabic");
    let names: Vec<&str> = list[2..]
        .iter()
        .map(|l| l["name"].as_str().unwrap())
        .collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);

    let r = send(app(), get_with_key("/api/v3/language/1")).await;
    assert_eq!(
        r.json(),
        json!({"id": 1, "name": "English", "nameLower": "english"})
    );

    let r = send(app(), get_with_key("/api/v3/language/999")).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        r.json()["message"],
        "ID does not match a known language (Parameter 'id')"
    );
}

/// Upstream v4 still answers the deprecated v3 language profile endpoints
/// (captured from a real Sonarr 4.0.20); Overseerr's Sonarr test calls
/// `GET /languageprofile` and failed on our 404.
#[tokio::test]
async fn deprecated_language_profile_endpoints() {
    let profile = json!({
        "name": "Deprecated",
        "upgradeAllowed": true,
        "cutoff": {"id": 1, "name": "English"},
        "languages": [{"language": {"id": 1, "name": "English"}, "allowed": true}],
        "id": 1
    });
    let r = send(app(), get_with_key("/api/v3/languageprofile")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json(), json!([profile.clone()]));
    for uri in [
        "/api/v3/languageprofile/1",
        "/api/v3/languageprofile/schema",
        "/api/v3/languageprofile/7",
    ] {
        let r = send(app(), get_with_key(uri)).await;
        assert_eq!(r.json(), profile, "{uri}");
    }
    let put = Request::put("/api/v3/languageprofile/1")
        .header("X-Api-Key", KEY)
        .header("Content-Type", "application/json")
        .body(Body::from(profile.to_string()))
        .unwrap();
    let r = send(app(), put).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.json(), profile);
}

#[tokio::test]
async fn localization_strings() {
    let r = send(app(), get_with_key("/api/v3/localization")).await;
    assert_eq!(r.status, StatusCode::OK);
    let v = r.json();
    assert!(v.get("id").is_none());
    let strings = v["strings"].as_object().unwrap();
    assert!(strings.len() > 1000);
    assert_eq!(strings["Series"], "Series");

    let r = send(app(), get_with_key("/api/v3/localization/1")).await;
    assert_eq!(r.status, StatusCode::OK);

    let r = send(app(), get_with_key("/api/v3/localization/language")).await;
    assert_eq!(r.json(), json!({"identifier": "en"}));
}

// ---- extractors / error shapes -----------------------------------------------------------

#[tokio::test]
async fn json_body_rejections_match_asp_net() {
    use crate::extract::ApiJsonBody;
    use axum::routing::post;

    async fn echo(
        ApiJsonBody(v): ApiJsonBody<crate::resources::TagResource>,
    ) -> crate::json::ApiJson<crate::resources::TagResource> {
        crate::json::ApiJson::ok(v)
    }
    let app: Router = Router::new().route("/tag", post(echo));

    let req = Request::post("/tag").body(Body::from("{}")).unwrap();
    let r = send(app.clone(), req).await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let req = Request::post("/tag")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{nope"))
        .unwrap();
    let r = send(app.clone(), req).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        r.header("content-type"),
        Some("application/problem+json; charset=utf-8")
    );
    assert_eq!(r.json()["title"], "One or more validation errors occurred.");

    let req = Request::post("/tag")
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Body::from(r#"{"label":"hd","id":0}"#))
        .unwrap();
    let r = send(app, req).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json(), json!({"label": "hd"}));
}
