//! Ported from upstream `DelugeTests/DelugeFixture.cs`, against a fake
//! Deluge Web UI JSON-RPC endpoint served by wiremock.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use sonarr_download::deluge::{Deluge, DelugeSettings};
use sonarr_download::{
    DownloadClient, DownloadItemStatus, DownloadProtocol, RemoteRelease, TorrentSeedConfiguration,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
const MAGNET: &str = "magnet:?xt=urn:btih:ZPBPA2P6ROZPKRHK44D5OW6NHXU5Z6KR&tr=udp";
const MAGNET_HASH: &str = "CBC2F069FE8BB2F544EAE707D75BCD3DE9DCF951";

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

#[derive(Default)]
struct State {
    session: String,
    logins: usize,
    calls: Vec<(String, Value)>,
    torrents: Vec<Value>,
    config: Value,
    connected: bool,
    add_result: Value,
}

/// A fake Deluge Web UI.
struct FakeDeluge {
    server: MockServer,
    state: Arc<Mutex<State>>,
}

impl FakeDeluge {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let state = Arc::new(Mutex::new(State {
            config: json!({}),
            connected: true,
            add_result: json!(MAGNET_HASH.to_lowercase()),
            ..State::default()
        }));

        let shared = state.clone();
        Mock::given(method("POST"))
            .and(path("/json"))
            .respond_with(move |req: &Request| respond(&shared, req))
            .mount(&server)
            .await;

        Self { server, state }
    }

    fn client(&self, configure: impl FnOnce(&mut DelugeSettings)) -> Deluge {
        let mut settings = DelugeSettings {
            host: "127.0.0.1".to_string(),
            port: self.server.address().port(),
            tv_category: None,
            ..DelugeSettings::default()
        };
        configure(&mut settings);
        Deluge::new(settings).unwrap()
    }

    fn set_torrents(&self, torrents: Vec<Value>) {
        self.state.lock().unwrap().torrents = torrents;
    }

    fn calls(&self, name: &str) -> Vec<Value> {
        self.state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(m, _)| m == name)
            .map(|(_, p)| p.clone())
            .collect()
    }
}

fn rpc_result(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "id": "1", "result": result, "error": null }))
}

fn rpc_error(code: i64, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(
        json!({ "id": "1", "result": null, "error": { "message": message, "code": code } }),
    )
}

fn respond(state: &Arc<Mutex<State>>, req: &Request) -> ResponseTemplate {
    let body: Value = req.body_json().unwrap();
    let rpc_method = body["method"].as_str().unwrap().to_string();
    let params = body["params"].clone();
    let mut state = state.lock().unwrap();
    state.calls.push((rpc_method.clone(), params.clone()));

    if rpc_method == "auth.login" {
        if params[0] != json!("deluge") {
            return rpc_result(json!(false));
        }
        state.logins += 1;
        state.session = format!("session{}", state.logins);
        return rpc_result(json!(true)).insert_header(
            "Set-Cookie",
            format!("_session_id={}; Path=/json", state.session).as_str(),
        );
    }

    let cookie = req
        .headers
        .get("cookie")
        .and_then(|c| c.to_str().ok())
        .unwrap_or_default();
    if cookie != format!("_session_id={}", state.session) {
        return rpc_error(1, "Not authenticated");
    }

    match rpc_method.as_str() {
        "web.connected" => rpc_result(json!(state.connected)),
        "web.get_hosts" => rpc_result(json!([
            ["abc", "10.0.0.1", 58846, "Online"],
            ["def", "127.0.0.1", 58846, "Online"]
        ])),
        "web.connect" | "web.disconnect" => {
            state.connected = rpc_method == "web.connect";
            rpc_result(Value::Null)
        }
        "web.update_ui" => {
            let torrents: serde_json::Map<String, Value> = state
                .torrents
                .iter()
                .enumerate()
                .map(|(i, t)| (format!("key{i}"), t.clone()))
                .collect();
            rpc_result(json!({ "torrents": torrents, "connected": true, "stats": {} }))
        }
        "core.get_config" => rpc_result(state.config.clone()),
        "label.get_options" => rpc_result(Value::Null),
        "system.listMethods" => rpc_result(json!(["daemon.info", "core.add_torrent_file"])),
        "daemon.info" => rpc_result(json!("2.1.1")),
        "core.add_torrent_magnet" | "core.add_torrent_file" => rpc_result(state.add_result.clone()),
        "core.set_torrent_options" | "label.set_torrent" | "core.queue_top" => {
            rpc_result(Value::Null)
        }
        "core.remove_torrent" => rpc_result(json!(true)),
        _ => rpc_error(3, "Unknown method"),
    }
}

