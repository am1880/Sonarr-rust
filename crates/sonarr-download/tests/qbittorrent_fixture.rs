//! Port of upstream `QBittorrentTests/QBittorrentFixture.cs`, run against a
//! fake qBittorrent Web API served by wiremock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sonarr_download::qbittorrent::{
    QBittorrent, QBittorrentPriority, QBittorrentSeedTimeType, QBittorrentSettings,
    QBittorrentTorrent,
};
use sonarr_download::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientItem,
    DownloadItemStatus, DownloadProtocol, ReleaseSeriesInfo, RemoteRelease,
    TorrentSeedConfiguration,
};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const TORRENT_PATH: &str = "/Droned.S01E01.Pilot.1080p.WEB-DL-DRONE.ext";
const TORRENT_FILE: &[u8] = include_bytes!("fixtures/qbittorrent/Droned.S01E01.torrent");
const TORRENT_HASH: &str = "F0842BD3BAE6409694E5B61534DB9BF57F8666FE";
const MAGNET: &str = "magnet:?xt=urn:btih:ZPBPA2P6ROZPKRHK44D5OW6NHXU5Z6KR&tr=udp";
const MAGNET_HASH: &str = "CBC2F069FE8BB2F544EAE707D75BCD3DE9DCF951";

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    query: HashMap<String, String>,
    form: HashMap<String, String>,
    cookie: Option<String>,
}

struct State {
    api_version: String,
    preferences: Value,
    torrents: Vec<Value>,
    /// Exact-hash property overrides (in addition to the per-torrent
    /// `save_path` properties keyed by lower-case hash).
    properties: HashMap<String, Value>,
    files: HashMap<String, Value>,
    categories: Value,
    on_add: Option<Value>,
    /// Everything that is not explicitly handled answers "Ok.".
    status_overrides: HashMap<String, u16>,
    /// Torrent download URL behaviour.
    torrent_redirect: Option<String>,
    /// When set, API requests without this cookie get 403.
    required_cookie: Option<String>,
    v2_supported: bool,
    requests: Vec<Recorded>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            api_version: "2.0".to_string(),
            preferences: json!({ "dht": true, "save_path": "" }),
            torrents: Vec::new(),
            properties: HashMap::new(),
            files: HashMap::new(),
            categories: json!({}),
            on_add: None,
            status_overrides: HashMap::new(),
            torrent_redirect: None,
            required_cookie: None,
            v2_supported: true,
            requests: Vec::new(),
        }
    }
}

#[derive(Clone, Default)]
struct FakeQbit(Arc<Mutex<State>>);

fn parse_form(request: &Request) -> HashMap<String, String> {
    let content_type = request
        .headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let mut form = HashMap::new();
    if let Some(boundary) = content_type.split("boundary=").nth(1) {
        let body = String::from_utf8_lossy(&request.body);
        for part in body.split(&format!("--{boundary}")) {
            let Some((headers, value)) = part.split_once("\r\n\r\n") else {
                continue;
            };
            let Some(name) = headers
                .split("name=\"")
                .nth(1)
                .and_then(|n| n.split('"').next())
            else {
                continue;
            };
            form.insert(name.to_string(), value.trim_end_matches("\r\n").to_string());
        }
    } else {
        for (k, v) in url::form_urlencoded::parse(&request.body) {
            form.insert(k.into_owned(), v.into_owned());
        }
    }
    form
}

impl Respond for FakeQbit {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let path = request.url.path().to_string();
        let query: HashMap<String, String> = request
            .url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let cookie = request
            .headers
            .get("cookie")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        s.requests.push(Recorded {
            method: request.method.to_string(),
            path: path.clone(),
            query: query.clone(),
            form: parse_form(request),
            cookie: cookie.clone(),
        });

        if path == TORRENT_PATH || path == "/not-a-real-torrent.torrent" {
            if path == TORRENT_PATH {
                if let Some(location) = &s.torrent_redirect {
                    let status = if location.starts_with("magnet:") {
                        303
                    } else {
                        302
                    };
                    return ResponseTemplate::new(status)
                        .insert_header("Location", location.as_str());
                }
            }
            return ResponseTemplate::new(200).set_body_bytes(TORRENT_FILE.to_vec());
        }

        if let Some(status) = s.status_overrides.get(&path) {
            return ResponseTemplate::new(*status);
        }

        if path == "/api/v2/auth/login" {
            return ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "SID=fake-session; HttpOnly; path=/")
                .set_body_string("Ok.");
        }

        if !s.v2_supported && path.starts_with("/api/v2/") {
            return ResponseTemplate::new(404);
        }

        if let Some(required) = &s.required_cookie {
            if cookie.as_deref() != Some(required.as_str()) {
                return ResponseTemplate::new(403).set_body_string("Forbidden");
            }
        }

        match path.as_str() {
            "/api/v2/app/webapiVersion" => {
                ResponseTemplate::new(200).set_body_string(s.api_version.clone())
            }
            "/version/api" => ResponseTemplate::new(200).set_body_string(s.api_version.clone()),
            "/api/v2/app/preferences" | "/query/preferences" => {
                ResponseTemplate::new(200).set_body_json(s.preferences.clone())
            }
            "/api/v2/torrents/info" | "/query/torrents" => {
                ResponseTemplate::new(200).set_body_json(Value::Array(s.torrents.clone()))
            }
            "/api/v2/torrents/categories" => {
                ResponseTemplate::new(200).set_body_json(s.categories.clone())
            }
            "/api/v2/torrents/properties" => {
                let hash = query.get("hash").cloned().unwrap_or_default();
                if let Some(p) = s.properties.get(&hash) {
                    return ResponseTemplate::new(200).set_body_json(p.clone());
                }
                match s
                    .torrents
                    .iter()
                    .find(|t| t["hash"].as_str().unwrap_or_default().to_lowercase() == hash)
                {
                    Some(t) => ResponseTemplate::new(200)
                        .set_body_json(json!({ "save_path": t["save_path"], "seeding_time": 0 })),
                    None => ResponseTemplate::new(404).set_body_string("Not Found"),
                }
            }
            "/api/v2/torrents/files" => {
                let hash = query.get("hash").cloned().unwrap_or_default();
                if let Some(f) = s.files.get(&hash) {
                    return ResponseTemplate::new(200).set_body_json(f.clone());
                }
                match s
                    .torrents
                    .iter()
                    .find(|t| t["hash"].as_str().unwrap_or_default().to_lowercase() == hash)
                {
                    Some(t) => {
                        ResponseTemplate::new(200).set_body_json(json!([{ "name": t["name"] }]))
                    }
                    None => ResponseTemplate::new(404),
                }
            }
            "/api/v2/torrents/add" | "/command/download" | "/command/upload" => {
                if let Some(t) = s.on_add.clone() {
                    s.torrents = vec![t];
                }
                ResponseTemplate::new(200).set_body_string("Ok.")
            }
            _ => ResponseTemplate::new(200).set_body_string("Ok."),
        }
    }
}

