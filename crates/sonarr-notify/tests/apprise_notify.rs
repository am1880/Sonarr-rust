//! Apprise tests.

use serde_json::json;
use sonarr_notify::apprise::{Apprise, AppriseSettings};
use sonarr_notify::{
    HealthCheck, ImageInfo, ImageType, Notification, NotificationEvent, NotifyError,
    SeriesAddMessage, SeriesInfo,
};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn apprise(server: &MockServer, settings: AppriseSettings) -> Apprise {
    let settings = AppriseSettings {
        server_url: format!("{}/", server.uri()),
        ..settings
    };
    Apprise::with_client(settings, client())
}

fn keyed() -> AppriseSettings {
    AppriseSettings {
        configuration_key: "sonarr".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn keyed_notification_with_poster_tags_and_auth() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notify/sonarr"))
        .and(header("accept", "application/json"))
        .and(header("authorization", "Basic dXNlcjpwYXNz"))
        .and(body_json(json!({
            "title": "Series Added",
            "body": "Series added",
            "attachment": "https://img/poster.jpg",
            "type": "success",
            "tag": "tv,admin"
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let settings = AppriseSettings {
        notification_type: 1,
        tags: vec!["tv".into(), "admin".into()],
        include_poster: true,
        auth_username: "user".into(),
        auth_password: "pass".into(),
        ..keyed()
    };
    let message = SeriesAddMessage {
        message: "Series added".into(),
        series: SeriesInfo {
            images: vec![ImageInfo {
                cover_type: ImageType::Poster,
                url: None,
                remote_url: Some("https://img/poster.jpg".into()),
            }],
            ..Default::default()
        },
    };
    apprise(&server, settings)
        .on_series_add(&message)
        .await
        .unwrap();
}

#[tokio::test]
async fn stateless_urls_go_to_notify() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notify"))
        .and(body_json(json!({
            "urls": "mailto://user:pass@example.com",
            "title": "Health Check Restored",
            "body": "The following issue is now resolved: Fixed",
            "type": "info"
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = AppriseSettings {
        stateless_urls: "mailto://user:pass@example.com".into(),
        ..Default::default()
    };
    let check = HealthCheck {
        message: "Fixed".into(),
        ..Default::default()
    };
    apprise(&server, settings)
        .on_health_restored(&check)
        .await
        .unwrap();
}

#[tokio::test]
async fn http_errors_are_wrapped() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = apprise(&server, keyed())
        .on_health_issue(&HealthCheck::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, NotifyError::HttpStatus { status: 500, ref message } if message.starts_with("Unable to send Apprise notifications:")),
        "{err:?}"
    );
}

async fn test_error(response: ResponseTemplate) -> NotifyError {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(response)
        .mount(&server)
        .await;
    apprise(&server, keyed()).test().await.unwrap_err()
}

#[tokio::test]
async fn test_error_mapping() {
    let err = test_error(ResponseTemplate::new(401)).await;
    assert!(
        matches!(err, NotifyError::Auth(ref m) if m.starts_with("HTTP Auth credentials are invalid:")),
        "{err:?}"
    );

    let err = test_error(
        ResponseTemplate::new(424)
            .set_body_string(r#"{"error":"One or more notification could not be sent."}"#),
    )
    .await;
    assert_eq!(
        err.to_string(),
        "unexpected http status 424: Unable to send test message. Response from API: One or more notification could not be sent."
    );

    let err = test_error(ResponseTemplate::new(500)).await;
    assert!(
        err.to_string()
            .contains("Unable to connect to Apprise API. Server connection failed: (500)"),
        "{err}"
    );
}

#[tokio::test]
async fn test_sends_test_payload() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notify/sonarr"))
        .and(body_json(json!({
            "title": "Sonarr - Test Notification",
            "body": "Success! You have properly configured your apprise notification settings.",
            "attachment": "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/128.png",
            "type": "info"
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = AppriseSettings {
        include_poster: true,
        ..keyed()
    };
    apprise(&server, settings).test().await.unwrap();
}

#[test]
fn supports_and_name() {
    let a = Apprise::with_client(AppriseSettings::default(), client());
    assert_eq!(a.name(), "Apprise");
    assert!(!a.supports(NotificationEvent::Rename));
    assert!(a.supports(NotificationEvent::ManualInteractionRequired));
}
