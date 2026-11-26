//! Port of upstream `NzbgetTests/NzbgetFixture.cs`.

use std::time::Duration;

use serde_json::{json, Value};
use sonarr_download::nzbget::{Nzbget, NzbgetSettings};
use sonarr_download::{
    DownloadClient, DownloadClientError, DownloadClientItem, DownloadItemStatus, RemoteRelease,
};
use wiremock::matchers::{body_partial_json, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file subject="x"/></nzb>"#;

struct Fixture {
    server: MockServer,
    settings: NzbgetSettings,
    queue: Vec<Value>,
    history: Vec<Value>,
    config: Vec<(String, String)>,
    version: String,
    append_result: Value,
}

fn queued() -> Value {
    json!({
        "NZBID": 1, "FileSizeLo": 1000, "RemainingSizeLo": 10, "Category": "tv", "NZBName": TITLE,
        "Parameters": [{ "Name": "drone", "Value": "id" }]
    })
}

fn failed() -> Value {
    json!({
        "ID": 2, "FileSizeLo": 1000, "Category": "tv", "Name": TITLE, "DestDir": "somedirectory",
        "Parameters": [{ "Name": "drone", "Value": "id" }],
        "ParStatus": "Some Error", "UnpackStatus": "NONE", "MoveStatus": "NONE", "ScriptStatus": "NONE",
        "DeleteStatus": "NONE", "MarkStatus": "NONE"
    })
}

fn completed() -> Value {
    json!({
        "ID": 3, "FileSizeLo": 1000, "Category": "tv", "Name": TITLE,
        "DestDir": format!("/remote/mount/tv/{TITLE}"),
        "Parameters": [{ "Name": "drone", "Value": "id" }],
        "ParStatus": "SUCCESS", "UnpackStatus": "NONE", "MoveStatus": "SUCCESS", "ScriptStatus": "NONE",
        "DeleteStatus": "NONE", "MarkStatus": "NONE"
    })
}

fn rpc(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_json(json!({ "version": "1.1", "result": result, "error": null }))
}

impl Fixture {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let settings = NzbgetSettings {
            host: "127.0.0.1".into(),
            port: server.address().port(),
            username: Some("admin".into()),
            password: Some("pass".into()),
            tv_category: Some("tv".into()),
            recent_tv_priority: 50,
            ..Default::default()
        };
        Self {
            server,
            settings,
            queue: vec![],
            history: vec![],
            config: vec![
                ("Category1.Name".into(), "tv".into()),
                ("Category1.DestDir".into(), "/remote/mount/tv".into()),
            ],
            version: "14.0".into(),
            append_result: json!(true),
        }
    }

    fn set_config(&mut self, key: &str, value: &str) {
        self.config.retain(|(k, _)| k != key);
        self.config.push((key.into(), value.into()));
    }

    async fn mount(&self) -> Nzbget {
        let m = |method: &str| {
            Mock::given(path("/jsonrpc")).and(body_partial_json(json!({ "method": method })))
        };
        m("status")
            .respond_with(rpc(json!({ "DownloadRate": 7000000 })))
            .mount(&self.server)
            .await;
        m("listgroups")
            .respond_with(rpc(json!(self.queue)))
            .mount(&self.server)
            .await;
        m("history")
            .respond_with(rpc(json!(self.history)))
            .mount(&self.server)
            .await;
        m("version")
            .respond_with(rpc(json!(self.version)))
            .mount(&self.server)
            .await;
        let config: Vec<Value> = self
            .config
            .iter()
            .map(|(k, v)| json!({ "Name": k, "Value": v }))
            .collect();
        m("config")
            .respond_with(rpc(json!(config)))
            .mount(&self.server)
            .await;
        m("append")
            .respond_with(rpc(self.append_result.clone()))
            .mount(&self.server)
            .await;
        m("editqueue")
            .respond_with(rpc(json!(true)))
            .mount(&self.server)
            .await;
        Mock::given(path("/release.nzb"))
            .respond_with(ResponseTemplate::new(200).set_body_string(NZB))
            .mount(&self.server)
            .await;
        Nzbget::with_http_client(self.settings.clone(), reqwest::Client::new())
    }

    fn release(&self) -> RemoteRelease {
        RemoteRelease {
            title: TITLE.into(),
            download_url: Some(format!("{}/release.nzb", self.server.uri())),
            ..Default::default()
        }
    }

    async fn calls(&self, method: &str) -> Vec<Value> {
        self.server
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
            .filter(|b| b["method"] == method)
            .collect()
    }
}