struct Fixture {
    server: MockServer,
    fake: FakeQbit,
    settings: QBittorrentSettings,
}

impl Fixture {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let fake = FakeQbit::default();
        Mock::given(any())
            .respond_with(fake.clone())
            .mount(&server)
            .await;
        let port = server.address().port();
        let settings = QBittorrentSettings {
            host: "127.0.0.1".to_string(),
            port,
            username: Some("admin".to_string()),
            password: Some("pass".to_string()),
            tv_category: Some("tv".to_string()),
            ..Default::default()
        };
        Self {
            server,
            fake,
            settings,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.fake.0.lock().unwrap()
    }

    fn subject(&self) -> QBittorrent {
        QBittorrent::new(self.settings.clone()).unwrap()
    }

    fn given_torrents(&self, torrents: Vec<Value>) {
        self.state().torrents = torrents;
    }

    fn given_api_version(&self, version: &str) {
        self.state().api_version = version.to_string();
    }

    fn given_global_seed_limits(
        &self,
        max_ratio: f32,
        max_seeding_time: i64,
        max_inactive: i64,
        action: i32,
    ) {
        self.state().preferences = json!({
            "dht": true,
            "save_path": "",
            "max_ratio_act": action,
            "max_ratio": max_ratio,
            "max_ratio_enabled": max_ratio >= 0.0,
            "max_seeding_time": max_seeding_time,
            "max_seeding_time_enabled": max_seeding_time >= 0,
            "max_inactive_seeding_time": max_inactive,
            "max_inactive_seeding_time_enabled": max_inactive >= 0,
        });
    }

    fn given_successful_download(&self) {
        self.state().on_add = Some(torrent(TORRENT_HASH, TITLE, 1.0, 8_640_000, "queuedUP"));
    }

    fn given_high_priority(&mut self) {
        self.settings.older_tv_priority = QBittorrentPriority::First as i32;
        self.settings.recent_tv_priority = QBittorrentPriority::First as i32;
    }

    fn release(&self) -> RemoteRelease {
        RemoteRelease {
            title: TITLE.to_string(),
            protocol: DownloadProtocol::Torrent,
            download_url: Some(format!("{}{TORRENT_PATH}", self.server.uri())),
            series: Some(ReleaseSeriesInfo::default()),
            ..Default::default()
        }
    }

    fn requests(&self, path: &str) -> Vec<Recorded> {
        self.state()
            .requests
            .iter()
            .filter(|r| r.path == path)
            .cloned()
            .collect()
    }

    fn single_form(&self, path: &str) -> HashMap<String, String> {
        let requests = self.requests(path);
        assert_eq!(requests.len(), 1, "expected exactly one request to {path}");
        requests[0].form.clone()
    }

    /// Upstream `GivenQBittorrentProxyV2`: version + DHT-enabled preferences,
    /// everything else answers "Ok.".
    fn given_proxy_v2(&self, version: &str) {
        let mut s = self.state();
        s.api_version = version.to_string();
        s.preferences = json!({ "dht": true });
        s.properties.insert(MAGNET_HASH.to_lowercase(), json!({}));
        s.properties.insert(TORRENT_HASH.to_lowercase(), json!({}));
    }
}

fn torrent(hash: &str, name: &str, progress: f64, eta: i64, state: &str) -> Value {
    json!({
        "hash": hash,
        "name": name,
        "size": 1000,
        "progress": progress,
        "eta": eta,
        "state": state,
        "label": "",
        "save_path": "",
    })
}

async fn single_item(f: &Fixture) -> DownloadClientItem {
    let mut items = f.subject().get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    items.remove(0)
}

fn verify_identifiable(item: &DownloadClientItem) {
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.client_info.type_name, "qBittorrent");
    assert!(!item.download_id.is_empty());
    assert!(!item.title.is_empty());
}

fn verify_status(item: &DownloadClientItem, status: DownloadItemStatus) {
    verify_identifiable(item);
    assert_eq!(item.status, status);
    match status {
        DownloadItemStatus::Queued
        | DownloadItemStatus::Paused
        | DownloadItemStatus::Downloading => {
            assert_ne!(item.remaining_size, 0)
        }
        DownloadItemStatus::Completed => {
            assert_eq!(item.remaining_size, 0);
            assert_eq!(item.remaining_time, Some(Duration::ZERO));
        }
        _ => {}
    }
}

#[tokio::test]
async fn error_item_should_have_required_properties() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 8_640_000, "error")]);
    let item = single_item(&f).await;
    verify_status(&item, DownloadItemStatus::Warning);
}

#[tokio::test]
async fn paused_item_should_have_required_properties() {
    for state in ["pausedDL", "stoppedDL"] {
        let f = Fixture::new().await;
        f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 8_640_000, state)]);
        let item = single_item(&f).await;
        verify_status(&item, DownloadItemStatus::Paused);
        assert_eq!(item.remaining_time, None, "{state}");
    }
}

#[tokio::test]
async fn completed_item_should_have_required_properties() {
    for state in [
        "pausedUP",
        "stoppedUP",
        "queuedUP",
        "uploading",
        "stalledUP",
        "forcedUP",
    ] {
        let f = Fixture::new().await;
        f.given_torrents(vec![torrent("HASH", TITLE, 1.0, 8_640_000, state)]);
        let item = single_item(&f).await;
        verify_status(&item, DownloadItemStatus::Completed);
        assert_eq!(item.remaining_time, Some(Duration::ZERO), "{state}");
    }
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    for state in [
        "queuedDL",
        "checkingDL",
        "checkingUP",
        "metaDL",
        "checkingResumeData",
    ] {
        let f = Fixture::new().await;
        f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 8_640_000, state)]);
        let item = single_item(&f).await;
        verify_status(&item, DownloadItemStatus::Queued);
        assert_eq!(item.remaining_time, None, "{state}");
    }
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 60, "downloading")]);
    let item = single_item(&f).await;
    verify_status(&item, DownloadItemStatus::Downloading);
    assert_eq!(item.remaining_time, Some(Duration::from_secs(60)));
}

