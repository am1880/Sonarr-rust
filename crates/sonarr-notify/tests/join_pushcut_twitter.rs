//! Join, Pushcut and Twitter (upstream v4 providers).

use std::collections::HashMap;

use serde_json::json;
use sonarr_notify::join::{Join, JoinSettings};
use sonarr_notify::pushcut::{Pushcut, PushcutSettings};
use sonarr_notify::twitter::{Twitter, TwitterSettings};
use sonarr_notify::{
    default_settings, settings_schema, GrabMessage, HealthCheck, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesInfo, ValidationFailure,
};
use wiremock::matchers::{body_json, body_string, header, header_regex, method, path, query_param};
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

// Join

fn join_settings() -> JoinSettings {
    JoinSettings {
        api_key: "join-key".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn join_sends_get_with_query_to_all_devices() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/send"))
        .and(query_param("deviceId", "group.all"))
        .and(query_param("apikey", "join-key"))
        .and(query_param("title", "Sonarr - Episode Grabbed"))
        .and(query_param("text", "Series - 1x01 - Pilot [HDTV-720p]"))
        .and(query_param(
            "icon",
            "https://cdn.rawgit.com/Sonarr/Sonarr/main/Logo/256.png",
        ))
        .and(query_param("priority", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
        .expect(1)
        .mount(&server)
        .await;
    Join::with_client(join_settings(), client())
        .with_url(format!("{}/send", server.uri()))
        .on_grab(&grab())
        .await
        .unwrap();
}

#[tokio::test]
async fn join_prefers_device_names_over_ids() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("deviceNames", "phone,tablet"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
        .expect(1)
        .mount(&server)
        .await;
    let settings = JoinSettings {
        device_names: "phone,tablet".into(),
        device_ids: "abc".into(),
        priority: 2,
        ..join_settings()
    };
    Join::with_client(settings, client())
        .with_url(server.uri())
        .on_health_restored(&HealthCheck {
            message: "Indexers unavailable".into(),
            ..Default::default()
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn join_test_maps_api_errors_like_upstream() {
    for (body, field, message) in [
        (
            json!({"success": false, "errorMessage": "No devices to send to"}),
            "DeviceIds",
            "Device IDs appear invalid.",
        ),
        (
            json!({"success": false, "userAuthError": true}),
            "ApiKey",
            "Unable to send test message: Authentication failed.",
        ),
        (
            json!({"success": false, "errorMessage": "No device to send message to"}),
            "ApiKey",
            "Unable to send test message: Authentication failed.",
        ),
        (
            json!({"success": false, "errorMessage": "Boom"}),
            "ApiKey",
            "Unable to send test message: Boom",
        ),
        (
            json!({"success": false}),
            "ApiKey",
            "Unable to send test message: Unknown error. Join message failed to send.",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(query_param("title", "Test Notification"))
            .and(query_param("text", "This is a test message from Sonarr."))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        let join = Join::with_client(join_settings(), client()).with_url(server.uri());
        assert_eq!(
            join.test_failures().await,
            vec![ValidationFailure::new(field, message)]
        );
    }

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let join = Join::with_client(join_settings(), client()).with_url(server.uri());
    assert_eq!(
        join.test_failures().await,
        vec![ValidationFailure::new(
            "ApiKey",
            "Unable to send test message: HTTP request failed: [500:Internal Server Error] [GET]"
        )]
    );
}

#[test]
fn join_validation_and_schema() {
    let failures = |s: JoinSettings| match s.validate() {
        Ok(()) => Vec::new(),
        Err(e) => e.into_validation_failures(),
    };
    assert_eq!(
        failures(JoinSettings::default()),
        vec![ValidationFailure::new(
            "ApiKey",
            "'Api Key' must not be empty."
        )]
    );
    assert_eq!(
        failures(JoinSettings {
            device_ids: "x".into(),
            ..join_settings()
        }),
        vec![ValidationFailure::new(
            "DeviceIds",
            "Use Device Names instead"
        )]
    );
    assert_eq!(
        default_settings("Join").unwrap(),
        json!({"apiKey": "", "deviceIds": "", "deviceNames": "", "priority": 0})
    );
    let schema = settings_schema("Join");
    let names: Vec<_> = schema.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["apiKey", "deviceIds", "deviceNames", "priority"]);
    assert_eq!(schema[1].hidden.as_deref(), Some("hiddenIfNotSet"));
    let priorities: Vec<_> = schema[3]
        .select_options
        .iter()
        .map(|o| (o.value, o.name.as_str()))
        .collect();
    assert_eq!(
        priorities,
        [
            (-2, "Silent"),
            (-1, "Quiet"),
            (0, "Normal"),
            (1, "High"),
            (2, "Emergency")
        ]
    );
    let join = Join::with_client(join_settings(), client());
    assert!(!join.supports(NotificationEvent::Rename));
    assert!(join.supports(NotificationEvent::ManualInteractionRequired));
}

// Pushcut

fn pushcut_settings() -> PushcutSettings {
    PushcutSettings {
        notification_name: "Sonarr Notif".into(),
        api_key: "pc-key".into(),
        time_sensitive: true,
    }
}

#[tokio::test]
async fn pushcut_posts_json_with_api_key_header() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/notifications/Sonarr%20Notif"))
        .and(header("API-Key", "pc-key"))
        .and(header("accept", "application/json"))
        .and(body_json(json!({
            "title": "Series Added",
            "text": "The Series added to library",
            "isTimeSensitive": true
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Pushcut::with_client(pushcut_settings(), client())
        .with_base_url(format!("{}/v1/notifications", server.uri()))
        .on_series_add(&SeriesAddMessage {
            message: "ignored".into(),
            series: SeriesInfo {
                title: "The Series".into(),
                ..Default::default()
            },
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn pushcut_test_maps_http_errors_like_upstream() {
    let cases = [
        (
            ResponseTemplate::new(403),
            ValidationFailure::new(
                "API Key",
                "API Key is invalid: Unable to send Pushcut notification: HTTP request failed: [403:Forbidden] [POST]",
            ),
        ),
        (
            ResponseTemplate::new(400).set_body_json(json!({"error": "Notification not found"})),
            ValidationFailure::new(
                "Url",
                "Unable to send test message. Response from API: Notification not found",
            ),
        ),
        (
            ResponseTemplate::new(502),
            ValidationFailure::new(
                "Host",
                "Unable to connect to {service} API. Server connection failed: (BadGateway) Unable to send Pushcut notification: HTTP request failed: [502:Bad Gateway] [POST]",
            ),
        ),
    ];
    for (response, expected) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_json(json!({
                "title": "Sonarr Test Title",
                "text": "Success! You have properly configured your Pushcut notification settings.",
                "isTimeSensitive": true
            })))
            .respond_with(response)
            .mount(&server)
            .await;
        let pushcut =
            Pushcut::with_client(pushcut_settings(), client()).with_base_url(server.uri());
        assert_eq!(pushcut.test_failures().await, vec![expected]);
    }
}

#[test]
fn pushcut_validation_and_schema() {
    let err = PushcutSettings::default().validate().unwrap_err();
    assert_eq!(
        err.into_validation_failures(),
        vec![
            ValidationFailure::new("ApiKey", "'Api Key' must not be empty."),
            ValidationFailure::new("NotificationName", "'Notification Name' must not be empty."),
        ]
    );
    assert_eq!(
        default_settings("Pushcut").unwrap(),
        json!({"notificationName": "", "apiKey": "", "timeSensitive": false})
    );
    let schema = settings_schema("Pushcut");
    assert_eq!(schema[1].name, "apiKey");
    assert!(schema[1].privacy.is_secret());
}

// Twitter

fn twitter_settings() -> TwitterSettings {
    TwitterSettings {
        consumer_key: "ck".into(),
        consumer_secret: "cs".into(),
        access_token: "at".into(),
        access_token_secret: "ats".into(),
        mention: "someone".into(),
        direct_message: true,
        authorize_notification: "startOAuth".into(),
    }
}

const OAUTH_HEADER: &str = r#"^OAuth oauth_consumer_key="ck",oauth_nonce="[a-z0-9]{16}",oauth_signature="[A-Za-z0-9%]+",oauth_signature_method="HMAC-SHA1",oauth_timestamp="\d+",oauth_token="at",oauth_version="1.0"$"#;

#[tokio::test]
async fn twitter_direct_message_is_signed_form_post() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/1.1/direct_messages/new.json"))
        .and(header_regex("authorization", OAUTH_HEADER))
        .and(header("content-type", "application/x-www-form-urlencoded"))
        .and(body_string(
            "text=Grabbed%3A%20Series%20-%201x01%20-%20Pilot%20%5BHDTV-720p%5D&screenname=someone",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string("{}"))
        .expect(1)
        .mount(&server)
        .await;
    Twitter::with_client(twitter_settings(), client())
        .with_api_base(server.uri())
        .on_grab(&grab())
        .await
        .unwrap();
}

#[tokio::test]
async fn twitter_status_update_appends_mention() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/1.1/statuses/update.json"))
        .and(header_regex("authorization", OAUTH_HEADER))
        .and(body_string(
            "status=Health%20Issue%20Resolved%3A%20Disk%20full%20%40someone",
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = TwitterSettings {
        direct_message: false,
        ..twitter_settings()
    };
    Twitter::with_client(settings, client())
        .with_api_base(server.uri())
        .on_health_restored(&HealthCheck {
            message: "Disk full".into(),
            ..Default::default()
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn twitter_oauth_actions() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/oauth/request_token"))
        .and(header_regex(
            "authorization",
            r#"^OAuth oauth_callback="http://localhost:8989/oauth.html",oauth_consumer_key="ck",oauth_nonce="[a-z0-9]{16}",oauth_signature="[^"]+",oauth_signature_method="HMAC-SHA1",oauth_timestamp="\d+",oauth_version="1.0"$"#,
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "oauth_token=req-token&oauth_token_secret=req-secret&oauth_callback_confirmed=true",
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/oauth/access_token"))
        .and(header_regex(
            "authorization",
            r#"oauth_token="req-token",oauth_verifier="the-verifier",oauth_version="1.0"$"#,
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "oauth_token=acc-token&oauth_token_secret=acc-secret&user_id=1&screen_name=me",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let settings = TwitterSettings {
        access_token: String::new(),
        access_token_secret: String::new(),
        ..twitter_settings()
    };
    let twitter = Twitter::with_client(settings, client()).with_api_base(server.uri());
    let q = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    let start = twitter
        .request_action(
            "startOAuth",
            &q(&[("callbackUrl", "http://localhost:8989/oauth.html")]),
        )
        .await
        .unwrap();
    assert_eq!(
        start,
        Some(json!({"oauthUrl": "https://api.twitter.com/oauth/authorize?oauth_token=req-token"}))
    );
    let token = twitter
        .request_action(
            "getOAuthToken",
            &q(&[
                ("oauth_token", "req-token"),
                ("oauth_verifier", "the-verifier"),
            ]),
        )
        .await
        .unwrap();
    assert_eq!(
        token,
        Some(json!({"accessToken": "acc-token", "accessTokenSecret": "acc-secret"}))
    );
    assert!(matches!(
        twitter.request_action("startOAuth", &q(&[])).await,
        Err(NotifyError::InvalidConfig(ref m)) if m == "QueryParam callbackUrl invalid."
    ));
    assert_eq!(
        twitter.request_action("other", &q(&[])).await.unwrap(),
        None
    );

    let no_keys = Twitter::with_client(TwitterSettings::default(), client());
    let err = no_keys
        .request_action("startOAuth", &q(&[("callbackUrl", "x")]))
        .await
        .unwrap_err();
    assert_eq!(
        err.into_validation_failures(),
        vec![
            ValidationFailure::new("ConsumerKey", "'Consumer Key' must not be empty."),
            ValidationFailure::new("ConsumerSecret", "'Consumer Secret' must not be empty."),
        ]
    );
}

#[tokio::test]
async fn twitter_test_failure_is_reported_on_host() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let twitter = Twitter::with_client(twitter_settings(), client()).with_api_base(server.uri());
    assert_eq!(
        twitter.test_failures().await,
        vec![ValidationFailure::new(
            "Host",
            "Unable to send test message: HTTP request failed: [401:Unauthorized] [POST]"
        )]
    );
}

#[test]
fn twitter_validation_and_schema() {
    let failures = |s: TwitterSettings| match s.validate() {
        Ok(()) => Vec::new(),
        Err(e) => e.into_validation_failures(),
    };
    assert_eq!(
        failures(TwitterSettings::default()),
        vec![
            ValidationFailure::new("ConsumerKey", "'Consumer Key' must not be empty."),
            ValidationFailure::new("ConsumerSecret", "'Consumer Secret' must not be empty."),
            ValidationFailure::new("AccessToken", "'Access Token' must not be empty."),
            ValidationFailure::new(
                "AccessTokenSecret",
                "'Access Token Secret' must not be empty."
            ),
            ValidationFailure::new("Mention", "'Mention' must not be empty."),
            ValidationFailure::new("AuthorizeNotification", "Authenticate app."),
        ]
    );
    assert!(failures(twitter_settings()).is_empty());
    assert_eq!(
        failures(TwitterSettings {
            direct_message: false,
            ..twitter_settings()
        }),
        vec![ValidationFailure::warning(
            "DirectMessage",
            "Using Direct Messaging is recommended, or use a private account."
        )]
    );
    assert_eq!(
        default_settings("Twitter").unwrap(),
        json!({
            "consumerKey": "", "consumerSecret": "", "accessToken": "",
            "accessTokenSecret": "", "mention": "", "directMessage": true,
            "authorizeNotification": "startOAuth"
        })
    );
    let schema = settings_schema("Twitter");
    assert_eq!(schema.len(), 7);
    assert_eq!(schema[6].name, "authorizeNotification");
    assert_eq!(schema[6].field_type.as_str(), "oAuth");
    assert!(schema[2].advanced && schema[2].privacy.is_secret());
}