fn queued() -> Value {
    json!({
        "hash": "HASH", "is_finished": false, "state": "Queued", "name": TITLE,
        "total_size": 1000, "total_done": 0, "progress": 0.0, "save_path": "somepath",
        "eta": 0
    })
}

fn downloading() -> Value {
    json!({
        "hash": "HASH", "is_finished": false, "state": "Downloading", "name": TITLE,
        "total_size": 1000, "total_done": 100, "progress": 10.0, "save_path": "somepath",
        "eta": 60.5
    })
}

fn failed() -> Value {
    json!({
        "hash": "HASH", "is_finished": false, "state": "Error", "name": TITLE,
        "total_size": 1000, "total_done": 100, "progress": 10.0, "message": "Error",
        "save_path": "somepath"
    })
}

fn completed() -> Value {
    json!({
        "hash": "HASH", "is_finished": true, "state": "Paused", "name": TITLE,
        "total_size": 1000, "total_done": 1000, "progress": 100.0, "save_path": "somepath",
        "is_auto_managed": true, "stop_at_ratio": true, "stop_ratio": 1.0, "ratio": 1.5,
        "eta": 0
    })
}

fn with(mut torrent: Value, key: &str, value: Value) -> Value {
    torrent[key] = value;
    torrent
}

fn release(download_url: &str) -> RemoteRelease {
    RemoteRelease {
        title: TITLE.to_string(),
        protocol: DownloadProtocol::Torrent,
        download_url: Some(download_url.to_string()),
        ..RemoteRelease::default()
    }
}

async fn single_item(fake: &FakeDeluge, torrent: Value) -> sonarr_download::DownloadClientItem {
    fake.set_torrents(vec![torrent]);
    let items = fake.client(|_| {}).get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    items.into_iter().next().unwrap()
}

fn verify_identifiable(item: &sonarr_download::DownloadClientItem) {
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.client_info.type_name, "Deluge");
    assert!(!item.download_id.is_empty());
    assert!(!item.title.is_empty());
}

#[tokio::test]
async fn queued_item_should_have_required_properties() {
    let fake = FakeDeluge::start().await;
    let item = single_item(&fake, queued()).await;
    verify_identifiable(&item);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Queued);
    assert_eq!(
        item.output_path.as_deref(),
        Some(format!("somepath/{TITLE}").as_str())
    );
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let fake = FakeDeluge::start().await;
    let item = single_item(&fake, downloading()).await;
    verify_identifiable(&item);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Downloading);
    assert_eq!(item.remaining_time, Some(Duration::from_secs_f64(60.5)));
}

#[tokio::test]
async fn failed_item_should_have_required_properties() {
    let fake = FakeDeluge::start().await;
    let item = single_item(&fake, failed()).await;
    verify_identifiable(&item);
    assert_eq!(item.status, DownloadItemStatus::Warning);
    assert_eq!(
        item.message.as_deref(),
        Some("Deluge is reporting an error")
    );
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let fake = FakeDeluge::start().await;
    let item = single_item(&fake, completed()).await;
    verify_identifiable(&item);
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO));
    assert_eq!(item.status, DownloadItemStatus::Completed);
    assert!(item.can_be_removed);
    assert!(item.can_move_files);
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let fake = FakeDeluge::start().await;
    let (torrent, hash) = torrent_file();
    Mock::given(method("GET"))
        .and(path("/file.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent.clone()))
        .mount(&fake.server)
        .await;
    fake.state.lock().unwrap().add_result = json!(hash.to_lowercase());

    let client = fake.client(|s| s.tv_category = Some("tv-sonarr".to_string()));
    let id = client
        .download(&release(&format!("{}/file.torrent", fake.server.uri())))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, hash);

    let add = fake.calls("core.add_torrent_file");
    assert_eq!(add.len(), 1);
    assert_eq!(add[0][0], json!(format!("{TITLE}.torrent")));
    use base64::Engine;
    assert_eq!(
        add[0][1],
        json!(base64::engine::general_purpose::STANDARD.encode(&torrent))
    );
    assert_eq!(
        add[0][2],
        json!({ "add_paused": false, "remove_at_ratio": false })
    );
    assert_eq!(
        fake.calls("label.set_torrent"),
        vec![json!([hash.to_lowercase(), "tv-sonarr"])]
    );
}

#[tokio::test]
async fn download_should_get_hash_from_magnet_url() {
    let fake = FakeDeluge::start().await;
    let client = fake.client(|_| {});

    let id = client
        .download(&release(MAGNET))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, MAGNET_HASH);
    let add = fake.calls("core.add_torrent_magnet");
    assert_eq!(add.len(), 1);
    assert_eq!(add[0][0], json!(MAGNET));
    // No category configured: no label call.
    assert!(fake.calls("label.set_torrent").is_empty());
}

