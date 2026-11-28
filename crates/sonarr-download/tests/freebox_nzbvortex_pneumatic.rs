//! Freebox Download, NZBVortex and Pneumatic (upstream v4 clients), over
//! HTTP against mocked APIs and on a temporary disk. Cases follow upstream's
//! `TorrentFreeboxDownloadFixture`, `NzbVortexFixture` and
//! `PneumaticProviderFixture`.

use base64::Engine as _;
use serde_json::json;
use sonarr_download::freebox::{FreeboxDownloadSettings, TorrentFreeboxDownload};
use sonarr_download::nzbvortex::{NzbVortex, NzbVortexSettings};
use sonarr_download::pneumatic::{Pneumatic, PneumaticSettings};
use sonarr_download::{
    create_download_client, default_settings, settings_schema, ClientPorts, DownloadClient,
    DownloadClientDefinition, DownloadClientError, DownloadItemStatus, RemoteRelease,
    TorrentSeedConfiguration,
};
use wiremock::matchers::{
    body_json, body_string_contains, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const MAGNET: &str = "magnet:?xt=urn:btih:5dee65101db281ac9c46344cd6b175cdcad53426&dn=download";
const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file subject="x"/></nzb>"#;

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

// ---------------------------------------------------------------------------
// Freebox
// ---------------------------------------------------------------------------

fn fbx_ok(result: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "success": true, "result": result }))
}

