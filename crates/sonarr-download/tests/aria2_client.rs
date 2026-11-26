//! Aria2 client tests against a mocked aria2 XML-RPC endpoint (upstream
//! has no Aria2 fixture; these cover add, list mapping, remove and auth).

use std::time::Duration;

use sonarr_download::aria2::{Aria2, Aria2Settings};
use sonarr_download::{
    DownloadClient, DownloadClientError, DownloadClientItem, DownloadItemStatus, RemoteRelease,
};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MAGNET: &str = "magnet:?xt=urn:btih:5dee65101db281ac9c46344cd6b175cdcad53426&dn=download";
const HASH: &str = "5DEE65101DB281AC9C46344CD6B175CDCAD53426";

fn settings(server: &MockServer) -> Aria2Settings {
    let url = url::Url::parse(&server.uri()).unwrap();
    Aria2Settings {
        host: url.host_str().unwrap().to_string(),
        port: url.port().unwrap(),
        secret_token: "secret".into(),
        directory: Some("/downloads/tv".into()),
        ..Default::default()
    }
}

fn client(server: &MockServer) -> Aria2 {
    Aria2::new(settings(server))
        .unwrap()
        .with_add_wait(3, Duration::from_millis(1))
}

fn response(value: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodResponse><params><param><value>{value}</value></param></params></methodResponse>"
    ))
}

fn member(name: &str, value: &str) -> String {
    format!("<member><name>{name}</name><value>{value}</value></member>")
}

fn s(v: &str) -> String {
    format!("<string>{v}</string>")
}

fn status_xml(gid: &str, hash: &str, status: &str, completed: &str, files: &[&str]) -> String {
    let files: String = files
        .iter()
        .map(|p| format!("<value><struct>{}</struct></value>", member("path", &s(p))))
        .collect();
    format!(
        "<struct>{}{}{}{}{}{}{}{}{}</struct>",
        member("gid", &s(gid)),
        member("infoHash", &s(hash)),
        member("status", &s(status)),
        member("completedLength", &s(completed)),
        member("totalLength", &s("1000")),
        member("uploadLength", &s("250")),
        member("downloadSpeed", &s("100")),
        member("files", &format!("<array><data>{files}</data></array>")),
        member(
            "bittorrent",
            &format!(
                "<struct>{}</struct>",
                member(
                    "info",
                    &format!("<struct>{}</struct>", member("name", &s("Show.S01E01")))
                )
            )
        ),
    )
}

fn array(items: &[String]) -> String {
    let values: String = items
        .iter()
        .map(|i| format!("<value>{i}</value>"))
        .collect();
    format!("<array><data>{values}</data></array>")
}

async fn mount_lists(
    server: &MockServer,
    active: Vec<String>,
    waiting: Vec<String>,
    stopped: Vec<String>,
) {
    for (name, items) in [
        ("aria2.tellActive", active),
        ("aria2.tellWaiting", waiting),
        ("aria2.tellStopped", stopped),
    ] {
        Mock::given(method("POST"))
            .and(path("/rpc"))
            .and(body_string_contains(format!(
                "<methodName>{name}</methodName>"
            )))
            .respond_with(response(&array(&items)))
            .mount(server)
            .await;
    }
}

#[tokio::test]
async fn download_magnet_adds_uri_with_token_and_dir() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains(
            "<methodName>aria2.addUri</methodName>",
        ))
        .and(body_string_contains(
            "<value><string>token:secret</string></value>",
        ))
        .and(body_string_contains(
            "<member><name>dir</name><value>/downloads/tv</value></member>",
        ))
        .respond_with(response(&s("gid1")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains(
            "<methodName>aria2.tellStatus</methodName>",
        ))
        .and(body_string_contains("<string>gid1</string>"))
        .respond_with(response(&status_xml(
            "gid1",
            &HASH.to_lowercase(),
            "active",
            "0",
            &["[METADATA]x"],
        )))
        .expect(1)
        .mount(&server)
        .await;

    let release = RemoteRelease {
        title: "Show.S01E01".into(),
        download_url: Some(MAGNET.into()),
        ..Default::default()
    };
    assert_eq!(
        client(&server)
            .download(&release)
            .await
            .unwrap()
            .expect("download id"),
        HASH
    );
}

