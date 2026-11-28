//! Port of upstream `SabnzbdTests/SabnzbdFixture.cs`.

use std::time::Duration;

use serde_json::{json, Value};
use sonarr_download::sabnzbd::{Sabnzbd, SabnzbdSettings};
use sonarr_download::{DownloadClient, DownloadClientItem, DownloadItemStatus, RemoteRelease};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const NZB: &str = r#"<?xml version="1.0" encoding="utf-8"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file subject="x"><segments><segment number="1">a@b</segment></segments></file></nzb>"#;

struct Fixture {
    server: MockServer,
    settings: SabnzbdSettings,
    queue: Value,
    history: Value,
    config: Value,
    full_status: Value,
    version: Value,
}

fn queued() -> Value {
    json!({
        "my_home": "/nzbget/root",
        "paused": false,
        "slots": [{
            "status": "Downloading", "mb": "1000", "mbleft": "10", "timeleft": "0:00:10",
            "cat": "tv", "nzo_id": "sabnzbd_nzb12345", "filename": TITLE
        }]
    })
}

fn completed() -> Value {
    json!({ "slots": [{
        "status": "Completed", "bytes": 1000, "category": "tv", "nzo_id": "sabnzbd_nzb12345",
        "name": TITLE, "storage": format!("/remote/mount/vv/{TITLE}")
    }]})
}

impl Fixture {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let settings = SabnzbdSettings {
            host: "127.0.0.1".into(),
            port: server.address().port(),
            api_key: Some("5c770e3197e4fe763423ee7c392c25d1".into()),
            username: Some("admin".into()),
            password: Some("pass".into()),
            tv_category: Some("tv".into()),
            recent_tv_priority: 1,
            ..Default::default()
        };
        Self {
            server,
            settings,
            queue: json!({ "my_home": "/nzbget/root", "slots": [] }),
            history: json!({ "slots": [] }),
            config: json!({
                "misc": { "complete_dir": "/remote/mount" },
                "categories": [{ "name": "tv", "dir": "vv" }]
            }),
            full_status: json!({ "completedir": "/nzbget/root/complete" }),
            version: json!("1.2.3"),
        }
    }

    async fn mount(&self) -> Sabnzbd {
        let api = |mode: &str| Mock::given(path("/api")).and(query_param("mode", mode));
        let ok = |body: Value| ResponseTemplate::new(200).set_body_json(body);
        api("queue")
            .and(query_param("name", "delete"))
            .respond_with(ok(json!({"status": true})))
            .mount(&self.server)
            .await;
        api("history")
            .and(query_param("name", "delete"))
            .respond_with(ok(json!({"status": true})))
            .mount(&self.server)
            .await;
        api("queue")
            .respond_with(ok(json!({ "queue": self.queue })))
            .mount(&self.server)
            .await;
        api("history")
            .respond_with(ok(json!({ "history": self.history })))
            .mount(&self.server)
            .await;
        api("get_config")
            .respond_with(ok(json!({ "config": self.config })))
            .mount(&self.server)
            .await;
        api("fullstatus")
            .respond_with(ok(json!({ "status": self.full_status })))
            .mount(&self.server)
            .await;
        api("version")
            .respond_with(ok(json!({ "version": self.version })))
            .mount(&self.server)
            .await;
        api("addfile")
            .and(method("POST"))
            .respond_with(ok(
                json!({ "status": true, "nzo_ids": ["sabznbd_nzo12345"] }),
            ))
            .mount(&self.server)
            .await;
        Mock::given(path("/release.nzb"))
            .respond_with(ResponseTemplate::new(200).set_body_string(NZB))
            .mount(&self.server)
            .await;
        Sabnzbd::with_http_client(self.settings.clone(), reqwest::Client::new())
    }

    fn release(&self) -> RemoteRelease {
        RemoteRelease {
            title: TITLE.into(),
            download_url: Some(format!("{}/release.nzb", self.server.uri())),
            ..Default::default()
        }
    }

    async fn requests(&self, mode: &str) -> Vec<wiremock::Request> {
        self.server
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.url.query_pairs().any(|(k, v)| k == "mode" && v == mode))
            .collect()
    }
}

