//! Port of upstream `DownloadStationTests/UsenetDownloadStationFixture.cs`,
//! run against a mocked DiskStation (Task API v1 and v2).

mod download_station_common;

use download_station_common::*;
use serde_json::Value;
use sonarr_download::download_station::{DownloadStationSettings, UsenetDownloadStation};
use sonarr_download::{
    DownloadClient, DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const CATEGORY: &str = "sonarr";
const TV_DIRECTORY: &str = "video/Series";
const NZB: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1" subject="s"><groups><group>a.b</group></groups><segments><segment bytes="1" number="1">x@y</segment></segments></file></nzb>"#;

fn nzb_name() -> String {
    format!("{TITLE}.nzb")
}

fn nzb_task(id: &str, status: &str, downloaded: &str, speed: &str) -> Value {
    task(
        id,
        "NZB",
        status,
        "title",
        &nzb_name(),
        downloaded,
        None,
        speed,
    )
}

fn queued() -> Value {
    nzb_task("id1", "waiting", "0", "0")
}
fn completed() -> Value {
    nzb_task("id2", "finished", "1000", "0")
}
fn seeding() -> Value {
    nzb_task("id2", "seeding", "1000", "0")
}
fn downloading() -> Value {
    nzb_task("id3", "downloading", "100", "50")
}
fn failed() -> Value {
    nzb_task("id4", "error", "10", "0")
}

async fn release(ds: &Ds) -> RemoteRelease {
    Mock::given(method("GET"))
        .and(path("/release.nzb"))
        .respond_with(ResponseTemplate::new(200).set_body_string(NZB))
        .mount(&ds.server)
        .await;
    RemoteRelease {
        title: TITLE.into(),
        download_url: Some(format!("{}/release.nzb", ds.server.uri())),
        protocol: DownloadProtocol::Usenet,
        ..Default::default()
    }
}

fn subject(ds: &Ds, f: impl FnOnce(&mut DownloadStationSettings)) -> UsenetDownloadStation {
    let mut settings = ds.settings();
    f(&mut settings);
    UsenetDownloadStation::new(settings).unwrap()
}

async fn items(ds: &Ds, tasks: Vec<Value>) -> Vec<DownloadClientItem> {
    ds.given_serial_number().await;
    ds.given_tasks(tasks).await;
    subject(ds, |_| {}).get_items().await.unwrap()
}

/// The `destination` form field of the single upload.
async fn upload_destination(ds: &Ds) -> Option<String> {
    let reqs = ds.requests_to(ds.task_api(), "create").await;
    assert_eq!(reqs.len(), 1, "expected one create call");
    assert_eq!(reqs[0].method.as_str(), "POST");
    let body = String::from_utf8_lossy(&reqs[0].body).into_owned();
    assert!(body.contains(&format!("filename=\"{}\"", nzb_name())));
    assert!(body.contains("<nzb"));
    let marker = "name=\"destination\"\r\n\r\n";
    let start = body.find(marker)? + marker.len();
    let end = body[start..].find("\r\n")? + start;
    Some(body[start..end].trim_matches('"').to_string())
}

async fn download_with(v2: bool, f: impl FnOnce(&mut DownloadStationSettings)) -> (Ds, String) {
    let ds = start(v2).await;
    ds.given_serial_number().await;
    ds.given_tasks(vec![queued()]).await;
    ds.given_successful_task_calls().await;
    let release = release(&ds).await;
    let id = subject(&ds, f)
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    (ds, id)
}

#[tokio::test]
async fn download_with_tv_directory_should_force_directory() {
    for v2 in [false, true] {
        let (ds, id) = download_with(v2, |s| s.tv_directory = Some(TV_DIRECTORY.into())).await;
        assert_eq!(id, format!("{}:id1", hashed_serial()));
        assert_eq!(upload_destination(&ds).await.as_deref(), Some(TV_DIRECTORY));
    }
}

#[tokio::test]
async fn download_with_category_should_force_directory() {
    for v2 in [false, true] {
        let (ds, id) = download_with(v2, |s| s.tv_category = Some(CATEGORY.into())).await;
        assert!(!id.is_empty());
        assert_eq!(
            upload_destination(&ds).await,
            Some(format!("{DEFAULT_DESTINATION}/{CATEGORY}"))
        );
    }
}

#[tokio::test]
async fn download_without_tv_directory_and_category_should_use_default() {
    for v2 in [false, true] {
        let (ds, id) = download_with(v2, |_| {}).await;
        assert!(!id.is_empty());
        assert_eq!(
            upload_destination(&ds).await.as_deref(),
            Some(DEFAULT_DESTINATION)
        );
    }
}

#[tokio::test]
async fn download_rejects_invalid_nzb() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    ds.given_successful_task_calls().await;
    Mock::given(method("GET"))
        .and(path("/bad.nzb"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>nope</html>"))
        .mount(&ds.server)
        .await;
    let release = RemoteRelease {
        title: TITLE.into(),
        download_url: Some(format!("{}/bad.nzb", ds.server.uri())),
        ..Default::default()
    };
    assert!(subject(&ds, |_| {}).download(&release).await.is_err());
    assert!(ds.requests_to(ds.task_api(), "create").await.is_empty());
}

#[tokio::test]
async fn get_items_should_return_empty_list_if_no_tasks_available() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        assert!(items(&ds, vec![]).await.is_empty());
    }
}