#[tokio::test]
async fn stalled_dl_item_should_have_required_properties() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 8_640_000, "stalledDL")]);
    let item = single_item(&f).await;
    verify_status(&item, DownloadItemStatus::Warning);
    assert_eq!(item.remaining_time, None);
}

#[tokio::test]
async fn missing_files_item_should_have_required_properties() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 8_640_000, "missingFiles")]);
    let item = single_item(&f).await;
    verify_status(&item, DownloadItemStatus::Warning);
    assert_eq!(item.remaining_time, None);
}

#[tokio::test]
async fn meta_dl_with_dht_disabled_should_be_warning() {
    let f = Fixture::new().await;
    f.state().preferences = json!({ "dht": false });
    f.given_torrents(vec![torrent("HASH", TITLE, 0.0, 8_640_000, "metaDL")]);
    let item = single_item(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Warning);
}

fn given_files(f: &Fixture, hash: &str, names: &[&str]) {
    let files: Vec<Value> = names.iter().map(|n| json!({ "name": n })).collect();
    f.state()
        .files
        .insert(hash.to_lowercase(), Value::Array(files));
}

fn torrent_with_save_path(name: &str) -> Value {
    let mut t = torrent("HASH", name, 0.7, 8_640_000, "stalledDL");
    t["save_path"] = json!("/C/Torrents");
    t
}

#[tokio::test]
async fn single_file_torrent_outputpath_should_have_sanitised_name() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent_with_save_path(
        r"Droned.S01E01.Test\'s.1080p.WEB-DL-DRONE.mkv",
    )]);
    given_files(&f, "HASH", &["Droned.S01E01.Tests.1080p.WEB-DL-DRONE.mkv"]);

    let item = DownloadClientItem {
        download_id: "HASH".to_string(),
        ..Default::default()
    };
    let result = f.subject().get_import_item(&item, None).await.unwrap();
    assert_eq!(
        result.output_path.as_deref(),
        Some("/C/Torrents/Droned.S01E01.Tests.1080p.WEB-DL-DRONE.mkv")
    );
}

#[tokio::test]
async fn single_file_torrent_with_folder_should_only_have_first_subfolder() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent_with_save_path(
        r"Droned.S01E01.Test\'s.1080p.WEB-DL-DRONE",
    )]);
    given_files(
        &f,
        "HASH",
        &["Folder/Droned.S01E01.Tests.1080p.WEB-DL-DRONE.mkv"],
    );

    let item = DownloadClientItem {
        download_id: "HASH".to_string(),
        ..Default::default()
    };
    let result = f.subject().get_import_item(&item, None).await.unwrap();
    assert_eq!(result.output_path.as_deref(), Some("/C/Torrents/Folder"));
}

#[tokio::test]
async fn should_return_files_from_torrent_including_files_that_were_not_downloaded() {
    let f = Fixture::new().await;
    let mut t = torrent("HASH", TITLE, 1.0, 0, "uploading");
    t["save_path"] = json!("/C/Torrents");
    f.given_torrents(vec![t]);
    given_files(&f, "HASH", &["Droned.S01E01/Droned.S01E01.bat"]);

    let item = DownloadClientItem {
        download_id: "HASH".to_string(),
        ..Default::default()
    };
    let files = f.subject().get_files(&item).await.unwrap();
    assert_eq!(files, vec!["Droned.S01E01/Droned.S01E01.bat".to_string()]);
}

#[tokio::test]
async fn multi_file_torrent_outputpath_should_have_sanitised_name() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent_with_save_path(r"Droned.S01.\1/2")]);
    given_files(
        &f,
        "HASH",
        &["Droned.S01.12/E01.mkv", "Droned.S01.12/E02.mkv"],
    );

    let item = DownloadClientItem {
        download_id: "HASH".to_string(),
        ..Default::default()
    };
    let result = f.subject().get_import_item(&item, None).await.unwrap();
    assert_eq!(
        result.output_path.as_deref(),
        Some("/C/Torrents/Droned.S01.12")
    );
}

#[tokio::test]
async fn api_261_should_use_content_path() {
    for state in ["pausedUP", "stoppedUP"] {
        let f = Fixture::new().await;
        let mut t = torrent("HASH", r"Droned.S01.\1/2", 0.7, 8_640_000, state);
        t["save_path"] = json!("/C/Torrents");
        t["content_path"] = json!("/C/Torrents/Droned.S01.12");
        f.given_torrents(vec![t]);
        f.given_api_version("2.6.1");

        let item = DownloadClientItem {
            download_id: "HASH".to_string(),
            output_path: Some("/C/Torrents/Droned.S01.12".to_string()),
            ..Default::default()
        };
        let result = f.subject().get_import_item(&item, None).await.unwrap();
        assert_eq!(
            result.output_path.as_deref(),
            Some("/C/Torrents/Droned.S01.12")
        );

        // GetItems on 2.6.1 reports the content path directly.
        let item = single_item(&f).await;
        assert_eq!(
            item.output_path.as_deref(),
            Some("/C/Torrents/Droned.S01.12")
        );
    }
}

fn rar_torrent(state: &str, root_path: Option<&str>, content_path: &str) -> Value {
    let mut t = torrent("HASH", "Droned.S01E01", 1.0, 8_640_000, state);
    t["save_path"] = json!("/C/Torrents");
    t["content_path"] = json!(content_path);
    t["root_path"] = json!(root_path);
    t
}

#[tokio::test]
async fn should_use_root_path_when_qbit_created_a_subfolder() {
    for state in ["pausedUP", "stoppedUP"] {
        let f = Fixture::new().await;
        f.given_torrents(vec![rar_torrent(
            state,
            Some("/C/Torrents/Droned.S01E01"),
            "/C/Torrents/Droned.S01E01/Droned.S01E01.rar",
        )]);
        f.given_api_version("2.11.2");
        let item = single_item(&f).await;
        assert_eq!(item.status, DownloadItemStatus::Completed);
        assert_eq!(
            item.output_path.as_deref(),
            Some("/C/Torrents/Droned.S01E01")
        );
    }
}