#[tokio::test]
async fn download_applies_options_seed_ratio_and_queue_priority() {
    let fake = FakeDeluge::start().await;
    let client = fake.client(|s| {
        s.add_paused = true;
        s.download_directory = Some("/downloading".to_string());
        s.completed_directory = Some("/finished".to_string());
        s.recent_tv_priority = 1;
    });

    let mut rel = release(MAGNET);
    rel.is_recent = true;
    rel.seed_configuration = Some(TorrentSeedConfiguration {
        ratio: Some(2.5),
        seed_time: None,
    });
    client.download(&rel).await.unwrap().expect("download id");

    let add = fake.calls("core.add_torrent_magnet");
    assert_eq!(
        add[0][1],
        json!({
            "add_paused": true,
            "remove_at_ratio": false,
            "download_location": "/downloading",
            "move_completed_path": "/finished",
            "move_completed": true
        })
    );
    let hash = MAGNET_HASH.to_lowercase();
    assert_eq!(
        fake.calls("core.set_torrent_options"),
        vec![json!([[hash], { "stop_ratio": 2.5, "stop_at_ratio": 1 }])]
    );
    assert_eq!(fake.calls("core.queue_top"), vec![json!([[hash]])]);
}

async fn assert_status(base: fn() -> Value, state: &str, expected: DownloadItemStatus) {
    let fake = FakeDeluge::start().await;
    let item = single_item(&fake, with(base(), "state", json!(state))).await;
    assert_eq!(item.status, expected, "state {state}");
}

#[tokio::test]
async fn get_items_should_return_queued_item_as_download_item_status() {
    use DownloadItemStatus::*;
    for (state, expected) in [
        ("Paused", Paused),
        ("Checking", Downloading),
        ("Queued", Queued),
        ("Downloading", Downloading),
        ("Seeding", Downloading),
    ] {
        assert_status(queued, state, expected).await;
    }
}

#[tokio::test]
async fn get_items_should_return_downloading_item_as_download_item_status() {
    use DownloadItemStatus::*;
    for (state, expected) in [
        ("Paused", Paused),
        ("Checking", Downloading),
        ("Queued", Queued),
        ("Downloading", Downloading),
        ("Seeding", Downloading),
    ] {
        assert_status(downloading, state, expected).await;
    }
}

#[tokio::test]
async fn get_items_should_return_completed_item_as_download_item_status() {
    use DownloadItemStatus::*;
    for (state, expected) in [
        ("Paused", Completed),
        ("Checking", Downloading),
        ("Queued", Completed),
        ("Seeding", Completed),
    ] {
        assert_status(completed, state, expected).await;
    }
}

#[tokio::test]
async fn get_items_should_check_share_ratio_for_move_files_and_remove() {
    for (ratio, can_be_removed) in [(0.5, false), (1.01, true)] {
        let fake = FakeDeluge::start().await;
        let torrent = with(completed(), "ratio", json!(ratio));
        let item = single_item(&fake, torrent).await;
        assert_eq!(item.status, DownloadItemStatus::Completed);
        assert_eq!(item.can_move_files, can_be_removed, "ratio {ratio}");
        assert_eq!(item.can_be_removed, can_be_removed, "ratio {ratio}");
    }
}

#[tokio::test]
async fn get_items_should_ignore_items_without_hash() {
    let fake = FakeDeluge::start().await;
    fake.set_torrents(vec![with(downloading(), "hash", Value::Null), queued()]);

    let items = fake.client(|_| {}).get_items().await.unwrap();

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, DownloadItemStatus::Queued);
}

#[tokio::test]
async fn get_items_should_filter_by_label_when_category_set() {
    let fake = FakeDeluge::start().await;
    fake.set_torrents(vec![queued()]);

    let items = fake
        .client(|s| s.tv_category = Some("tv-sonarr".to_string()))
        .get_items()
        .await
        .unwrap();

    assert_eq!(items[0].category.as_deref(), Some("tv-sonarr"));
    let calls = fake.calls("web.update_ui");
    assert_eq!(calls[0][1], json!({ "label": "tv-sonarr" }));
    assert!(calls[0][0]
        .as_array()
        .unwrap()
        .contains(&json!("stop_at_ratio")));
}

#[tokio::test]
async fn should_return_status_with_outputdirs() {
    let fake = FakeDeluge::start().await;
    fake.state.lock().unwrap().config = json!({
        "download_location": "/Downloads/Downloading/deluge",
        "move_completed_path": "/Downloads/Finished/deluge",
        "move_completed": true
    });

    let status = fake.client(|_| {}).get_status().await.unwrap();

    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec!["/Downloads/Finished/deluge"]
    );
}

