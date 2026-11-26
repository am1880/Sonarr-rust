//! Gotify tests.

use serde_json::json;
use sonarr_notify::gotify::{Gotify, GotifySettings};
use sonarr_notify::{
    DownloadMessage, HealthCheck, ImageInfo, ImageType, Notification, NotificationEvent,
    NotifyError, SeriesInfo,
};
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn gotify(server: &MockServer, settings: GotifySettings) -> Gotify {
    let settings = GotifySettings {
        server: format!("{}/", server.uri()),
        app_token: "app-token".into(),
        ..settings
    };
    Gotify::with_client(settings, client())
}

fn series() -> SeriesInfo {
    SeriesInfo {
        title: "Series".into(),
        tvdb_id: 42,
        tv_maze_id: 7,
        images: vec![ImageInfo {
            cover_type: ImageType::Poster,
            url: Some("/MediaCover/1/poster.jpg".into()),
            remote_url: Some("https://artworks.thetvdb.com/poster.jpg".into()),
        }],
        ..Default::default()
    }
}

#[tokio::test]
async fn plain_text_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/message"))
        .and(query_param("token", "app-token"))
        .and(body_json(json!({
            "title": "Health Check Failure",
            "message": "Disk full\n",
            "priority": 8,
            "extras": {"client::display": {"contentType": "text/plain"}}
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let settings = GotifySettings {
        priority: 8,
        include_series_poster: true,
        metadata_links: vec![1],
        ..Default::default()
    };
    let check = HealthCheck {
        message: "Disk full".into(),
        ..Default::default()
    };
    gotify(&server, settings)
        .on_health_issue(&check)
        .await
        .unwrap();
}

#[tokio::test]
async fn markdown_message_with_poster_and_links() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/message"))
        .and(body_json(json!({
            "title": "Episode Downloaded",
            "message": "Series - S01E01\n\r![](https://artworks.thetvdb.com/poster.jpg)\n\n[TVDb](http://www.thetvdb.com/?tab=series&id=42)\n[TVMaze](http://www.tvmaze.com/shows/7/_)\n[Trakt](http://trakt.tv/search/tvdb/42?id_type=show)\n",
            "priority": 5,
            "extras": {
                "client::display": {"contentType": "text/markdown"},
                "client::notification": {
                    "bigImageUrl": "https://artworks.thetvdb.com/poster.jpg",
                    "click": {"url": "http://www.tvmaze.com/shows/7/_"}
                }
            }
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let settings = GotifySettings {
        include_series_poster: true,
        metadata_links: vec![1, 2, 3],
        preferred_metadata_link: 2,
        ..Default::default()
    };
    let message = DownloadMessage {
        message: "Series - S01E01".into(),
        series: series(),
        ..Default::default()
    };
    gotify(&server, settings)
        .on_download(&message)
        .await
        .unwrap();
}

#[tokio::test]
async fn unauthorized_maps_to_auth_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let check = HealthCheck::default();
    let err = gotify(&server, GotifySettings::default())
        .on_health_issue(&check)
        .await
        .unwrap_err();
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "Unauthorized - AuthToken is invalid"));
}

#[tokio::test]
async fn other_status_maps_to_http_status() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = gotify(&server, GotifySettings::default())
        .on_health_issue(&HealthCheck::default())
        .await
        .unwrap_err();
    assert!(matches!(err, NotifyError::HttpStatus { status: 500, .. }));
}

#[tokio::test]
async fn test_sends_test_payload() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/message"))
        .and(body_json(json!({
            "title": "Test Notification",
            "message": "This is a test message from Sonarr\n\r![](https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/128.png)\n\n[Sonarr.tv](https://sonarr.tv)\n",
            "priority": 5,
            "extras": {
                "client::display": {"contentType": "text/markdown"},
                "client::notification": {
                    "bigImageUrl": "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/128.png",
                    "click": {"url": "https://sonarr.tv"}
                }
            }
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let settings = GotifySettings {
        include_series_poster: true,
        metadata_links: vec![0],
        preferred_metadata_link: 0,
        ..Default::default()
    };
    gotify(&server, settings).test().await.unwrap();
}

#[tokio::test]
async fn test_failure_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = gotify(&server, GotifySettings::default())
        .test()
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send test message: Unauthorized - AuthToken is invalid"
    );
}

#[test]
fn supports_and_defaults() {
    let g = Gotify::with_client(GotifySettings::default(), client());
    assert_eq!(g.name(), "Gotify");
    assert!(!g.supports(NotificationEvent::Rename));
    assert!(g.supports(NotificationEvent::Grab));
    let s: GotifySettings =
        serde_json::from_str(r#"{"server":"http://g","appToken":"t"}"#).unwrap();
    assert_eq!(s.priority, 5);
    assert_eq!(s.preferred_metadata_link, 1);
}