async fn single(f: &Fixture) -> DownloadClientItem {
    let items = f.mount().await.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    items.into_iter().next().unwrap()
}

#[tokio::test]
async fn get_items_should_return_no_items_when_queue_is_empty() {
    let f = Fixture::new().await;
    assert!(f.mount().await.get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn remove_item_should_delete_folder() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join(TITLE);
    std::fs::create_dir(&target).unwrap();
    let mut f = Fixture::new().await;
    f.history = vec![completed()];
    let c = f.mount().await;
    let item = DownloadClientItem {
        download_id: "id".into(),
        output_path: Some(target.to_string_lossy().into_owned()),
        ..Default::default()
    };
    c.remove_item(&item, true).await.unwrap();
    assert!(!target.exists());
    let edits = f.calls("editqueue").await;
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["params"], json!(["HistoryDelete", 0, "", 3]));
}

#[tokio::test]
async fn remove_item_by_nzbid_from_queue() {
    let mut f = Fixture::new().await;
    f.queue = vec![queued()];
    let c = f.mount().await;
    let item = DownloadClientItem {
        download_id: "1".into(),
        ..Default::default()
    };
    c.remove_item(&item, false).await.unwrap();
    assert_eq!(
        f.calls("editqueue").await[0]["params"],
        json!(["GroupFinalDelete", 0, "", 1])
    );
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    let mut f = Fixture::new().await;
    f.queue = vec![queued()];
    let item = single(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Queued);
    assert_eq!(item.download_id, "id");
    assert_ne!(item.remaining_size, 0);
    assert!(item.can_be_removed && item.can_move_files);
}

#[tokio::test]
async fn paused_item_should_have_required_properties() {
    let mut f = Fixture::new().await;
    let mut q = queued();
    q["PausedSizeLo"] = json!(10);
    f.queue = vec![q];
    let item = single(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Paused);
    assert_eq!(item.remaining_size, 10);
    assert!(item.can_be_removed && item.can_move_files);
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let mut f = Fixture::new().await;
    let mut q = queued();
    q["ActiveDownloads"] = json!(1);
    f.queue = vec![q];
    let item = single(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Downloading);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO)); // 10 bytes at 7MB/s
    assert!(item.can_be_removed && item.can_move_files);
}

#[tokio::test]
async fn post_processing_item_should_have_required_properties() {
    let mut f = Fixture::new().await;
    let mut q = queued();
    q["ActiveDownloads"] = json!(1);
    q["RemainingSizeLo"] = json!(0);
    f.queue = vec![q];
    let item = single(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Downloading);
    assert!(item.can_be_removed && item.can_move_files);
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let mut f = Fixture::new().await;
    f.history = vec![completed()];
    let item = single(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Completed);
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO));
    assert!(item.can_be_removed && item.can_move_files);
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let mut f = Fixture::new().await;
    f.history = vec![failed()];
    assert_eq!(single(&f).await.status, DownloadItemStatus::Failed);
}

async fn status_with(field: &str, value: &str) -> DownloadItemStatus {
    let mut f = Fixture::new().await;
    let mut h = completed();
    h[field] = json!(value);
    f.history = vec![h];
    single(&f).await.status
}

#[tokio::test]
async fn should_report_deletestatus_health_dupe_copy_as_failed() {
    for s in ["HEALTH", "DUPE", "COPY"] {
        assert_eq!(
            status_with("DeleteStatus", s).await,
            DownloadItemStatus::Failed,
            "{s}"
        );
    }
}

#[tokio::test]
async fn should_report_unpackstatus_freespace_as_warning() {
    assert_eq!(
        status_with("UnpackStatus", "SPACE").await,
        DownloadItemStatus::Warning
    );
}

