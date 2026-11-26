//! Ported from upstream `UTorrentTests/UTorrentFixture.cs`, against a fake
//! uTorrent Web UI served by wiremock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use sonarr_download::utorrent::{torrent_status as ts, UTorrent, UTorrentSettings};
use sonarr_download::{
    DownloadClient, DownloadClientError, DownloadClientItem, DownloadItemStatus, DownloadProtocol,
    RemoteRelease, TorrentSeedConfiguration,
};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const MAGNET: &str = "magnet:?xt=urn:btih:ZPBPA2P6ROZPKRHK44D5OW6NHXU5Z6KR&tr=udp";
const MAGNET_HASH: &str = "CBC2F069FE8BB2F544EAE707D75BCD3DE9DCF951";
// base64("admin:pass")
const BASIC_AUTH: &str = "Basic YWRtaW46cGFzcw==";

fn torrent_file() -> (Vec<u8>, String) {
    let info = b"d6:lengthi1000e4:name38:Droned.S01E01.Pilot.1080p.WEB-DL-DRONE12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaae";
    let mut data = b"d8:announce19:http://tracker/a/b/4:info".to_vec();
    data.extend_from_slice(info);
    data.push(b'e');
    let hash = Sha1::digest(info)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    (data, hash)
}

#[derive(Debug, Clone)]
struct Torrent {
    hash: String,
    status: u32,
    name: String,
    size: i64,
    remaining: i64,
    /// permille
    progress: i64,
    label: String,
    root_download_path: String,
    eta: i64,
}

impl Torrent {
    fn row(&self) -> Value {
        json!([
            self.hash,
            self.status,
            self.name,
            self.size,
            self.progress,
            0,
            0,
            0,
            0,
            0,
            self.eta,
            self.label,
            0,
            0,
            0,
            0,
            0,
            1,
            self.remaining,
            "http://somewhere.com/x.ext",
            "",
            "",
            "",
            0,
            0,
            "",
            self.root_download_path,
            0,
            0
        ])
    }
}

fn base(status: u32, remaining: i64, progress: i64) -> Torrent {
    Torrent {
        hash: "HASH".to_string(),
        status,
        name: TITLE.to_string(),
        size: 1000,
        remaining,
        progress,
        label: "tv".to_string(),
        root_download_path: "somepath".to_string(),
        eta: -1,
    }
}

fn queued() -> Torrent {
    base(ts::QUEUED | ts::LOADED, 1000, 0)
}

fn downloading() -> Torrent {
    base(ts::STARTED | ts::LOADED, 100, 900)
}

fn failed() -> Torrent {
    base(ts::ERROR, 100, 900)
}

fn completed() -> Torrent {
    base(ts::CHECKED | ts::LOADED, 0, 1000)
}

#[derive(Default)]
struct State {
    token_requests: usize,
    /// `list=1` responses keyed by the `cid` query parameter.
    lists: HashMap<Option<String>, Value>,
    list_cids: Vec<Option<String>>,
    actions: Vec<Vec<(String, String)>>,
    settings: Value,
    build: i64,
    /// When set, the next API request is rejected with this status.
    reject_next: Option<u16>,
    uploads: usize,
}

struct FakeUTorrent {
    server: MockServer,
    state: Arc<Mutex<State>>,
}