#[tokio::test]
async fn download_torrent_file_adds_base64_torrent() {
    let server = MockServer::start().await;
    let torrent =
        b"d4:infod6:lengthi1e4:name1:a12:piece lengthi1e6:pieces20:aaaaaaaaaaaaaaaaaaaaee".to_vec();
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains(
            "<methodName>aria2.addTorrent</methodName>",
        ))
        .and(body_string_contains("<base64>"))
        .and(body_string_contains("<array><data /></array>"))
        .respond_with(response(&s("gid2")))
        .expect(1)
        .mount(&server)
        .await;
    // The hash never shows up: the client gives up waiting but still
    // returns the expected hash.
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains(
            "<methodName>aria2.tellStatus</methodName>",
        ))
        .respond_with(response(&status_xml("gid2", "other", "waiting", "0", &[])))
        .expect(3)
        .mount(&server)
        .await;

    let release = RemoteRelease {
        title: "Show.S01E01".into(),
        file_content: Some(torrent),
        ..Default::default()
    };
    let id = client(&server)
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id.len(), 40);
}

#[tokio::test]
async fn get_items_maps_active_waiting_and_stopped() {
    let server = MockServer::start().await;
    mount_lists(
        &server,
        vec![
            status_xml(
                "g1",
                "aaaa",
                "active",
                "500",
                &["/dl/Show/a.mkv", "/dl/Show/a.nfo"],
            ),
            status_xml("g2", "bbbb", "active", "1000", &["/dl/b.mkv"]),
            status_xml("g3", "cccc", "active", "0", &["[METADATA]cccc"]),
        ],
        vec![
            status_xml("g4", "dddd", "waiting", "0", &["/dl/d.mkv"]),
            status_xml("g5", "eeee", "paused", "0", &["/dl/e.mkv"]),
        ],
        vec![
            status_xml("g6", "ffff", "complete", "1000", &["/dl/f.mkv"]),
            status_xml("g7", "gggg", "error", "10", &["/dl/g.mkv"]),
            status_xml("g8", "hhhh", "removed", "10", &["/dl/h.mkv"]),
        ],
    )
    .await;

    let items = client(&server).get_items().await.unwrap();
    let by = |id: &str| items.iter().find(|i| i.download_id == id).unwrap();
    assert_eq!(items.len(), 6);
    assert_eq!(by("AAAA").status, DownloadItemStatus::Downloading);
    assert_eq!(by("AAAA").output_path.as_deref(), Some("/dl/Show"));
    assert_eq!(by("AAAA").remaining_time, Some(Duration::from_secs(5)));
    assert_eq!(by("AAAA").seed_ratio, Some(0.25));
    assert_eq!(by("AAAA").title, "Show.S01E01");
    assert_eq!(by("BBBB").status, DownloadItemStatus::Completed);
    assert_eq!(by("BBBB").output_path.as_deref(), Some("/dl/b.mkv"));
    assert_eq!(by("DDDD").status, DownloadItemStatus::Queued);
    assert_eq!(by("EEEE").status, DownloadItemStatus::Paused);
    assert_eq!(by("FFFF").status, DownloadItemStatus::Completed);
    assert!(by("FFFF").can_be_removed);
    assert!(!by("BBBB").can_be_removed);
    assert_eq!(by("GGGG").status, DownloadItemStatus::Failed);
}

