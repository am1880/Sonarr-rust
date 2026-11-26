//! Flood client tests against a mocked Flood REST API (upstream has no
//! Flood fixture; these cover add, list mapping, remove, tags and auth).

use serde_json::{json, Value};
use sonarr_download::flood::{Flood, FloodSettings};
use sonarr_download::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientItem,
    DownloadItemStatus, ReleaseSeriesInfo, RemoteRelease, SeedConfigProvider,
    TorrentSeedConfiguration,
};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MAGNET: &str = "magnet:?xt=urn:btih:5dee65101db281ac9c46344cd6b175cdcad53426&dn=download";
const HASH: &str = "5DEE65101DB281AC9C46344CD6B175CDCAD53426";

fn settings(server: &MockServer) -> FloodSettings {
    let url = url::Url::parse(&server.uri()).unwrap();
    FloodSettings {
        host: url.host_str().unwrap().to_string(),
        port: url.port().unwrap(),
        username: "user".into(),
        password: "pass".into(),
        ..Default::default()
    }
}

async fn mount_auth(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/api/auth/authenticate"))
        .and(body_json(json!({ "username": "user", "password": "pass" })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "jwt=token123; Path=/; HttpOnly")
                .set_body_json(json!({ "success": true })),
        )
        .mount(server)
        .await;
}

async fn mount_torrents(server: &MockServer, torrents: Value) {
    Mock::given(method("GET"))
        .and(path("/api/torrents"))
        .and(header("cookie", "jwt=token123"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "id": 1, "torrents": torrents })),
        )
        .mount(server)
        .await;
}

fn torrent(status: &[&str], tags: &[&str]) -> Value {
    json!({
        "bytesDone": 400,
        "directory": "/downloads/Show.S01E01",
        "eta": 30,
        "message": "",
        "name": "Show.S01E01",
        "ratio": 1.5,
        "sizeBytes": 1000,
        "status": status,
        "tags": tags,
        "dateFinished": 0
    })
}