fn set(v: &mut Value, pointer: &str, value: Value) {
    *v.pointer_mut(pointer).expect(pointer) = value;
}

#[tokio::test]
async fn get_items_should_return_no_items_when_queue_is_empty() {
    let f = Fixture::new().await;
    let c = f.mount().await;
    assert!(c.get_items().await.unwrap().is_empty());
}

async fn single_queue_item(status: &str) -> DownloadClientItem {
    let mut f = Fixture::new().await;
    f.queue = queued();
    set(&mut f.queue, "/slots/0/status", json!(status));
    let c = f.mount().await;
    let items = c.get_items().await.unwrap();
    assert_eq!(items.len(), 1, "{status}");
    let item = items.into_iter().next().unwrap();
    assert!(item.can_be_removed && item.can_move_files);
    assert!(!item.download_id.is_empty() && !item.title.is_empty());
    assert_ne!(item.remaining_size, 0);
    item
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    for status in ["Grabbing", "Queued"] {
        let item = single_queue_item(status).await;
        assert_eq!(item.status, DownloadItemStatus::Queued);
        assert_ne!(item.remaining_time, Some(Duration::ZERO));
    }
}

#[tokio::test]
async fn paused_item_should_have_required_properties() {
    let item = single_queue_item("Paused").await;
    assert_eq!(item.status, DownloadItemStatus::Paused);
    assert_eq!(item.remaining_time, None);
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    for status in [
        "Checking",
        "Downloading",
        "QuickCheck",
        "Verifying",
        "Repairing",
        "Fetching",
        "Extracting",
        "Moving",
        "Running",
    ] {
        let item = single_queue_item(status).await;
        assert_eq!(item.status, DownloadItemStatus::Downloading, "{status}");
        assert_ne!(item.remaining_time, Some(Duration::ZERO));
        assert_eq!(item.total_size, 1000 * 1024 * 1024);
        assert_eq!(item.remaining_size, 10 * 1024 * 1024);
    }
}

#[tokio::test]
async fn paused_queue_should_not_pause_forced_items() {
    let mut f = Fixture::new().await;
    f.queue = queued();
    set(&mut f.queue, "/paused", json!(true));
    let c = f.mount().await;
    assert_eq!(
        c.get_items().await.unwrap()[0].status,
        DownloadItemStatus::Paused
    );

    let mut f = Fixture::new().await;
    f.queue = queued();
    set(&mut f.queue, "/paused", json!(true));
    f.queue["slots"][0]["priority"] = json!("Force");
    let c = f.mount().await;
    assert_eq!(
        c.get_items().await.unwrap()[0].status,
        DownloadItemStatus::Downloading
    );
}

#[tokio::test]
async fn encrypted_title_is_detected() {
    let mut f = Fixture::new().await;
    f.queue = queued();
    set(
        &mut f.queue,
        "/slots/0/filename",
        json!(format!("ENCRYPTED / {TITLE}")),
    );
    let c = f.mount().await;
    let item = &c.get_items().await.unwrap()[0];
    assert!(item.is_encrypted);
    assert_eq!(item.title, format!(" {TITLE}"));
}

async fn single_history_item(f: Fixture) -> DownloadClientItem {
    let c = f.mount().await;
    let items = c.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    let item = items.into_iter().next().unwrap();
    assert!(item.can_be_removed && item.can_move_files);
    item
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let mut f = Fixture::new().await;
    f.history = completed();
    let item = single_history_item(f).await;
    assert_eq!(item.status, DownloadItemStatus::Completed);
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO));
    assert_eq!(item.total_size, 1000);
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let mut f = Fixture::new().await;
    f.history = completed();
    set(&mut f.history, "/slots/0/status", json!("Failed"));
    assert_eq!(
        single_history_item(f).await.status,
        DownloadItemStatus::Failed
    );
}

