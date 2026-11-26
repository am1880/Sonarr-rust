//! Shared harness for the Transmission and Vuze fixtures (upstream
//! `TransmissionFixtureBase.cs`): a fake Transmission RPC endpoint served by
//! wiremock.

#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};
use sonarr_download::transmission::{Transmission, TransmissionSettings, Vuze};
use sonarr_download::{
    DownloadClient, DownloadClientItem, DownloadProtocol, ReleaseSeriesInfo, RemoteRelease,
    ValidationFailure,
};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub const TITLE: &str = "Droned.S01E01.Pilot.1080p.WEB-DL-DRONE";
pub const TORRENT_PATH: &str = "/Droned.S01E01.Pilot.1080p.WEB-DL-DRONE.ext";
pub const TORRENT_FILE: &[u8] = include_bytes!("../fixtures/transmission/Droned.S01E01.torrent");
pub const TORRENT_HASH: &str = "F0842BD3BAE6409694E5B61534DB9BF57F8666FE";
pub const MAGNET: &str = "magnet:?xt=urn:btih:ZPBPA2P6ROZPKRHK44D5OW6NHXU5Z6KR&tr=udp";
pub const MAGNET_HASH: &str = "CBC2F069FE8BB2F544EAE707D75BCD3DE9DCF951";
const SESSION_ID: &str = "fake-session-id";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Transmission,
    Vuze,
}

#[derive(Debug, Clone)]
pub struct Rpc {
    pub method: String,
    pub arguments: Value,
    pub authorization: Option<String>,
}

pub struct State {
    pub config: Map<String, Value>,
    pub torrents: Vec<Value>,
    pub on_add: Option<Vec<Value>>,
    pub rpcs: Vec<Rpc>,
    pub handshakes: usize,
    /// The session id the server currently accepts.
    pub session_id: String,
}

#[derive(Clone)]
pub struct FakeTransmission(pub Arc<Mutex<State>>);

impl Respond for FakeTransmission {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut s = self.0.lock().unwrap();
        let path = request.url.path();

        if path == TORRENT_PATH {
            return ResponseTemplate::new(200).set_body_bytes(TORRENT_FILE.to_vec());
        }
        if path != "/transmission/rpc" {
            return ResponseTemplate::new(404);
        }

        let session = request
            .headers
            .get("x-transmission-session-id")
            .and_then(|v| v.to_str().ok());
        if session != Some(s.session_id.as_str()) {
            s.handshakes += 1;
            return ResponseTemplate::new(409)
                .insert_header("X-Transmission-Session-Id", s.session_id.as_str());
        }

        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let method = body["method"].as_str().unwrap_or_default().to_string();
        let arguments = body.get("arguments").cloned().unwrap_or(Value::Null);
        s.rpcs.push(Rpc {
            method: method.clone(),
            arguments: arguments.clone(),
            authorization: request
                .headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string),
        });

        let result = match method.as_str() {
            "session-get" => Value::Object(s.config.clone()),
            "torrent-get" => {
                let torrents: Vec<Value> = match arguments["ids"].as_array() {
                    Some(ids) => s
                        .torrents
                        .iter()
                        .filter(|t| {
                            ids.iter().any(|id| {
                                id.as_str().map(str::to_lowercase)
                                    == t["hashString"].as_str().map(str::to_lowercase)
                            })
                        })
                        .cloned()
                        .collect(),
                    None => s.torrents.clone(),
                };
                json!({ "torrents": torrents })
            }
            "torrent-add" => {
                if let Some(torrents) = s.on_add.clone() {
                    s.torrents = torrents;
                }
                json!({ "torrent-added": { "hashString": "x" } })
            }
            _ => json!({}),
        };
        ResponseTemplate::new(200)
            .set_body_json(json!({ "result": "success", "arguments": result }))
    }
}

pub struct Fixture {
    pub kind: Kind,
    pub server: MockServer,
    pub fake: FakeTransmission,
    pub settings: TransmissionSettings,
}

pub fn torrent(status: i64, is_finished: bool, total: i64, left: i64) -> Value {
    json!({
        "hashString": "HASH",
        "isFinished": is_finished,
        "status": status,
        "name": TITLE,
        "totalSize": total,
        "leftUntilDone": left,
        "downloadDir": "somepath",
        "eta": 0,
    })
}

pub fn queued() -> Value {
    torrent(3, false, 1000, 1000)
}

pub fn downloading() -> Value {
    torrent(4, false, 1000, 100)
}

pub fn failed() -> Value {
    let mut t = torrent(0, false, 1000, 100);
    t["errorString"] = json!("Error");
    t
}

/// Upstream `_completed`; Vuze never sets `isFinished`.
pub fn completed(kind: Kind) -> Value {
    let mut t = torrent(6, kind == Kind::Transmission, 1000, 0);
    t["downloadedEver"] = json!(1000);
    t["uploadedEver"] = json!(900);
    t
}

pub fn magnet() -> Value {
    torrent(4, false, 0, 100)
}

/// Upstream `PrepareClientToReturnCompletedItem`.
#[derive(Clone, Copy)]
pub struct CompletedOpts {
    pub stopped: bool,
    pub ratio: f64,
    /// Minutes.
    pub seeding_time: i64,
    pub ratio_limit: Option<f64>,
    pub idle_limit: Option<i64>,
}