/// Mounts the challenge / session login; the token is `tok`.
async fn fbx_login(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/v1/login"))
        .and(wiremock::matchers::header_exists("X-Fbx-App-Auth").not())
        .respond_with(fbx_ok(json!({ "logged_in": false, "challenge": "chal" })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/login/session"))
        // hex(hmac_sha1("app-token", "chal"))
        .and(body_json(json!({
            "app_id": "fr.sonarr",
            "password": hmac_hex("app-token", "chal")
        })))
        .respond_with(fbx_ok(json!({ "session_token": "tok" })))
        .expect(1)
        .mount(server)
        .await;
}

fn hmac_hex(key: &str, data: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(key.as_bytes()).unwrap();
    mac.update(data.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn freebox(server: &MockServer, settings: FreeboxDownloadSettings) -> TorrentFreeboxDownload {
    TorrentFreeboxDownload::from_definition(
        DownloadClientDefinition {
            name: "Freebox".into(),
            remove_completed_downloads: true,
            ..Default::default()
        },
        FreeboxDownloadSettings {
            app_id: "fr.sonarr".into(),
            app_token: "app-token".into(),
            ..settings
        },
        http(),
        ClientPorts::default(),
    )
    .unwrap()
    .with_base_url(format!("{}/api/v1/", server.uri()))
}

trait NotMatcher: Sized {
    fn not(self) -> Not<Self> {
        Not(self)
    }
}
impl<M: wiremock::Match> NotMatcher for M {}
struct Not<M>(M);
impl<M: wiremock::Match> wiremock::Match for Not<M> {
    fn matches(&self, request: &wiremock::Request) -> bool {
        !self.0.matches(request)
    }
}

#[tokio::test]
async fn freebox_download_with_category_uses_default_folder_and_settings() {
    let server = MockServer::start().await;
    fbx_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/downloads/config/"))
        .and(header("X-Fbx-App-Auth", "tok"))
        .respond_with(fbx_ok(
            json!({ "download_dir": b64("/Disque dur/Downloads/") }),
        ))
        .mount(&server)
        .await;
    let expected_dir = b64(&format!("/Disque dur/Downloads/sonarr/{TITLE}"));
    Mock::given(method("POST"))
        .and(path("/api/v1/downloads/add"))
        .and(header("X-Fbx-App-Auth", "tok"))
        .and(body_string_contains("download_url=magnet%3A%3Fxt%3Durn"))
        .and(body_string_contains(format!(
            "download_dir={}",
            url::form_urlencoded::byte_serialize(expected_dir.as_bytes()).collect::<String>()
        )))
        .respond_with(fbx_ok(json!({ "id": "42" })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/downloads/42"))
        .and(body_json(
            json!({ "status": "stopped", "queue_pos": "1", "stop_ratio": 150.0 }),
        ))
        .respond_with(fbx_ok(json!({ "id": "42" })))
        .expect(1)
        .mount(&server)
        .await;

    let client = freebox(
        &server,
        FreeboxDownloadSettings {
            category: Some("sonarr".into()),
            add_paused: true,
            recent_priority: 1,
            ..Default::default()
        },
    );
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(MAGNET.into()),
        is_recent: true,
        seed_configuration: Some(TorrentSeedConfiguration {
            ratio: Some(1.5),
            seed_time: None,
        }),
        ..Default::default()
    };
    assert_eq!(
        client.download(&release).await.unwrap().as_deref(),
        Some("42")
    );
}

#[tokio::test]
async fn freebox_destination_directory_forces_the_folder_and_skips_settings() {
    let server = MockServer::start().await;
    fbx_login(&server).await;
    let expected_dir = b64(&format!("/somepath/{TITLE}"));
    Mock::given(method("POST"))
        .and(path("/api/v1/downloads/add"))
        .and(body_string_contains(
            url::form_urlencoded::byte_serialize(expected_dir.as_bytes()).collect::<String>(),
        ))
        .respond_with(fbx_ok(json!({ "id": "7" })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(fbx_ok(json!({})))
        .expect(0)
        .mount(&server)
        .await;
    let client = freebox(
        &server,
        FreeboxDownloadSettings {
            destination_directory: Some("/somepath/".into()),
            ..Default::default()
        },
    );
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(MAGNET.into()),
        ..Default::default()
    };
    assert_eq!(
        client.download(&release).await.unwrap().as_deref(),
        Some("7")
    );
}

#[tokio::test]
async fn freebox_get_items_status_and_remove() {
    let server = MockServer::start().await;
    fbx_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/v1/downloads/"))
        .respond_with(fbx_ok(json!([
            {
                "id": "1", "name": TITLE, "download_dir": b64("/Downloads/sonarr/"),
                "status": "done", "type": "bt", "size": 1000, "rx_pct": 10000,
                "stop_ratio": 0, "eta": 0
            },
            {
                "id": "2", "name": "other", "download_dir": b64("/Downloads/"),
                "status": "downloading", "type": "http", "size": 1, "rx_pct": 0
            },
            {
                "id": "3", "name": "err", "download_dir": b64("/Downloads/sonarr/"),
                "status": "error", "error": "disk_full", "type": "bt", "size": 10, "rx_pct": 5000
            },
            {
                "id": "4", "name": "new", "download_dir": b64("/Downloads/sonarr/"),
                "status": "extracting", "type": "bt", "size": 10, "rx_pct": 0
            }
        ])))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/downloads/1/erase"))
        .respond_with(fbx_ok(json!(null)))
        .expect(1)
        .mount(&server)
        .await;

    let client = freebox(&server, FreeboxDownloadSettings::default());
    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 3, "the http task is not a torrent");
    assert_eq!(items[0].status, DownloadItemStatus::Completed);
    assert_eq!(items[0].output_path.as_deref(), Some("/Downloads/sonarr/"));
    assert_eq!(items[0].remaining_size, 0);
    assert!(items[0].can_be_removed && items[0].can_move_files);
    assert_eq!(items[1].status, DownloadItemStatus::Warning);
    assert_eq!(items[1].message.as_deref(), Some("The disk is full."));
    assert_eq!(items[2].status, DownloadItemStatus::Downloading);
    assert_eq!(
        items[2].message.as_deref(),
        Some("Unknown download state: Extracting")
    );
    client.remove_item(&items[0], true).await.unwrap();
}

#[tokio::test]
async fn freebox_test_reports_failures_on_the_right_fields() {
    // Wrong token: 403 from the session request.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/login"))
        .respond_with(fbx_ok(json!({ "challenge": "c" })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/login/session"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "success": false, "error_code": "invalid_token"
        })))
        .mount(&server)
        .await;
    let failures = freebox(&server, FreeboxDownloadSettings::default())
        .validate()
        .await;
    let msg = "Authentication to Freebox API failed. Reason: The app token you are trying to use is invalid or has been revoked.";
    assert_eq!(
        failures
            .iter()
            .map(|f| (f.property_name.as_str(), f.message.as_str()))
            .collect::<Vec<_>>(),
        [("AppId", msg), ("AppToken", msg)]
    );

    // Wrong API URL: 404.
    let server = MockServer::start().await;
    let failures = freebox(&server, FreeboxDownloadSettings::default())
        .validate()
        .await;
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "ApiUrl");

    // Unreachable: Host and Port.
    let client = TorrentFreeboxDownload::from_definition(
        DownloadClientDefinition::default(),
        FreeboxDownloadSettings {
            host: "127.0.0.1".into(),
            port: 9,
            use_ssl: false,
            ..Default::default()
        },
        http(),
        ClientPorts::default(),
    )
    .unwrap();
    let props: Vec<_> = client
        .validate()
        .await
        .into_iter()
        .map(|f| f.property_name)
        .collect();
    assert_eq!(props, ["Host", "Port"]);
}

// ---------------------------------------------------------------------------
// NZBVortex
// ---------------------------------------------------------------------------

fn vortex(server: &MockServer) -> NzbVortex {
    NzbVortex::from_definition(
        DownloadClientDefinition::default(),
        NzbVortexSettings {
            host: "127.0.0.1".into(),
            port: 2222,
            api_key: Some("1234-ABCD".into()),
            tv_category: Some("tv".into()),
            recent_tv_priority: 1,
            ..Default::default()
        },
        http(),
    )
    .with_base_url(format!("{}/api", server.uri()))
}

async fn vortex_login(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/auth/nonce"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "authNonce": "n0nce" })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/auth/login"))
        .and(query_param("nonce", "n0nce"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "result": "ok", "loginResult": "successful", "sessionID": "sess"
        })))
        .mount(server)
        .await;
}