fn magnet_release() -> RemoteRelease {
    RemoteRelease {
        title: "Show.S01E01".into(),
        download_url: Some(MAGNET.into()),
        indexer: "Torznab".into(),
        quality: Some("HDTV-720p".into()),
        series: Some(ReleaseSeriesInfo {
            title_slug: "show".into(),
            year: 2020,
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn download_magnet_posts_add_urls_with_tags_destination_and_start() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/torrents/add-urls"))
        .and(header("cookie", "jwt=token123"))
        .and(body_json(json!({
            "urls": [MAGNET],
            "tags": ["sonarr", "show", "Torznab"],
            "destination": "/tv",
            "start": true
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let s = FloodSettings {
        destination: Some("/tv".into()),
        additional_tags: vec![0, 5],
        ..settings(&server)
    };
    let id = Flood::new(s)
        .unwrap()
        .download(&magnet_release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, HASH);
}

#[tokio::test]
async fn download_torrent_file_posts_add_files_base64() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    let torrent_bytes =
        b"d4:infod6:lengthi1e4:name1:a12:piece lengthi1e6:pieces20:aaaaaaaaaaaaaaaaaaaaee".to_vec();
    Mock::given(method("GET"))
        .and(path("/release.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent_bytes.clone()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/torrents/add-files"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let s = FloodSettings {
        start_on_add: false,
        ..settings(&server)
    };
    let release = RemoteRelease {
        title: "Show.S01E01".into(),
        download_url: Some(format!("{}/release.torrent", server.uri())),
        ..Default::default()
    };
    let id = Flood::new(s)
        .unwrap()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id.len(), 40);

    let requests = server.received_requests().await.unwrap();
    let add = requests
        .iter()
        .find(|r| r.url.path() == "/api/torrents/add-files")
        .unwrap();
    let body: Value = serde_json::from_slice(&add.body).unwrap();
    use base64::Engine as _;
    assert_eq!(
        body["files"][0],
        base64::engine::general_purpose::STANDARD.encode(&torrent_bytes)
    );
    assert_eq!(body["tags"], json!(["sonarr"]));
    assert!(body.get("start").is_none());
    assert!(body.get("destination").is_none());
}

#[tokio::test]
async fn magnet_redirect_from_torrent_url_is_followed() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("GET"))
        .and(path("/redirect.torrent"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", MAGNET))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/torrents/add-urls"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let release = RemoteRelease {
        title: "Show.S01E01".into(),
        download_url: Some(format!("{}/redirect.torrent", server.uri())),
        ..Default::default()
    };
    let id = Flood::new(settings(&server))
        .unwrap()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, HASH);
}

#[tokio::test]
async fn get_items_maps_each_status() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    mount_torrents(
        &server,
        json!({
            "A": torrent(&["seeding", "active"], &["sonarr"]),
            "B": torrent(&["complete", "inactive"], &["sonarr"]),
            "C": torrent(&["stopped"], &["sonarr"]),
            "D": torrent(&["error"], &["sonarr"]),
            "E": torrent(&["downloading"], &["sonarr", "extra"]),
            "F": torrent(&["checking"], &["sonarr"]),
            "G": torrent(&["downloading"], &["other"])
        }),
    )
    .await;

    let items = Flood::new(settings(&server))
        .unwrap()
        .get_items()
        .await
        .unwrap();
    let status = |id: &str| items.iter().find(|i| i.download_id == id).map(|i| i.status);
    assert_eq!(items.len(), 6);
    assert_eq!(status("A"), Some(DownloadItemStatus::Completed));
    assert_eq!(status("B"), Some(DownloadItemStatus::Completed));
    assert_eq!(status("C"), Some(DownloadItemStatus::Paused));
    assert_eq!(status("D"), Some(DownloadItemStatus::Warning));
    assert_eq!(status("E"), Some(DownloadItemStatus::Downloading));
    assert_eq!(status("F"), Some(DownloadItemStatus::Queued));
    assert_eq!(status("G"), None);

    let e = items.iter().find(|i| i.download_id == "E").unwrap();
    assert_eq!(e.title, "Show.S01E01");
    assert_eq!(e.category.as_deref(), Some("sonarr"));
    assert_eq!(e.remaining_size, 600);
    assert_eq!(e.total_size, 1000);
    assert_eq!(e.seed_ratio, Some(1.5));
    assert_eq!(e.remaining_time, Some(std::time::Duration::from_secs(30)));
    assert_eq!(e.output_path.as_deref(), Some("/downloads/Show.S01E01"));
    assert!(!e.can_be_removed && !e.can_move_files);

    // Authentication happened once; the cookie is cached.
    let auths = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/auth/authenticate")
        .count();
    assert_eq!(auths, 1);
}

#[tokio::test]
async fn completed_item_is_removable_after_seed_goal() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    mount_torrents(&server, json!({ HASH: torrent(&["seeding"], &["sonarr"]) })).await;
    Mock::given(method("POST"))
        .and(path("/api/torrents/add-urls"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    // Core's seed-config provider knows the goals recorded at grab time.
    struct Goals;
    #[async_trait::async_trait]
    impl SeedConfigProvider for Goals {
        async fn get_seed_configuration(
            &self,
            info_hash: &str,
        ) -> Option<TorrentSeedConfiguration> {
            (info_hash == HASH).then_some(TorrentSeedConfiguration {
                ratio: Some(1.0),
                seed_time: None,
            })
        }
    }
    let flood = Flood::from_definition(
        DownloadClientDefinition::default(),
        settings(&server),
        reqwest::Client::new(),
        ClientPorts {
            seed_config: Some(std::sync::Arc::new(Goals)),
            ..Default::default()
        },
    )
    .unwrap();
    let release = magnet_release();
    flood
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    let items = flood.get_items().await.unwrap();
    assert!(items[0].can_be_removed);
    assert!(items[0].can_move_files);
}

#[tokio::test]
async fn remove_item_deletes_with_data() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/torrents/delete"))
        .and(body_json(json!({ "hashes": ["ABC"], "deleteData": true })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let item = DownloadClientItem {
        download_id: "ABC".into(),
        ..Default::default()
    };
    Flood::new(settings(&server))
        .unwrap()
        .remove_item(&item, true)
        .await
        .unwrap();
}

#[tokio::test]
async fn mark_item_as_imported_adds_post_import_tags() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    mount_torrents(
        &server,
        json!({ "ABC": torrent(&["seeding"], &["sonarr"]) }),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path("/api/torrents/tags"))
        .and(body_json(
            json!({ "hashes": ["ABC"], "tags": ["sonarr", "imported"] }),
        ))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;

    let s = FloodSettings {
        post_import_tags: vec!["imported".into()],
        ..settings(&server)
    };
    let item = DownloadClientItem {
        download_id: "ABC".into(),
        ..Default::default()
    };
    Flood::new(s)
        .unwrap()
        .mark_item_as_imported(&item)
        .await
        .unwrap();
}

#[tokio::test]
async fn get_status_uses_destination_or_default_directory() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/client/settings"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "directoryDefault": "/data/flood" })),
        )
        .mount(&server)
        .await;

    let status = Flood::new(settings(&server))
        .unwrap()
        .get_status()
        .await
        .unwrap();
    assert!(status.is_localhost);
    assert_eq!(status.output_root_folders, vec!["/data/flood".to_string()]);

    let s = FloodSettings {
        destination: Some("/tv".into()),
        ..settings(&server)
    };
    let status = Flood::new(s).unwrap().get_status().await.unwrap();
    assert_eq!(status.output_root_folders, vec!["/tv".to_string()]);
}

#[tokio::test]
async fn import_item_uses_torrent_contents() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/torrents/ABC/contents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "path": "Show.S01E01/a.mkv" }, { "path": "Show.S01E01/a.nfo" }
        ])))
        .mount(&server)
        .await;
    let item = DownloadClientItem {
        download_id: "ABC".into(),
        output_path: Some("/downloads".into()),
        ..Default::default()
    };
    let result = Flood::new(settings(&server))
        .unwrap()
        .get_import_item(&item, None)
        .await
        .unwrap();
    assert_eq!(
        result.output_path.as_deref(),
        Some("/downloads/Show.S01E01")
    );
}