#[tokio::test]
async fn should_report_movestatus_failure_as_warning() {
    assert_eq!(
        status_with("MoveStatus", "FAILURE").await,
        DownloadItemStatus::Warning
    );
}

#[tokio::test]
async fn should_report_scriptstatus_failure_as_failed() {
    assert_eq!(
        status_with("ScriptStatus", "FAILURE").await,
        DownloadItemStatus::Failed
    );
}

#[tokio::test]
async fn should_report_unknown_deletestatus_as_warning() {
    assert_eq!(
        status_with("DeleteStatus", "OTHER").await,
        DownloadItemStatus::Warning
    );
}

#[tokio::test]
async fn should_pass_script_status_to_history_message() {
    let mut f = Fixture::new().await;
    let mut h = completed();
    h["ScriptStatus"] = json!("WARNING");
    f.history = vec![h];
    let message = single(&f).await.message.unwrap();
    assert!(message.contains("Script Status: WARNING"), "{message}");
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let mut f = Fixture::new().await;
    f.version = "16.0".into();
    f.append_result = json!(5);
    let c = f.mount().await;
    let mut release = f.release();
    release.is_recent = true;
    let id = c.download(&release).await.unwrap().expect("download id");
    assert_eq!(id.len(), 32);
    let append = &f.calls("append").await[0]["params"];
    assert_eq!(append[0], json!(format!("{TITLE}.nzb")));
    assert_eq!(append[2], json!("tv"));
    assert_eq!(append[3], json!(50));
    assert_eq!(append[9], json!(["drone", id]));
    use base64::Engine;
    let nzb = base64::engine::general_purpose::STANDARD
        .decode(append[1].as_str().unwrap())
        .unwrap();
    assert_eq!(nzb, NZB.as_bytes());
}

#[tokio::test]
async fn download_should_set_drone_parameter_on_legacy_versions() {
    let mut f = Fixture::new().await;
    f.version = "14.0".into();
    f.append_result = json!(1);
    f.queue = vec![queued()];
    let c = f.mount().await;
    let id = c
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    let edit = &f.calls("editqueue").await[0]["params"];
    assert_eq!(
        edit,
        &json!(["GroupSetParameter", 0, format!("drone={id}"), 1])
    );
}

#[tokio::test]
async fn download_should_throw_if_failed() {
    let mut f = Fixture::new().await;
    f.version = "16.0".into();
    f.append_result = json!(0);
    let c = f.mount().await;
    assert!(matches!(
        c.download(&f.release()).await,
        Err(DownloadClientError::Rejected(_))
    ));
}

