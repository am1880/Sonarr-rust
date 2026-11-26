//! Pushover tests.

use sonarr_notify::pushover::{Pushover, PushoverSettings};
use sonarr_notify::{
    GrabMessage, HealthCheck, Notification, NotificationEvent, NotifyError, SeriesAddMessage,
};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn pushover(server: &MockServer, settings: PushoverSettings) -> Pushover {
    Pushover::with_client(settings, client()).with_url(format!("{}/1/messages.json", server.uri()))
}

fn settings() -> PushoverSettings {
    PushoverSettings {
        api_key: "app-token".into(),
        user_key: "user-key".into(),
        devices: vec!["phone".into(), "tablet".into()],
        ..Default::default()
    }
}

fn form(req: &Request) -> Vec<(String, String)> {
    url::form_urlencoded::parse(&req.body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn field<'a>(form: &'a [(String, String)], key: &str) -> Option<&'a str> {
    form.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

async fn mount_ok(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/1/messages.json"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"status":1}"#))
        .mount(server)
        .await;
}

async fn single_form(server: &MockServer) -> Vec<(String, String)> {
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    form(&requests[0])
}

#[tokio::test]
async fn grab_sends_form() {
    let server = MockServer::start().await;
    mount_ok(&server).await;

    let message = GrabMessage {
        message: "Series - S01E01 - Title [HDTV-720p]".into(),
        ..Default::default()
    };
    pushover(&server, settings())
        .on_grab(&message)
        .await
        .unwrap();

    let form = single_form(&server).await;
    assert_eq!(
        form,
        vec![
            ("token".to_string(), "app-token".to_string()),
            ("user".into(), "user-key".into()),
            ("device".into(), "phone,tablet".into()),
            ("title".into(), "Episode Grabbed".into()),
            (
                "message".into(),
                "Series - S01E01 - Title [HDTV-720p]".into()
            ),
            ("priority".into(), "0".into()),
        ]
    );
}

#[tokio::test]
async fn emergency_sends_retry_expire_ttl_and_sound() {
    let server = MockServer::start().await;
    mount_ok(&server).await;

    let s = PushoverSettings {
        priority: 2,
        retry: 60,
        expire: 3600,
        ttl: 120,
        sound: "siren".into(),
        ..settings()
    };
    let check = HealthCheck {
        message: "Indexers unavailable".into(),
        ..Default::default()
    };
    pushover(&server, s)
        .on_health_restored(&check)
        .await
        .unwrap();

    let form = single_form(&server).await;
    assert_eq!(field(&form, "title"), Some("Health Check Restored"));
    assert_eq!(
        field(&form, "message"),
        Some("The following issue is now resolved: Indexers unavailable")
    );
    assert_eq!(field(&form, "priority"), Some("2"));
    assert_eq!(field(&form, "retry"), Some("60"));
    assert_eq!(field(&form, "expire"), Some("3600"));
    assert_eq!(field(&form, "ttl"), Some("120"));
    assert_eq!(field(&form, "sound"), Some("siren"));
    assert_eq!(field(&form, "encrypted"), None);
}

#[tokio::test]
async fn non_emergency_omits_retry() {
    let server = MockServer::start().await;
    mount_ok(&server).await;
    let s = PushoverSettings {
        priority: 1,
        retry: 60,
        ..settings()
    };
    let message = SeriesAddMessage {
        message: "Added".into(),
        ..Default::default()
    };
    pushover(&server, s).on_series_add(&message).await.unwrap();
    let form = single_form(&server).await;
    assert_eq!(field(&form, "title"), Some("Series Added"));
    assert_eq!(field(&form, "retry"), None);
    assert_eq!(field(&form, "ttl"), None);
    assert_eq!(field(&form, "sound"), None);
}

#[tokio::test]
async fn encryption_key_encrypts_title_and_message() {
    let server = MockServer::start().await;
    mount_ok(&server).await;
    let s = PushoverSettings {
        encryption_key: "0f".repeat(32),
        ..settings()
    };
    pushover(&server, s)
        .send_notification("Title", "Message")
        .await
        .unwrap();
    let form = single_form(&server).await;
    assert_eq!(field(&form, "encrypted"), Some("1"));
    assert_ne!(field(&form, "title"), Some("Title"));
    assert_ne!(field(&form, "message"), Some("Message"));
}

#[tokio::test]
async fn http_errors_are_returned() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_string(r#"{"user":"invalid"}"#))
        .mount(&server)
        .await;
    let err = pushover(&server, settings())
        .send_notification("t", "m")
        .await
        .unwrap_err();
    assert!(matches!(err, NotifyError::HttpStatus { status: 400, .. }));
}

#[tokio::test]
async fn test_sends_test_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("title=Test+Notification"))
        .and(body_string_contains(
            "message=This+is+a+test+message+from+Sonarr",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    pushover(&server, settings()).test().await.unwrap();
}

#[tokio::test]
async fn test_failure_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let err = pushover(&server, settings()).test().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send test message: HTTP request failed: [400:Bad Request] [POST]"
    );
}

#[test]
fn supports_all_but_rename() {
    let p = Pushover::with_client(settings(), client());
    assert_eq!(p.name(), "Pushover");
    assert!(!p.supports(NotificationEvent::Rename));
    assert!(p.supports(NotificationEvent::ManualInteractionRequired));
}

#[test]
fn deserializes_upstream_settings() {
    let s: PushoverSettings = serde_json::from_str(
        r#"{"apiKey":"a","userKey":"u","devices":null,"priority":-1,"retry":0,"expire":0,"ttl":0,"sound":null}"#,
    )
    .unwrap();
    assert!(s.devices.is_empty());
    assert_eq!(s.priority, -1);
    assert!(s.validate().is_ok());
}
