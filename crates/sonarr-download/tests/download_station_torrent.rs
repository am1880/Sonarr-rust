//! Port of upstream `DownloadStationTests/TorrentDownloadStationFixture.cs`,
//! run against a mocked DiskStation (Task API v1 and v2). Upstream mocks the
//! shared-folder resolver to always return `/mnt/sdb1/mydata`; here the real
//! resolver maps the shared folder `/shared` to it, so a task in
//! `shared/folder` resolves to `/mnt/sdb1/mydata/folder`.

mod download_station_common;

use download_station_common::*;
use serde_json::Value;
use sonarr_download::download_station::{DownloadStationSettings, TorrentDownloadStation};
use sonarr_download::{
    DownloadClient, DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

const DOWNLOAD_URL: &str =
    "magnet:?xt=urn:btih:5dee65101db281ac9c46344cd6b175cdcad53426&dn=download";
const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const CATEGORY: &str = "sonarr";
const TV_DIRECTORY: &str = "video/Series";

fn queued() -> Value {
    task(
        "id1",
        "BT",
        "waiting",
        "title",
        DOWNLOAD_URL,
        "0",
        Some("0"),
        "0",
    )
}
fn completed() -> Value {
    task(
        "id2",
        "BT",
        "finished",
        "title",
        DOWNLOAD_URL,
        "1000",
        Some("100"),
        "0",
    )
}
fn seeding() -> Value {
    task(
        "id2",
        "BT",
        "seeding",
        "title",
        DOWNLOAD_URL,
        "1000",
        Some("100"),
        "0",
    )
}
fn downloading() -> Value {
    task(
        "id3",
        "BT",
        "downloading",
        "title",
        DOWNLOAD_URL,
        "100",
        Some("10"),
        "50",
    )
}
fn failed() -> Value {
    task(
        "id4",
        "BT",
        "error",
        "title",
        DOWNLOAD_URL,
        "10",
        Some("1"),
        "0",
    )
}
fn single_file() -> Value {
    task(
        "id5",
        "BT",
        "seeding",
        "a.mkv",
        DOWNLOAD_URL,
        "1000",
        Some("100"),
        "0",
    )
}
fn multiple_files() -> Value {
    task(
        "id6",
        "BT",
        "seeding",
        "title",
        DOWNLOAD_URL,
        "1000",
        Some("100"),
        "0",
    )
}
fn single_file_completed() -> Value {
    task(
        "id6",
        "BT",
        "finished",
        "a.mkv",
        DOWNLOAD_URL,
        "1000",
        Some("100"),
        "0",
    )
}
fn multiple_files_completed() -> Value {
    task(
        "id6",
        "BT",
        "finished",
        "title",
        DOWNLOAD_URL,
        "1000",
        Some("100"),
        "0",
    )
}

fn release() -> RemoteRelease {
    RemoteRelease {
        title: TITLE.into(),
        download_url: Some(DOWNLOAD_URL.into()),
        protocol: DownloadProtocol::Torrent,
        ..Default::default()
    }
}

fn subject(ds: &Ds, f: impl FnOnce(&mut DownloadStationSettings)) -> TorrentDownloadStation {
    let mut settings = ds.settings();
    f(&mut settings);
    TorrentDownloadStation::new(settings).unwrap()
}

async fn items(ds: &Ds, tasks: Vec<Value>) -> Vec<DownloadClientItem> {
    ds.given_serial_number().await;
    ds.given_tasks(tasks).await;
    subject(ds, |_| {}).get_items().await.unwrap()
}

async fn create_destination(ds: &Ds) -> Option<String> {
    let reqs = ds.requests_to(ds.task_api(), "create").await;
    assert_eq!(reqs.len(), 1, "expected one create call");
    reqs[0]
        .url
        .query_pairs()
        .find(|(k, _)| k == "destination")
        .map(|(_, v)| v.into_owned())
}

#[tokio::test]
async fn download_with_tv_directory_should_force_directory() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        ds.given_serial_number().await;
        ds.given_tasks(vec![queued()]).await;
        ds.given_successful_task_calls().await;
        let id = subject(&ds, |s| s.tv_directory = Some(TV_DIRECTORY.into()))
            .download(&release())
            .await
            .unwrap()
            .expect("download id");
        assert_eq!(id, format!("{}:id1", hashed_serial()));
        assert_eq!(create_destination(&ds).await.as_deref(), Some(TV_DIRECTORY));
    }
}