#[tokio::test]
async fn get_items_should_ignore_downloads_from_other_categories() {
    let mut f = Fixture::new().await;
    let mut h = completed();
    h["Category"] = json!("mycat");
    f.history = vec![h];
    assert!(f.mount().await.get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn should_return_status_with_outputdir() {
    let f = Fixture::new().await;
    let status = f.mount().await.get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec!["/remote/mount/tv".to_string()]
    );
}

#[tokio::test]
async fn should_use_dest_dir_if_final_dir_is_null_or_empty() {
    let mut f = Fixture::new().await;
    f.history = vec![completed()];
    assert_eq!(
        single(&f).await.output_path,
        Some(format!("/remote/mount/tv/{TITLE}"))
    );

    let mut f = Fixture::new().await;
    let mut h = completed();
    h["FinalDir"] = json!("");
    f.history = vec![h];
    assert_eq!(
        single(&f).await.output_path,
        Some(format!("/remote/mount/tv/{TITLE}"))
    );
}

#[tokio::test]
async fn should_use_final_dir_when_set_instead_of_dest_dir() {
    let mut f = Fixture::new().await;
    let mut h = completed();
    h["FinalDir"] = json!(format!("/remote/mount/tv2/{TITLE}"));
    f.history = vec![h];
    assert_eq!(
        single(&f).await.output_path,
        Some(format!("/remote/mount/tv2/{TITLE}"))
    );
}

#[tokio::test]
async fn should_report_deletestatus_manual_with_markstatus_bad_as_failed() {
    let mut f = Fixture::new().await;
    let mut h = completed();
    h["DeleteStatus"] = json!("MANUAL");
    h["MarkStatus"] = json!("BAD");
    f.history = vec![h];
    assert_eq!(single(&f).await.status, DownloadItemStatus::Failed);
}

#[tokio::test]
async fn should_ignore_deletestatus_manual_without_markstatus() {
    let mut f = Fixture::new().await;
    let mut h = completed();
    h["DeleteStatus"] = json!("MANUAL");
    f.history = vec![h];
    assert!(f.mount().await.get_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn should_test_version() {
    for (version, expected) in [
        ("11.0", false),
        ("12.0", true),
        ("11.0-b30ef0134", false),
        ("13.0-b30ef0134", true),
    ] {
        let mut f = Fixture::new().await;
        f.version = version.into();
        assert_eq!(f.mount().await.test().await.is_ok(), expected, "{version}");
    }
}

#[tokio::test]
async fn should_test_keephistory() {
    for (keep, expected) in [("0", false), ("1", true), (" 7", false), ("5000000", false)] {
        let mut f = Fixture::new().await;
        f.set_config("KeepHistory", keep);
        assert_eq!(f.mount().await.test().await.is_ok(), expected, "{keep:?}");
    }
}

#[tokio::test]
async fn should_test_missing_category_and_auth_failure() {
    let mut f = Fixture::new().await;
    f.settings.tv_category = Some("other".into());
    let failures = f.mount().await.validate().await;
    assert!(failures.iter().any(|x| x.property_name == "TvCategory"));

    let f = Fixture::new().await;
    Mock::given(path("/jsonrpc"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&f.server)
        .await;
    let c = Nzbget::with_http_client(f.settings.clone(), reqwest::Client::new());
    let failures = c.validate().await;
    assert!(
        failures.iter().any(|x| x.property_name == "Username"),
        "{failures:?}"
    );
    assert!(matches!(
        c.get_items().await,
        Err(DownloadClientError::Auth(_))
    ));
}

#[tokio::test]
async fn sends_basic_auth_and_surfaces_rpc_errors() {
    let f = Fixture::new().await;
    Mock::given(body_partial_json(json!({ "method": "status" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "version": "1.1", "result": null, "error": { "name": "JSONRPCError", "code": 1, "message": "boom" } }),
        ))
        .mount(&f.server)
        .await;
    let c = f.mount().await;
    let err = c.get_items().await.unwrap_err().to_string();
    assert!(err.contains("boom"), "{err}");
    let reqs = f.server.received_requests().await.unwrap();
    let auth = reqs[0]
        .headers
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap();
    assert_eq!(auth, "Basic YWRtaW46cGFzcw==");
}

#[tokio::test]
async fn parses_real_responses() {
    let server = MockServer::start().await;
    let fixture = |name: &str| {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/nzbget/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let m = |method: &str| Mock::given(body_partial_json(json!({ "method": method })));
    m("status")
        .respond_with(rpc(
            json!({ "DownloadRate": 1000, "DownloadPaused": false }),
        ))
        .mount(&server)
        .await;
    m("listgroups")
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("listgroups.json")))
        .mount(&server)
        .await;
    m("history")
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("history.json")))
        .mount(&server)
        .await;
    let settings = NzbgetSettings {
        host: "localhost".into(),
        port: server.address().port(),
        ..Default::default()
    };
    let items = Nzbget::with_http_client(settings, reqwest::Client::new())
        .get_items()
        .await
        .unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].download_id, "a1b2c3d4e5f60718293a4b5c6d7e8f90");
    assert_eq!(items[0].total_size, (1i64 << 32) + 1000);
    assert_eq!(items[0].status, DownloadItemStatus::Downloading);
    assert_eq!(
        items[1].output_path.as_deref(),
        Some("/downloads/tv/Droned.S01E02.1080p.WEB-DL-DRONE")
    );
    assert_eq!(items[1].status, DownloadItemStatus::Completed);
    assert_eq!(items[2].download_id, "3");
    assert_eq!(items[2].status, DownloadItemStatus::Failed);
}