fn respond(state: &Arc<Mutex<State>>, req: &Request) -> ResponseTemplate {
    let mut state = state.lock().unwrap();
    let auth = req
        .headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if auth != BASIC_AUTH {
        return ResponseTemplate::new(401);
    }

    if req.url.path() == "/gui/token.html" {
        state.token_requests += 1;
        return ResponseTemplate::new(200)
            .insert_header(
                "Set-Cookie",
                format!("GUID=guid{}", state.token_requests).as_str(),
            )
            .set_body_string(format!(
                "<html><div id='token' style='display:none;'>token{}</div></html>",
                state.token_requests
            ));
    }

    if let Some(status) = state.reject_next.take() {
        return ResponseTemplate::new(status);
    }

    let query: Vec<(String, String)> = req.url.query_pairs().into_owned().collect();
    let expected_token = format!("token{}", state.token_requests);
    let expected_cookie = format!("GUID=guid{}", state.token_requests);
    let cookie = req
        .headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if query.first() != Some(&("token".to_string(), expected_token)) || cookie != expected_cookie {
        return ResponseTemplate::new(400);
    }

    let get = |k: &str| query.iter().find(|(qk, _)| qk == k).map(|(_, v)| v.clone());

    if get("list").as_deref() == Some("1") {
        let cid = get("cid");
        state.list_cids.push(cid.clone());
        let body = state
            .lists
            .get(&cid)
            .cloned()
            .unwrap_or_else(|| json!({ "build": state.build, "torrents": [] }));
        return ResponseTemplate::new(200).set_body_json(body);
    }

    if get("action").as_deref() == Some("getsettings") {
        return ResponseTemplate::new(200)
            .set_body_json(json!({ "build": state.build, "settings": state.settings }));
    }

    if get("action").as_deref() == Some("add-file") {
        state.uploads += 1;
    }

    state.actions.push(query[1..].to_vec());
    ResponseTemplate::new(200).set_body_json(json!({ "build": state.build }))
}

impl FakeUTorrent {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let state = Arc::new(Mutex::new(State {
            build: 30000,
            settings: json!([]),
            ..State::default()
        }));
        let shared = state.clone();
        Mock::given(path_regex("^/gui/"))
            .respond_with(move |req: &Request| respond(&shared, req))
            .mount(&server)
            .await;
        Self { server, state }
    }

    fn client(&self) -> UTorrent {
        self.client_with(|_| {})
    }

    fn client_with(&self, configure: impl FnOnce(&mut UTorrentSettings)) -> UTorrent {
        let mut settings = UTorrentSettings {
            host: "127.0.0.1".to_string(),
            port: self.server.address().port(),
            username: Some("admin".to_string()),
            password: Some("pass".to_string()),
            tv_category: Some("tv".to_string()),
            ..UTorrentSettings::default()
        };
        configure(&mut settings);
        UTorrent::new(settings).unwrap()
    }

    fn set_torrents(&self, torrents: &[Torrent], cache_number: Option<&str>) {
        let rows: Vec<Value> = torrents.iter().map(Torrent::row).collect();
        self.state.lock().unwrap().lists.insert(
            None,
            json!({ "build": 30000, "torrents": rows, "torrentc": cache_number }),
        );
    }

    fn set_differential(
        &self,
        old: &str,
        changed: &[Torrent],
        removed: &[&str],
        cache_number: &str,
    ) {
        let rows: Vec<Value> = changed.iter().map(Torrent::row).collect();
        self.state.lock().unwrap().lists.insert(
            Some(old.to_string()),
            json!({ "build": 30000, "torrentp": rows, "torrentm": removed, "torrentc": cache_number }),
        );
    }

    fn actions(&self) -> Vec<Vec<(String, String)>> {
        self.state.lock().unwrap().actions.clone()
    }
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn release(download_url: &str) -> RemoteRelease {
    RemoteRelease {
        title: TITLE.to_string(),
        protocol: DownloadProtocol::Torrent,
        download_url: Some(download_url.to_string()),
        ..RemoteRelease::default()
    }
}

async fn single_item(fake: &FakeUTorrent, torrent: Torrent) -> DownloadClientItem {
    fake.set_torrents(&[torrent], None);
    let items = fake.client().get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    items.into_iter().next().unwrap()
}