#[tokio::test]
async fn get_items_should_return_ignore_tasks_of_unknown_type() {
    let ds = start(false).await;
    let mut t = completed();
    t["type"] = "ipfs".into();
    assert!(items(&ds, vec![t]).await.is_empty());
}

#[tokio::test]
async fn get_items_ignores_torrent_tasks() {
    let ds = start(false).await;
    let mut t = completed();
    t["type"] = "BT".into();
    assert!(items(&ds, vec![t]).await.is_empty());
}

#[tokio::test]
async fn get_items_should_ignore_downloads_in_wrong_folder() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    ds.given_tasks(vec![completed()]).await;
    let items = subject(&ds, |s| s.tv_directory = Some("/shared/folder/sub".into()))
        .get_items()
        .await
        .unwrap();
    assert!(items.is_empty());
}

#[tokio::test]
async fn get_items_should_throw_if_shared_folder_resolve_fails() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    let mut t = completed();
    t["additional"]["detail"]["destination"] = "unknownshare/folder".into();
    ds.given_tasks(vec![queued(), t, failed(), downloading(), seeding()])
        .await;
    assert!(subject(&ds, |_| {}).get_items().await.is_err());
}

#[tokio::test]
async fn get_items_should_throw_if_serial_number_unavailable() {
    let ds = start(false).await;
    ds.given_serial_number_unavailable().await;
    ds.given_tasks(vec![
        queued(),
        completed(),
        failed(),
        downloading(),
        seeding(),
    ])
    .await;
    assert!(subject(&ds, |_| {}).get_items().await.is_err());
}

#[tokio::test]
async fn download_should_throw_and_not_add_task_if_cannot_get_serial_number() {
    let ds = start(false).await;
    ds.given_serial_number_unavailable().await;
    ds.given_tasks(vec![queued()]).await;
    ds.given_successful_task_calls().await;
    let release = release(&ds).await;
    assert!(subject(&ds, |_| {}).download(&release).await.is_err());
    assert!(ds.requests_to(ds.task_api(), "create").await.is_empty());
}

#[tokio::test]
async fn get_items_should_not_map_outputpath_for_queued_or_downloading_tasks() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        let items = items(&ds, vec![queued(), downloading()]).await;
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.output_path.is_none()));
    }
}

#[tokio::test]
async fn get_items_should_map_outputpath_for_completed_or_failed_tasks() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        let items = items(&ds, vec![completed(), failed(), seeding()]).await;
        assert_eq!(items.len(), 3);
        assert!(items
            .iter()
            .all(|i| i.output_path.as_deref() == Some(&format!("{PHYSICAL_PATH}/folder/title"))));
    }
}

#[tokio::test]
async fn get_items_should_return_item_as_download_item_status() {
    for v2 in [false, true] {
        for (status, expected) in [
            ("downloading", DownloadItemStatus::Downloading),
            ("error", DownloadItemStatus::Failed),
            ("extracting", DownloadItemStatus::Downloading),
            ("finished", DownloadItemStatus::Completed),
            ("finishing", DownloadItemStatus::Downloading),
            ("hash_checking", DownloadItemStatus::Downloading),
            ("captcha_needed", DownloadItemStatus::Downloading),
            ("paused", DownloadItemStatus::Paused),
            ("seeding", DownloadItemStatus::Completed),
            ("filehosting_waiting", DownloadItemStatus::Queued),
            ("waiting", DownloadItemStatus::Queued),
            ("unknown", DownloadItemStatus::Queued),
        ] {
            let ds = start(v2).await;
            let mut t = queued();
            t["status"] = status.into();
            let items = items(&ds, vec![t]).await;
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].status, expected, "{status} (v2: {v2})");
        }
    }
}

#[tokio::test]
async fn get_items_uses_global_speed_and_cumulative_remaining_time() {
    let ds = start(false).await;
    let mut paused = nzb_task("id5", "paused", "0", "0");
    paused["size"] = 5000.into();
    let items = items(
        &ds,
        vec![
            nzb_task("id1", "downloading", "500", "50"),
            paused,
            nzb_task("id3", "waiting", "0", "0"),
        ],
    )
    .await;
    // Global speed is 50 B/s; remaining sizes accumulate in order.
    assert_eq!(
        items[0].remaining_time,
        Some(std::time::Duration::from_secs(10))
    );
    assert_eq!(items[1].remaining_time, None);
    assert_eq!(
        items[2].remaining_time,
        Some(std::time::Duration::from_secs(30))
    );
    assert!(items.iter().all(|i| i.can_be_removed && i.can_move_files));
    assert!(items.iter().all(|i| i.seed_ratio.is_none()));
    assert_eq!(items[0].client_info.protocol, DownloadProtocol::Usenet);
}

#[tokio::test]
async fn get_items_reports_extraction_progress() {
    let ds = start(false).await;
    let mut t = nzb_task("id1", "extracting", "1000", "0");
    t["status_extra"] = serde_json::json!({ "unzip_progress": 42 });
    let items = items(&ds, vec![t]).await;
    assert_eq!(items[0].message.as_deref(), Some("Extracting: 42%"));
}

#[tokio::test]
async fn test_reports_nzb_list() {
    let ds = start(true).await;
    ds.given_serial_number().await;
    ds.given_tasks(vec![queued()]).await;
    subject(&ds, |_| {}).test().await.unwrap();
}
