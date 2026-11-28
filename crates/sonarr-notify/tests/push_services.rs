//! Mailgun, SendGrid, Signal, Simplepush and Prowl.

use serde_json::json;
use sonarr_notify::mailgun::{Mailgun, MailgunSettings};
use sonarr_notify::prowl::{Prowl, ProwlSettings};
use sonarr_notify::sendgrid::{SendGrid, SendGridSettings};
use sonarr_notify::signal::{Signal, SignalSettings};
use sonarr_notify::simplepush::{Simplepush, SimplepushSettings};
use sonarr_notify::{
    create_notification, AppContext, EpisodeDeleteMessage, GrabMessage, HealthCheck, Notification,
    NotificationDefinition, NotificationEvent, NotifyError, ValidationFailure,
};
use wiremock::matchers::{body_json, body_string, body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn grab() -> GrabMessage {
    GrabMessage {
        message: "Series - 1x01 - Pilot [HDTV-720p]".into(),
        ..Default::default()
    }
}

// Mailgun

fn mailgun_settings() -> MailgunSettings {
    MailgunSettings {
        api_key: "mg-key".into(),
        use_eu_endpoint: false,
        from: "sonarr@example.com".into(),
        sender_domain: "mg.example.com".into(),
        recipients: vec!["a@example.com".into(), "b@example.com".into()],
    }
}

#[tokio::test]
async fn mailgun_posts_form_with_basic_auth() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/mg.example.com/messages"))
        // "api:mg-key"
        .and(header("authorization", "Basic YXBpOm1nLWtleQ=="))
        .and(body_string(
            "from=sonarr%40example.com&to=a%40example.com&to=b%40example.com\
             &subject=Episode+Grabbed&text=Series+-+1x01+-+Pilot+%5BHDTV-720p%5D",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mailgun::with_client(mailgun_settings(), client())
        .with_base_url(format!("{}/v3", server.uri()))
        .on_grab(&grab())
        .await
        .unwrap();
}

#[tokio::test]
async fn mailgun_delete_body_and_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("text=Pilot+deleted."))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let mailgun = Mailgun::with_client(mailgun_settings(), client()).with_base_url(server.uri());
    mailgun
        .on_episode_file_delete(&EpisodeDeleteMessage {
            message: "Pilot".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let mailgun = Mailgun::with_client(mailgun_settings(), client()).with_base_url(server.uri());
    assert!(matches!(
        mailgun.on_grab(&grab()).await,
        Err(NotifyError::Auth(ref m)) if m == "Unauthorised - ApiKey is invalid"
    ));
    assert_eq!(
        mailgun.test_failures().await,
        vec![ValidationFailure::general(
            "Unable to send test message: Unauthorised - ApiKey is invalid"
        )]
    );
    assert!(!mailgun.supports(NotificationEvent::Rename));
}

#[test]
fn mailgun_validation() {
    let Err(NotifyError::Validation(f)) = MailgunSettings::default().validate() else {
        panic!("expected failures");
    };
    let fields: Vec<_> = f.iter().map(|f| f.property_name.as_str()).collect();
    assert_eq!(fields, ["ApiKey", "From", "Recipients"]);
}

// SendGrid

#[tokio::test]
async fn sendgrid_posts_json_with_bearer_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/mail/send"))
        .and(header("authorization", "Bearer sg-key"))
        .and(body_json(json!({
            "content": [{"type": "text/plain", "value": "This is a test message from Sonarr"}],
            "from": {"email": "sonarr@example.com"},
            "personalizations": [{
                "to": [{"email": "a@example.com"}],
                "subject": "Test Notification"
            }]
        })))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    let sendgrid = SendGrid::with_client(
        SendGridSettings {
            base_url: format!("{}/v3/", server.uri()),
            api_key: "sg-key".into(),
            from: "sonarr@example.com".into(),
            recipients: vec!["a@example.com".into()],
        },
        client(),
    );
    sendgrid.test().await.unwrap();
}

#[tokio::test]
async fn sendgrid_status_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let sendgrid = SendGrid::with_client(
        SendGridSettings {
            base_url: server.uri(),
            api_key: "sg-key".into(),
            from: "sonarr@example.com".into(),
            recipients: vec!["a@example.com".into()],
        },
        client(),
    );
    let err = sendgrid
        .on_health_issue(&HealthCheck::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, NotifyError::HttpStatus { status: 500, ref message } if message == "Unable to connect to SendGrid. Status Code: 500")
    );
    assert!(!err.to_string().contains("sg-key"));
}

// Signal

fn signal(server: &MockServer) -> Signal {
    Signal::with_client(
        SignalSettings {
            host: "127.0.0.1".into(),
            port: i32::from(server.address().port()),
            use_ssl: false,
            sender_number: "+1555".into(),
            receiver_id: "group.abc".into(),
            auth_username: "user".into(),
            auth_password: "pass".into(),
        },
        client(),
    )
}

#[tokio::test]
async fn signal_sends_title_and_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/send"))
        .and(header("authorization", "Basic dXNlcjpwYXNz"))
        .and(body_json(json!({
            "message": "Episode Grabbed\nSeries - 1x01 - Pilot [HDTV-720p]\n",
            "number": "+1555",
            "recipients": ["group.abc"]
        })))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    signal(&server).on_grab(&grab()).await.unwrap();
}

