//! Emby / Jellyfin tests.

use serde_json::json;
use sonarr_notify::emby::{MediaBrowser, MediaBrowserSettings};
use sonarr_notify::{
    DownloadMessage, GrabMessage, HealthCheck, Notification, NotificationEvent, NotifyError,
    RenameMessage, SeriesInfo,
};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/emby/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn emby(server: &MockServer, settings: MediaBrowserSettings) -> MediaBrowser {
    let settings = MediaBrowserSettings {
        host: "127.0.0.1".into(),
        port: i32::from(server.address().port()),
        api_key: "emby-key".into(),
        ..settings
    };
    MediaBrowser::with_client(settings, client())
}

fn series() -> SeriesInfo {
    SeriesInfo {
        id: 7,
        title: "Series Title".into(),
        path: "/tv/Series Title".into(),
        tvdb_id: 5,
        year: 2020,
        ..Default::default()
    }
}

async fn mount_items(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("recursive", "true"))
        .and(query_param("includeItemTypes", "Series"))
        .and(query_param("fields", "Path,ProviderIds"))
        .and(query_param("years", "2020"))
        .and(header("X-MediaBrowser-Token", "emby-key"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("items.json")))
        .mount(server)
        .await;
}

async fn expect_update(server: &MockServer, update: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/Library/Media/Updated"))
        .and(body_json(json!({ "updates": [update] })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn notifies_with_branded_title_and_auth_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/emby/Notifications/Admin"))
        .and(header("X-MediaBrowser-Token", "emby-key"))
        .and(header("Authorization", "MediaBrowser Token=\"emby-key\""))
        .and(body_json(json!({
            "name": "Sonarr - Episode Grabbed",
            "description": "Series - S01E01",
            "imageUrl": "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png"
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let settings = MediaBrowserSettings {
        notify: true,
        url_base: "/emby".into(),
        ..Default::default()
    };
    let message = GrabMessage {
        message: "Series - S01E01".into(),
        ..Default::default()
    };
    let n = emby(&server, settings);
    n.on_grab(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn health_restored_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Notifications/Admin"))
        .and(body_json(json!({
            "name": "Sonarr - Health Check Restored",
            "description": "The following issue is now resolved: Disk full",
            "imageUrl": "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png"
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let settings = MediaBrowserSettings {
        notify: true,
        ..Default::default()
    };
    let check = HealthCheck {
        message: "Disk full".into(),
        ..Default::default()
    };
    let n = emby(&server, settings);
    n.on_health_restored(&check).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn download_updates_matching_paths_and_series_path() {
    let server = MockServer::start().await;
    mount_items(&server).await;
    expect_update(
        &server,
        json!({"path": "/media/tv/Series Title", "updateType": "Created"}),
    )
    .await;
    expect_update(
        &server,
        json!({"path": "/tv/Series Title", "updateType": "Created"}),
    )
    .await;

    let message = DownloadMessage {
        series: series(),
        ..Default::default()
    };
    // Notify is off by default: no admin notification is sent.
    let n = emby(&server, MediaBrowserSettings::default());
    n.on_download(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn rename_maps_series_path() {
    let server = MockServer::start().await;
    mount_items(&server).await;
    expect_update(
        &server,
        json!({"path": "/media/tv/Series Title", "updateType": "Modified"}),
    )
    .await;
    expect_update(
        &server,
        json!({"path": "/data/Series Title", "updateType": "Modified"}),
    )
    .await;

    let settings = MediaBrowserSettings {
        map_from: "/tv".into(),
        map_to: "/data".into(),
        ..Default::default()
    };
    let message = RenameMessage {
        series: series(),
        ..Default::default()
    };
    let n = emby(&server, settings);
    n.on_rename(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn update_without_type_omits_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"Items":[]}"#))
        .mount(&server)
        .await;
    expect_update(&server, json!({"path": "/tv/Series Title"})).await;

    emby(&server, MediaBrowserSettings::default())
        .update(&series(), None)
        .await
        .unwrap();
}

#[tokio::test]
async fn update_library_disabled_sends_nothing() {
    let server = MockServer::start().await;
    let settings = MediaBrowserSettings {
        update_library: false,
        ..Default::default()
    };
    let message = DownloadMessage {
        series: series(),
        ..Default::default()
    };
    let n = emby(&server, settings);
    n.on_download(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn test_checks_connection_and_notifies() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{}"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Notifications/Admin"))
        .and(body_json(json!({
            "name": "Test from Sonarr",
            "description": "Success! MediaBrowser has been successfully configured!",
            "imageUrl": "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png"
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let settings = MediaBrowserSettings {
        notify: true,
        ..Default::default()
    };
    emby(&server, settings).test().await.unwrap();
}

#[tokio::test]
async fn test_reports_invalid_api_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Configuration"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = emby(&server, MediaBrowserSettings::default())
        .test()
        .await
        .unwrap_err();
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "API Key is invalid"));
}

#[tokio::test]
async fn test_reports_jellyfin_notification_404() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Configuration"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/Notifications/Admin"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let settings = MediaBrowserSettings {
        notify: true,
        ..Default::default()
    };
    let err = emby(&server, settings).test().await.unwrap_err();
    assert!(
        err.to_string().contains("If you're using Jellyfin disable"),
        "{err}"
    );
}

#[tokio::test]
async fn test_reports_other_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Configuration"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = emby(&server, MediaBrowserSettings::default())
        .test()
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send test message: HTTP request failed: [500:Internal Server Error] [GET]"
    );
}

#[test]
fn supports_and_settings() {
    let e = MediaBrowser::with_client(MediaBrowserSettings::default(), client());
    assert_eq!(e.name(), "Emby / Jellyfin");
    assert!(e.supports(NotificationEvent::Grab));
    assert!(e.supports(NotificationEvent::Rename));
    assert!(!e.supports(NotificationEvent::ManualInteractionRequired));

    let s: MediaBrowserSettings = serde_json::from_str(
        r#"{"host":"emby","port":8096,"useSsl":false,"apiKey":"k","notify":true,"updateLibrary":true}"#,
    )
    .unwrap();
    assert!(s.validate().is_ok());
    assert_eq!(s.address(), "emby:8096");
    let bad = MediaBrowserSettings {
        host: "emby".into(),
        ..Default::default()
    };
    assert!(bad.validate().is_err());
}