#[tokio::test]
async fn download_with_category_should_force_directory() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        ds.given_serial_number().await;
        ds.given_tasks(vec![queued()]).await;
        ds.given_successful_task_calls().await;
        let id = subject(&ds, |s| s.tv_category = Some(CATEGORY.into()))
            .download(&release())
            .await
            .unwrap()
            .expect("download id");
        assert!(!id.is_empty());
        assert_eq!(
            create_destination(&ds).await,
            Some(format!("{DEFAULT_DESTINATION}/{CATEGORY}"))
        );
    }
}

#[tokio::test]
async fn download_without_tv_directory_and_category_should_use_default() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        ds.given_serial_number().await;
        ds.given_tasks(vec![queued()]).await;
        ds.given_successful_task_calls().await;
        let id = subject(&ds, |_| {})
            .download(&release())
            .await
            .unwrap()
            .expect("download id");
        assert!(!id.is_empty());
        assert_eq!(
            create_destination(&ds).await.as_deref(),
            Some(DEFAULT_DESTINATION)
        );

        let create = &ds.requests_to(ds.task_api(), "create").await[0];
        let q: Vec<(String, String)> = create.url.query_pairs().into_owned().collect();
        if v2 {
            assert!(q.contains(&("type".into(), "url".into())));
            assert!(q.contains(&("url".into(), DOWNLOAD_URL.into())));
            assert!(q.contains(&("create_list".into(), "false".into())));
            assert!(q.contains(&("version".into(), "2".into())));
        } else {
            assert!(q.contains(&("uri".into(), DOWNLOAD_URL.into())));
            assert!(q.contains(&("version".into(), "3".into())));
        }
    }
}

#[tokio::test]
async fn download_torrent_file_uploads_data() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        let torrent =
            b"d4:infod6:lengthi1e4:name1:a12:piece lengthi1e6:pieces20:aaaaaaaaaaaaaaaaaaaaee"
                .to_vec();
        Mock::given(method("GET"))
            .and(path("/file.torrent"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent))
            .mount(&ds.server)
            .await;
        ds.given_serial_number().await;
        ds.given_tasks(vec![task(
            "id9",
            "BT",
            "waiting",
            "title",
            TITLE,
            "0",
            Some("0"),
            "0",
        )])
        .await;
        ds.given_successful_task_calls().await;

        let release = RemoteRelease {
            download_url: Some(format!("{}/file.torrent", ds.server.uri())),
            ..release()
        };
        let id = subject(&ds, |_| {})
            .download(&release)
            .await
            .unwrap()
            .expect("download id");
        assert_eq!(id, format!("{}:id9", hashed_serial()));

        let create = ds.requests_to(ds.task_api(), "create").await;
        assert_eq!(create.len(), 1);
        assert_eq!(create[0].method.as_str(), "POST");
        let body = String::from_utf8_lossy(&create[0].body);
        assert!(body.contains(&format!("filename=\"{TITLE}.torrent\"")));
        if v2 {
            assert!(create[0]
                .url
                .query_pairs()
                .any(|(k, v)| k == "_sid" && v == SID));
            assert!(body.contains("name=\"fileData\""));
            assert!(body.contains("name=\"destination\"\r\n\r\n\"somepath\"\r\n"));
            assert!(body.contains("name=\"type\"\r\n\r\n\"file\"\r\n"));
        } else {
            assert!(body.contains(&format!("name=\"_sid\"\r\n\r\n{SID}\r\n")));
            assert!(body.contains("name=\"file\"; filename="));
            assert!(body.contains("name=\"destination\"\r\n\r\nsomepath\r\n"));
        }
    }
}

