//! Trakt collection sync.

use chrono::{Duration, Utc};
use serde_json::{json, Value};
use sonarr_notify::trakt::{oauth_url, Trakt, TraktSettings};
use sonarr_notify::{
    DownloadMessage, EpisodeDeleteMessage, EpisodeFileInfo, EpisodeInfo, ImportCompleteMessage,
    MediaInfoSummary, Notification, NotifyError, QualityInfo, SeriesAddMessage, SeriesInfo,
    ValidationFailure,
};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn settings(expires_in: Duration) -> TraktSettings {
    TraktSettings {
        access_token: "access".into(),
        refresh_token: "refresh".into(),
        expires: Some(Utc::now() + expires_in),
        auth_user: "me".into(),
        ..Default::default()
    }
}

fn trakt(server: &MockServer, settings: TraktSettings) -> Trakt {
    Trakt::with_client(settings, client())
        .with_urls(server.uri(), format!("{}/renew", server.uri()))
}

fn series() -> SeriesInfo {
    SeriesInfo {
        id: 1,
        title: "Series Title".into(),
        year: 2020,
        tvdb_id: 1234,
        imdb_id: Some("tt0001".into()),
        ..Default::default()
    }
}

fn episode(id: i32, number: i32) -> EpisodeInfo {
    EpisodeInfo {
        id,
        season_number: 2,
        episode_number: number,
        ..Default::default()
    }
}

fn file() -> EpisodeFileInfo {
    EpisodeFileInfo {
        relative_path: "Season 02/S02E03.mkv".into(),
        quality: QualityInfo {
            name: "Bluray-1080p".into(),
            resolution: 1080,
            source: Some("bluray".into()),
            ..Default::default()
        },
        media_info: Some(MediaInfoSummary {
            audio_channels: 7.1,
            audio_codec: Some("TrueHD Atmos".into()),
            scan_type: Some("Interlaced".into()),
            video_hdr_format: Some("DolbyVisionHdr10".into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

async fn collection_requests(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path().starts_with("/sync/collection"))
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn download_adds_episode_with_media_details() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync/collection"))
        .and(header("trakt-api-version", "2"))
        .and(header("authorization", "Bearer access"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    let n = trakt(&server, settings(Duration::days(30)));
    n.on_download(&DownloadMessage {
        series: series(),
        episodes: vec![episode(10, 3)],
        episode_file: file(),
        ..Default::default()
    })
    .await
    .unwrap();

    let mut body = collection_requests(&server).await.remove(0);
    let collected_at = body["shows"][0]["seasons"][0]["episodes"][0]
        .as_object_mut()
        .unwrap()
        .remove("collected_at");
    assert!(collected_at.is_some_and(|c| c.as_str().is_some()));
    assert_eq!(
        body,
        json!({"shows": [{
            "title": "Series Title", "year": 2020,
            "ids": {"trakt": 0, "imdb": "tt0001", "tvdb": 1234},
            "seasons": [{"number": 2, "episodes": [{
                "number": 3, "resolution": "hd_1080i", "hdr": "hdr10",
                "audio_channels": "7.1", "audio": "dolby_atmos", "media_type": "bluray"
            }]}]
        }]})
    );
    // No renewal was needed.
    assert!(n.updated_settings().is_none());
}

#[tokio::test]
async fn import_complete_adds_each_file_with_its_episodes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync/collection"))
        .respond_with(ResponseTemplate::new(201))
        .expect(2)
        .mount(&server)
        .await;
    let first = EpisodeFileInfo {
        episode_ids: vec![10],
        ..file()
    };
    let second = EpisodeFileInfo {
        episode_ids: vec![11],
        ..file()
    };
    trakt(&server, settings(Duration::days(30)))
        .on_import_complete(&ImportCompleteMessage {
            series: series(),
            episodes: vec![episode(10, 3), episode(11, 4)],
            episode_files: vec![first, second],
            ..Default::default()
        })
        .await
        .unwrap();
    let numbers: Vec<_> = collection_requests(&server)
        .await
        .iter()
        .map(|b| b["shows"][0]["seasons"][0]["episodes"][0]["number"].clone())
        .collect();
    assert_eq!(numbers, [json!(3), json!(4)]);
}

#[tokio::test]
async fn deletes_and_series_payloads() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let n = trakt(&server, settings(Duration::days(30)));
    n.on_episode_file_delete(&EpisodeDeleteMessage {
        series: series(),
        episodes: vec![episode(10, 3)],
        episode_file: file(),
        ..Default::default()
    })
    .await
    .unwrap();
    n.on_series_add(&SeriesAddMessage {
        series: series(),
        ..Default::default()
    })
    .await
    .unwrap();

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].url.path(), "/sync/collection/remove");
    let delete: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        delete["shows"][0]["seasons"][0]["episodes"][0],
        json!({"number": 3, "collected_at": "0001-01-01T00:00:00"})
    );
    let add: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(
        add,
        json!({"shows": [{"title": "Series Title", "year": 2020,
                          "ids": {"trakt": 0, "imdb": "tt0001", "tvdb": 1234}}]})
    );
}

#[tokio::test]
async fn expiring_tokens_are_renewed_and_offered_for_saving() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/renew"))
        .and(query_param("refresh_token", "refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "new-access", "token_type": "bearer",
            "expires_in": 7776000, "refresh_token": "new-refresh"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sync/collection"))
        .and(header("authorization", "Bearer new-access"))
        .and(body_partial_json(
            json!({"shows": [{"title": "Series Title"}]}),
        ))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    let n = trakt(&server, settings(Duration::minutes(1)));
    n.on_series_add(&SeriesAddMessage {
        series: series(),
        ..Default::default()
    })
    .await
    .unwrap();
    let saved = n.updated_settings().expect("renewed settings");
    assert_eq!(saved["accessToken"], "new-access");
    assert_eq!(saved["refreshToken"], "new-refresh");
    assert_eq!(saved["authUser"], "me");
    assert!(n.updated_settings().is_none());
}

#[tokio::test]
async fn test_reports_invalid_token_on_token_field() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/users/settings"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(
        trakt(&server, settings(Duration::days(30)))
            .test_failures()
            .await,
        vec![ValidationFailure::new("Token", "Access Token is invalid")]
    );

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/users/settings"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"user": {"ids": {"slug": "me"}}})),
        )
        .mount(&server)
        .await;
    let n = trakt(&server, settings(Duration::days(30)));
    n.test().await.unwrap();
    assert_eq!(n.user_name().await.unwrap().as_deref(), Some("me"));
}

#[test]
fn settings_round_trip_upstream_json() {
    let s: TraktSettings = serde_json::from_value(json!({
        "accessToken": "a", "refreshToken": "r",
        "expires": "2030-01-02T03:04:05Z", "authUser": "me", "signIn": "startOAuth"
    }))
    .unwrap();
    assert!(s.validate().is_ok());
    assert_eq!(
        serde_json::to_value(&s).unwrap()["expires"],
        "2030-01-02T03:04:05Z"
    );
    let unset: TraktSettings =
        serde_json::from_value(json!({"expires": "0001-01-01T00:00:00Z"})).unwrap();
    assert!(unset.expires.is_none());
    assert!(matches!(unset.validate(), Err(NotifyError::Validation(ref f)) if f.len() == 3));
    assert!(oauth_url("http://localhost:8989/oauth.html")
        .starts_with("https://trakt.tv/oauth/authorize?client_id="));
}