fn verify_identifiable(item: &DownloadClientItem) {
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.client_info.type_name, "uTorrent");
    assert!(!item.download_id.is_empty());
    assert!(!item.title.is_empty());
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    let fake = FakeUTorrent::start().await;
    let item = single_item(&fake, queued()).await;
    verify_identifiable(&item);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Queued);
    assert_eq!(item.remaining_time, None);
    assert_eq!(
        item.output_path.as_deref(),
        Some(format!("somepath/{TITLE}").as_str())
    );
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let fake = FakeUTorrent::start().await;
    let mut t = downloading();
    t.eta = 30;
    let item = single_item(&fake, t).await;
    verify_identifiable(&item);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Downloading);
    assert_eq!(item.remaining_time, Some(Duration::from_secs(30)));
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let fake = FakeUTorrent::start().await;
    let item = single_item(&fake, failed()).await;
    verify_identifiable(&item);
    assert_eq!(item.status, DownloadItemStatus::Warning);
    assert_eq!(
        item.message.as_deref(),
        Some("uTorrent is reporting an error")
    );
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let fake = FakeUTorrent::start().await;
    let mut t = completed();
    t.eta = 0;
    let item = single_item(&fake, t).await;
    verify_identifiable(&item);
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO));
    assert_eq!(item.status, DownloadItemStatus::Completed);
    assert!(item.can_be_removed);
    assert!(item.can_move_files);
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let fake = FakeUTorrent::start().await;
    let (torrent, hash) = torrent_file();
    Mock::given(method("GET"))
        .and(path("/file.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent))
        .mount(&fake.server)
        .await;

    let id = fake
        .client()
        .download(&release(&format!("{}/file.torrent", fake.server.uri())))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, hash);
    assert_eq!(fake.state.lock().unwrap().uploads, 1);
    assert_eq!(
        fake.actions(),
        vec![
            pairs(&[("action", "add-file"), ("path", "")]),
            pairs(&[
                ("action", "setprops"),
                ("hash", &hash),
                ("s", "label"),
                ("v", "tv")
            ]),
            pairs(&[("action", "start"), ("hash", &hash)]),
        ]
    );
}

#[tokio::test]
async fn get_items_should_ignore_downloads_from_other_categories() {
    let fake = FakeUTorrent::start().await;
    let mut t = completed();
    t.label = "myowncat".to_string();
    fake.set_torrents(&[t], None);

    let items = fake.client().get_items().await.unwrap();

    assert!(items.is_empty());
}

#[tokio::test]
async fn download_should_get_hash_from_magnet_url() {
    let fake = FakeUTorrent::start().await;

    let id = fake
        .client()
        .download(&release(MAGNET))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, MAGNET_HASH);
    assert_eq!(
        fake.actions()[0],
        pairs(&[("action", "add-url"), ("s", MAGNET)])
    );
}

#[tokio::test]
async fn download_applies_seed_configuration_priority_and_initial_state() {
    let fake = FakeUTorrent::start().await;
    let client = fake.client_with(|s| {
        s.recent_tv_priority = 1;
        s.initial_state = 1;
    });
    let mut rel = release(MAGNET);
    rel.is_recent = true;
    rel.seed_configuration = Some(TorrentSeedConfiguration {
        ratio: Some(1.5),
        seed_time: Some(Duration::from_secs(3600)),
    });

    client.download(&rel).await.unwrap().expect("download id");

    assert_eq!(
        fake.actions(),
        vec![
            pairs(&[("action", "add-url"), ("s", MAGNET)]),
            pairs(&[
                ("action", "setprops"),
                ("hash", MAGNET_HASH),
                ("s", "seed_override"),
                ("v", "1"),
                ("s", "seed_ratio"),
                ("v", "1500"),
                ("s", "seed_time"),
                ("v", "3600"),
            ]),
            pairs(&[
                ("action", "setprops"),
                ("hash", MAGNET_HASH),
                ("s", "label"),
                ("v", "tv")
            ]),
            pairs(&[("action", "queuetop"), ("hash", MAGNET_HASH)]),
            pairs(&[("action", "forcestart"), ("hash", MAGNET_HASH)]),
        ]
    );
}

async fn assert_status(t: Torrent, expected: DownloadItemStatus, can_remove: Option<bool>) {
    let fake = FakeUTorrent::start().await;
    let status = t.status;
    let item = single_item(&fake, t).await;
    assert_eq!(item.status, expected, "status flags {status}");
    if let Some(can_remove) = can_remove {
        assert_eq!(item.can_be_removed, can_remove, "status flags {status}");
        assert_eq!(item.can_move_files, can_remove, "status flags {status}");
    }
}

#[tokio::test]
async fn get_items_should_return_queued_item_as_download_item_status() {
    use DownloadItemStatus::*;
    for (flags, expected) in [
        (ts::LOADED, Queued),
        (ts::LOADED | ts::CHECKING, Queued),
        (ts::LOADED | ts::QUEUED, Queued),
        (ts::LOADED | ts::STARTED, Downloading),
        (ts::LOADED | ts::QUEUED | ts::STARTED, Downloading),
    ] {
        let mut t = queued();
        t.status = flags;
        assert_status(t, expected, None).await;
    }
}