#[tokio::test]
async fn should_use_content_path_when_root_path_is_missing() {
    for (root_path, state) in [
        (None, "pausedUP"),
        (Some(""), "pausedUP"),
        (None, "stoppedUP"),
        (Some(""), "stoppedUP"),
    ] {
        let f = Fixture::new().await;
        f.given_torrents(vec![rar_torrent(
            state,
            root_path,
            "/C/Torrents/Droned.S01E01.rar",
        )]);
        f.given_api_version("2.11.2");
        let item = single_item(&f).await;
        assert_eq!(item.status, DownloadItemStatus::Completed);
        assert_eq!(
            item.output_path.as_deref(),
            Some("/C/Torrents/Droned.S01E01.rar")
        );
    }
}

#[tokio::test]
async fn should_ignore_root_path_before_api_2_11_2() {
    for state in ["pausedUP", "stoppedUP"] {
        let f = Fixture::new().await;
        f.given_torrents(vec![rar_torrent(
            state,
            Some("/C/Torrents/Droned.S01E01"),
            "/C/Torrents/Droned.S01E01/Droned.S01E01.rar",
        )]);
        f.given_api_version("2.6.1");
        let item = single_item(&f).await;
        assert_eq!(item.status, DownloadItemStatus::Completed);
        assert_eq!(
            item.output_path.as_deref(),
            Some("/C/Torrents/Droned.S01E01/Droned.S01E01.rar")
        );
    }
}

#[tokio::test]
async fn should_warn_when_stripped_multifile_content_path_is_the_save_path() {
    let f = Fixture::new().await;
    let mut t = torrent("HASH", "Droned.S01", 1.0, 8_640_000, "stoppedUP");
    t["save_path"] = json!("/C/Torrents");
    t["content_path"] = json!("/C/Torrents");
    t["root_path"] = json!("");
    f.given_torrents(vec![t]);
    f.given_api_version("2.11.2");
    let item = single_item(&f).await;
    assert_eq!(item.status, DownloadItemStatus::Warning);
    assert_eq!(item.output_path, None);
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let f = Fixture::new().await;
    f.given_successful_download();
    let id = f
        .subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, TORRENT_HASH);
    assert_eq!(f.requests("/api/v2/torrents/add")[0].method, "POST");

    // The torrent file was uploaded with the category.
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("category").map(String::as_str), Some("tv"));
    assert!(form.contains_key("torrents"));
}

#[tokio::test]
async fn download_should_get_hash_from_magnet_url() {
    let f = Fixture::new().await;
    f.given_successful_download();
    let mut release = f.release();
    release.download_url = Some(MAGNET.to_string());
    let id = f
        .subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, MAGNET_HASH);
    assert_eq!(
        f.single_form("/api/v2/torrents/add")
            .get("urls")
            .map(String::as_str),
        Some(MAGNET)
    );
}

#[tokio::test]
async fn download_should_refuse_magnet_if_no_trackers_provided_and_dht_is_disabled() {
    let f = Fixture::new().await;
    f.state().preferences = json!({ "dht": false });
    let mut release = f.release();
    release.download_url = Some("magnet:?xt=urn:btih:ZPBPA2P6ROZPKRHK44D5OW6NHXU5Z6KR".to_string());
    let result = f.subject().download(&release).await;
    assert!(
        matches!(&result, Err(DownloadClientError::ReleaseDownload(m)) if m.contains("Magnet not supported")),
        "{result:?}"
    );
    assert!(f.requests("/api/v2/torrents/add").is_empty());
}

#[tokio::test]
async fn download_should_accept_magnet_if_trackers_provided_and_dht_is_disabled() {
    let f = Fixture::new().await;
    f.state().preferences = json!({ "dht": false });
    let mut release = f.release();
    release.download_url =
        Some("magnet:?xt=urn:btih:ZPBPA2P6ROZPKRHK44D5OW6NHXU5Z6KR&tr=udp://abc".to_string());
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(f.requests("/api/v2/torrents/add").len(), 1);
}

#[tokio::test]
async fn download_should_set_top_priority() {
    let mut f = Fixture::new().await;
    f.given_high_priority();
    f.given_successful_download();
    f.subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    let top = f.single_form("/api/v2/torrents/topPrio");
    assert_eq!(
        top.get("hashes").map(String::as_str),
        Some(TORRENT_HASH.to_lowercase().as_str())
    );
}

#[tokio::test]
async fn download_should_not_fail_if_top_priority_not_available() {
    let mut f = Fixture::new().await;
    f.given_high_priority();
    f.given_successful_download();
    f.state()
        .status_overrides
        .insert("/api/v2/torrents/topPrio".to_string(), 403);
    let id = f
        .subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert!(!id.is_empty());
}

#[tokio::test]
async fn should_return_status_with_outputdirs() {
    let f = Fixture::new().await;
    f.state().preferences = json!({ "save_path": "/C/Downloads/Finished/QBittorrent" });
    let status = f.subject().get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec!["/C/Downloads/Finished/QBittorrent".to_string()]
    );
}

#[tokio::test]
async fn should_correct_category_output_path() {
    let f = Fixture::new().await;
    {
        let mut s = f.state();
        s.preferences = json!({ "save_path": "/C/Downloads/Finished/QBittorrent" });
        s.api_version = "2.0".to_string();
        s.categories = json!({ "tv": { "name": "tv", "savePath": "//server/store/downloads" } });
    }
    let status = f.subject().get_status().await.unwrap();
    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec![r"\\server\store\downloads".to_string()]
    );
}

#[tokio::test]
async fn should_append_relative_category_output_path() {
    let f = Fixture::new().await;
    {
        let mut s = f.state();
        s.preferences = json!({ "save_path": "/downloads" });
        s.categories = json!({ "tv": { "name": "tv", "savePath": "tv-sonarr" } });
    }
    let status = f.subject().get_status().await.unwrap();
    assert_eq!(
        status.output_root_folders,
        vec!["/downloads/tv-sonarr".to_string()]
    );
}

#[tokio::test]
async fn download_should_handle_http_redirect_to_magnet() {
    let f = Fixture::new().await;
    f.given_successful_download();
    f.state().torrent_redirect = Some(MAGNET.to_string());
    let id = f
        .subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, MAGNET_HASH);
}