fn queue_item(state: i64, destination: &str) -> serde_json::Value {
    json!({
        "id": 5, "uiTitle": TITLE, "destinationPath": destination, "isPaused": false,
        "state": state, "downloadedSize": 1000, "totalDownloadSize": 1000,
        "groupName": "tv", "addUUID": "uuid-5"
    })
}

#[tokio::test]
async fn nzbvortex_queue_maps_items_and_uses_the_session() {
    let server = MockServer::start().await;
    vortex_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/nzb"))
        .and(query_param("groupName", "tv"))
        .and(query_param("limitDone", "30"))
        .and(query_param("sessionid", "sess"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "result": "ok",
            "nzbs": [
                queue_item(20, &format!("/remote/mount/tv/{TITLE}")),
                queue_item(21, "somedirectory"),
                queue_item(0, "x"),
            ]
        })))
        .mount(&server)
        .await;
    let items = vortex(&server).get_items().await.unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].status, DownloadItemStatus::Completed);
    assert_eq!(items[0].download_id, "uuid-5");
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(format!("/remote/mount/tv/{TITLE}").as_str())
    );
    assert_eq!(items[0].remaining_time, Some(std::time::Duration::ZERO));
    assert!(items[0].can_be_removed && items[0].can_move_files);
    assert_eq!(items[1].status, DownloadItemStatus::Failed);
    assert_eq!(items[1].output_path, None);
    assert_eq!(items[2].status, DownloadItemStatus::Queued);
}

#[tokio::test]
async fn nzbvortex_completed_download_outside_a_job_folder_uses_its_files() {
    let server = MockServer::start().await;
    vortex_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/nzb"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "result": "ok", "nzbs": [queue_item(20, "/mymount/")]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/file/5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "result": "ok",
            "files": [{ "id": 1, "fileName": format!("{TITLE}.mkv") }, { "id": 2, "fileName": format!("{TITLE}.nfo") }]
        })))
        .mount(&server)
        .await;
    let items = vortex(&server).get_items().await.unwrap();
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(format!("/mymount/{TITLE}.mkv").as_str())
    );
    assert_eq!(items[0].status, DownloadItemStatus::Warning);
    assert!(items[0]
        .message
        .as_deref()
        .unwrap()
        .starts_with("Download contains multiple files and is not in a job folder"));
}

