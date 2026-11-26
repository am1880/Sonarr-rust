//! Telegram messages (upstream `Telegram.cs` / `TelegramProxy.cs`).

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_notify::telegram::{format_message, generate_links, Telegram, TelegramSettings};
use sonarr_notify::{Notification, NotificationEvent, NotifyError};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn settings() -> TelegramSettings {
    TelegramSettings {
        bot_token: "123:ABC".into(),
        chat_id: "-1001".into(),
        ..TelegramSettings::default()
    }
}

fn telegram(server: &MockServer, settings: TelegramSettings) -> Telegram {
    Telegram::new(settings, "MySonarr")
        .expect("client")
        .with_base_url(server.uri())
}

#[test]
fn html_message_format() {
    let links = generate_links(Some(&fixtures::series()), &[0, 1, 2, 3]);
    let text = format_message("Episode Grabbed", "Tom & Jerry <S01E01>", &links);
    assert_eq!(
        text,
        "<b>Episode Grabbed</b>\n\
         Tom &amp; Jerry &lt;S01E01&gt;\n\
         <a href=\"https://www.imdb.com/title/tt0386676\">IMDb</a>\n\
         <a href=\"http://www.thetvdb.com/?tab=series&id=73244\">TVDb</a>\n\
         <a href=\"http://www.tvmaze.com/shows/526/_\">TVMaze</a>\n\
         <a href=\"http://trakt.tv/search/tvdb/73244?id_type=show\">Trakt</a>\n"
    );
}

#[test]
fn links_skip_missing_ids() {
    let mut series = fixtures::series();
    series.imdb_id = None;
    series.tv_maze_id = 0;
    let links = generate_links(Some(&series), &[0, 2, 3]);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].label, "Trakt");
    assert!(generate_links(None, &[0, 1]).is_empty());
}

#[tokio::test]
async fn grab_sends_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot123:ABC/sendmessage"))
        .and(header("content-type", "application/json"))
        .and(body_json(json!({
            "chat_id": "-1001",
            "parse_mode": "HTML",
            "text": "<b>Sonarr - Episode Grabbed - MySonarr</b>\nThe Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2]\n<a href=\"https://www.imdb.com/title/tt0386676\">IMDb</a>\n",
            "disable_notification": true,
            "message_thread_id": 42,
            "link_preview_options": { "is_disabled": false, "url": "https://www.imdb.com/title/tt0386676" }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;

    let t = telegram(
        &server,
        TelegramSettings {
            topic_id: Some(42),
            send_silently: true,
            include_app_name_in_title: true,
            include_instance_name_in_title: true,
            metadata_links: vec![0],
            link_preview: 0,
            ..settings()
        },
    );
    t.on_grab(&fixtures::grab()).await.expect("grab");
}

#[tokio::test]
async fn titles_per_event() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let t = telegram(&server, settings());

    t.on_download(&fixtures::download(false))
        .await
        .expect("download");
    t.on_import_complete(&fixtures::import_complete())
        .await
        .expect("import complete");
    t.on_episode_file_delete(&fixtures::episode_delete())
        .await
        .expect("delete");
    t.on_series_add(&fixtures::series_add()).await.expect("add");
    t.on_series_delete(&fixtures::series_delete())
        .await
        .expect("series delete");
    t.on_health_issue(&fixtures::health())
        .await
        .expect("health");
    t.on_health_restored(&fixtures::health())
        .await
        .expect("restored");
    t.on_application_update(&fixtures::application_update())
        .await
        .expect("update");
    t.on_manual_interaction_required(&fixtures::manual_interaction())
        .await
        .expect("manual");
    t.test().await.expect("test");

    let requests = server.received_requests().await.expect("requests");
    let texts: Vec<String> = requests
        .iter()
        .map(|r| {
            let v: Value = serde_json::from_slice(&r.body).expect("json");
            assert!(v.get("message_thread_id").is_none());
            assert_eq!(v["link_preview_options"], json!({ "is_disabled": true }));
            v["text"].as_str().unwrap_or_default().to_string()
        })
        .collect();
    let titles: Vec<&str> = texts
        .iter()
        .map(|t| t.split('\n').next().unwrap_or_default())
        .collect();
    assert_eq!(
        titles,
        [
            "<b>Episode Downloaded</b>",
            "<b>Episode Downloaded</b>",
            "<b>Episode Deleted</b>",
            "<b>Series Added</b>",
            "<b>Series Deleted</b>",
            "<b>Health Check Failure</b>",
            "<b>Health Check Restored</b>",
            "<b>Application Updated</b>",
            "<b>Manual Interaction</b>",
            "<b>Test Notification</b>",
        ]
    );
    assert_eq!(
        texts[6],
        "<b>Health Check Restored</b>\nThe following issue is now resolved: Indexers unavailable due to failures: NZBgeek\n"
    );
    assert_eq!(
        texts[9],
        "<b>Test Notification</b>\nThis is a test message from Sonarr\n<a href=\"https://sonarr.tv\">Sonarr.tv</a>\n"
    );
}

#[tokio::test]
async fn bad_request_maps_to_setting() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "ok": false, "error_code": 400, "description": "Bad Request: chat not found"
        })))
        .mount(&server)
        .await;
    let err = telegram(&server, settings())
        .test()
        .await
        .expect_err("fails");
    match err {
        NotifyError::InvalidConfig(m) => {
            assert_eq!(m, "ChatId: Unable to connect: Bad Request: chat not found")
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn errors_do_not_leak_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string("Unauthorized"))
        .mount(&server)
        .await;
    let err = telegram(&server, settings())
        .test()
        .await
        .expect_err("fails");
    assert!(matches!(err, NotifyError::Auth(_)));
    assert!(!err.to_string().contains("123:ABC"));

    // Transport error (nothing listening): the URL with the token must not
    // appear in the error.
    let t = Telegram::new(settings(), "MySonarr")
        .expect("client")
        .with_base_url("http://127.0.0.1:9");
    let err = t.test().await.expect_err("fails");
    assert!(!err.to_string().contains("123:ABC"), "{err}");
}

#[test]
fn settings_validation_and_supports() {
    let s: TelegramSettings = serde_json::from_str(
        r#"{"botToken":"t","chatId":"1","topicId":null,"sendSilently":false,
            "includeAppNameInTitle":true,"includeInstanceNameInTitle":false,
            "metadataLinks":[0,3],"linkPreview":3}"#,
    )
    .expect("settings");
    s.validate().expect("valid");
    assert!(TelegramSettings {
        link_preview: 2,
        ..s.clone()
    }
    .validate()
    .is_err());
    assert!(TelegramSettings {
        link_preview: 1,
        metadata_links: vec![1],
        ..s.clone()
    }
    .validate()
    .is_err());
    assert!(TelegramSettings {
        topic_id: Some(1),
        ..s.clone()
    }
    .validate()
    .is_err());
    assert!(TelegramSettings {
        chat_id: String::new(),
        ..s.clone()
    }
    .validate()
    .is_err());
    assert_eq!(TelegramSettings::default().link_preview, -1);
    assert!(!format!("{s:?}").contains("botToken"));

    let t = Telegram::new(s, "x").expect("client");
    assert!(!t.supports(NotificationEvent::Rename));
    assert!(t.supports(NotificationEvent::Grab));
}
