//! `GET/PUT /api/v3/config/host` (v4 `HostConfigController`).

mod api_frontend_support;

use api_frontend_support::*;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_core::services::auth::UserService;

fn api(method: &str, uri: &str, body: Option<&Value>) -> Request<Body> {
    let b = Request::builder()
        .method(method)
        .uri(uri)
        .header("X-Api-Key", KEY);
    match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

#[tokio::test]
async fn get_returns_config_without_password() {
    let t = app(config(), true).await;
    let r = send(&t.router, api("GET", "/api/v3/config/host", None)).await;
    assert_eq!(r.status, StatusCode::OK);
    let v = r.json();
    assert_eq!(v["id"], 1);
    assert_eq!(v["port"], 8989);
    assert_eq!(v["bindAddress"], "*");
    assert_eq!(v["authenticationMethod"], "none");
    assert_eq!(v["authenticationRequired"], "enabled");
    assert_eq!(v["updateMechanism"], "docker");
    assert_eq!(v["apiKey"], KEY);
    assert_eq!(v["username"], "");
    assert_eq!(v["password"], "");
    assert_eq!(v["passwordConfirmation"], "");
    // `Config` table settings with upstream defaults.
    assert_eq!(v["proxyPort"], 8080);
    assert_eq!(v["proxyType"], "http");
    assert_eq!(v["certificateValidation"], "enabled");
    assert_eq!(v["backupFolder"], "Backups");
    assert_eq!(v["backupInterval"], 7);
    assert_eq!(v["backupRetention"], 28);
    assert_eq!(v["proxyBypassLocalAddresses"], true);

    UserService::new(&t.db).add("Admin", "pw").await.unwrap();
    let v = send(&t.router, api("GET", "/api/v3/config/host/1", None))
        .await
        .json();
    assert_eq!(v["username"], "admin");
    assert_eq!(v["password"], "********", "the hash is never returned");

    // API key required.
    let r = send(&t.router, get("/api/v3/config/host")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn first_run_put_enables_forms_and_creates_the_user() {
    let t = app(config(), true).await;
    let mut v = send(&t.router, api("GET", "/api/v3/config/host", None))
        .await
        .json();
    v["authenticationMethod"] = json!("forms");
    v["username"] = json!("Admin");
    v["password"] = json!("hunter22");
    v["passwordConfirmation"] = json!("hunter2");

    // Confirmation must match.
    let r = send(&t.router, api("PUT", "/api/v3/config/host/1", Some(&v))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let errors = r.json();
    assert_eq!(errors[0]["propertyName"], "PasswordConfirmation");
    assert_eq!(errors[0]["errorMessage"], "Must match Password");

    v["passwordConfirmation"] = json!("hunter22");
    v["proxyPort"] = json!(3128);
    // The first-run modal saves with `PUT /config/host` (no route id).
    let r = send(&t.router, api("PUT", "/api/v3/config/host", Some(&v))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text());
    assert_eq!(r.header("location"), Some("/api/v3/config/host/1"));
    let saved = r.json();
    assert_eq!(saved["authenticationMethod"], "forms");
    assert_eq!(saved["username"], "admin");
    assert_eq!(saved["password"], "********");
    assert_eq!(saved["proxyPort"], 3128);
    assert_eq!(
        t.store.values.lock().unwrap()["AuthenticationMethod"],
        "Forms"
    );

    // The live config switched to Forms: status reports it, pages need login.
    let status = send(&t.router, api("GET", "/api/v3/system/status", None))
        .await
        .json();
    assert_eq!(status["authentication"], "forms");
    assert_eq!(send(&t.router, get("/")).await.status, StatusCode::FOUND);

    let users = UserService::new(&t.db);
    assert!(users
        .find_user_by_credentials("admin", "hunter22")
        .await
        .unwrap()
        .is_some());

    // Saving again with the placeholder keeps the password.
    let mut again = saved.clone();
    again["username"] = json!("Boss");
    again["passwordConfirmation"] = json!("");
    let r = send(&t.router, api("PUT", "/api/v3/config/host/1", Some(&again))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text());
    assert!(users
        .find_user_by_credentials("boss", "hunter22")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn validation_rules() {
    let t = app(config(), true).await;
    let base = send(&t.router, api("GET", "/api/v3/config/host", None))
        .await
        .json();
    let check = |field: &str, value: Value, property: &str, message: &str| {
        let mut v = base.clone();
        v[field] = value;
        (v, property.to_string(), message.to_string())
    };
    let cases = vec![
        check("port", json!(80000), "Port", "'Port' must be between 1 and 65535. You entered 80000."),
        check("port", json!(500), "Port", "'Port' must be between 1 and 65535. You entered 500."),
        check("bindAddress", json!("nope"), "BindAddress", "Must contain wildcard (*) or a valid IP Address"),
        check("instanceName", json!("MyTV"), "InstanceName", "Must start or end with Sonarr"),
        check("urlBase", json!("http://host"), "UrlBase", "Must be a valid URL path (ie: '/sonarr')"),
        check("logSizeLimit", json!(11), "LogSizeLimit", "'Log Size Limit' must be between 1 and 10. You entered 11."),
        check("branch", json!(""), "Branch", "Branch name is required, 'main' is the default"),
        check("backupRetention", json!(0), "BackupRetention", "'Backup Retention' must be between 1 and 90. You entered 0."),
        check("trustedNetworks", json!("10.0.0.0/8, bogus"), "TrustedNetworks", "Must be a comma separated list of IP addresses or networks in CIDR notation, such as 172.17.0.1, 10.0.0.0/8 or fc00::/7"),
        check("authenticationRequired", json!("disabledForLocalAddresses"), "AllowedHosts", "Allowed Hosts is required when 'Authentication Required' is not 'Enabled'"),
        check("allowedHosts", json!("http://x:80"), "AllowedHosts", "Must be a comma separated list of host names or IP addresses only, without a protocol or port"),
        check("authenticationMethod", json!("forms"), "Username", "'Username' must not be empty."),
    ];
    for (body, property, message) in cases {
        let r = send(&t.router, api("PUT", "/api/v3/config/host/1", Some(&body))).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{property}");
        let errors = r.json();
        assert!(
            errors
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["propertyName"] == property.as_str()
                    && e["errorMessage"] == message.as_str()),
            "{property}: {errors}"
        );
    }
    // Nothing was saved by the rejected requests.
    assert_eq!(t.store.values.lock().unwrap()["Port"], "8989");
}

/// Replayed against a real Sonarr 4.0.20: `PUT config/ui` with a new theme,
/// then `PUT config/host`, keeps the theme. We kept it only in memory until
/// a background task wrote it, and the host save reloaded the old one from
/// `config.xml`.
#[tokio::test]
async fn ui_theme_is_written_to_config_xml_before_a_host_save() {
    let t = app(config(), true).await;
    let mut ui = send(&t.router, api("GET", "/api/v3/config/ui", None))
        .await
        .json();
    ui["theme"] = json!("light");
    let r = send(&t.router, api("PUT", "/api/v3/config/ui/1", Some(&ui))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let host = send(&t.router, api("GET", "/api/v3/config/host", None))
        .await
        .json();
    let r = send(&t.router, api("PUT", "/api/v3/config/host/1", Some(&host))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json());
    let ui = send(&t.router, api("GET", "/api/v3/config/ui", None))
        .await
        .json();
    assert_eq!(ui["theme"], "light");
}
