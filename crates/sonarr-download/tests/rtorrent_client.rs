//! Ported from upstream `RTorrentTests/RTorrentFixture.cs`, against a fake
//! rTorrent XML-RPC endpoint served by wiremock.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use regex::Regex;
use sha1::{Digest, Sha1};
use sonarr_download::rtorrent::{RTorrent, RTorrentSettings};
use sonarr_download::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadItemStatus,
    DownloadProtocol, RemoteRelease, SeedConfigProvider, TorrentSeedConfiguration,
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

#[derive(Debug, Clone, Default)]
struct Torrent {
    name: String,
    hash: String,
    path: String,
    label: String,
    size: i64,
    left: i64,
    down_rate: i64,
    ratio: i64,
    is_open: i64,
    is_active: i64,
    complete: i64,
    finished: i64,
}

#[derive(Default)]
struct State {
    calls: Vec<(String, Vec<String>)>,
    torrents: Vec<Torrent>,
    /// Name returned by `d.name` (`None` = fault).
    d_name: Option<String>,
    version: String,
}

struct FakeRTorrent {
    server: MockServer,
    state: Arc<Mutex<State>>,
}

fn param_regex() -> Regex {
    Regex::new(r"<value><(string|base64|int)>([^<]*)</(?:string|base64|int)></value>").unwrap()
}

fn params(body: &str) -> Vec<String> {
    param_regex()
        .captures_iter(body)
        .map(|c| {
            c[2].replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
        })
        .collect()
}

fn xml_response(value: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodResponse><params><param><value>{value}</value></param></params></methodResponse>"
    ))
}

fn xml_fault(code: i64, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(format!(
        "<?xml version=\"1.0\"?><methodResponse><fault><value><struct><member><name>faultCode</name><value><i4>{code}</i4></value></member><member><name>faultString</name><value><string>{message}</string></value></member></struct></value></fault></methodResponse>"
    ))
}

fn torrent_xml(t: &Torrent) -> String {
    let s = |v: &str| format!("<value><string>{v}</string></value>");
    let i = |v: i64| format!("<value><i8>{v}</i8></value>");
    format!(
        "<value><array><data>{}{}{}{}{}{}{}{}{}{}{}{}</data></array></value>",
        s(&t.name),
        s(&t.hash),
        s(&t.path),
        s(&t.label),
        i(t.size),
        i(t.left),
        i(t.down_rate),
        i(t.ratio),
        i(t.is_open),
        i(t.is_active),
        i(t.complete),
        i(t.finished)
    )
}

fn respond(state: &Arc<Mutex<State>>, req: &Request) -> ResponseTemplate {
    let body = String::from_utf8_lossy(&req.body).into_owned();
    let method_name = Regex::new(r"<methodName>([^<]*)</methodName>")
        .unwrap()
        .captures(&body)
        .map(|c| c[1].to_string())
        .unwrap();
    let args = params(&body);
    let mut state = state.lock().unwrap();
    state.calls.push((method_name.clone(), args.clone()));

    match method_name.as_str() {
        "system.client_version" => xml_response(&format!("<string>{}</string>", state.version)),
        "d.multicall2" => {
            let rows: String = state.torrents.iter().map(torrent_xml).collect();
            xml_response(&format!("<array><data>{rows}</data></array>"))
        }
        "load.start" | "load.normal" | "load.raw" | "load.raw_start" => xml_response("<i4>0</i4>"),
        "d.name" => match &state.d_name {
            Some(name) => xml_response(&format!("<string>{name}</string>")),
            None => xml_fault(-501, "Could not find info-hash."),
        },
        "d.custom1.set" => xml_response(&format!("<string>{}</string>", args[1])),
        "d.views.push_back_unique" | "d.erase" => xml_response("<i4>0</i4>"),
        _ => xml_fault(-506, &format!("Method '{method_name}' not defined")),
    }
}

impl FakeRTorrent {
    async fn start() -> Self {
        let server = MockServer::start().await;
        let state = Arc::new(Mutex::new(State {
            d_name: Some(TITLE.to_string()),
            version: "0.9.8".to_string(),
            ..State::default()
        }));
        let shared = state.clone();
        Mock::given(method("POST"))
            .and(path("/RPC2"))
            .respond_with(move |req: &Request| respond(&shared, req))
            .mount(&server)
            .await;
        Self { server, state }
    }