#[tokio::test]
async fn download_should_handle_http_redirect_to_torrent() {
    let f = Fixture::new().await;
    f.given_successful_download();
    f.state().torrent_redirect = Some("/not-a-real-torrent.torrent".to_string());
    let id = f
        .subject()
        .download(&f.release())
        .await
        .unwrap()
        .expect("download id");
    assert_eq!(id, TORRENT_HASH);
    assert_eq!(f.requests("/not-a-real-torrent.torrent").len(), 1);
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_ratio_not_reached() {
    let f = Fixture::new().await;
    f.given_global_seed_limits(1.0, -1, -1, 0);
    let mut t = torrent("HASH", TITLE, 1.0, 8_640_000, "uploading");
    t["ratio"] = json!(0.5);
    f.given_torrents(vec![t]);
    let item = single_item(&f).await;
    assert!(!item.can_be_removed);
    assert!(!item.can_move_files);
}

#[derive(Clone, Copy)]
struct Completed {
    ratio: f32,
    ratio_limit: f32,
    seeding_time: i64,
    seeding_time_limit: i64,
    inactive_seeding_time_limit: i64,
    /// Minutes since the last activity.
    inactive_minutes: i64,
}

impl Default for Completed {
    fn default() -> Self {
        Self {
            ratio: 0.1,
            ratio_limit: -2.0,
            seeding_time: 1,
            seeding_time_limit: -2,
            inactive_seeding_time_limit: -2,
            inactive_minutes: 0,
        }
    }
}

/// Upstream `GivenCompletedTorrent`.
fn given_completed_torrent(f: &Fixture, state: &str, c: Completed) {
    let now = chrono::Utc::now().timestamp();
    let mut t = torrent("HASH", TITLE, 1.0, 8_640_000, state);
    t["ratio"] = json!(c.ratio);
    t["ratio_limit"] = json!(c.ratio_limit);
    t["seeding_time_limit"] = json!(c.seeding_time_limit);
    t["inactive_seeding_time_limit"] = json!(c.inactive_seeding_time_limit);
    t["last_activity"] = json!(now - c.inactive_minutes * 60);
    f.given_torrents(vec![t]);
    f.state().properties.insert(
        "HASH".to_string(),
        json!({ "hash": "HASH", "seeding_time": c.seeding_time * 60 }),
    );
}

/// Runs a removal case for the given states; `global` is (max ratio, max
/// seeding time, max inactive seeding time).
async fn assert_removable(states: &[&str], global: (f32, i64, i64), c: Completed, expected: bool) {
    for state in states {
        let f = Fixture::new().await;
        f.given_global_seed_limits(global.0, global.1, global.2, 0);
        given_completed_torrent(&f, state, c);
        let item = single_item(&f).await;
        assert_eq!(item.can_be_removed, expected, "can_be_removed for {state}");
        assert_eq!(item.can_move_files, expected, "can_move_files for {state}");
    }
}

const PAUSED: &[&str] = &["pausedUP", "stoppedUP"];

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_ratio_reached_and_not_paused(
) {
    let c = Completed {
        ratio: 1.0,
        ..Default::default()
    };
    assert_removable(&["uploading"], (1.0, -1, -1), c, false).await;
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_ratio_is_not_set() {
    let c = Completed {
        ratio: 1.0,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, -1, -1), c, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_ratio_reached_and_paused() {
    let c = Completed {
        ratio: 1.0,
        ..Default::default()
    };
    assert_removable(PAUSED, (1.0, -1, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_ratio_reached_after_rounding_and_paused(
) {
    let c = Completed {
        ratio: 1.100_606_7,
        ..Default::default()
    };
    assert_removable(PAUSED, (1.0, -1, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_just_under_max_ratio_reached_after_rounding_and_paused(
) {
    let c = Completed {
        ratio: 0.9999,
        ..Default::default()
    };
    assert_removable(PAUSED, (1.0, -1, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_overridden_max_ratio_reached_and_paused(
) {
    let c = Completed {
        ratio: 1.0,
        ratio_limit: 0.8,
        ..Default::default()
    };
    assert_removable(PAUSED, (2.0, -1, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_overridden_max_ratio_reached_after_rounding_and_paused(
) {
    let c = Completed {
        ratio: 1.100_606_7,
        ratio_limit: 1.1,
        ..Default::default()
    };
    assert_removable(PAUSED, (2.0, -1, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_just_under_overridden_max_ratio_reached_after_rounding_and_paused(
) {
    let c = Completed {
        ratio: 0.9999,
        ratio_limit: 1.0,
        ..Default::default()
    };
    assert_removable(PAUSED, (2.0, -1, -1), c, true).await;
}

#[tokio::test]
async fn should_not_be_removable_if_overridden_max_ratio_not_reached_and_paused() {
    let c = Completed {
        ratio: 0.5,
        ratio_limit: 0.8,
        ..Default::default()
    };
    assert_removable(PAUSED, (0.2, -1, -1), c, false).await;
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_seedingtime_reached_and_not_paused(
) {
    let c = Completed {
        ratio: 2.0,
        seeding_time: 30,
        ..Default::default()
    };
    assert_removable(&["uploading"], (-1.0, 20, -1), c, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_seedingtime_reached_and_paused() {
    let c = Completed {
        ratio: 2.0,
        seeding_time: 20,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, 20, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_overridden_max_seedingtime_reached_and_paused(
) {
    let c = Completed {
        ratio: 2.0,
        seeding_time: 20,
        seeding_time_limit: 10,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, 40, -1), c, true).await;
}

#[tokio::test]
async fn should_not_be_removable_if_overridden_max_seedingtime_not_reached_and_paused() {
    let c = Completed {
        ratio: 2.0,
        seeding_time: 30,
        seeding_time_limit: 40,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, 20, -1), c, false).await;
}

#[tokio::test]
async fn should_not_be_removable_and_should_not_allow_move_files_if_max_inactive_seedingtime_reached_and_not_paused(
) {
    let c = Completed {
        ratio: 2.0,
        inactive_minutes: 25,
        ..Default::default()
    };
    assert_removable(&["uploading"], (-1.0, -1, 20), c, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_inactive_seedingtime_reached_and_paused(
) {
    let c = Completed {
        ratio: 2.0,
        inactive_minutes: 25,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, -1, 20), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_overridden_max_inactive_seedingtime_reached_and_paused(
) {
    let c = Completed {
        ratio: 2.0,
        seeding_time: 20,
        inactive_seeding_time_limit: 10,
        inactive_minutes: 15,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, -1, 40), c, true).await;
}

#[tokio::test]
async fn should_not_be_removable_if_overridden_max_inactive_seedingtime_not_reached_and_paused() {
    let c = Completed {
        ratio: 2.0,
        seeding_time: 30,
        inactive_seeding_time_limit: 40,
        inactive_minutes: 30,
        ..Default::default()
    };
    assert_removable(PAUSED, (-1.0, -1, 20), c, false).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_seedingtime_reached_but_ratio_not_and_paused(
) {
    let c = Completed {
        ratio: 1.0,
        seeding_time: 30,
        ..Default::default()
    };
    assert_removable(PAUSED, (2.0, 20, -1), c, true).await;
}

#[tokio::test]
async fn should_be_removable_and_should_allow_move_files_if_max_inactive_seedingtime_reached_but_ratio_not_and_paused(
) {
    let c = Completed {
        ratio: 1.0,
        inactive_minutes: 25,
        ..Default::default()
    };
    assert_removable(PAUSED, (2.0, -1, 20), c, true).await;
}

#[tokio::test]
async fn should_not_be_removable_when_remove_completed_downloads_is_off() {
    let f = Fixture::new().await;
    f.given_global_seed_limits(1.0, -1, -1, 0);
    given_completed_torrent(
        &f,
        "pausedUP",
        Completed {
            ratio: 1.0,
            ..Default::default()
        },
    );
    let items = QBittorrent::from_definition(
        DownloadClientDefinition {
            remove_completed_downloads: false,
            ..Default::default()
        },
        f.settings.clone(),
        reqwest::Client::new(),
        ClientPorts::default(),
    )
    .unwrap()
    .get_items()
    .await
    .unwrap();
    assert!(!items[0].can_be_removed);
    assert!(!items[0].client_info.remove_completed_downloads);
}

#[tokio::test]
async fn should_not_fetch_details_twice() {
    for state in PAUSED {
        let f = Fixture::new().await;
        f.given_global_seed_limits(-1.0, 30, -1, 0);
        given_completed_torrent(
            &f,
            state,
            Completed {
                ratio: 2.0,
                seeding_time: 20,
                ..Default::default()
            },
        );

        let subject = f.subject();
        let items = subject.get_items().await.unwrap();
        assert!(!items[0].can_be_removed);
        assert!(!items[0].can_move_files);
        subject.get_items().await.unwrap();

        assert_eq!(f.requests("/api/v2/torrents/properties").len(), 1);
    }
}

#[tokio::test]
async fn should_get_category_from_the_category_if_set() {
    for state in PAUSED {
        let f = Fixture::new().await;
        f.given_global_seed_limits(1.0, -1, -1, 0);
        let mut t = torrent("HASH", TITLE, 1.0, 8_640_000, state);
        t["category"] = json!("tv-sonarr");
        t["label"] = Value::Null;
        t["ratio"] = json!(1.0);
        f.given_torrents(vec![t]);
        let item = single_item(&f).await;
        assert_eq!(item.category.as_deref(), Some("tv-sonarr"));
    }
}

#[tokio::test]
async fn should_get_category_from_the_label_if_the_category_is_not_available() {
    for state in PAUSED {
        let f = Fixture::new().await;
        f.given_global_seed_limits(1.0, -1, -1, 0);
        let mut t = torrent("HASH", TITLE, 1.0, 8_640_000, state);
        t["label"] = json!("tv-sonarr");
        t["ratio"] = json!(1.0);
        f.given_torrents(vec![t]);
        let item = single_item(&f).await;
        assert_eq!(item.category.as_deref(), Some("tv-sonarr"));
    }
}

#[test]
fn should_handle_eta_biginteger() {
    let torrent: QBittorrentTorrent =
        serde_json::from_str(r#"{ "eta": 18446744073709335000 }"#).unwrap();
    assert_eq!(torrent.eta.to_string(), "18446744073709335000");
}

fn release_with_seed_configuration(f: &Fixture, seed_time: Duration) -> RemoteRelease {
    RemoteRelease {
        seed_configuration: Some(TorrentSeedConfiguration {
            ratio: Some(1.5),
            seed_time: Some(seed_time),
        }),
        ..f.release()
    }
}

#[tokio::test]
async fn download_should_send_total_seeding_time_limit_by_default() {
    let f = Fixture::new().await;
    f.given_proxy_v2("2.11.0");
    f.subject()
        .download(&release_with_seed_configuration(
            &f,
            Duration::from_secs(3600),
        ))
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("seedingTimeLimit").map(String::as_str), Some("60"));
    assert_eq!(form.get("ratioLimit").map(String::as_str), Some("1.5"));
    assert!(!form.contains_key("inactiveSeedingTimeLimit"));
}

#[tokio::test]
async fn download_should_send_total_seeding_time_limit_when_seed_time_type_is_total() {
    let mut f = Fixture::new().await;
    f.settings.seed_time_type = QBittorrentSeedTimeType::Total as i32;
    f.given_proxy_v2("2.11.0");
    f.subject()
        .download(&release_with_seed_configuration(
            &f,
            Duration::from_secs(3600),
        ))
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("seedingTimeLimit").map(String::as_str), Some("60"));
    assert!(!form.contains_key("inactiveSeedingTimeLimit"));
}

#[tokio::test]
async fn download_should_send_inactive_seeding_time_limit_when_seed_time_type_is_inactive() {
    for version in ["2.9.2", "2.11.0"] {
        let mut f = Fixture::new().await;
        f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
        f.given_proxy_v2(version);
        f.subject()
            .download(&release_with_seed_configuration(
                &f,
                Duration::from_secs(3600),
            ))
            .await
            .unwrap()
            .expect("download id");
        let form = f.single_form("/api/v2/torrents/add");
        assert_eq!(
            form.get("inactiveSeedingTimeLimit").map(String::as_str),
            Some("60")
        );
        assert_eq!(form.get("ratioLimit").map(String::as_str), Some("1.5"));
        assert!(!form.contains_key("seedingTimeLimit"));
    }
}

#[tokio::test]
async fn download_magnet_should_send_inactive_seeding_time_limit_when_seed_time_type_is_inactive() {
    let mut f = Fixture::new().await;
    f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
    f.given_proxy_v2("2.11.0");
    let mut release = release_with_seed_configuration(&f, Duration::from_secs(3600));
    release.download_url = Some(MAGNET.to_string());
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(
        form.get("inactiveSeedingTimeLimit").map(String::as_str),
        Some("60")
    );
    assert!(!form.contains_key("seedingTimeLimit"));
}

#[tokio::test]
async fn download_should_send_seed_time_in_minutes_as_inactive_seeding_time_limit_when_seed_time_type_is_inactive(
) {
    let mut f = Fixture::new().await;
    f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
    f.given_proxy_v2("2.11.0");
    f.subject()
        .download(&release_with_seed_configuration(
            &f,
            Duration::from_secs(7 * 24 * 3600),
        ))
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(
        form.get("inactiveSeedingTimeLimit").map(String::as_str),
        Some("10080")
    );
    assert!(!form.contains_key("seedingTimeLimit"));
}

#[tokio::test]
async fn download_should_not_send_seeding_time_limit_when_seed_time_is_not_set_and_seed_time_type_is_inactive(
) {
    let mut f = Fixture::new().await;
    f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
    f.given_proxy_v2("2.11.0");
    let release = RemoteRelease {
        seed_configuration: Some(TorrentSeedConfiguration {
            ratio: Some(1.5),
            seed_time: None,
        }),
        ..f.release()
    };
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("ratioLimit").map(String::as_str), Some("1.5"));
    assert!(!form.contains_key("seedingTimeLimit"));
    assert!(!form.contains_key("inactiveSeedingTimeLimit"));
}

#[tokio::test]
async fn download_should_fall_back_to_total_seeding_time_limit_when_inactive_is_not_supported() {
    let mut f = Fixture::new().await;
    f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
    // qBittorrent 4.5.x
    f.given_proxy_v2("2.8.19");
    f.subject()
        .download(&release_with_seed_configuration(
            &f,
            Duration::from_secs(3600),
        ))
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("seedingTimeLimit").map(String::as_str), Some("60"));
    assert!(!form.contains_key("inactiveSeedingTimeLimit"));
}

#[tokio::test]
async fn download_should_fall_back_to_total_seeding_time_limit_when_share_limits_are_set_after_adding(
) {
    let mut f = Fixture::new().await;
    f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
    // Before API v2.8.1 share limits are set with a separate call.
    f.given_proxy_v2("2.2.0");
    f.subject()
        .download(&release_with_seed_configuration(
            &f,
            Duration::from_secs(3600),
        ))
        .await
        .unwrap()
        .expect("download id");

    let add = f.single_form("/api/v2/torrents/add");
    assert!(!add.contains_key("seedingTimeLimit"));
    assert!(!add.contains_key("inactiveSeedingTimeLimit"));

    let share = f.single_form("/api/v2/torrents/setShareLimits");
    assert_eq!(
        share.get("seedingTimeLimit").map(String::as_str),
        Some("60")
    );
    assert_eq!(share.get("ratioLimit").map(String::as_str), Some("1.5"));
    assert_eq!(
        share.get("hashes").map(String::as_str),
        Some(TORRENT_HASH.to_lowercase().as_str())
    );
    assert!(!share.contains_key("inactiveSeedingTimeLimit"));
}

#[tokio::test]
async fn download_should_send_initial_state_and_options() {
    let mut f = Fixture::new().await;
    f.settings.initial_state = 2; // Stop
    f.settings.sequential_order = true;
    f.settings.first_and_last = true;
    f.settings.content_layout = 1; // Original
    f.given_proxy_v2("2.11.0");
    let mut release = f.release();
    release.download_url = Some(MAGNET.to_string());
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("stopped").map(String::as_str), Some("true"));
    assert_eq!(
        form.get("sequentialDownload").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        form.get("firstLastPiecePrio").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        form.get("contentLayout").map(String::as_str),
        Some("Original")
    );
    assert!(f.requests("/api/v2/torrents/setForceStart").is_empty());
}

#[tokio::test]
async fn download_should_send_paused_before_api_2_11() {
    let f = Fixture::new().await;
    f.given_proxy_v2("2.8.19");
    let mut release = f.release();
    release.download_url = Some(MAGNET.to_string());
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");
    let form = f.single_form("/api/v2/torrents/add");
    assert_eq!(form.get("paused").map(String::as_str), Some("false"));
}

#[tokio::test]
async fn download_should_force_start_and_add_tags() {
    let mut f = Fixture::new().await;
    f.settings.initial_state = 1; // ForceStart
    f.settings.add_series_tags = true;
    f.given_proxy_v2("2.11.0");
    let mut release = f.release();
    release.download_url = Some(MAGNET.to_string());
    release.series = Some(ReleaseSeriesInfo {
        tags: vec!["anime".to_string(), "4k".to_string()],
        ..Default::default()
    });
    f.subject()
        .download(&release)
        .await
        .unwrap()
        .expect("download id");

    let add = f.single_form("/api/v2/torrents/add");
    assert!(!add.contains_key("stopped") && !add.contains_key("paused"));
    let force = f.single_form("/api/v2/torrents/setForceStart");
    assert_eq!(force.get("value").map(String::as_str), Some("true"));
    assert_eq!(
        force.get("hashes").map(String::as_str),
        Some(MAGNET_HASH.to_lowercase().as_str())
    );
    let tags = f.single_form("/api/v2/torrents/addTags");
    assert_eq!(tags.get("tags").map(String::as_str), Some("anime,4k"));
}

#[tokio::test]
async fn download_should_reject_on_conflict() {
    let f = Fixture::new().await;
    f.state()
        .status_overrides
        .insert("/api/v2/torrents/add".to_string(), 409);
    let result = f.subject().download(&f.release()).await;
    assert!(
        matches!(result, Err(DownloadClientError::Rejected(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn test_should_warn_if_inactive_seed_time_is_not_supported() {
    for (version, expect_warning) in [("2.8.19", true), ("2.9.2", false)] {
        let mut f = Fixture::new().await;
        f.settings.seed_time_type = QBittorrentSeedTimeType::Inactive as i32;
        f.settings.tv_category = None;
        f.given_api_version(version);

        let failures = f.subject().validate().await;
        let failure = failures.iter().find(|e| e.property_name == "SeedTimeType");
        if expect_warning {
            let failure = failure.expect("expected a SeedTimeType warning");
            assert!(failure.is_warning);
        } else {
            assert!(failure.is_none(), "{failures:?}");
        }
        // Warnings do not fail the test.
        f.subject().test().await.unwrap();
    }
}

#[tokio::test]
async fn test_should_not_warn_about_seed_time_type_when_seed_time_type_is_total() {
    let mut f = Fixture::new().await;
    f.settings.tv_category = None;
    f.given_api_version("2.8.19");
    let failures = f.subject().validate().await;
    assert!(!failures.iter().any(|e| e.property_name == "SeedTimeType"));
}

#[tokio::test]
async fn test_should_force_api_version_check() {
    let f = Fixture::new().await;
    // Make TestConnection fail quickly.
    f.given_api_version("1.0");
    let subject = f.subject();
    subject.get_items().await.ok();
    let before = f.requests("/api/v2/app/webapiVersion").len();
    let failures = subject.validate().await;
    assert!(failures
        .iter()
        .any(|e| e.property_name == "Host" && !e.is_warning));
    assert!(subject.test().await.is_err());
    // The cached proxy was not reused: the version endpoint was probed again
    // (unauthenticated probe + version request).
    assert!(f.requests("/api/v2/app/webapiVersion").len() >= before + 2);
}

#[tokio::test]
async fn test_should_create_missing_categories() {
    let mut f = Fixture::new().await;
    f.settings.tv_imported_category = Some("tv-imported".to_string());
    f.given_api_version("2.8.19");
    f.state().categories = json!({ "tv": { "name": "tv", "savePath": "" } });
    let failures = f.subject().validate().await;
    // The fake does not persist created categories, so creation "fails".
    let created = f.requests("/api/v2/torrents/createCategory");
    assert_eq!(created.len(), 1);
    assert_eq!(
        created[0].form.get("category").map(String::as_str),
        Some("tv-imported")
    );
    assert!(failures
        .iter()
        .any(|e| e.property_name == "TvImportedCategory" && !e.is_warning));
}

#[tokio::test]
async fn test_should_fail_when_qbittorrent_removes_at_ratio_limit() {
    let f = Fixture::new().await;
    f.given_api_version("2.8.19");
    f.given_global_seed_limits(1.0, -1, -1, 1);
    assert!(f.subject().test().await.is_err());
    assert!(
        f.subject()
            .get_status()
            .await
            .unwrap()
            .removes_completed_downloads
    );
}

#[tokio::test]
async fn should_log_in_and_send_cookie() {
    let f = Fixture::new().await;
    f.state().required_cookie = Some("SID=fake-session".to_string());
    f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 60, "downloading")]);
    let subject = f.subject();
    subject.get_items().await.unwrap();
    subject.get_items().await.unwrap();

    let logins = f.requests("/api/v2/auth/login");
    assert_eq!(logins.len(), 1, "login is cached");
    assert_eq!(
        logins[0].form.get("username").map(String::as_str),
        Some("admin")
    );
    let info = f.requests("/api/v2/torrents/info");
    assert!(info
        .iter()
        .all(|r| r.cookie.as_deref() == Some("SID=fake-session")));
    assert_eq!(
        info[0].query.get("category").map(String::as_str),
        Some("tv")
    );
}

#[tokio::test]
async fn should_reauthenticate_on_forbidden() {
    let f = Fixture::new().await;
    f.given_torrents(vec![torrent("HASH", TITLE, 0.7, 60, "downloading")]);
    let subject = f.subject();
    subject.get_items().await.unwrap();
    assert_eq!(f.requests("/api/v2/auth/login").len(), 1);

    // The session expires: requests now need a new cookie.
    f.state().required_cookie = Some("SID=fake-session-2".to_string());
    // The login hands out the old cookie, so the retried request fails too.
    let result = subject.get_items().await;
    assert!(result.is_err());
    assert_eq!(f.requests("/api/v2/auth/login").len(), 2);
}

#[tokio::test]
async fn should_use_api_key_without_logging_in() {
    let mut f = Fixture::new().await;
    f.settings.username = None;
    f.settings.password = None;
    f.settings.api_key = Some("secret-key".to_string());
    let subject = f.subject();
    subject.get_items().await.unwrap();
    assert!(f.requests("/api/v2/auth/login").is_empty());

    f.state()
        .status_overrides
        .insert("/api/v2/torrents/info".to_string(), 403);
    assert!(matches!(
        subject.get_items().await,
        Err(DownloadClientError::Auth(_))
    ));
}

#[tokio::test]
async fn should_fall_back_to_api_v1() {
    let f = Fixture::new().await;
    {
        let mut s = f.state();
        s.v2_supported = false;
        s.api_version = "16".to_string();
        s.torrents = vec![torrent("HASH", TITLE, 0.7, 60, "downloading")];
    }
    let subject = f.subject();
    let items = subject.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    let query = &f.requests("/query/torrents")[0].query;
    assert_eq!(query.get("label").map(String::as_str), Some("tv"));
    assert_eq!(query.get("category").map(String::as_str), Some("tv"));

    subject.remove_item(&items[0], true).await.unwrap();
    assert_eq!(
        f.single_form("/command/deletePerm")
            .get("hashes")
            .map(String::as_str),
        Some("hash")
    );
}

#[tokio::test]
async fn remove_item_should_delete_files() {
    let f = Fixture::new().await;
    let item = DownloadClientItem {
        download_id: "ABCDEF".to_string(),
        ..Default::default()
    };
    f.subject().remove_item(&item, true).await.unwrap();
    let form = f.single_form("/api/v2/torrents/delete");
    assert_eq!(form.get("hashes").map(String::as_str), Some("abcdef"));
    assert_eq!(form.get("deleteFiles").map(String::as_str), Some("true"));
}

#[tokio::test]
async fn mark_item_as_imported_should_set_post_import_category() {
    let mut f = Fixture::new().await;
    f.settings.tv_imported_category = Some("tv-imported".to_string());
    let item = DownloadClientItem {
        download_id: "ABCDEF".to_string(),
        ..Default::default()
    };
    f.subject().mark_item_as_imported(&item).await.unwrap();
    let form = f.single_form("/api/v2/torrents/setCategory");
    assert_eq!(form.get("hashes").map(String::as_str), Some("abcdef"));
    assert_eq!(
        form.get("category").map(String::as_str),
        Some("tv-imported")
    );

    // Failures are only logged.
    f.state()
        .status_overrides
        .insert("/api/v2/torrents/setCategory".to_string(), 409);
    f.subject().mark_item_as_imported(&item).await.unwrap();
}