#[tokio::test]
async fn download_fails_when_task_is_not_found() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    ds.given_tasks(vec![]).await;
    ds.given_successful_task_calls().await;
    let err = subject(&ds, |_| {}).download(&release()).await.unwrap_err();
    assert!(err
        .to_string()
        .contains("Failed to add magnet task to Download Station"));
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
async fn get_items_filters_by_category_and_directory() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    let mut in_cat = completed();
    in_cat["additional"]["detail"]["destination"] = "shared/sonarr".into();
    ds.given_tasks(vec![completed(), in_cat]).await;
    let by_cat = subject(&ds, |s| s.tv_category = Some(CATEGORY.into()))
        .get_items()
        .await
        .unwrap();
    assert_eq!(by_cat.len(), 1);
    assert_eq!(by_cat[0].category.as_deref(), Some(CATEGORY));

    let by_dir = subject(&ds, |s| s.tv_directory = Some("shared/folder".into()))
        .get_items()
        .await
        .unwrap();
    assert_eq!(by_dir.len(), 1);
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
    assert!(subject(&ds, |_| {}).download(&release()).await.is_err());
    assert!(ds.requests_to(ds.task_api(), "create").await.is_empty());
}

async fn single_output_path(task: Value) -> Option<String> {
    let ds = start(false).await;
    let items = items(&ds, vec![task]).await;
    assert_eq!(items.len(), 1);
    items[0].output_path.clone()
}

#[tokio::test]
async fn get_items_should_set_output_path_to_base_folder_when_single_file_non_finished_tasks() {
    assert_eq!(
        single_output_path(single_file()).await,
        Some(format!("{PHYSICAL_PATH}/folder/a.mkv"))
    );
}

#[tokio::test]
async fn get_items_should_set_output_path_to_torrent_folder_when_multiple_files_non_finished_tasks()
{
    assert_eq!(
        single_output_path(multiple_files()).await,
        Some(format!("{PHYSICAL_PATH}/folder/title"))
    );
}

#[tokio::test]
async fn get_items_should_set_output_path_to_base_folder_when_single_file_finished_tasks() {
    assert_eq!(
        single_output_path(single_file_completed()).await,
        Some(format!("{PHYSICAL_PATH}/folder/a.mkv"))
    );
}

#[tokio::test]
async fn get_items_should_set_output_path_to_torrent_folder_when_multiple_files_finished_tasks() {
    assert_eq!(
        single_output_path(multiple_files_completed()).await,
        Some(format!("{PHYSICAL_PATH}/folder/title"))
    );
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
        assert!(items.iter().all(|i| i.output_path.is_some()));
    }
}

#[tokio::test]
async fn get_items_should_return_can_be_moved_and_can_be_deleted_as_expected() {
    for (status, can_move, can_remove) in [
        ("downloading", false, false),
        ("finished", true, true),
        ("seeding", false, false),
        ("waiting", false, false),
    ] {
        let ds = start(false).await;
        let mut t = queued();
        t["status"] = status.into();
        let items = items(&ds, vec![t]).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].can_be_removed, can_remove, "{status}");
        assert_eq!(items[0].can_move_files, can_move, "{status}");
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
async fn get_items_maps_sizes_ratio_and_ids() {
    let ds = start(false).await;
    let items = items(&ds, vec![downloading()]).await;
    let item = &items[0];
    assert_eq!(item.download_id, format!("{}:id3", hashed_serial()));
    assert_eq!(item.title, "title");
    assert_eq!(item.total_size, 1000);
    assert_eq!(item.remaining_size, 900);
    assert_eq!(
        item.remaining_time,
        Some(std::time::Duration::from_secs(18))
    );
    assert_eq!(item.seed_ratio, Some(0.1));
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.client_info.type_name, "Download Station");
}

#[tokio::test]
async fn get_items_reports_error_detail() {
    let ds = start(false).await;
    let mut t = failed();
    t["status_extra"] = serde_json::json!({ "error_detail": "broken_link" });
    let items = items(&ds, vec![t]).await;
    assert_eq!(items[0].message.as_deref(), Some("broken_link"));
}

#[tokio::test]
async fn remove_item_deletes_task() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        ds.given_successful_task_calls().await;
        let item = DownloadClientItem {
            download_id: "HASH:dbid_1".into(),
            ..Default::default()
        };
        subject(&ds, |_| {})
            .remove_item(&item, false)
            .await
            .unwrap();
        let reqs = ds.requests_to(ds.task_api(), "delete").await;
        assert_eq!(reqs.len(), 1);
        let q: Vec<(String, String)> = reqs[0].url.query_pairs().into_owned().collect();
        assert!(q.contains(&("id".into(), "dbid_1".into())));
        assert!(q.contains(&("force_complete".into(), "false".into())));
        assert!(q.contains(&("version".into(), if v2 { "2" } else { "1" }.into())));
    }
}

