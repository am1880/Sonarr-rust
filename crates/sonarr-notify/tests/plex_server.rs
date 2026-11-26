//! Plex Media Server tests (ports `PlexServerServiceFixture`).

use sonarr_notify::plex::{PlexServer, PlexServerSettings};
use sonarr_notify::{
    DownloadMessage, Notification, NotificationEvent, NotifyError, SeriesDeleteMessage, SeriesInfo,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/plex/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn plex(server: &MockServer, settings: PlexServerSettings) -> PlexServer {
    let settings = PlexServerSettings {
        host: "127.0.0.1".into(),
        port: i32::from(server.address().port()),
        auth_token: "secret-token".into(),
        ..settings
    };
    PlexServer::with_client(settings, "client-id", client())
}

fn series() -> SeriesInfo {
    SeriesInfo {
        id: 1,
        title: "Series Title".into(),
        path: "/Test/TV/Series Title".into(),
        ..Default::default()
    }
}

async fn mount_identity(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/identity"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("identity.json")))
        .mount(server)
        .await;
}

fn sections_body(sections: &[(i64, &[&str])]) -> String {
    let dirs: Vec<serde_json::Value> = sections
        .iter()
        .map(|(id, paths)| {
            serde_json::json!({
                "key": id.to_string(),
                "type": "show",
                "Location": paths.iter().enumerate().map(|(i, p)| serde_json::json!({"id": i, "path": p})).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({"MediaContainer": {"Directory": dirs}}).to_string()
}

async fn mount_sections(server: &MockServer, body: String) {
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .and(query_param("X-Plex-Token", "secret-token"))
        .and(query_param("X-Plex-Client-Identifier", "client-id"))
        .and(query_param("X-Plex-Product", "Sonarr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(server)
        .await;
}

async fn expect_refresh(server: &MockServer, section: i64, times: u64) {
    Mock::given(method("GET"))
        .and(path(format!("/library/sections/{section}/refresh")))
        .and(query_param("path", "/Test/TV/Series Title"))
        .respond_with(ResponseTemplate::new(200))
        .expect(times)
        .mount(server)
        .await;
}

#[tokio::test]
async fn should_update_all_sections_matching_the_series_path() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(
        &server,
        sections_body(&[(1, &["/Test/TV"]), (2, &["/Test/TV"])]),
    )
    .await;
    expect_refresh(&server, 1, 1).await;
    expect_refresh(&server, 2, 1).await;

    plex(&server, PlexServerSettings::default())
        .update_library(&[series()])
        .await
        .unwrap();
}

#[tokio::test]
async fn should_update_only_the_matching_section_when_a_single_section_matches() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(&server, fixture("sections.json")).await;
    expect_refresh(&server, 1, 1).await;
    expect_refresh(&server, 2, 0).await;

    plex(&server, PlexServerSettings::default())
        .update_library(&[series()])
        .await
        .unwrap();
}

#[tokio::test]
async fn should_only_update_a_section_once_when_multiple_locations_match() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(&server, sections_body(&[(1, &["/Test/TV", "/Test/TV/"])])).await;
    expect_refresh(&server, 1, 1).await;

    plex(&server, PlexServerSettings::default())
        .update_library(&[series()])
        .await
        .unwrap();
}

#[tokio::test]
async fn should_fall_back_to_updating_every_section_when_none_match() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(
        &server,
        sections_body(&[(1, &["/Test/OtherTv"]), (2, &["/Test/OtherTv2"])]),
    )
    .await;
    for (section, location) in [(1, "/Test/OtherTv"), (2, "/Test/OtherTv2")] {
        Mock::given(method("GET"))
            .and(path(format!("/library/sections/{section}/refresh")))
            .and(query_param("path", format!("{location}/Series Title")))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
    }

    plex(&server, PlexServerSettings::default())
        .update_library(&[series()])
        .await
        .unwrap();
}

#[tokio::test]
async fn maps_paths_for_partial_scan() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(
        &server,
        sections_body(&[(1, &["/data/tv"]), (2, &["/elsewhere"])]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/1/refresh"))
        .and(query_param("path", "/data/tv/Series Title"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/2/refresh"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let settings = PlexServerSettings {
        map_from: "/Test/TV".into(),
        map_to: "/data/tv".into(),
        ..Default::default()
    };
    plex(&server, settings)
        .update_library(&[series()])
        .await
        .unwrap();
}

#[tokio::test]
async fn legacy_sections_format_is_supported() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(&server, fixture("sections_legacy.json")).await;
    expect_refresh(&server, 5, 1).await;

    plex(&server, PlexServerSettings::default())
        .update_library(&[series()])
        .await
        .unwrap();
}

#[tokio::test]
async fn bad_version_fails_update() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/identity"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"MediaContainer":{"version":"1.3.0.3000-abc"}}"#),
        )
        .mount(&server)
        .await;

    // A distinct host keeps the (process-wide) version cache entry away from
    // the other tests, which may reuse this mock server's port.
    let settings = PlexServerSettings {
        host: "localhost".into(),
        port: i32::from(server.address().port()),
        ..Default::default()
    };
    let err = PlexServer::with_client(settings, "client-id", client())
        .update_library(&[series()])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("upgrade to PMS 1.3.1"), "{err}");
}

#[tokio::test]
async fn on_download_updates_library() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(&server, fixture("sections.json")).await;
    expect_refresh(&server, 1, 1).await;

    let message = DownloadMessage {
        series: series(),
        ..Default::default()
    };
    let n = plex(&server, PlexServerSettings::default());
    n.on_download(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn update_library_disabled_sends_nothing() {
    let server = MockServer::start().await;
    let message = DownloadMessage {
        series: series(),
        ..Default::default()
    };
    let settings = PlexServerSettings {
        update_library: false,
        ..Default::default()
    };
    let n = plex(&server, settings);
    n.on_download(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn series_delete_without_files_is_ignored() {
    let server = MockServer::start().await;
    let message = SeriesDeleteMessage {
        series: series(),
        deleted_files: false,
        ..Default::default()
    };
    let n = plex(&server, PlexServerSettings::default());
    n.on_series_delete(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn test_succeeds_with_tv_sections() {
    let server = MockServer::start().await;
    mount_sections(&server, fixture("sections.json")).await;
    plex(&server, PlexServerSettings::default())
        .test()
        .await
        .unwrap();
}

#[tokio::test]
async fn test_requires_a_tv_library() {
    let server = MockServer::start().await;
    mount_sections(&server, r#"{"MediaContainer":{"Directory":[]}}"#.into()).await;
    let err = plex(&server, PlexServerSettings::default())
        .test()
        .await
        .unwrap_err();
    assert!(
        matches!(err, NotifyError::InvalidConfig(ref m) if m == "At least one TV library is required")
    );
}

#[tokio::test]
async fn test_reports_invalid_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = plex(&server, PlexServerSettings::default())
        .test()
        .await
        .unwrap_err();
    assert!(matches!(err, NotifyError::Auth(ref m) if m == "Authentication Token is invalid"));
}

#[tokio::test]
async fn test_reports_server_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = plex(&server, PlexServerSettings::default())
        .test()
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to connect: Unable to connect to Plex Media Server. Status Code: 500"
    );
}

#[tokio::test]
async fn test_reports_errors_in_body() {
    let server = MockServer::start().await;
    mount_sections(&server, r#"{"MediaContainer":{"error":"Nope"}}"#.into()).await;
    let err = plex(&server, PlexServerSettings::default())
        .test()
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "Unable to connect: Nope");
}

#[tokio::test]
async fn test_validates_settings() {
    let p = PlexServer::with_client(PlexServerSettings::default(), "id", client());
    assert!(matches!(
        p.test().await.unwrap_err(),
        NotifyError::Validation(ref f) if f.iter().any(|f| f.property_name == "Host")
    ));
}

#[test]
fn supports_upstream_events() {
    let p = PlexServer::with_client(PlexServerSettings::default(), "id", client());
    assert_eq!(p.name(), "Plex Media Server");
    assert!(p.supports(NotificationEvent::Download));
    assert!(p.supports(NotificationEvent::Rename));
    assert!(p.supports(NotificationEvent::SeriesDelete));
    assert!(!p.supports(NotificationEvent::Grab));
    assert!(!p.supports(NotificationEvent::HealthIssue));
    assert!(!p.supports(NotificationEvent::ManualInteractionRequired));
}

#[test]
fn settings_round_trip_upstream_json() {
    let json = r#"{"host":"plex","port":32400,"useSsl":true,"urlBase":"/plex","authToken":"t","signIn":"startOAuth","updateLibrary":true,"mapFrom":"","mapTo":""}"#;
    let s: PlexServerSettings = serde_json::from_str(json).unwrap();
    assert!(s.use_ssl);
    assert_eq!(s.url_base, "/plex");
    let back: serde_json::Value = serde_json::to_value(&s).unwrap();
    assert_eq!(
        back,
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    );
}

#[tokio::test]
async fn updates_are_deferred_and_batched_until_process_queue() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    mount_sections(&server, sections_body(&[(1, &["/Test/TV"])])).await;
    expect_refresh(&server, 1, 1).await;

    let message = DownloadMessage {
        series: series(),
        ..Default::default()
    };
    let n = plex(&server, PlexServerSettings::default());
    n.on_download(&message).await.unwrap();
    n.on_download(&message).await.unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
    n.process_queue().await.unwrap();
    // Drained: nothing more to do.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn partial_scan_uses_the_series_root_folder() {
    let server = MockServer::start().await;
    mount_identity(&server).await;
    // Only the configured root folder `/Test` is a section location; the
    // series' parent directory `/Test/TV` is not.
    mount_sections(&server, sections_body(&[(3, &["/Test"])])).await;
    expect_refresh(&server, 3, 1).await;

    let message = DownloadMessage {
        series: SeriesInfo {
            root_folder_path: Some("/Test".into()),
            ..series()
        },
        ..Default::default()
    };
    let n = plex(&server, PlexServerSettings::default());
    n.on_download(&message).await.unwrap();
    n.process_queue().await.unwrap();
}