#[tokio::test]
async fn should_return_status_with_download_location_when_move_completed_disabled() {
    let fake = FakeDeluge::start().await;
    fake.state.lock().unwrap().config = json!({
        "download_location": "/Downloads/Downloading/deluge",
        "move_completed_path": "/Downloads/Finished/deluge",
        "move_completed": false
    });

    let status = fake.client(|_| {}).get_status().await.unwrap();

    assert_eq!(
        status.output_root_folders,
        vec!["/Downloads/Downloading/deluge"]
    );
}

#[tokio::test]
async fn should_return_status_with_outputdirs_for_directories_in_settings() {
    let fake = FakeDeluge::start().await;

    let status = fake
        .client(|s| {
            s.download_directory = Some("/D/Downloads/Downloading/deluge".to_string());
            s.completed_directory = Some("/D/Downloads/Finished/deluge".to_string());
        })
        .get_status()
        .await
        .unwrap();

    assert!(status.is_localhost);
    assert_eq!(
        status.output_root_folders,
        vec!["/D/Downloads/Finished/deluge"]
    );
}

#[tokio::test]
async fn should_attempt_deluge_reconnect_after_failure() {
    let fake = FakeDeluge::start().await;
    let client = fake.client(|_| {});
    let invalid = with(downloading(), "hash", Value::Null);

    fake.set_torrents(vec![invalid.clone()]);
    client.get_items().await.unwrap();
    assert_eq!(fake.calls("web.disconnect").len(), 1);

    client.get_items().await.unwrap();
    assert_eq!(fake.calls("web.disconnect").len(), 1);

    let valid = with(
        with(queued(), "hash", json!("VALID_HASH")),
        "name",
        json!("Valid Title"),
    );
    fake.set_torrents(vec![valid]);
    client.get_items().await.unwrap();

    fake.set_torrents(vec![invalid]);
    client.get_items().await.unwrap();
    assert_eq!(fake.calls("web.disconnect").len(), 2);
    // Reconnect connects to the 127.0.0.1 host again.
    assert_eq!(
        fake.calls("web.connect"),
        vec![json!(["def"]), json!(["def"])]
    );
}

#[tokio::test]
async fn should_reauthenticate_when_session_expires() {
    let fake = FakeDeluge::start().await;
    let client = fake.client(|_| {});
    fake.set_torrents(vec![queued()]);

    client.get_items().await.unwrap();
    assert_eq!(fake.state.lock().unwrap().logins, 1);

    // The Web UI forgets the session.
    fake.state.lock().unwrap().session = "expired".to_string();

    let items = client.get_items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(fake.state.lock().unwrap().logins, 2);
}

#[tokio::test]
async fn should_fail_with_auth_error_on_wrong_password() {
    let fake = FakeDeluge::start().await;
    let client = fake.client(|s| s.password = "wrong".to_string());

    let err = client.get_items().await.unwrap_err();
    assert!(matches!(err, sonarr_download::DownloadClientError::Auth(_)));
}

#[tokio::test]
async fn should_connect_daemon_after_login_when_disconnected() {
    let fake = FakeDeluge::start().await;
    fake.state.lock().unwrap().connected = false;
    fake.set_torrents(vec![queued()]);

    fake.client(|_| {}).get_items().await.unwrap();

    assert_eq!(fake.calls("web.get_hosts").len(), 1);
    assert_eq!(fake.calls("web.connect"), vec![json!(["def"])]);
}

#[tokio::test]
async fn remove_item_sends_lowercase_hash() {
    let fake = FakeDeluge::start().await;
    fake.set_torrents(vec![completed()]);
    let client = fake.client(|_| {});
    let item = client.get_items().await.unwrap().remove(0);

    client.remove_item(&item, true).await.unwrap();

    assert_eq!(
        fake.calls("core.remove_torrent"),
        vec![json!(["hash", true])]
    );
}

#[tokio::test]
async fn mark_item_as_imported_sets_post_import_label() {
    let fake = FakeDeluge::start().await;
    fake.set_torrents(vec![completed()]);
    let client = fake.client(|s| {
        s.tv_category = Some("tv-sonarr".to_string());
        s.tv_imported_category = Some("tv-imported".to_string());
    });
    let item = client.get_items().await.unwrap().remove(0);
    assert!(item.client_info.has_post_import_category);

    client.mark_item_as_imported(&item).await.unwrap();

    assert_eq!(
        fake.calls("label.set_torrent"),
        vec![json!(["hash", "tv-imported"])]
    );
}

#[tokio::test]
async fn test_should_pass_without_category() {
    let fake = FakeDeluge::start().await;
    fake.client(|_| {}).test().await.unwrap();
    assert_eq!(fake.calls("daemon.info").len(), 1);
}

#[tokio::test]
async fn test_should_fail_when_label_plugin_inactive() {
    let fake = FakeDeluge::start().await;
    let err = fake
        .client(|s| s.tv_category = Some("tv-sonarr".to_string()))
        .test()
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Label plugin not activated"));
}
