//! ntfy tests.

use sonarr_notify::ntfy::{Ntfy, NtfyHeader, NtfySettings};
use sonarr_notify::{GrabMessage, Notification, NotificationEvent, NotifyError};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn ntfy(server: &MockServer, settings: NtfySettings) -> Ntfy {
    let settings = NtfySettings {
        server_url: format!("{}/", server.uri()),
        ..settings
    };
    Ntfy::with_client(settings, client())
}

fn grab() -> GrabMessage {
    GrabMessage {
        message: "Series - S01E01".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn posts_to_every_topic_with_query_params() {
    let server = MockServer::start().await;
    for topic in ["alpha", "beta"] {
        Mock::given(method("POST"))
            .and(path(format!("/{topic}")))
            .and(query_param("title", "Sonarr - Episode Grabbed"))
            .and(query_param("message", "Series - S01E01"))
            .and(query_param("priority", "4"))
            .and(query_param(
                "icon",
                "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/256.png",
            ))
            .and(query_param("tags", "tv,warning"))
            .and(query_param("click", "https://sonarr.local"))
            .and(header("authorization", "Bearer tk_123"))
            .and(header("x-custom", "yes"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
    }
    let settings = NtfySettings {
        topics: vec!["alpha".into(), "beta".into()],
        priority: 4,
        tags: vec!["tv".into(), "warning".into()],
        click_url: "https://sonarr.local".into(),
        access_token: "tk_123".into(),
        user_name: "ignored".into(),
        password: "ignored".into(),
        headers: vec![NtfyHeader {
            key: "X-Custom".into(),
            value: "yes".into(),
        }],
        ..Default::default()
    };
    ntfy(&server, settings).on_grab(&grab()).await.unwrap();
}

#[tokio::test]
async fn basic_auth_without_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/alpha"))
        .and(header("authorization", "Basic dXNlcjpwYXNz"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = NtfySettings {
        topics: vec!["alpha".into()],
        user_name: "user".into(),
        password: "pass".into(),
        ..Default::default()
    };
    ntfy(&server, settings).on_grab(&grab()).await.unwrap();
}

#[tokio::test]
async fn failing_topic_reports_after_trying_all() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bad"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/good"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = NtfySettings {
        topics: vec!["bad".into(), "good".into()],
        ..Default::default()
    };
    let err = ntfy(&server, settings).on_grab(&grab()).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send Ntfy notifications to all topics"
    );
}

#[tokio::test]
async fn unauthorized_stops_immediately() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/first"))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/second"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let settings = NtfySettings {
        topics: vec!["first".into(), "second".into()],
        ..Default::default()
    };
    let err = ntfy(&server, settings).on_grab(&grab()).await.unwrap_err();
    assert!(matches!(err, NotifyError::HttpStatus { status: 403, .. }));
}

async fn test_with_401(settings: NtfySettings) -> NotifyError {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let settings = NtfySettings {
        topics: vec!["t".into()],
        ..settings
    };
    ntfy(&server, settings).test().await.unwrap_err()
}

#[tokio::test]
async fn test_auth_error_messages() {
    let err = test_with_401(NtfySettings {
        access_token: "tk".into(),
        ..Default::default()
    })
    .await;
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "Access Token is invalid"));

    let err = test_with_401(NtfySettings {
        user_name: "u".into(),
        password: "p".into(),
        ..Default::default()
    })
    .await;
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "Invalid username or password"));

    let err = test_with_401(NtfySettings::default()).await;
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "Authorization is required"));
}

#[tokio::test]
async fn test_sends_test_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sonarr"))
        .and(query_param("title", "Sonarr - Test Notification"))
        .and(query_param("message", "This is a test message from Sonarr"))
        .and(query_param("priority", "3"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = NtfySettings {
        topics: vec!["sonarr".into()],
        ..Default::default()
    };
    ntfy(&server, settings).test().await.unwrap();
}

#[tokio::test]
async fn test_other_failure_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let settings = NtfySettings {
        topics: vec!["sonarr".into()],
        ..Default::default()
    };
    let err = ntfy(&server, settings).test().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send test message: Unable to send Ntfy notifications to all topics"
    );
}

#[test]
fn supports_and_name() {
    let n = Ntfy::with_client(NtfySettings::default(), client());
    assert_eq!(n.name(), "ntfy.sh");
    assert!(!n.supports(NotificationEvent::Rename));
    assert!(n.supports(NotificationEvent::HealthRestored));
}
