//! Notifiarr tests.

use chrono::{TimeZone, Utc};
use serde_json::json;
use sonarr_notify::notifiarr::{Notifiarr, NotifiarrSettings};
use sonarr_notify::webhook::WebhookPayloadBuilder;
use sonarr_notify::{
    ApplicationUpdateMessage, CustomFormatInfo, DownloadClientSummary, DownloadMessage,
    EpisodeFileInfo, EpisodeInfo, GrabMessage, GrabbedReleaseSummary, HealthCheck,
    HealthCheckResult, ImageInfo, ImageType, Notification, NotificationEvent, NotifyError,
    QualityInfo, ReleaseSummary, SeriesInfo,
};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn context() -> WebhookPayloadBuilder {
    WebhookPayloadBuilder::new("Sonarr", "https://sonarr.example")
}

/// Notifiarr payloads are the webhook payloads (upstream `Notifiarr :
/// WebhookBase`).
fn to_json<T: serde::Serialize>(payload: T) -> serde_json::Value {
    serde_json::to_value(payload).unwrap()
}

fn notifiarr(server: &MockServer) -> Notifiarr {
    Notifiarr::with_client(
        NotifiarrSettings {
            api_key: "notifiarr-key".into(),
        },
        context(),
        client(),
    )
    .with_url(format!("{}/api/v1/notification/sonarr", server.uri()))
}

fn series() -> SeriesInfo {
    SeriesInfo {
        id: 1,
        title: "Series Title".into(),
        title_slug: "series-title".into(),
        path: "/tv/Series Title".into(),
        tvdb_id: 1234,
        tv_maze_id: 5,
        tmdb_id: 6,
        imdb_id: Some("tt0001".into()),
        year: 2020,
        genres: vec!["Drama".into()],
        images: vec![ImageInfo {
            cover_type: ImageType::Poster,
            url: Some("/MediaCover/1/poster.jpg".into()),
            remote_url: Some("https://img/poster.jpg".into()),
        }],
        tags: vec!["zeta".into(), "alpha".into()],
        original_language: Some("English".into()),
        ..Default::default()
    }
}

fn episode() -> EpisodeInfo {
    EpisodeInfo {
        id: 10,
        series_id: 1,
        tvdb_id: 99,
        season_number: 1,
        episode_number: 2,
        title: "Pilot".into(),
        air_date: Some("2020-01-02".into()),
        air_date_utc: Some(Utc.with_ymd_and_hms(2020, 1, 2, 3, 0, 0).unwrap()),
        ..Default::default()
    }
}

fn expected_series() -> serde_json::Value {
    json!({
        "id": 1, "title": "Series Title", "titleSlug": "series-title", "path": "/tv/Series Title",
        "tvdbId": 1234, "tvMazeId": 5, "tmdbId": 6, "imdbId": "tt0001", "malIds": [], "aniListIds": [],
        "type": "standard", "year": 2020, "genres": ["Drama"],
        "images": [{"coverType": "poster", "url": "/MediaCover/1/poster.jpg", "remoteUrl": "https://img/poster.jpg"}],
        "tags": ["alpha", "zeta"],
        "originalLanguage": {"id": 1, "name": "English"}
    })
}

fn expected_episode() -> serde_json::Value {
    json!({
        "id": 10, "episodeNumber": 2, "seasonNumber": 1, "title": "Pilot", "airDate": "2020-01-02",
        "airDateUtc": "2020-01-02T03:00:00Z", "seriesId": 1, "tvdbId": 99
    })
}

#[test]
fn grab_payload_matches_upstream_shape() {
    let message = GrabMessage {
        message: "ignored".into(),
        series: series(),
        episodes: vec![episode()],
        release: ReleaseSummary {
            release_title: "Series.Title.S01E02.720p.HDTV-GRP".into(),
            indexer: "Indexer".into(),
            size: 1000,
            quality: QualityInfo {
                name: "HDTV-720p".into(),
                version: 1,
                real: 0,
                ..Default::default()
            },
            release_group: Some("GRP".into()),
            custom_formats: vec![CustomFormatInfo {
                id: 3,
                name: "x265".into(),
            }],
            custom_format_score: 10,
            languages: vec!["English".into()],
            indexer_flags: vec!["Freeleech".into()],
            ..Default::default()
        },
        quality: QualityInfo {
            name: "HDTV-720p".into(),
            version: 1,
            real: 0,
            ..Default::default()
        },
        download_client: Some(DownloadClientSummary {
            name: "SAB".into(),
            type_name: "SABnzbd".into(),
        }),
        download_id: Some("abc".into()),
    };
    assert_eq!(
        to_json(context().grab(&message)),
        json!({
            "eventType": "Grab",
            "instanceName": "Sonarr",
            "applicationUrl": "https://sonarr.example",
            "series": expected_series(),
            "episodes": [expected_episode()],
            "release": {
                "quality": "HDTV-720p", "qualityVersion": 1, "releaseGroup": "GRP",
                "releaseTitle": "Series.Title.S01E02.720p.HDTV-GRP", "indexer": "Indexer", "size": 1000,
                "customFormatScore": 10, "customFormats": ["x265"],
                "languages": [{"id": 1, "name": "English"}], "indexerFlags": ["Freeleech"]
            },
            "downloadClient": "SAB",
            "downloadClientType": "SABnzbd",
            "downloadId": "abc",
            "customFormatInfo": {"customFormats": [{"id": 3, "name": "x265"}], "customFormatScore": 10}
        })
    );
}