#[tokio::test]
async fn nzbvortex_reauthenticates_once_when_not_logged_in() {
    let server = MockServer::start().await;
    vortex_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/group"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": "notLoggedIn" })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/group"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "result": "ok", "groups": [{ "groupName": "tv" }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/app/appversion"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "version": "3.0" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/app/apilevel"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "apilevel": "2.4" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/nzb"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "nzbs": [] })))
        .mount(&server)
        .await;
    assert_eq!(vortex(&server).validate().await, vec![]);
    let logins = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/auth/login")
        .count();
    assert_eq!(logins, 2, "one login, one re-login after notLoggedIn");
}

#[tokio::test]
async fn nzbvortex_test_requires_api_level_2_3() {
    for (level, ok) in [("1.0", false), ("2.2", false), ("2.3", true), ("3.0", true)] {
        let server2 = MockServer::start().await;
        vortex_login(&server2).await;
        Mock::given(method("GET"))
            .and(path("/api/app/appversion"))
            .and(query_param_is_missing("sessionid"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "result": "ok", "version": "3.0" })),
            )
            .mount(&server2)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/app/apilevel"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "result": "ok", "apilevel": level })),
            )
            .mount(&server2)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/nzb"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "result": "ok", "nzbs": [] })),
            )
            .mount(&server2)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/group"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result": "ok", "groups": [{ "groupName": "tv" }]
            })))
            .mount(&server2)
            .await;
        let failures = vortex(&server2).validate().await;
        assert_eq!(failures.is_empty(), ok, "{level}: {failures:?}");
        if !ok {
            assert_eq!(
                failures[0].message,
                format!("NZBVortex version should be at least 2.3. Version reported is {level}")
            );
        }
    }
}

#[tokio::test]
async fn nzbvortex_download_uploads_the_nzb_with_priority_and_group() {
    let server = MockServer::start().await;
    vortex_login(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/nzb/add"))
        .and(query_param("priority", "1"))
        .and(query_param("groupname", "tv"))
        .and(query_param("sessionid", "sess"))
        .and(body_string_contains(
            "name=\"name\"; filename=\"Droned.S01E01.Pilot.1080p.WEB-DL-DRONE.nzb\"",
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "result": "ok", "add_uuid": "abc" })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let release = RemoteRelease {
        title: TITLE.into(),
        file_content: Some(NZB.as_bytes().to_vec()),
        is_recent: true,
        ..Default::default()
    };
    assert_eq!(
        vortex(&server).download(&release).await.unwrap().as_deref(),
        Some("abc")
    );

    // A response without an id is a failure (upstream `DownloadClientException`).
    let server = MockServer::start().await;
    vortex_login(&server).await;
    Mock::given(method("POST"))
        .and(path("/api/nzb/add"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": "ok" })))
        .mount(&server)
        .await;
    assert!(matches!(
        vortex(&server).download(&release).await,
        Err(DownloadClientError::Other(_))
    ));
}

#[tokio::test]
async fn nzbvortex_wrong_key_is_an_api_key_failure() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/auth/nonce"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "authNonce": "n" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "loginResult": "failed" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/app/appversion"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "version": "3" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/app/apilevel"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "apilevel": "2.4" })))
        .mount(&server)
        .await;
    let failures = vortex(&server).validate().await;
    assert_eq!(failures[0].property_name, "ApiKey");
    assert_eq!(failures[0].message, "API Key Incorrect");
}

// ---------------------------------------------------------------------------
// Pneumatic
// ---------------------------------------------------------------------------

fn pneumatic(nzb: &std::path::Path, strm: &std::path::Path) -> Pneumatic {
    Pneumatic::from_definition(
        DownloadClientDefinition {
            name: "Pneumatic".into(),
            ..Default::default()
        },
        PneumaticSettings {
            nzb_folder: nzb.to_string_lossy().into_owned(),
            strm_folder: strm.to_string_lossy().into_owned(),
        },
        http(),
    )
}

#[tokio::test]
async fn pneumatic_downloads_nzb_and_writes_strm() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/url"))
        .respond_with(ResponseTemplate::new(200).set_body_string(NZB))
        .expect(1)
        .mount(&server)
        .await;
    let nzb = tempfile::tempdir().unwrap();
    let strm = tempfile::tempdir().unwrap();
    let client = pneumatic(nzb.path(), strm.path());
    let title = "Saturday Night Live - S38E08 - Jeremy Renner/Maroon 5 [SDTV]";
    let release = RemoteRelease {
        title: title.into(),
        download_url: Some(format!("{}/url", server.uri())),
        ..Default::default()
    };
    let id = client.download(&release).await.unwrap().unwrap();
    let clean = "Saturday Night Live - S38E08 - Jeremy Renner+Maroon 5 [SDTV]";
    let nzb_file = nzb.path().join(format!("{clean}.nzb"));
    assert_eq!(std::fs::read_to_string(&nzb_file).unwrap(), NZB);
    let strm_file = strm.path().join(format!("{clean}.strm"));
    assert_eq!(
        std::fs::read_to_string(&strm_file).unwrap(),
        format!(
            "plugin://plugin.program.pneumatic/?mode=strm&type=add_file&nzb={}&nzbname={clean}",
            nzb_file.display()
        )
    );
    assert!(id.starts_with(&format!("Pneumatic_{clean}.strm_")), "{id}");

    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].download_id, id);
    assert_eq!(items[0].title, format!("{clean}.strm"));
    assert_eq!(items[0].status, DownloadItemStatus::Completed);
    assert!(items[0].can_be_removed && items[0].can_move_files);
}