async fn signal_test_failures(status: u16, body: &str) -> Vec<ValidationFailure> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .mount(&server)
        .await;
    signal(&server).test_failures().await
}

#[tokio::test]
async fn signal_test_maps_failures_to_fields() {
    assert_eq!(
        signal_test_failures(400, r#"{"error":"Invalid group id"}"#).await,
        vec![ValidationFailure::new(
            "ReceiverId",
            "Unable to send test message: Invalid group id"
        )]
    );
    assert_eq!(
        signal_test_failures(400, r#"{"error":"Invalid account (number)"}"#).await[0].property_name,
        "SenderNumber"
    );
    assert_eq!(
        signal_test_failures(
            400,
            "<h1>400 The plain HTTP request was sent to HTTPS port</h1>"
        )
        .await,
        vec![ValidationFailure::new("UseSsl", "SSL seems to be required")]
    );
    assert_eq!(
        signal_test_failures(401, "").await,
        vec![ValidationFailure::new(
            "AuthUsername",
            "Invalid username or password"
        )]
    );
    assert_eq!(
        signal_test_failures(500, "").await,
        vec![ValidationFailure::new(
            "Host",
            "Unable to send test message: HTTP request failed: [500:Internal Server Error] [POST]"
        )]
    );
}

// Simplepush

#[tokio::test]
async fn simplepush_posts_form() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/send"))
        .and(body_string(
            "key=sp-key&event=tv&title=Health+Check+Restored\
             &msg=The+following+issue+is+now+resolved%3A+Disk+full",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Simplepush::with_client(
        SimplepushSettings {
            key: "sp-key".into(),
            event: "tv".into(),
        },
        client(),
    )
    .with_url(format!("{}/send", server.uri()))
    .on_health_restored(&HealthCheck {
        message: "Disk full".into(),
        ..Default::default()
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn simplepush_test_failure_is_on_api_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let failures = Simplepush::with_client(
        SimplepushSettings {
            key: "sp-key".into(),
            event: String::new(),
        },
        client(),
    )
    .with_url(server.uri())
    .test_failures()
    .await;
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "ApiKey");
    assert!(failures[0]
        .error_message
        .starts_with("Unable to send test message: "));
}

// Prowl

fn prowl(server: &MockServer) -> Prowl {
    Prowl::with_client(
        ProwlSettings {
            api_key: "prowl-key".into(),
            priority: 1,
        },
        client(),
    )
    .with_url(format!("{}/publicapi/add", server.uri()))
}

#[tokio::test]
async fn prowl_posts_form() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/publicapi/add"))
        .and(body_string(
            "apikey=prowl-key&application=Sonarr&event=Episode+Grabbed\
             &description=Series+-+1x01+-+Pilot+%5BHDTV-720p%5D&priority=1",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    prowl(&server).on_grab(&grab()).await.unwrap();
}

#[tokio::test]
async fn prowl_errors_do_not_leak_the_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = prowl(&server).on_grab(&grab()).await.unwrap_err();
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "Apikey is invalid"));
    let failures = prowl(&server).test_failures().await;
    assert_eq!(
        failures,
        vec![ValidationFailure::new(
            "ApiKey",
            "Unable to send test message: Apikey is invalid"
        )]
    );
    assert!(!failures[0].error_message.contains("prowl-key"));
}

// Registry

#[tokio::test]
async fn registry_builds_new_providers_from_settings_json() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/publicapi/add"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let n = create_notification(
        "Simplepush",
        NotificationDefinition {
            id: 3,
            ..Default::default()
        },
        &json!({ "key": "k", "event": null }),
        client(),
        AppContext::default(),
    )
    .unwrap();
    assert_eq!(n.name(), "Simplepush");
    assert_eq!(n.definition().map(|d| d.id), Some(3));
    assert!(n.validate_settings().is_ok());

    let n = create_notification(
        "MailGun",
        NotificationDefinition::default(),
        &json!({}),
        client(),
        AppContext::default(),
    )
    .unwrap();
    assert_eq!(n.name(), "Mailgun");
    let failures = n.test_failures().await;
    assert_eq!(failures[0].property_name, "ApiKey");
}

#[tokio::test]
async fn test_failures_carry_upstream_field_names() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let webhook = create_notification(
        "Webhook",
        NotificationDefinition::default(),
        &json!({ "url": format!("{}/hook", server.uri()), "method": 1 }),
        client(),
        AppContext::default(),
    )
    .unwrap();
    let failures = webhook.test_failures().await;
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "Url");
    assert!(!failures[0].is_warning);

    // Settings validation keeps its own field names.
    let webhook = create_notification(
        "Webhook",
        NotificationDefinition::default(),
        &json!({ "url": "not a url" }),
        client(),
        AppContext::default(),
    )
    .unwrap();
    let Err(NotifyError::Validation(failures)) = webhook.validate_settings() else {
        panic!("expected a validation failure");
    };
    // Upstream UrlValidator message, as a real Sonarr 4.0.20 answers.
    assert_eq!(
        failures,
        vec![ValidationFailure::new("Url", "Invalid Url: 'not a url'")]
    );
}