    fn settings(&self) -> RTorrentSettings {
        RTorrentSettings {
            host: "127.0.0.1".to_string(),
            port: self.server.address().port(),
            tv_category: None,
            ..RTorrentSettings::default()
        }
    }

    fn client_with(&self, configure: impl FnOnce(&mut RTorrentSettings)) -> RTorrent {
        let mut settings = self.settings();
        configure(&mut settings);
        RTorrent::new(settings)
            .unwrap()
            .with_add_verification(2, Duration::from_millis(1))
    }

    fn client(&self) -> RTorrent {
        self.client_with(|_| {})
    }

    fn set_torrents(&self, torrents: Vec<Torrent>) {
        self.state.lock().unwrap().torrents = torrents;
    }

    fn calls(&self, name: &str) -> Vec<Vec<String>> {
        self.state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(m, _)| m == name)
            .map(|(_, a)| a.clone())
            .collect()
    }
}

fn downloading() -> Torrent {
    Torrent {
        hash: "HASH".to_string(),
        complete: 0,
        is_open: 1,
        is_active: 1,
        name: TITLE.to_string(),
        size: 1000,
        left: 500,
        path: "somepath".to_string(),
        ..Torrent::default()
    }
}

fn completed() -> Torrent {
    Torrent {
        hash: "HASH".to_string(),
        complete: 1,
        name: TITLE.to_string(),
        size: 1000,
        left: 0,
        path: "somepath".to_string(),
        ..Torrent::default()
    }
}

fn release(download_url: &str) -> RemoteRelease {
    RemoteRelease {
        title: TITLE.to_string(),
        protocol: DownloadProtocol::Torrent,
        download_url: Some(download_url.to_string()),
        ..RemoteRelease::default()
    }
}

#[tokio::test]
async fn downloading_item_should_have_required_properties() {
    let fake = FakeRTorrent::start().await;
    fake.set_torrents(vec![downloading()]);

    let items = fake.client().get_items().await.unwrap();

    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.client_info.protocol, DownloadProtocol::Torrent);
    assert_eq!(item.client_info.type_name, "rTorrent");
    assert_eq!(item.download_id, "HASH");
    assert_eq!(item.title, TITLE);
    assert_ne!(item.remaining_size, 0);
    assert_eq!(item.status, DownloadItemStatus::Downloading);
    assert_eq!(item.output_path.as_deref(), Some("somepath"));
}

#[tokio::test]
async fn completed_download_should_have_required_properties() {
    let fake = FakeRTorrent::start().await;
    fake.set_torrents(vec![completed()]);

    let items = fake.client().get_items().await.unwrap();

    let item = &items[0];
    assert!(!item.download_id.is_empty());
    assert_eq!(item.remaining_size, 0);
    assert_eq!(item.remaining_time, Some(Duration::ZERO));
    assert_eq!(item.status, DownloadItemStatus::Completed);
    // No seed configuration known: not removable.
    assert!(!item.can_be_removed);
}

#[tokio::test]
async fn download_should_return_unique_id() {
    let fake = FakeRTorrent::start().await;
    let (torrent, hash) = torrent_file();
    Mock::given(method("GET"))
        .and(path("/file.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent.clone()))
        .mount(&fake.server)
        .await;

    let client = fake.client_with(|s| {
        s.tv_category = Some("tv-sonarr".to_string());
        s.tv_directory = Some("/downloads/tv".to_string());
        s.older_tv_priority = 3;
    });
    let id = client
        .download(&release(&format!("{}/file.torrent", fake.server.uri())))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, hash);
    let loads = fake.calls("load.raw_start");
    assert_eq!(
        loads,
        vec![vec![
            String::new(),
            base64::engine::general_purpose::STANDARD.encode(&torrent),
            "d.custom1.set=tv-sonarr".to_string(),
            "d.priority.set=3".to_string(),
            "d.directory.set=/downloads/tv".to_string(),
        ]]
    );
    assert_eq!(fake.calls("d.name"), vec![vec![hash]]);
}

#[tokio::test]
async fn download_magnet_uses_load_start_and_returns_hash() {
    let fake = FakeRTorrent::start().await;

    let id = fake
        .client()
        .download(&release(MAGNET))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, MAGNET_HASH);
    // Normal priority and no label / directory: no commands.
    assert_eq!(
        fake.calls("load.start"),
        vec![vec![String::new(), MAGNET.to_string()]]
    );
}

