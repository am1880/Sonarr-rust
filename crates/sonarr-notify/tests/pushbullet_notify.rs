//! Pushbullet tests.

use sonarr_notify::pushbullet::{PushBullet, PushBulletSettings};
use sonarr_notify::{GrabMessage, Notification, NotificationEvent, NotifyError};
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn pushbullet(server: &MockServer, settings: PushBulletSettings) -> PushBullet {
    let settings = PushBulletSettings {
        api_key: "o.token".into(),
        ..settings
    };
    PushBullet::with_client(settings, client()).with_api_url(server.uri())
}

fn grab() -> GrabMessage {
    GrabMessage {
        message: "Series - S01E01".into(),
        ..Default::default()
    }
}

// "o.token:" base64-encoded.
const AUTH: &str = "Basic by50b2tlbjo=";

#[tokio::test]
async fn pushes_to_all_devices_by_default() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/pushes"))
        .and(header("authorization", AUTH))
        .and(body_string(
            "type=note&title=Sonarr+-+Episode+Grabbed&body=Series+-+S01E01",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    pushbullet(&server, PushBulletSettings::default())
        .on_grab(&grab())
        .await
        .unwrap();
}

#[tokio::test]
async fn pushes_to_each_device_with_sender() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/pushes"))
        .and(body_string(
            "device_id=12345&type=note&title=Sonarr+-+Episode+Grabbed&body=Series+-+S01E01&source_device_iden=me",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/pushes"))
        .and(body_string(
            "device_iden=ujpah72o0sjAoRtnM0jc&type=note&title=Sonarr+-+Episode+Grabbed&body=Series+-+S01E01&source_device_iden=me",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = PushBulletSettings {
        device_ids: vec!["12345".into(), "ujpah72o0sjAoRtnM0jc".into()],
        sender_id: "me".into(),
        ..Default::default()
    };
    pushbullet(&server, settings)
        .on_grab(&grab())
        .await
        .unwrap();
}

#[tokio::test]
async fn channel_tags_take_precedence() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/pushes"))
        .and(body_string(
            "channel_tag=sonarr&type=note&title=Sonarr+-+Episode+Grabbed&body=Series+-+S01E01",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = PushBulletSettings {
        device_ids: vec!["12345".into()],
        channel_tags: vec!["sonarr".into()],
        ..Default::default()
    };
    pushbullet(&server, settings)
        .on_grab(&grab())
        .await
        .unwrap();
}

#[tokio::test]
async fn partial_failure_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .expect(2)
        .mount(&server)
        .await;
    let settings = PushBulletSettings {
        channel_tags: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    let err = pushbullet(&server, settings)
        .on_grab(&grab())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send PushBullet notifications to all channels or devices"
    );
}

#[tokio::test]
async fn test_reports_invalid_api_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let err = pushbullet(&server, PushBulletSettings::default())
        .test()
        .await
        .unwrap_err();
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "API Key is invalid"));
}

#[tokio::test]
async fn test_sends_test_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string(
            "type=note&title=Sonarr+-+Test+Notification&body=This+is+a+test+message+from+Sonarr",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    pushbullet(&server, PushBulletSettings::default())
        .test()
        .await
        .unwrap();
}

#[tokio::test]
async fn lists_named_devices() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/devices"))
        .and(header("authorization", AUTH))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"devices":[{"iden":"b","nickname":"phone","manufacturer":"x","model":"y"},{"iden":"a","nickname":"Android"},{"iden":"c"}]}"#,
        ))
        .mount(&server)
        .await;
    let options = pushbullet(&server, PushBulletSettings::default())
        .device_options()
        .await
        .unwrap();
    assert_eq!(
        options,
        vec![
            ("a".to_string(), "Android".to_string()),
            ("b".to_string(), "phone".to_string())
        ]
    );
}

#[tokio::test]
async fn devices_unauthorized_is_error_other_failures_empty() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert!(pushbullet(&server, PushBulletSettings::default())
        .get_devices()
        .await
        .is_err());

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    assert!(pushbullet(&server, PushBulletSettings::default())
        .get_devices()
        .await
        .unwrap()
        .is_empty());
}

#[test]
fn supports_and_name() {
    let p = PushBullet::with_client(PushBulletSettings::default(), client());
    assert_eq!(p.name(), "Pushbullet");
    assert!(!p.supports(NotificationEvent::Rename));
    assert!(p.supports(NotificationEvent::Grab));
    assert!(PushBulletSettings::default().validate().is_err());
}