#[tokio::test]
async fn remove_item_uses_force_remove_or_remove_download_result() {
    let server = MockServer::start().await;
    mount_lists(
        &server,
        vec![status_xml("g1", "aaaa", "active", "500", &["/dl/a.mkv"])],
        vec![],
        vec![status_xml("g6", "ffff", "complete", "1000", &["/dl/f.mkv"])],
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains(
            "<methodName>aria2.forceRemove</methodName>",
        ))
        .and(body_string_contains("<string>g1</string>"))
        .respond_with(response(&s("g1")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains(
            "<methodName>aria2.removeDownloadResult</methodName>",
        ))
        .and(body_string_contains("<string>g6</string>"))
        .respond_with(response(&s("OK")))
        .expect(1)
        .mount(&server)
        .await;

    let c = client(&server);
    c.remove_item(
        &DownloadClientItem {
            download_id: "AAAA".into(),
            ..Default::default()
        },
        false,
    )
    .await
    .unwrap();
    c.remove_item(
        &DownloadClientItem {
            download_id: "FFFF".into(),
            ..Default::default()
        },
        false,
    )
    .await
    .unwrap();
    // Unknown hashes are ignored.
    c.remove_item(
        &DownloadClientItem {
            download_id: "ZZZZ".into(),
            ..Default::default()
        },
        false,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn remove_item_deletes_local_data() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("f.mkv");
    std::fs::write(&data, b"x").unwrap();

    let server = MockServer::start().await;
    mount_lists(
        &server,
        vec![],
        vec![],
        vec![status_xml("g6", "ffff", "complete", "1000", &["/dl/f.mkv"])],
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains("aria2.removeDownloadResult"))
        .respond_with(response(&s("OK")))
        .mount(&server)
        .await;

    let item = DownloadClientItem {
        download_id: "FFFF".into(),
        output_path: Some(data.to_string_lossy().into_owned()),
        ..Default::default()
    };
    client(&server).remove_item(&item, true).await.unwrap();
    assert!(!data.exists());
}

#[tokio::test]
async fn get_status_reports_global_dir() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains("aria2.getGlobalOption"))
        .respond_with(response(&format!(
            "<struct>{}{}</struct>",
            member("dir", &s("/data/aria2")),
            member("max-concurrent-downloads", &s("5"))
        )))
        .mount(&server)
        .await;
    let status = client(&server).get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(status.output_root_folders, vec!["/data/aria2".to_string()]);
}

async fn mount_version(server: &MockServer, version: &str) {
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .and(body_string_contains("aria2.getVersion"))
        .respond_with(response(&format!(
            "<struct>{}</struct>",
            member("version", &s(version))
        )))
        .mount(server)
        .await;
}

#[tokio::test]
async fn test_checks_version() {
    let server = MockServer::start().await;
    mount_version(&server, "1.36.0").await;
    client(&server).test().await.unwrap();

    let old = MockServer::start().await;
    mount_version(&old, "1.33.1").await;
    let err = client(&old).test().await.unwrap_err();
    assert!(err.to_string().contains("at least 1.34.0"), "{err}");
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
async fn wrong_secret_is_an_auth_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/rpc"))
        .respond_with(ResponseTemplate::new(400).set_body_string(
            "<?xml version=\"1.0\"?><methodResponse><fault><value><struct>\
             <member><name>faultCode</name><value><int>1</int></value></member>\
             <member><name>faultString</name><value><string>Unauthorized</string></value></member>\
             </struct></value></fault></methodResponse>",
        ))
        .mount(&server)
        .await;
    let err = client(&server).test().await.unwrap_err();
    let failure = failure_for(&err, "Host");
    assert_eq!(failure.message, "Unable to connect to Aria2");
    assert!(
        failure
            .detailed_description
            .as_deref()
            .is_some_and(|d| d.contains("Unauthorized")),
        "{failure:?}"
    );
    let err = client(&server).get_items().await.unwrap_err();
    assert!(
        err.to_string()
            .contains("Aria2 returned error code 1: Unauthorized"),
        "{err}"
    );
}