#[tokio::test]
async fn download_magnet_returns_hash_even_when_not_resolved() {
    let fake = FakeRTorrent::start().await;
    fake.state.lock().unwrap().d_name = Some(format!("{MAGNET_HASH}.meta"));

    let id = fake
        .client()
        .download(&release(MAGNET))
        .await
        .unwrap()
        .expect("download id");

    assert_eq!(id, MAGNET_HASH);
    assert_eq!(fake.calls("d.name").len(), 2);
}

#[tokio::test]
async fn download_torrent_fails_when_torrent_not_added() {
    let fake = FakeRTorrent::start().await;
    fake.state.lock().unwrap().d_name = None;
    let (torrent, _) = torrent_file();
    Mock::given(method("GET"))
        .and(path("/file.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(torrent))
        .mount(&fake.server)
        .await;

    let err = fake
        .client_with(|s| s.add_stopped = true)
        .download(&release(&format!("{}/file.torrent", fake.server.uri())))
        .await
        .unwrap_err();

    assert!(matches!(err, DownloadClientError::Rejected(_)));
    assert_eq!(fake.calls("load.raw").len(), 1);
}

#[tokio::test]
async fn get_items_filters_category_and_invalid_paths() {
    let fake = FakeRTorrent::start().await;
    let mut other = downloading();
    other.label = "movies".to_string();
    let mut ours = downloading();
    ours.label = "tv%2Dsonarr".to_string();
    ours.down_rate = 100;
    let mut relative = downloading();
    relative.label = "tv-sonarr".to_string();
    relative.path = "./relative".to_string();
    let mut empty = downloading();
    empty.label = "tv-sonarr".to_string();
    empty.path = String::new();
    fake.set_torrents(vec![other, ours, relative, empty]);

    let items = fake
        .client_with(|s| s.tv_category = Some("tv-sonarr".to_string()))
        .get_items()
        .await
        .unwrap();

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].category.as_deref(), Some("tv-sonarr"));
    assert_eq!(items[0].remaining_time, Some(Duration::from_secs(5)));
}

#[tokio::test]
async fn get_items_paused_when_inactive() {
    let fake = FakeRTorrent::start().await;
    let mut t = downloading();
    t.is_active = 0;
    fake.set_torrents(vec![t]);

    let items = fake.client().get_items().await.unwrap();

    assert_eq!(items[0].status, DownloadItemStatus::Paused);
}

struct FixedSeedConfig(TorrentSeedConfiguration);

#[async_trait::async_trait]
impl SeedConfigProvider for FixedSeedConfig {
    async fn get_seed_configuration(&self, info_hash: &str) -> Option<TorrentSeedConfiguration> {
        (info_hash == "HASH").then_some(self.0)
    }
}

#[tokio::test]
async fn get_items_uses_seed_configuration_for_removal() {
    let fake = FakeRTorrent::start().await;
    let now = chrono::Utc::now().timestamp();

    let cases = [
        // (ratio permille, finished seconds ago, seed config, can remove)
        (1500, 0, (Some(1.0), None), true),
        (500, 0, (Some(1.0), None), false),
        (500, 7200, (Some(1.0), Some(3600)), true),
        (500, 60, (Some(1.0), Some(3600)), false),
        (500, 7200, (None, Some(3600)), true),
    ];

    for (ratio, ago, (goal_ratio, goal_secs), expected) in cases {
        let mut t = completed();
        t.ratio = ratio;
        t.finished = now - ago;
        fake.set_torrents(vec![t]);

        let provider = Arc::new(FixedSeedConfig(TorrentSeedConfiguration {
            ratio: goal_ratio,
            seed_time: goal_secs.map(Duration::from_secs),
        }));
        let ports = ClientPorts {
            seed_config: Some(provider),
            ..Default::default()
        };
        let items = RTorrent::from_definition(
            DownloadClientDefinition::default(),
            fake.settings(),
            reqwest::Client::new(),
            ports,
        )
        .unwrap()
        .get_items()
        .await
        .unwrap();

        assert_eq!(items[0].can_be_removed, expected, "ratio {ratio} ago {ago}");
        assert_eq!(items[0].can_move_files, expected);
    }
}