#[tokio::test]
async fn get_items_should_return_downloading_item_as_download_item_status() {
    use DownloadItemStatus::*;
    for (flags, expected) in [
        (ts::LOADED | ts::CHECKING, Queued),
        (ts::LOADED | ts::CHECKED | ts::QUEUED, Queued),
        (ts::LOADED | ts::STARTED, Downloading),
        (ts::LOADED | ts::QUEUED | ts::STARTED, Downloading),
    ] {
        let mut t = downloading();
        t.status = flags;
        assert_status(t, expected, None).await;
    }
}

#[tokio::test]
async fn get_items_should_return_completed_item_as_download_item_status() {
    use DownloadItemStatus::*;
    for (flags, expected, can_remove) in [
        (ts::LOADED | ts::CHECKING, Queued, true),
        (ts::LOADED | ts::CHECKED, Completed, true),
        (ts::LOADED | ts::CHECKED | ts::QUEUED, Completed, false),
        (ts::LOADED | ts::CHECKED | ts::STARTED, Completed, false),
        (
            ts::LOADED | ts::CHECKED | ts::QUEUED | ts::PAUSED,
            Completed,
            false,
        ),
    ] {
        let mut t = completed();
        t.status = flags;
        assert_status(t, expected, Some(can_remove)).await;
    }
}

#[tokio::test]
async fn should_return_status_with_outputdirs() {
    let fake = FakeUTorrent::start().await;
    fake.state.lock().unwrap().settings = json!([
        ["dir_active_download_flag", 1, "true"],
        ["dir_active_download", 2, "/Downloads/Downloading/utorrent"],
        ["dir_completed_download", 2, "/Downloads/Finished/utorrent"],
        ["dir_completed_download_flag", 1, "true"],
        ["dir_add_label", 1, "true"]
    ]);

    let status = fake.client().get_status().await.unwrap();

    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec!["/Downloads/Finished/utorrent/tv"]
    );
}

#[tokio::test]
async fn should_combine_drive_letter() {
    let fake = FakeUTorrent::start().await;
    let mut t = completed();
    t.root_download_path = "D:".to_string();

    let item = single_item(&fake, t).await;

    assert_eq!(item.output_path, Some(format!("D:\\{TITLE}")));
}

#[tokio::test]
async fn output_path_is_root_when_it_already_ends_with_name() {
    let fake = FakeUTorrent::start().await;
    let mut t = completed();
    t.root_download_path = format!("/downloads/{TITLE}");

    let item = single_item(&fake, t).await;

    assert_eq!(item.output_path, Some(format!("/downloads/{TITLE}")));
}

#[tokio::test]
async fn download_should_handle_http_redirect_to_magnet() {
    let fake = FakeUTorrent::start().await;
    Mock::given(method("GET"))
        .and(path("/redirect.ext"))
        .respond_with(ResponseTemplate::new(303).insert_header("Location", MAGNET))
        .mount(&fake.server)
        .await;

    let id = fake
        .client()
        .download(&release(&format!("{}/redirect.ext", fake.server.uri())))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, MAGNET_HASH);
    assert_eq!(
        fake.actions()[0],
        pairs(&[("action", "add-url"), ("s", MAGNET)])
    );
}

#[tokio::test]
async fn download_should_handle_http_redirect_to_torrent() {
    let fake = FakeUTorrent::start().await;
    let (torrent, hash) = torrent_file();
    Mock::given(method("GET"))
        .and(path("/redirect.ext"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", "/not-a-real-torrent.torrent"),
        )
        .mount(&fake.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/not-a-real-torrent.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent))
        .mount(&fake.server)
        .await;

    let id = fake
        .client()
        .download(&release(&format!("{}/redirect.ext", fake.server.uri())))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, hash);
}

