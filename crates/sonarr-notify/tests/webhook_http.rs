//! Webhook delivery (upstream `WebhookProxy`) against a mock server.

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use sonarr_notify::webhook::{Webhook, WebhookHeader, WebhookSettings};
use sonarr_notify::{Notification, NotifyError};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn settings(server: &MockServer) -> WebhookSettings {
    WebhookSettings {
        url: format!("{}/hook", server.uri()),
        ..WebhookSettings::default()
    }
}

fn webhook(settings: WebhookSettings) -> Webhook {
    Webhook::new(settings, "Sonarr", "").expect("client")
}

#[tokio::test]
async fn posts_json_for_every_event() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .and(header("content-type", "application/json"))
        .and(header("accept", "application/json"))
        .respond_with(ResponseTemplate::new(200))
        .expect(12)
        .mount(&server)
        .await;

    let hook = webhook(settings(&server));
    hook.on_grab(&fixtures::grab()).await.expect("grab");
    hook.on_download(&fixtures::download(true))
        .await
        .expect("download");
    hook.on_import_complete(&fixtures::import_complete())
        .await
        .expect("import complete");
    hook.on_rename(&fixtures::rename()).await.expect("rename");
    hook.on_series_add(&fixtures::series_add())
        .await
        .expect("add");
    hook.on_series_delete(&fixtures::series_delete())
        .await
        .expect("delete");
    hook.on_episode_file_delete(&fixtures::episode_delete())
        .await
        .expect("file delete");
    hook.on_health_issue(&fixtures::health())
        .await
        .expect("health");
    hook.on_health_restored(&fixtures::health())
        .await
        .expect("restored");
    hook.on_application_update(&fixtures::application_update())
        .await
        .expect("update");
    hook.on_manual_interaction_required(&fixtures::manual_interaction())
        .await
        .expect("manual");
    hook.test().await.expect("test");

    let requests = server.received_requests().await.expect("requests");
    let event_types: Vec<String> = requests
        .iter()
        .map(|r| {
            let v: serde_json::Value = serde_json::from_slice(&r.body).expect("json body");
            v["eventType"].as_str().unwrap_or_default().to_string()
        })
        .collect();
    assert_eq!(
        event_types,
        [
            "Grab",
            "Download",
            "Download",
            "Rename",
            "SeriesAdd",
            "SeriesDelete",
            "EpisodeFileDelete",
            "Health",
            "HealthRestored",
            "ApplicationUpdate",
            "ManualInteractionRequired",
            "Test"
        ]
    );
}

#[tokio::test]
async fn put_with_basic_auth_and_custom_headers() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/hook"))
        // base64("user:pass")
        .and(header("authorization", "Basic dXNlcjpwYXNz"))
        .and(header("x-custom", "value 1"))
        .and(body_partial_json(serde_json::json!({
            "eventType": "Test",
            "instanceName": "Sonarr",
            "applicationUrl": "",
            "series": { "id": 1, "title": "Test Title", "tvdbId": 1234, "tags": ["test-tag"] },
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let hook = webhook(WebhookSettings {
        method: 2,
        username: Some("user".into()),
        password: Some("pass".into()),
        headers: vec![WebhookHeader {
            key: "X-Custom".into(),
            value: "value 1".into(),
        }],
        ..settings(&server)
    });
    hook.test().await.expect("test");
}

#[tokio::test]
async fn no_auth_header_without_credentials() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let hook = webhook(WebhookSettings {
        username: Some("  ".into()),
        ..settings(&server)
    });
    hook.on_series_add(&fixtures::series_add())
        .await
        .expect("send");
    let requests = server.received_requests().await.expect("requests");
    assert!(requests[0].headers.get("authorization").is_none());
}

#[tokio::test]
async fn error_status_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
        .mount(&server)
        .await;

    let err = webhook(settings(&server))
        .on_grab(&fixtures::grab())
        .await
        .expect_err("should fail");
    match err {
        NotifyError::HttpStatus { status, message } => {
            assert_eq!(status, 500);
            assert!(message.contains("boom"));
        }
        other => panic!("unexpected error {other:?}"),
    }
}

#[tokio::test]
async fn invalid_method_is_rejected() {
    let server = MockServer::start().await;
    let hook = webhook(WebhookSettings {
        method: 3,
        ..settings(&server)
    });
    assert!(matches!(
        hook.on_grab(&fixtures::grab()).await,
        Err(NotifyError::InvalidConfig(_))
    ));
}

#[test]
fn settings_deserialize_from_upstream_json() {
    let settings: WebhookSettings = serde_json::from_str(
        r#"{"url":"http://localhost:9000/hook","method":2,"username":"u","password":"p",
            "headers":[{"key":"X-A","value":"1"},{"Key":"X-B","Value":"2"}]}"#,
    )
    .expect("settings");
    assert_eq!(settings.method, 2);
    assert_eq!(settings.headers.len(), 2);
    assert_eq!(settings.headers[1].key, "X-B");
    settings.validate().expect("valid");

    let defaults: WebhookSettings = serde_json::from_str("{}").expect("defaults");
    assert_eq!(defaults.method, 1);
    assert!(defaults.validate().is_err());
    assert!(!format!("{settings:?}").contains("\"p\""));
}

#[test]
fn supports_every_event() {
    use sonarr_notify::NotificationEvent::*;
    let hook = Webhook::new(WebhookSettings::default(), "Sonarr", "").expect("client");
    for event in [
        Grab,
        Download,
        Upgrade,
        ImportComplete,
        Rename,
        SeriesAdd,
        SeriesDelete,
        EpisodeFileDelete,
        EpisodeFileDeleteForUpgrade,
        HealthIssue,
        HealthRestored,
        ApplicationUpdate,
        ManualInteractionRequired,
    ] {
        assert!(hook.supports(event));
    }
    assert_eq!(hook.name(), "Webhook");
}