#[test]
fn download_payload_with_upgrade() {
    let file = EpisodeFileInfo {
        id: 4,
        relative_path: "Season 01/S01E02.mkv".into(),
        path: "/tv/Series Title/Season 01/S01E02.mkv".into(),
        quality: QualityInfo {
            name: "WEBDL-1080p".into(),
            version: 2,
            real: 0,
            ..Default::default()
        },
        size: 5,
        date_added: Some(Utc.with_ymd_and_hms(2024, 5, 6, 7, 8, 9).unwrap()),
        languages: vec!["French".into()],
        ..Default::default()
    };
    let old = EpisodeFileInfo {
        id: 3,
        relative_path: "Season 01/old.mkv".into(),
        recycle_bin_path: Some("/recycle/old.mkv".into()),
        ..Default::default()
    };
    let message = DownloadMessage {
        series: series(),
        episodes: vec![episode()],
        episode_file: file,
        old_files: vec![old],
        source_path: Some("/downloads/x.mkv".into()),
        release: Some(GrabbedReleaseSummary {
            release_title: "Rel".into(),
            indexer: "Idx".into(),
            size: Some(9),
            release_type: Some("singleEpisode".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let p = to_json(context().download(&message));
    assert_eq!(p["eventType"], "Download");
    assert_eq!(p["isUpgrade"], true);
    assert_eq!(
        p["episodeFile"],
        json!({
            "id": 4, "relativePath": "Season 01/S01E02.mkv", "path": "/tv/Series Title/Season 01/S01E02.mkv",
            "quality": "WEBDL-1080p", "qualityVersion": 2, "size": 5, "dateAdded": "2024-05-06T07:08:09Z",
            "languages": [{"id": 2, "name": "French"}], "sourcePath": "/downloads/x.mkv"
        })
    );
    assert_eq!(
        p["deletedFiles"][0]["path"],
        "/tv/Series Title/Season 01/old.mkv"
    );
    assert_eq!(p["deletedFiles"][0]["recycleBinPath"], "/recycle/old.mkv");
    assert_eq!(
        p["release"],
        json!({"releaseTitle": "Rel", "indexer": "Idx", "size": 9, "indexerFlags": [], "releaseType": "singleEpisode"})
    );
    assert!(p.get("downloadClient").is_none());
}

#[test]
fn health_and_update_payloads() {
    let check = HealthCheck {
        source: "IndexerStatusCheck".into(),
        kind: HealthCheckResult::Warning,
        message: "Indexers unavailable".into(),
        wiki_url: Some("https://wiki.servarr.com/sonarr/system#indexers".into()),
    };
    assert_eq!(
        to_json(context().health(&check)),
        json!({
            "eventType": "Health", "instanceName": "Sonarr", "level": "warning",
            "message": "Indexers unavailable", "type": "IndexerStatusCheck",
            "wikiUrl": "https://wiki.servarr.com/sonarr/system#indexers"
        })
    );
    assert_eq!(
        to_json(context().health_restored(&check))["eventType"],
        "HealthRestored"
    );
    let update = ApplicationUpdateMessage {
        message: "Sonarr updated".into(),
        previous_version: "4.0.0".into(),
        new_version: "4.0.1".into(),
    };
    assert_eq!(
        to_json(context().application_update(&update)),
        json!({
            "eventType": "ApplicationUpdate", "instanceName": "Sonarr",
            "message": "Sonarr updated", "previousVersion": "4.0.0", "newVersion": "4.0.1"
        })
    );
}

#[tokio::test]
async fn sends_payload_with_api_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/notification/sonarr"))
        .and(header("X-API-Key", "notifiarr-key"))
        .and(header("accept", "application/json"))
        .and(body_json(to_json(context().test())))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    notifiarr(&server).test().await.unwrap();
}

#[test]
fn test_payload_matches_upstream() {
    assert_eq!(
        to_json(context().test()),
        json!({
            "eventType": "Test", "instanceName": "Sonarr", "applicationUrl": "https://sonarr.example",
            "series": {"id": 1, "title": "Test Title", "path": "C:\\testpath", "tvdbId": 1234,
                       "tvMazeId": 0, "tmdbId": 0, "type": "standard", "year": 0, "tags": ["test-tag"]},
            "episodes": [{"id": 123, "episodeNumber": 1, "seasonNumber": 1, "title": "Test title",
                          "seriesId": 0, "tvdbId": 0}]
        })
    );
}

async fn status_result(status: u16) -> Result<(), NotifyError> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(status))
        .mount(&server)
        .await;
    notifiarr(&server)
        .on_health_issue(&HealthCheck::default())
        .await
}

#[tokio::test]
async fn status_mapping() {
    assert!(matches!(
        status_result(401).await,
        Err(NotifyError::Auth(ref m)) if m == "API key is invalid"
    ));
    assert!(status_result(400).await.is_ok());
    assert!(matches!(
        status_result(503).await,
        Err(NotifyError::HttpStatus { status: 503, ref message }) if message == "Unable to send notification. Service Unavailable"
    ));
    assert!(matches!(
        status_result(522).await,
        Err(NotifyError::HttpStatus { ref message, .. }) if message == "Cloudflare Related HTTP Error - Unable to send notification"
    ));
    assert!(matches!(
        status_result(418).await,
        Err(NotifyError::HttpStatus { ref message, .. }) if message == "Unknown HTTP Error - Unable to send notification"
    ));
}

#[tokio::test]
async fn test_failure_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = notifiarr(&server).test().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "authentication failed: Unable to send test message: API key is invalid"
    );
}

#[test]
fn supports_everything() {
    let n = Notifiarr::with_client(NotifiarrSettings::default(), context(), client());
    assert_eq!(n.name(), "Notifiarr");
    assert!(n.supports(NotificationEvent::Rename));
    assert!(n.supports(NotificationEvent::ManualInteractionRequired));
    assert!(NotifiarrSettings::default().validate().is_err());
}
