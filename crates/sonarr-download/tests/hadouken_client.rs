//! Port of upstream `HadoukenTests/HadoukenFixture.cs`, exercised over
//! HTTP against a mocked Hadouken JSON-RPC endpoint.

use serde_json::{json, Value};
use sonarr_download::hadouken::{Hadouken, HadoukenSettings};
use sonarr_download::{
    DownloadClient, DownloadClientError, DownloadClientItem, DownloadItemStatus, DownloadProtocol,
    RemoteRelease,
};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";

fn settings(server: &MockServer) -> HadoukenSettings {
    let url = url::Url::parse(&server.uri()).unwrap();
    HadoukenSettings {
        host: url.host_str().unwrap().to_string(),
        port: url.port().unwrap(),
        username: "admin".into(),
        password: "pass".into(),
        ..Default::default()
    }
}

fn client(server: &MockServer) -> Hadouken {
    Hadouken::new(settings(server)).unwrap()
}

fn rpc_result(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "jsonrpc": "2.0", "id": 1, "result": result }))
}

/// A raw `webui.list` row.
fn row(hash: &str, state: i64, progress: f64, downloaded: i64, label: &str, error: &str) -> Value {
    let mut r = vec![Value::Null; 27];
    r[0] = json!(hash);
    r[1] = json!(state);
    r[2] = json!(TITLE);
    r[3] = json!(1000);
    r[4] = json!(progress);
    r[5] = json!(downloaded);
    r[6] = json!(0);
    r[9] = json!(0);
    r[11] = json!(label);
    r[21] = json!(error);
    r[26] = json!("somepath");
    Value::Array(r)
}

async fn given_torrents(server: &MockServer, rows: Vec<Value>) {
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({ "method": "webui.list" })))
        .respond_with(rpc_result(json!({ "torrents": rows })))
        .mount(server)
        .await;
}

async fn single_item(rows: Vec<Value>) -> DownloadClientItem {
    let server = MockServer::start().await;
    given_torrents(&server, rows).await;
    let mut items = client(&server).get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    items.remove(0)
}

fn verify_identifiable(item: &DownloadClientItem) {
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert!(!item.download_id.is_empty());
    assert!(!item.title.is_empty());
}

/// A minimal valid single-file torrent.
fn torrent_file() -> Vec<u8> {
    b"d8:announce14:http://tracker4:infod6:lengthi1000e4:name5:a.mkv12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee".to_vec()
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    let item = single_item(vec![row("HASH", 64, 0.0, 0, "sonarr-tv", "")]).await;
    verify_identifiable(&item);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Queued);
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let item = single_item(vec![row("HASH", 1, 10.0, 100, "sonarr-tv", "")]).await;
    verify_identifiable(&item);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Downloading);
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let item = single_item(vec![row("HASH", 1, 10.0, 100, "sonarr-tv", "some error")]).await;
    verify_identifiable(&item);
    assert_eq!(item.status, DownloadItemStatus::Warning);
    assert_eq!(item.message.as_deref(), Some("some error"));
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let item = single_item(vec![row("HASH", 32, 1000.0, 1000, "sonarr-tv", "")]).await;
    verify_identifiable(&item);
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(std::time::Duration::ZERO));
    assert_eq!(item.status, DownloadItemStatus::Completed);
    assert!(item.can_be_removed);
    assert!(item.can_move_files);
}

#[tokio::test]
async fn get_items_should_return_torrents_with_download_id_uppercase() {
    let item = single_item(vec![row("hash", 32, 1000.0, 1000, "sonarr-tv", "")]).await;
    assert_eq!(item.download_id, "HASH");
}

#[tokio::test]
async fn get_items_should_ignore_torrents_with_a_different_category() {
    let server = MockServer::start().await;
    given_torrents(
        &server,
        vec![row("hash", 32, 1000.0, 1000, "sonarr-tv-other", "")],
    )
    .await;
    assert!(client(&server).get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn download_from_magnet_link_should_return_hash_uppercase() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({
            "method": "webui.addTorrent",
            "params": ["url", "magnet:?xt=urn:btih:a45129e59d8750f9da982f53552b1e4f0457ee9f", { "label": "sonarr-tv" }]
        })))
        .respond_with(rpc_result(Value::Null))
        .expect(1)
        .mount(&server)
        .await;

    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some("magnet:?xt=urn:btih:a45129e59d8750f9da982f53552b1e4f0457ee9f".into()),
        protocol: DownloadProtocol::Torrent,
        ..Default::default()
    };
    let id = client(&server)
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, "A45129E59D8750F9DA982F53552B1E4F0457EE9F");
    assert!(!id.chars().any(|c| c.is_lowercase()));
}