#[tokio::test]
async fn deleted_queue_item_should_be_ignored() {
    let mut f = Fixture::new().await;
    f.queue = queued();
    set(&mut f.queue, "/slots/0/status", json!("Deleted"));
    assert!(f.mount().await.get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn deleted_history_item_should_be_ignored() {
    let mut f = Fixture::new().await;
    f.history = completed();
    set(&mut f.history, "/slots/0/status", json!("Deleted"));
    assert!(f.mount().await.get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn download_should_use_clean_title() {
    let f = Fixture::new().await;
    let c = f.mount().await;
    let mut release = f.release();
    release.title = "[ TOWN ]-[ http://www.town.ag ]-[ ANIME ]-[Usenet Provider >> http://www.ssl- <<] - [Commie] Aldnoah Zero 18 [234C8FC7]".into();
    c.download(&release).await.unwrap().expect("download id");
    let reqs = f.requests("addfile").await;
    assert_eq!(reqs.len(), 1);
    let body = String::from_utf8_lossy(&reqs[0].body);
    assert!(body.contains("filename=\"[ TOWN ]-[ http-++www.town.ag ]-[ ANIME ]-[Usenet Provider  http-++www.ssl- ] - [Commie] Aldnoah Zero 18 [234C8FC7].nzb\""), "{body}");
    assert!(body.contains("<nzb"));
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let f = Fixture::new().await;
    let c = f.mount().await;
    assert_eq!(
        c.download(&f.release())
            .await
            .unwrap()
            .expect("download id"),
        "sabznbd_nzo12345"
    );
}

#[tokio::test]
async fn download_should_use_supplied_file_content() {
    let f = Fixture::new().await;
    let c = f.mount().await;
    let mut release = f.release();
    release.download_url = None;
    release.file_content = Some(NZB.as_bytes().to_vec());
    c.download(&release).await.unwrap().expect("download id");
    assert_eq!(f.requests("addfile").await.len(), 1);
}

#[tokio::test]
async fn download_should_reject_invalid_nzb() {
    let f = Fixture::new().await;
    let c = f.mount().await;
    let mut release = f.release();
    release.file_content = Some(b"<html></html>".to_vec());
    assert!(c.download(&release).await.is_err());
    assert!(f.requests("addfile").await.is_empty());
}

#[tokio::test]
async fn download_should_throw_if_no_ids() {
    let f = Fixture::new().await;
    Mock::given(query_param("mode", "addfile"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"status": true, "nzo_ids": []})),
        )
        .mount(&f.server)
        .await;
    let c = f.mount().await;
    assert!(matches!(
        c.download(&f.release()).await,
        Err(sonarr_download::DownloadClientError::Rejected(_))
    ));
}

#[tokio::test]
async fn get_items_should_ignore_downloads_from_other_categories() {
    let mut f = Fixture::new().await;
    f.history = completed();
    set(&mut f.history, "/slots/0/category", json!("myowncat"));
    assert!(f.mount().await.get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn should_report_diskspace_unpack_error_as_warning() {
    let mut f = Fixture::new().await;
    f.history = completed();
    set(&mut f.history, "/slots/0/status", json!("Failed"));
    f.history["slots"][0]["fail_message"] = json!("Unpacking failed, write error or disk is full?");
    assert_eq!(
        single_history_item(f).await.status,
        DownloadItemStatus::Warning
    );
}

#[tokio::test]
async fn download_should_use_sab_recent_tv_priority_when_recent_episode_is_true() {
    let f = Fixture::new().await;
    let c = f.mount().await;
    let mut release = f.release();
    release.is_recent = true;
    c.download(&release).await.unwrap().expect("download id");
    let reqs = f.requests("addfile").await;
    assert!(reqs[0]
        .url
        .query_pairs()
        .any(|(k, v)| k == "priority" && v == "1"));
    assert!(reqs[0]
        .url
        .query_pairs()
        .any(|(k, v)| k == "cat" && v == "tv"));

    release.is_recent = false;
    c.download(&release).await.unwrap().expect("download id");
    let reqs = f.requests("addfile").await;
    assert!(reqs[1]
        .url
        .query_pairs()
        .any(|(k, v)| k == "priority" && v == "-100"));
}

async fn output_path_for(title: &str, storage: &str) -> Option<String> {
    let mut f = Fixture::new().await;
    f.history = completed();
    set(&mut f.history, "/slots/0/name", json!(title));
    set(&mut f.history, "/slots/0/storage", json!(storage));
    single_history_item(f).await.output_path
}

#[tokio::test]
async fn should_return_path_to_jobfolder() {
    let t = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
    let tm = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE.mkv";
    for (title, storage) in [
        (t, "Droned.S01E01_Pilot_1080p_WEB-DL-DRONE.mkv"),
        (t, "SubDir\\Droned.S01E01_Pilot_1080p_WEB-DL-DRONE.mkv"),
        (tm, "SubDir\\Droned.S01E01_Pilot_1080p_WEB-DL-DRONE.mkv"),
        (
            tm,
            "SubDir\\SubDir\\Droned.S01E01_Pilot_1080p_WEB-DL-DRONE.mkv",
        ),
    ] {
        let windows = format!("C:\\sorted\\{title}\\{storage}");
        assert_eq!(
            output_path_for(title, &windows).await.as_deref(),
            Some(format!("C:\\sorted\\{title}\\").as_str())
        );
        let unix = format!("/C/sorted/{title}/{}", storage.replace('\\', "/"));
        assert_eq!(
            output_path_for(title, &unix).await.as_deref(),
            Some(format!("/C/sorted/{title}/").as_str())
        );
    }
}

#[tokio::test]
async fn should_not_blow_up_if_storage_is_drive_root() {
    assert_eq!(
        output_path_for(TITLE, "C:\\").await.as_deref(),
        Some("C:\\")
    );
    assert_eq!(output_path_for(TITLE, "/").await.as_deref(), Some("/"));
}

#[tokio::test]
async fn should_not_blow_up_if_storage_doesnt_have_jobfolder() {
    let p = "C:\\sorted\\somewhere\\asdfasdf\\asdfasdf.mkv";
    assert_eq!(output_path_for(TITLE, p).await.as_deref(), Some(p));
    let p = "/C/sorted/somewhere/asdfasdf/asdfasdf.mkv";
    assert_eq!(output_path_for(TITLE, p).await.as_deref(), Some(p));
}

const OUTPUT_DIR_CASES: [(&str, &str, &str, &str, &str); 4] = [
    (
        "Y:\\nzbget\\root",
        "completed\\downloads",
        "vv",
        "Y:\\nzbget\\root\\completed\\downloads",
        "Y:\\nzbget\\root\\completed\\downloads\\vv",
    ),
    (
        "Y:\\nzbget\\root",
        "completed",
        "vv",
        "Y:\\nzbget\\root\\completed",
        "Y:\\nzbget\\root\\completed\\vv",
    ),
    (
        "/nzbget/root",
        "completed/downloads",
        "vv",
        "/nzbget/root/completed/downloads",
        "/nzbget/root/completed/downloads/vv",
    ),
    (
        "/nzbget/root",
        "completed",
        "vv",
        "/nzbget/root/completed",
        "/nzbget/root/completed/vv",
    ),
];

#[tokio::test]
async fn should_return_status_with_outputdir_for_version_lt_2() {
    for (root, complete, cat, _full_complete, full_cat) in OUTPUT_DIR_CASES {
        let mut f = Fixture::new().await;
        f.full_status = json!({ "completedir": null });
        f.queue["my_home"] = json!(root);
        f.config["misc"]["complete_dir"] = json!(complete);
        f.config["categories"][0]["dir"] = json!(cat);
        f.version = json!("1.2.1");
        let status = f.mount().await.get_status().await.unwrap();
        assert!(status.is_localhost);
        assert_eq!(status.output_root_folders, vec![full_cat.to_string()]);
    }
}

#[tokio::test]
async fn should_return_status_with_outputdir_for_version_gte_2() {
    for (_root, complete, cat, full_complete, full_cat) in OUTPUT_DIR_CASES {
        let mut f = Fixture::new().await;
        f.full_status = json!({ "completedir": full_complete });
        f.queue["my_home"] = Value::Null;
        f.config["misc"]["complete_dir"] = json!(complete);
        f.config["categories"][0]["dir"] = json!(cat);
        f.version = json!("2.0.0beta1");
        let status = f.mount().await.get_status().await.unwrap();
        assert!(status.is_localhost);
        assert_eq!(status.output_root_folders, vec![full_cat.to_string()]);
    }
}

#[tokio::test]
async fn should_return_status_with_rooted_complete_dir() {
    let f = Fixture::new().await;
    let status = f.mount().await.get_status().await.unwrap();
    assert_eq!(
        status.output_root_folders,
        vec!["/remote/mount/vv".to_string()]
    );
    assert_eq!(status.sorting_mode, None);
}

async fn removes_completed(misc: Value) -> bool {
    let mut f = Fixture::new().await;
    for (k, v) in misc.as_object().unwrap() {
        f.config["misc"][k] = v.clone();
    }
    f.mount()
        .await
        .get_status()
        .await
        .unwrap()
        .removes_completed_downloads
}

#[tokio::test]
async fn should_set_history_removes_completed_downloads_false() {
    for r in [json!("0"), json!("15d"), json!(""), Value::Null] {
        assert!(
            !removes_completed(json!({ "history_retention": r })).await,
            "{r}"
        );
    }
}

#[tokio::test]
async fn should_set_history_removes_completed_downloads_true() {
    for r in ["-1", "15", "3", "3d"] {
        assert!(
            removes_completed(json!({ "history_retention": r })).await,
            "{r}"
        );
    }
}

#[tokio::test]
async fn should_set_history_removes_completed_downloads_false_for_separate_properties() {
    for (o, n) in [("all", 0), ("days-archive", 15), ("days-delete", 15)] {
        assert!(
            !removes_completed(
                json!({ "history_retention_option": o, "history_retention_number": n })
            )
            .await
        );
    }
}

#[tokio::test]
async fn should_set_history_removes_completed_downloads_true_for_separate_properties() {
    for (o, n) in [
        ("number-archive", 10),
        ("number-delete", 10),
        ("number-archive", 0),
        ("number-delete", 0),
        ("days-archive", 3),
        ("days-delete", 3),
        ("all-archive", 0),
        ("all-delete", 0),
    ] {
        assert!(
            removes_completed(
                json!({ "history_retention_option": o, "history_retention_number": n })
            )
            .await,
            "{o}"
        );
    }
}

#[tokio::test]
async fn should_report_sorting_mode() {
    let mut f = Fixture::new().await;
    f.config["misc"]["enable_tv_sorting"] = json!(1);
    f.config["misc"]["tv_categories"] = json!(["tv"]);
    assert_eq!(
        f.mount()
            .await
            .get_status()
            .await
            .unwrap()
            .sorting_mode
            .as_deref(),
        Some("TV")
    );

    let mut f = Fixture::new().await;
    f.config["misc"]["enable_date_sorting"] = json!(true);
    f.config["misc"]["date_categories"] = json!("tv");
    assert_eq!(
        f.mount()
            .await
            .get_status()
            .await
            .unwrap()
            .sorting_mode
            .as_deref(),
        Some("Date")
    );
}

async fn test_result(f: Fixture) -> (bool, bool) {
    let c = f.mount().await;
    let failures = c.validate().await;
    let ok = c.test().await.is_ok();
    assert_eq!(ok, failures.iter().all(|x| x.is_warning));
    (ok, failures.iter().any(|x| x.is_warning))
}

#[tokio::test]
async fn should_test_version() {
    for (version, expected) in [
        ("0.6.9", false),
        ("0.7.0", true),
        ("0.8.0", true),
        ("1.0.0", true),
        ("1.0.0RC1", true),
        ("1.1.x", true),
    ] {
        let mut f = Fixture::new().await;
        f.version = json!(version);
        assert_eq!(test_result(f).await.0, expected, "{version}");
    }
}

#[tokio::test]
async fn should_test_develop_version_successfully() {
    let mut f = Fixture::new().await;
    f.version = json!("develop");
    assert_eq!(test_result(f).await, (true, true));
}

#[tokio::test]
async fn should_fail_test_on_unknown_version_and_api_key_errors() {
    let mut f = Fixture::new().await;
    f.version = json!("foo");
    assert!(!test_result(f).await.0);

    let f = Fixture::new().await;
    Mock::given(query_param("mode", "get_config"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"status": false, "error": "API Key Incorrect"})),
        )
        .mount(&f.server)
        .await;
    let c = f.mount().await;
    let failures = c.validate().await;
    assert!(failures
        .iter()
        .any(|x| x.property_name == "APIKey" && x.message == "API Key Incorrect"));
}

/// Real-client finding (SABnzbd 5.1 in Docker): a wrong API key gets
/// `403 Forbidden` with the plain-text body `API Key Incorrect`; the test
/// must still say "API Key Incorrect", not "Test was aborted".
#[tokio::test]
async fn should_report_api_key_incorrect_on_http_403() {
    let f = Fixture::new().await;
    Mock::given(query_param("mode", "get_config"))
        .respond_with(ResponseTemplate::new(403).set_body_string("API Key Incorrect"))
        .mount(&f.server)
        .await;
    let c = f.mount().await;
    let failures = c.validate().await;
    assert!(
        failures
            .iter()
            .any(|x| x.property_name == "APIKey" && x.message == "API Key Incorrect"),
        "{failures:?}"
    );
}

#[tokio::test]
async fn should_fail_test_when_unreachable() {
    let mut f = Fixture::new().await;
    f.settings.port = 1;
    let c = Sabnzbd::with_http_client(f.settings.clone(), reqwest::Client::new());
    let failures = c.validate().await;
    assert!(failures.iter().any(|x| x.property_name == "Host"));
    assert!(c.test().await.is_err());
}

async fn sorting_case(
    enable: bool,
    tv_categories: Value,
    sorters: Value,
    category: Option<&str>,
) -> bool {
    let mut f = Fixture::new().await;
    f.config["misc"]["enable_tv_sorting"] = json!(enable);
    f.config["misc"]["tv_categories"] = tv_categories;
    f.config["sorters"] = sorters;
    if category.is_none() {
        f.settings.tv_category = None;
    }
    test_result(f).await.0
}

#[tokio::test]
async fn should_test_sorters_and_tv_sorting() {
    // should_test_success_if_sorters_are_empty
    assert!(sorting_case(false, Value::Null, json!([]), Some("tv")).await);
    // should_test_failed_if_sorter_is_enabled_for_non_tv_category (valid)
    assert!(
        sorting_case(
            false,
            Value::Null,
            json!([{"is_active": true, "sort_cats": ["tv-custom"]}]),
            Some("tv")
        )
        .await
    );
    // should_test_failed_if_sorter_is_enabled_for_tv_category
    assert!(
        !sorting_case(
            false,
            Value::Null,
            json!([{"is_active": true, "sort_cats": ["tv"]}]),
            Some("tv")
        )
        .await
    );
    // should_test_success_if_tv_sorting_disabled
    assert!(sorting_case(false, Value::Null, json!([]), Some("tv")).await);
    // should_test_failed_if_tv_sorting_null
    assert!(!sorting_case(true, Value::Null, json!([]), Some("tv")).await);
    // should_test_failed_if_tv_sorting_empty
    assert!(!sorting_case(true, json!([]), json!([]), Some("tv")).await);
    // should_test_success_if_tv_sorting_contains_different_category
    assert!(sorting_case(true, json!(["tv-custom"]), json!([]), Some("tv")).await);
    // should_test_failed_if_tv_sorting_contains_category
    assert!(!sorting_case(true, json!(["tv"]), json!([]), Some("tv")).await);
    // should_test_failed_if_tv_sorting_default_category
    assert!(!sorting_case(true, json!(["Default"]), json!([]), None).await);
}

#[tokio::test]
async fn should_test_category_rules() {
    let mut f = Fixture::new().await;
    f.config["categories"][0]["dir"] = json!("vv*");
    let c = f.mount().await;
    assert!(c
        .validate()
        .await
        .iter()
        .any(|x| x.message == "Enable Job folders"));

    let mut f = Fixture::new().await;
    f.settings.tv_category = Some("missing".into());
    let c = f.mount().await;
    assert!(c
        .validate()
        .await
        .iter()
        .any(|x| x.message == "Category does not exist"));

    let mut f = Fixture::new().await;
    f.config["misc"]["pre_check"] = json!(1);
    f.version = json!("1.0.0");
    assert!(!test_result(f).await.0);
}

fn completed_item(path: &str, status: DownloadItemStatus) -> DownloadClientItem {
    DownloadClientItem {
        status,
        download_id: "sabnzbd_nzb12345".into(),
        title: TITLE.into(),
        output_path: Some(path.into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn should_remove_output_path_folder_when_deleting_a_completed_item_and_delete_data_is_true() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("Series.Title.S01E01");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("a.mkv"), b"x").unwrap();
    let f = Fixture::new().await;
    let c = f.mount().await;
    c.remove_item(
        &completed_item(target.to_str().unwrap(), DownloadItemStatus::Completed),
        true,
    )
    .await
    .unwrap();
    assert!(!target.exists());
    let reqs = f.requests("history").await;
    let del = reqs
        .iter()
        .find(|r| {
            r.url
                .query_pairs()
                .any(|(k, v)| k == "name" && v == "delete")
        })
        .unwrap();
    assert!(del
        .url
        .query_pairs()
        .any(|(k, v)| k == "del_files" && v == "1"));
    assert!(del
        .url
        .query_pairs()
        .any(|(k, v)| k == "archive" && v == "1"));
}

#[tokio::test]
async fn should_remove_output_path_file_when_deleting_a_completed_item_and_delete_data_is_true() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("Series.Title.S01E01.mkv");
    std::fs::write(&target, b"x").unwrap();
    let c = Fixture::new().await.mount().await;
    c.remove_item(
        &completed_item(target.to_str().unwrap(), DownloadItemStatus::Completed),
        true,
    )
    .await
    .unwrap();
    assert!(!target.exists());
}

#[tokio::test]
async fn should_not_remove_output_path_file_when_deleting_a_completed_item_and_delete_data_is_true_if_it_does_not_exist(
) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("missing.mkv");
    let c = Fixture::new().await.mount().await;
    c.remove_item(
        &completed_item(target.to_str().unwrap(), DownloadItemStatus::Completed),
        true,
    )
    .await
    .unwrap();
    assert!(dir.path().exists());
}

#[tokio::test]
async fn should_not_remove_output_path_file_when_deleting_a_completed_item_and_delete_data_is_false(
) {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("Series.Title.S01E01.mkv");
    std::fs::write(&target, b"x").unwrap();
    let f = Fixture::new().await;
    let c = f.mount().await;
    c.remove_item(
        &completed_item(target.to_str().unwrap(), DownloadItemStatus::Failed),
        false,
    )
    .await
    .unwrap();
    assert!(target.exists());
    let reqs = f.requests("history").await;
    let del = reqs
        .iter()
        .find(|r| {
            r.url
                .query_pairs()
                .any(|(k, v)| k == "name" && v == "delete")
        })
        .unwrap();
    assert!(del
        .url
        .query_pairs()
        .any(|(k, v)| k == "archive" && v == "0"));
}

#[tokio::test]
async fn remove_queued_item_uses_queue_delete() {
    let mut f = Fixture::new().await;
    f.queue = queued();
    let c = f.mount().await;
    c.remove_item(
        &completed_item("/nowhere", DownloadItemStatus::Downloading),
        true,
    )
    .await
    .unwrap();
    let reqs = f.requests("queue").await;
    assert!(reqs.iter().any(|r| r
        .url
        .query_pairs()
        .any(|(k, v)| k == "name" && v == "delete")));
}

#[tokio::test]
async fn api_key_is_sent_and_error_responses_surface() {
    let f = Fixture::new().await;
    Mock::given(query_param("mode", "queue"))
        .respond_with(ResponseTemplate::new(200).set_body_string("error: API Key Required"))
        .mount(&f.server)
        .await;
    let c = f.mount().await;
    let err = c.get_items().await.unwrap_err();
    assert!(
        matches!(err, sonarr_download::DownloadClientError::Auth(_)),
        "{err}"
    );
    let reqs = f.requests("queue").await;
    assert!(reqs[0]
        .url
        .query_pairs()
        .any(|(k, v)| k == "apikey" && v == "5c770e3197e4fe763423ee7c392c25d1"));
    assert!(reqs[0]
        .url
        .query_pairs()
        .any(|(k, v)| k == "output" && v == "json"));
}

#[tokio::test]
async fn parses_real_responses() {
    let server = MockServer::start().await;
    let fixture = |name: &str| {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/sabnzbd/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    for (mode, file) in [
        ("queue", "queue.json"),
        ("history", "history.json"),
        ("get_config", "get_config.json"),
    ] {
        Mock::given(query_param("mode", mode))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture(file)))
            .mount(&server)
            .await;
    }
    Mock::given(query_param("mode", "version"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"version": "4.3.3"})))
        .mount(&server)
        .await;
    let settings = SabnzbdSettings {
        host: "localhost".into(),
        port: server.address().port(),
        api_key: Some("k".into()),
        ..Default::default()
    };
    let c = Sabnzbd::with_http_client(settings, reqwest::Client::new());
    let items = c.get_items().await.unwrap();
    assert_eq!(items.len(), 5);
    assert_eq!(items[0].status, DownloadItemStatus::Downloading);
    assert_eq!(
        items[0].remaining_time,
        Some(Duration::from_secs(16 * 60 + 44))
    );
    assert_eq!(items[1].status, DownloadItemStatus::Paused);
    assert!(items[1].is_encrypted);
    assert_eq!(items[2].status, DownloadItemStatus::Completed);
    assert_eq!(
        items[2].output_path.as_deref(),
        Some("/downloads/complete/tv/Droned.S01E01.Pilot.1080p.WEB-DL-DRONE/")
    );
    assert_eq!(items[3].status, DownloadItemStatus::Warning);
    assert_eq!(items[4].status, DownloadItemStatus::Downloading);
    assert_eq!(items[4].output_path, None);

    let status = c.get_status().await.unwrap();
    assert_eq!(
        status.output_root_folders,
        vec!["/downloads/complete/tv".to_string()]
    );
    assert!(!status.removes_completed_downloads);
    assert!(c.test().await.is_ok());
}