#[tokio::test]
async fn test_verifies_auth() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/auth/verify"))
        .and(header("cookie", "jwt=token123"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "username": "user" })))
        .expect(1)
        .mount(&server)
        .await;
    Flood::new(settings(&server)).unwrap().test().await.unwrap();
}

/// The validation failure for `property` in a failed `test()`.
fn failure_for<'a>(
    err: &'a DownloadClientError,
    property: &str,
) -> &'a sonarr_download::ValidationFailure {
    match err {
        DownloadClientError::Validation(failures) => failures
            .iter()
            .find(|f| f.property_name == property)
            .unwrap_or_else(|| panic!("no {property} failure in {failures:?}")),
        other => panic!("expected validation failures, got {other:?}"),
    }
}

#[tokio::test]
async fn auth_failure_is_reported_and_cookie_cleared() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/auth/authenticate"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let flood = Flood::new(settings(&server)).unwrap();
    let err = flood.test().await.unwrap_err();
    assert!(
        failure_for(&err, "Password")
            .message
            .contains("authenticate"),
        "{err:?}"
    );
    // Authentication is retried on the next call.
    let _ = flood.get_items().await.unwrap_err();
    let auths = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/auth/authenticate")
        .count();
    assert_eq!(auths, 2);
}

#[tokio::test]
async fn unreachable_flood_is_unavailable() {
    let s = FloodSettings {
        host: "127.0.0.1".into(),
        port: 1,
        ..Default::default()
    };
    let err = Flood::new(s).unwrap().test().await.unwrap_err();
    assert!(
        failure_for(&err, "Host")
            .message
            .contains("Unable to connect"),
        "{err:?}"
    );
}