impl Default for CompletedOpts {
    fn default() -> Self {
        Self {
            stopped: false,
            ratio: 0.9,
            seeding_time: 60,
            ratio_limit: None,
            idle_limit: None,
        }
    }
}

impl Fixture {
    pub async fn new(kind: Kind) -> Self {
        let server = MockServer::start().await;
        let mut config = Map::new();
        config.insert(
            "download-dir".into(),
            json!("C:/Downloads/Finished/transmission"),
        );
        config.insert("incomplete-dir".into(), Value::Null);
        config.insert("incomplete-dir-enabled".into(), json!(false));
        config.insert("version".into(), json!("4.0.6"));
        config.insert("rpc-version".into(), json!(17));
        let fake = FakeTransmission(Arc::new(Mutex::new(State {
            config,
            torrents: Vec::new(),
            on_add: None,
            rpcs: Vec::new(),
            handshakes: 0,
            session_id: SESSION_ID.to_string(),
        })));
        Mock::given(any())
            .respond_with(fake.clone())
            .mount(&server)
            .await;

        let settings = TransmissionSettings {
            host: "127.0.0.1".to_string(),
            port: server.address().port(),
            username: Some("admin".to_string()),
            password: Some("pass".to_string()),
            tv_category: Some(String::new()),
            ..Default::default()
        };
        Self {
            kind,
            server,
            fake,
            settings,
        }
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.fake.0.lock().unwrap()
    }

    pub fn subject(&self) -> Box<dyn DownloadClient> {
        match self.kind {
            Kind::Transmission => Box::new(Transmission::new(self.settings.clone()).unwrap()),
            Kind::Vuze => Box::new(Vuze::new(self.settings.clone()).unwrap()),
        }
    }

    pub async fn validate(&self) -> Vec<ValidationFailure> {
        match self.kind {
            Kind::Transmission => {
                Transmission::new(self.settings.clone())
                    .unwrap()
                    .validate()
                    .await
            }
            Kind::Vuze => Vuze::new(self.settings.clone()).unwrap().validate().await,
        }
    }

    pub async fn is_valid(&self) -> bool {
        self.validate().await.iter().all(|f| f.is_warning)
    }

    pub fn given_client_version(&self, version: &str) {
        self.state().config.insert("version".into(), json!(version));
    }

    pub fn given_protocol_version(&self, version: &str) {
        self.state()
            .config
            .insert("rpc-version".into(), json!(version));
    }

    pub fn given_tv_category(&mut self) {
        self.settings.tv_category = Some("sonarr".to_string());
    }

    pub fn given_tv_directory(&mut self) {
        self.settings.tv_directory = Some("C:/Downloads/Finished/sonarr".to_string());
    }

    pub fn given_torrents(&self, torrents: Vec<Value>) {
        self.state().torrents = torrents;
    }

    pub fn given_successful_download(&self) {
        self.state().on_add = Some(vec![queued()]);
    }

    pub fn prepare_completed(&self, o: CompletedOpts) {
        let mut t = completed(self.kind);
        if o.stopped {
            t["status"] = json!(0);
        }
        t["uploadedEver"] = json!((1000.0 * o.ratio) as i64);
        t["secondsSeeding"] = json!(o.seeding_time * 60);
        if let Some(limit) = o.ratio_limit {
            t["seedRatioMode"] = json!(1);
            t["seedRatioLimit"] = json!(limit);
        }
        if let Some(limit) = o.idle_limit {
            t["seedIdleMode"] = json!(1);
            t["seedIdleLimit"] = json!(limit);
        }
        self.given_torrents(vec![t]);
    }

    /// Upstream `GivenGlobalSeedLimits`.
    pub fn given_global_seed_limits(&self, ratio_limit: Option<f64>, idle_limit: Option<i64>) {
        let mut s = self.state();
        s.config
            .insert("seedRatioLimited".into(), json!(ratio_limit.is_some()));
        if let Some(r) = ratio_limit {
            s.config.insert("seedRatioLimit".into(), json!(r));
        }
        s.config.insert(
            "idle-seeding-limit-enabled".into(),
            json!(idle_limit.is_some()),
        );
        if let Some(i) = idle_limit {
            s.config.insert("idle-seeding-limit".into(), json!(i));
        }
    }

    pub fn release(&self) -> RemoteRelease {
        RemoteRelease {
            title: TITLE.to_string(),
            protocol: DownloadProtocol::Torrent,
            download_url: Some(format!("{}{TORRENT_PATH}", self.server.uri())),
            series: Some(ReleaseSeriesInfo::default()),
            ..Default::default()
        }
    }

    pub fn rpcs(&self, method: &str) -> Vec<Rpc> {
        self.state()
            .rpcs
            .iter()
            .filter(|r| r.method == method)
            .cloned()
            .collect()
    }

    /// The single `torrent-add` call's `download-dir` (None when not sent).
    pub fn added_download_dir(&self) -> Option<String> {
        let adds = self.rpcs("torrent-add");
        assert_eq!(adds.len(), 1, "expected exactly one torrent-add");
        adds[0].arguments["download-dir"]
            .as_str()
            .map(str::to_string)
    }

    pub async fn items(&self) -> Vec<DownloadClientItem> {
        self.subject().get_items().await.unwrap()
    }

    pub async fn single_item(&self) -> DownloadClientItem {
        let mut items = self.items().await;
        assert_eq!(items.len(), 1);
        items.remove(0)
    }
}