#[tokio::test]
async fn get_status_resolves_download_directory() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    let status = subject(&ds, |s| s.tv_directory = Some("shared/tv".into()))
        .get_status()
        .await
        .unwrap();
    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec![format!("{PHYSICAL_PATH}/tv")]
    );
}

#[tokio::test]
async fn session_is_cached_across_calls() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    ds.given_tasks(vec![queued()]).await;
    let s = subject(&ds, |_| {});
    s.get_items().await.unwrap();
    s.get_items().await.unwrap();
    assert_eq!(ds.requests_to("SYNO.API.Auth", "login").await.len(), 1);
    assert_eq!(ds.requests_to("SYNO.DSM.Info", "getinfo").await.len(), 1);
    assert_eq!(ds.requests_to("SYNO.API.Info", "query").await.len(), 3);
}

#[tokio::test]
async fn session_error_forces_new_login() {
    let ds = start(false).await;
    // DSM info fails with "session timeout" once, then succeeds.
    Mock::given(method("GET"))
        .and(path("/webapi/entry.cgi"))
        .and(query_param("api", "SYNO.DSM.Info"))
        .respond_with(fail(106))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&ds.server)
        .await;
    ds.given_serial_number().await;
    let s = subject(&ds, |_| {});
    let err = s.serial_number().await.unwrap_err();
    assert!(err.to_string().contains("Session timeout"), "{err}");
    s.serial_number().await.unwrap();
    assert_eq!(ds.requests_to("SYNO.API.Auth", "login").await.len(), 2);
}

#[tokio::test]
async fn test_passes_with_valid_setup() {
    for v2 in [false, true] {
        let ds = start(v2).await;
        ds.given_serial_number().await;
        ds.given_tasks(vec![queued()]).await;
        subject(&ds, |_| {}).test().await.unwrap();
    }
}

#[tokio::test]
async fn test_reports_missing_folder_and_share() {
    let ds = start(false).await;
    ds.given_serial_number().await;
    ds.given_tasks(vec![]).await;
    let err = subject(&ds, |s| s.tv_directory = Some("notadir".into()))
        .test()
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Folder does not exist"), "{err}");
    let err = subject(&ds, |s| s.tv_directory = Some("nosuchshare".into()))
        .test()
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("Shared folder does not exist"),
        "{err}"
    );
    let err = subject(&ds, |s| s.tv_directory = Some("missing".into()))
        .test()
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("No such file or directory"),
        "{err}"
    );
}

#[tokio::test]
async fn test_reports_authentication_failure() {
    let ds = start(false).await;
    Mock::given(method("GET"))
        .and(path("/webapi/auth.cgi"))
        .respond_with(fail(400))
        .with_priority(1)
        .mount(&ds.server)
        .await;
    let err = subject(&ds, |_| {}).test().await.unwrap_err();
    let sonarr_download::DownloadClientError::Validation(failures) = &err else {
        panic!("expected validation failures, got {err:?}");
    };
    // The output path check (which needs a login) reports the error.
    // Upstream shows the exception message itself (`ex.Message`).
    assert!(
        failures[0]
            .message
            .contains("No such account or incorrect password"),
        "{failures:?}"
    );
    assert!(
        !failures[0].message.starts_with("authentication failed"),
        "{failures:?}"
    );
    assert!(
        err.to_string()
            .contains("No such account or incorrect password"),
        "{err}"
    );
    assert!(
        !format!("{err:?}").contains("pass&"),
        "credentials must not leak: {err:?}"
    );
}

#[tokio::test]
async fn test_rejects_unsupported_api_version() {
    let server = wiremock::MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/webapi/query.cgi"))
        .respond_with(ok(serde_json::json!({
            "SYNO.API.Auth": { "path": "auth.cgi", "minVersion": 1, "maxVersion": 7 },
            "SYNO.DownloadStation.Task": { "path": "DownloadStation/task.cgi", "minVersion": 1, "maxVersion": 1 }
        })))
        .mount(&server)
        .await;
    let ds = Ds { server, v2: false };
    let err = subject(&ds, |_| {}).test().await.unwrap_err();
    assert!(
        err.to_string().contains("API version not supported"),
        "{err}"
    );
}