#[tokio::test]
async fn download_from_torrent_file_should_return_hash_uppercase() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Droned.S01E01.Pilot.1080p.WEB-DL-DRONE.ext"))
        .and(header("accept", "application/x-bittorrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent_file()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({ "method": "webui.addTorrent" })))
        .respond_with(rpc_result(json!("hash")))
        .expect(1)
        .mount(&server)
        .await;

    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(format!("{}/{TITLE}.ext", server.uri())),
        protocol: DownloadProtocol::Torrent,
        ..Default::default()
    };
    let id = client(&server)
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, "HASH");

    let requests = server.received_requests().await.unwrap();
    let add = requests.iter().find(|r| r.url.path() == "/api").unwrap();
    let body: Value = serde_json::from_slice(&add.body).unwrap();
    assert_eq!(body["params"][0], "file");
    assert_eq!(body["params"][2]["label"], "sonarr-tv");
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/file.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent_file()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({ "method": "webui.addTorrent" })))
        .respond_with(rpc_result(json!(
            "CBC2F069FE8BB2F544EAE707D75BCD3DE9DCF951".to_lowercase()
        )))
        .mount(&server)
        .await;
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(format!("{}/file.torrent", server.uri())),
        ..Default::default()
    };
    let id = client(&server)
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, "CBC2F069FE8BB2F544EAE707D75BCD3DE9DCF951");
}

#[tokio::test]
async fn failed_add_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0", "id": 1, "error": { "code": -32000, "message": "boom" }
        })))
        .mount(&server)
        .await;
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some("magnet:?xt=urn:btih:a45129e59d8750f9da982f53552b1e4f0457ee9f".into()),
        ..Default::default()
    };
    let err = client(&server).download(&release).await.unwrap_err();
    assert!(err
        .to_string()
        .contains("Error response received from Hadouken"));
}

#[tokio::test]
async fn should_return_status_with_outputdirs() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({ "method": "webui.getSettings" })))
        .respond_with(rpc_result(
            json!({ "bittorrent.defaultSavePath": "/Downloads/Downloading/deluge" }),
        ))
        .mount(&server)
        .await;

    let status = client(&server).get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec!["/Downloads/Downloading/deluge".to_string()]
    );
}

#[tokio::test]
async fn remove_item_uses_remove_or_removedata() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(
            json!({ "method": "webui.perform", "params": ["removedata", ["HASH"]] }),
        ))
        .respond_with(rpc_result(json!(true)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(
            json!({ "method": "webui.perform", "params": ["remove", ["HASH"]] }),
        ))
        .respond_with(rpc_result(json!(true)))
        .expect(1)
        .mount(&server)
        .await;

    let item = DownloadClientItem {
        download_id: "HASH".into(),
        ..Default::default()
    };
    let c = client(&server);
    c.remove_item(&item, true).await.unwrap();
    c.remove_item(&item, false).await.unwrap();
}

#[tokio::test]
async fn test_should_return_validation_failure_for_old_hadouken() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({ "method": "core.getSystemInfo" })))
        .respond_with(rpc_result(json!({ "versions": { "hadouken": "5.0.0.0" } })))
        .mount(&server)
        .await;
    given_torrents(&server, vec![]).await;

    let err = client(&server).test().await.unwrap_err();
    assert!(err.to_string().contains("at least 5.1"), "{err}");
}

#[tokio::test]
async fn test_passes_for_current_hadouken() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_partial_json(json!({ "method": "core.getSystemInfo" })))
        .respond_with(rpc_result(json!({ "versions": { "hadouken": "5.1.0.0" } })))
        .mount(&server)
        .await;
    given_torrents(&server, vec![]).await;
    client(&server).test().await.unwrap();

    // Requests carry basic auth.
    let requests = server.received_requests().await.unwrap();
    let auth = requests[0]
        .headers
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(auth.starts_with("Basic "));
}

#[tokio::test]
async fn test_reports_authentication_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let err = client(&server).test().await.unwrap_err();
    assert_eq!(
        failure_for(&err, "Password").message,
        "Authentication Failure"
    );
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