#[tokio::test]
async fn download_fails_when_torrent_no_longer_exists() {
    let fake = FakeUTorrent::start().await;
    Mock::given(method("GET"))
        .and(path("/gone.ext"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&fake.server)
        .await;

    let err = fake
        .client()
        .download(&release(&format!("{}/gone.ext", fake.server.uri())))
        .await
        .unwrap_err();

    assert!(
        matches!(err, DownloadClientError::ReleaseUnavailable(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn get_items_should_query_with_cache_id_if_available() {
    let fake = FakeUTorrent::start().await;
    let client = fake.client();
    let mut d = downloading();
    d.status = ts::STARTED;

    fake.set_torrents(&[d.clone()], Some("abc"));
    assert_eq!(client.get_items().await.unwrap().len(), 1);
    assert_eq!(fake.state.lock().unwrap().list_cids, vec![None]);

    fake.set_torrents(&[d, queued()], Some("abc2"));
    fake.set_differential("abc", &[queued()], &[], "abc2");
    fake.set_differential("abc2", &[], &[], "abc2");

    // Same hash: the changed (queued) row replaces the cached one.
    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, DownloadItemStatus::Queued);

    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 1);

    assert_eq!(
        fake.state.lock().unwrap().list_cids,
        vec![None, Some("abc".to_string()), Some("abc2".to_string())]
    );
}

#[tokio::test]
async fn get_items_applies_removed_torrents_from_differential_list() {
    let fake = FakeUTorrent::start().await;
    let client = fake.client();
    let mut other = queued();
    other.hash = "OTHER".to_string();

    fake.set_torrents(&[downloading(), other], Some("c1"));
    assert_eq!(client.get_items().await.unwrap().len(), 2);

    fake.set_differential("c1", &[], &["OTHER"], "c2");
    let items = client.get_items().await.unwrap();

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].download_id, "HASH");
}

#[tokio::test]
async fn should_reauthenticate_on_bad_request() {
    let fake = FakeUTorrent::start().await;
    let client = fake.client();
    fake.set_torrents(&[queued()], None);
    client.get_items().await.unwrap();
    assert_eq!(fake.state.lock().unwrap().token_requests, 1);

    fake.state.lock().unwrap().reject_next = Some(400);
    assert_eq!(client.get_items().await.unwrap().len(), 1);
    assert_eq!(fake.state.lock().unwrap().token_requests, 2);
}

#[tokio::test]
async fn should_fail_with_auth_error_on_wrong_credentials() {
    let fake = FakeUTorrent::start().await;
    let client = fake.client_with(|s| s.password = Some("wrong".to_string()));

    let err = client.get_items().await.unwrap_err();

    assert!(matches!(err, DownloadClientError::Auth(_)));
}

#[tokio::test]
async fn mark_item_as_imported_sets_new_label_and_removes_old() {
    let fake = FakeUTorrent::start().await;
    let client = fake.client_with(|s| s.tv_imported_category = Some("tv-done".to_string()));
    fake.set_torrents(&[completed()], None);
    let item = client.get_items().await.unwrap().remove(0);

    client.mark_item_as_imported(&item).await.unwrap();

    assert_eq!(
        fake.actions(),
        vec![
            pairs(&[
                ("action", "setprops"),
                ("hash", "hash"),
                ("s", "label"),
                ("v", "tv-done")
            ]),
            pairs(&[
                ("action", "setprops"),
                ("hash", "hash"),
                ("s", "label"),
                ("v", "tv"),
                ("s", "label"),
                ("v", ""),
            ]),
        ]
    );
}

#[tokio::test]
async fn remove_item_uses_removedata_when_deleting() {
    let fake = FakeUTorrent::start().await;
    let item = DownloadClientItem {
        download_id: "HASH".to_string(),
        ..Default::default()
    };

    fake.client().remove_item(&item, true).await.unwrap();
    fake.client().remove_item(&item, false).await.unwrap();

    assert_eq!(
        fake.actions(),
        vec![
            pairs(&[("action", "removedata"), ("hash", "HASH")]),
            pairs(&[("action", "remove"), ("hash", "HASH")]),
        ]
    );
}

#[tokio::test]
async fn test_checks_build() {
    let fake = FakeUTorrent::start().await;
    fake.client().test().await.unwrap();

    fake.state.lock().unwrap().build = 25000;
    let err = fake.client().test().await.unwrap_err();
    assert!(err.to_string().contains("at least 3.0"));
}