#[tokio::test]
async fn mark_item_as_imported_sets_label_and_view() {
    let fake = FakeRTorrent::start().await;
    fake.set_torrents(vec![completed()]);
    let client = fake.client_with(|s| s.tv_imported_category = Some("tv-done".to_string()));
    let item = client.get_items().await.unwrap().remove(0);

    client.mark_item_as_imported(&item).await.unwrap();

    assert_eq!(
        fake.calls("d.custom1.set"),
        vec![vec!["hash".to_string(), "tv-done".to_string()]]
    );
    assert_eq!(
        fake.calls("d.views.push_back_unique"),
        vec![vec!["hash".to_string(), "sonarr_imported".to_string()]]
    );
}

#[tokio::test]
async fn remove_item_erases_torrent_and_deletes_data() {
    let fake = FakeRTorrent::start().await;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join(TITLE);
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("file.mkv"), b"x").unwrap();

    let item = sonarr_download::DownloadClientItem {
        download_id: "HASH".to_string(),
        title: TITLE.to_string(),
        output_path: Some(data.to_string_lossy().into_owned()),
        ..Default::default()
    };

    fake.client().remove_item(&item, true).await.unwrap();

    assert!(!data.exists());
    assert_eq!(fake.calls("d.erase"), vec![vec!["HASH".to_string()]]);
}

#[tokio::test]
async fn faults_are_reported_as_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(xml_fault(-501, "boom"))
        .mount(&server)
        .await;
    let client = RTorrent::new(RTorrentSettings {
        host: "127.0.0.1".to_string(),
        port: server.address().port(),
        ..RTorrentSettings::default()
    })
    .unwrap();

    let err = client.get_items().await.unwrap_err();

    assert!(err
        .to_string()
        .contains("rTorrent returned error code -501: boom"));
}

#[tokio::test]
async fn test_checks_version() {
    let fake = FakeRTorrent::start().await;
    fake.client().test().await.unwrap();

    fake.state.lock().unwrap().version = "0.8.9".to_string();
    let err = fake.client().test().await.unwrap_err();
    assert!(err.to_string().contains("at least 0.9.0"));
}

#[tokio::test]
async fn get_status_reports_localhost() {
    let fake = FakeRTorrent::start().await;
    let status = fake.client().get_status().await.unwrap();
    assert!(status.is_localhost);
    assert!(status.output_root_folders.is_empty());
}

#[tokio::test]
async fn answers_digest_auth_challenges() {
    let server = MockServer::start().await;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&seen);
    Mock::given(method("POST"))
        .and(path("/RPC2"))
        .respond_with(move |req: &Request| {
            let auth = req
                .headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();
            log.lock().unwrap().push(auth.clone());
            if auth.starts_with("Digest ") {
                xml_response("<string>0.9.8</string>")
            } else {
                ResponseTemplate::new(401).insert_header(
                    "WWW-Authenticate",
                    r#"Digest realm="rtorrent", qop="auth", nonce="abc123", opaque="xyz""#,
                )
            }
        })
        .mount(&server)
        .await;

    let client = RTorrent::new(RTorrentSettings {
        host: "127.0.0.1".to_string(),
        port: server.address().port(),
        username: Some("user".to_string()),
        password: Some("pass".to_string()),
        ..RTorrentSettings::default()
    })
    .unwrap();

    // The first call is answered with a challenge, then retried with Digest
    // credentials; later calls reuse the challenge with a new nonce count.
    let failures = client.validate().await;
    assert!(
        failures
            .iter()
            .all(|f| !f.message.contains("Unable to connect")),
        "{failures:?}"
    );

    let seen = seen.lock().unwrap().clone();
    assert!(seen[0].starts_with("Basic "), "{seen:?}");
    let digests: Vec<&String> = seen.iter().filter(|a| a.starts_with("Digest ")).collect();
    assert!(digests.len() >= 2, "{seen:?}");
    for (i, header) in digests.iter().enumerate() {
        assert!(header.contains(r#"username="user""#), "{header}");
        assert!(header.contains(r#"realm="rtorrent""#), "{header}");
        assert!(header.contains(r#"nonce="abc123""#), "{header}");
        assert!(header.contains(r#"uri="/RPC2""#), "{header}");
        assert!(header.contains(r#"opaque="xyz""#), "{header}");
        assert!(header.contains(&format!("nc={:08x}", i + 1)), "{header}");
        assert!(!header.contains("pass"), "{header}");
    }
    assert_eq!(seen.iter().filter(|a| a.starts_with("Basic ")).count(), 1);
}
