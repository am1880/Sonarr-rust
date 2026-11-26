//! Slack payloads (upstream `Slack.cs`) and delivery.

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_notify::slack::{Slack, SlackSettings};
use sonarr_notify::{Notification, NotificationEvent};
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn slack(settings: SlackSettings) -> Slack {
    Slack::new(settings)
        .expect("client")
        .with_machine_name("nas")
}

fn settings() -> SlackSettings {
    SlackSettings {
        web_hook_url: "http://localhost/hook".into(),
        username: Some("Sonarr".into()),
        icon: Some(":tv:".into()),
        channel: Some("#tv".into()),
    }
}

fn v<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("json")
}

#[test]
fn grab_payload() {
    assert_eq!(
        v(&slack(settings()).build_grab(&fixtures::grab())),
        json!({
            "text": "Grabbed: The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]",
            "username": "Sonarr",
            "icon_emoji": ":tv:",
            "channel": "#tv",
            "attachments": [{
                "fallback": "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]",
                "title": "The Office (US)",
                "text": "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]",
                "color": "warning"
            }]
        })
    );
}

#[test]
fn icon_url_and_no_channel() {
    let s = slack(SlackSettings {
        icon: Some("https://example.com/icon.png".into()),
        channel: Some("  ".into()),
        ..settings()
    });
    let p = v(&s.build_series_add(&fixtures::series_add()));
    assert_eq!(
        p,
        json!({
            "text": "Series Added",
            "username": "Sonarr",
            "icon_url": "https://example.com/icon.png",
            "attachments": [{ "title": "The Office (US)" }]
        })
    );
}

#[test]
fn event_payloads() {
    let s = slack(settings());
    let a = |p: Value| p["attachments"][0].clone();

    let p = v(&s.build_download(&fixtures::download(false)));
    assert_eq!(
        p["text"],
        "Imported: The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]"
    );
    assert_eq!(a(p)["color"], "good");

    let p = v(&s.build_import_complete(&fixtures::import_complete()));
    assert_eq!(
        p["text"],
        "Imported all expected episodes: The Office (US) - 2x01-2x02"
    );
    assert_eq!(a(p)["color"], "good");

    let p = v(&s.build_rename(&fixtures::rename()));
    assert_eq!(p["text"], "Renamed");
    assert_eq!(a(p), json!({ "title": "The Office (US)" }));

    let p = v(&s.build_episode_file_delete(&fixtures::episode_delete()));
    assert_eq!(p["text"], "Episode Deleted");
    assert_eq!(
        a(p),
        json!({ "title": "The Office (US) - 2x01 - Episode 1" })
    );

    let p = v(&s.build_series_delete(&fixtures::series_delete()));
    assert_eq!(p["text"], "Series Deleted");
    assert_eq!(
        a(p),
        json!({ "title": "The Office (US)", "text": "Series removed and all files were deleted" })
    );

    let p = v(&s.build_health_issue(&fixtures::health()));
    assert_eq!(p["text"], "Health Issue");
    assert_eq!(
        a(p),
        json!({
            "title": "IndexerStatusCheck",
            "text": "Indexers unavailable due to failures: NZBgeek",
            "color": "warning"
        })
    );
    let mut error = fixtures::health();
    error.kind = sonarr_notify::HealthCheckResult::Error;
    assert_eq!(a(v(&s.build_health_issue(&error)))["color"], "danger");

    let p = v(&s.build_health_restored(&fixtures::health()));
    assert_eq!(p["text"], "Health Issue Resolved");
    assert_eq!(
        a(p)["text"],
        "The following issue is now resolved: Indexers unavailable due to failures: NZBgeek"
    );

    let p = v(&s.build_application_update(&fixtures::application_update()));
    assert_eq!(p["text"], "Application Updated");
    assert_eq!(
        a(p),
        json!({ "title": "nas", "text": "Sonarr updated from 4.0.0.1 to 4.0.1.2", "color": "good" })
    );

    let p = v(&s.build_manual_interaction_required(&fixtures::manual_interaction()));
    assert_eq!(p["text"], "Manual Interaction Required");
    assert_eq!(a(p)["title"], "nas");
}

#[tokio::test]
async fn posts_to_webhook() {
    let server = MockServer::start().await;
    let s = slack(SlackSettings {
        web_hook_url: format!("{}/services/T/B/X", server.uri()),
        ..settings()
    });
    let expected = v(&s.build_grab(&fixtures::grab()));
    Mock::given(method("POST"))
        .and(path("/services/T/B/X"))
        .and(body_json(expected))
        .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
        .expect(1)
        .mount(&server)
        .await;
    s.on_grab(&fixtures::grab()).await.expect("grab");
}

#[tokio::test]
async fn test_message_and_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/ok"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/bad"))
        .respond_with(ResponseTemplate::new(404).set_body_string("no_service"))
        .mount(&server)
        .await;

    let ok = slack(SlackSettings {
        web_hook_url: format!("{}/ok", server.uri()),
        ..settings()
    });
    ok.test().await.expect("test");
    let requests = server.received_requests().await.expect("requests");
    let body: Value = serde_json::from_slice(&requests[0].body).expect("json");
    assert!(body["text"]
        .as_str()
        .unwrap_or_default()
        .starts_with("Test message from Sonarr posted at "));
    assert!(body.get("attachments").is_none());

    let bad = slack(SlackSettings {
        web_hook_url: format!("{}/bad", server.uri()),
        ..settings()
    });
    assert!(bad.test().await.is_err());
    assert!(bad.on_series_add(&fixtures::series_add()).await.is_err());
}

#[test]
fn settings_and_supports() {
    let s: SlackSettings = serde_json::from_str(
        r##"{"webHookUrl":"https://hooks.slack.com/services/x","username":"Sonarr","icon":":tv:","channel":"#tv"}"##,
    )
    .expect("settings");
    s.validate().expect("valid");
    assert!(SlackSettings {
        username: None,
        ..s.clone()
    }
    .validate()
    .is_err());
    let slack = slack(s);
    assert!(slack.supports(NotificationEvent::Rename));
    assert_eq!(slack.name(), "Slack");
}