#[tokio::test]
async fn pneumatic_rejects_full_seasons_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let client = pneumatic(dir.path(), dir.path());
    let release = RemoteRelease {
        title: "30 Rock - Season 1".into(),
        full_season: true,
        ..Default::default()
    };
    assert!(matches!(
        client.download(&release).await,
        Err(DownloadClientError::NotSupported(_))
    ));
    let item = sonarr_download::DownloadClientItem::default();
    assert!(matches!(
        client.remove_item(&item, true).await,
        Err(DownloadClientError::NotSupported(_))
    ));
}

#[tokio::test]
async fn pneumatic_failed_download_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(server.uri()),
        ..Default::default()
    };
    assert!(pneumatic(dir.path(), dir.path())
        .download(&release)
        .await
        .is_err());
}

// ---------------------------------------------------------------------------
// Registry and schema
// ---------------------------------------------------------------------------

#[test]
fn registry_builds_the_new_clients_with_upstream_defaults() {
    for (implementation, name, fields) in [
        (
            "TorrentFreeboxDownload",
            "Freebox Download",
            vec![
                "host",
                "port",
                "useSsl",
                "apiUrl",
                "appId",
                "appToken",
                "destinationDirectory",
                "category",
                "recentPriority",
                "olderPriority",
                "addPaused",
            ],
        ),
        (
            "NzbVortex",
            "NZBVortex",
            vec![
                "host",
                "port",
                "urlBase",
                "apiKey",
                "tvCategory",
                "recentTvPriority",
                "olderTvPriority",
            ],
        ),
        ("Pneumatic", "Pneumatic", vec!["nzbFolder", "strmFolder"]),
    ] {
        let client = create_download_client(
            implementation,
            DownloadClientDefinition::default(),
            &serde_json::Value::Null,
            http(),
            ClientPorts::default(),
        )
        .unwrap();
        assert_eq!(client.name(), name);
        let schema: Vec<_> = settings_schema(implementation)
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(schema, fields, "{implementation}");
    }
    assert_eq!(
        default_settings("TorrentFreeboxDownload").unwrap()["host"],
        "mafreebox.freebox.fr"
    );
    assert_eq!(default_settings("NzbVortex").unwrap()["port"], 4321);
    let token = settings_schema("TorrentFreeboxDownload")
        .into_iter()
        .find(|f| f.name == "appToken")
        .unwrap();
    assert!(token.privacy.is_secret());
}
