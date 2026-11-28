//! Shared helpers for the `api_frontend_*` router tests.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::{Extension, Router};
use sonarr_api::controllers::frontend::{FormsSessions, Frontend, HostConfigStore};
use sonarr_api::resources::AuthenticationType;
use sonarr_api::{ApiConfig, ApiError, AppState};
use sonarr_core::services::auth::SessionCodec;
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

pub const KEY: &str = "0123456789abcdef0123456789abcdef";

pub fn config() -> ApiConfig {
    ApiConfig {
        api_key: KEY.into(),
        version: "4.0.15.2941".into(),
        ..Default::default()
    }
}

/// A fake UI bundle like the webpack output.
pub fn write_ui(dir: &Path) {
    let w = |rel: &str, text: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    w(
        "index.html",
        r#"<html><head><link rel="manifest" href="/Content/manifest.json"/><link rel="shortcut icon" href="/favicon.ico" data-no-hash/><script>window.Sonarr = { urlBase: '__URL_BASE__' };</script><script src="/index-abc.js" data-no-hash></script><link href="/Content/styles.css" rel="stylesheet"></head><body></body></html>"#,
    );
    w(
        "login.html",
        r#"<html><head><link href="/Content/styles.css" rel="stylesheet"></head><body data-theme="_THEME_"><img src="/Content/Images/logo.svg"/><form method="POST"></form></body></html>"#,
    );
    w("index-abc.js", "console.log('app');");
    w("Content/styles.css", "body{}");
    w("Content/Images/logo.svg", "<svg/>");
    w("Content/Images/Icons/favicon.ico", "ico");
    w("Content/Images/Icons/favicon-debug.ico", "debug-ico");
    w("Content/robots.txt", "User-agent: *\nDisallow: /");
    w(
        "Content/manifest.json",
        r#"{"name":"__INSTANCE_NAME__","start_url":"__URL_BASE__/"}"#,
    );
    w(
        "Content/browserconfig.xml",
        r#"<browserconfig src="__URL_BASE__/x.png"/>"#,
    );
}

/// An in-memory `config.xml` store.
#[derive(Default)]
pub struct MemoryStore {
    pub values: Mutex<BTreeMap<String, String>>,
    pub base: ApiConfig,
}

impl MemoryStore {
    pub fn new(base: ApiConfig) -> Self {
        let mut v = BTreeMap::new();
        for (k, val) in [
            ("BindAddress", "*"),
            ("Port", "8989"),
            ("SslPort", "9898"),
            ("EnableSsl", "False"),
            ("LaunchBrowser", "True"),
            ("ApiKey", KEY),
            ("AuthenticationMethod", "None"),
            ("AuthenticationRequired", "Enabled"),
            ("AllowedHosts", ""),
            ("AnalyticsEnabled", "True"),
            ("LogLevel", "info"),
            ("LogSizeLimit", "1"),
            ("ConsoleLogLevel", ""),
            ("Branch", "main"),
            ("SslCertPath", ""),
            ("SslCertPassword", ""),
            ("UrlBase", ""),
            ("TrustedNetworks", ""),
            ("InstanceName", "Sonarr"),
            ("UpdateAutomatically", "False"),
            ("UpdateMechanism", "Docker"),
            ("UpdateScriptPath", ""),
            ("TrustCgnatIpAddresses", "False"),
            ("Theme", "auto"),
        ] {
            v.insert(k.to_string(), val.to_string());
        }
        Self {
            values: Mutex::new(v),
            base,
        }
    }
}

#[async_trait]
impl HostConfigStore for MemoryStore {
    async fn values(&self) -> Result<BTreeMap<String, String>, ApiError> {
        Ok(self.values.lock().unwrap().clone())
    }

    async fn save(&self, values: BTreeMap<String, String>) -> Result<ApiConfig, ApiError> {
        let mut v = self.values.lock().unwrap();
        for (k, val) in values {
            if k != "ApiKey" && v.contains_key(&k) {
                v.insert(k, val);
            }
        }
        let mut c = self.base.clone();
        c.authentication_method = match v["AuthenticationMethod"].as_str() {
            "Forms" => AuthenticationType::Forms,
            "External" => AuthenticationType::External,
            "Basic" => AuthenticationType::Basic,
            _ => AuthenticationType::None,
        };
        c.instance_name = v["InstanceName"].clone();
        c.theme = v["Theme"].clone();
        Ok(c)
    }
}

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
    pub db: Database,
    pub sessions: Arc<FormsSessions>,
    pub store: Arc<MemoryStore>,
    pub _dir: tempfile::TempDir,
}

/// A router with the UI bundle (unless `ui` is false), sessions, an
/// in-memory database and an in-memory host config store.
pub async fn app(config: ApiConfig, ui: bool) -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let ui_dir = dir.path().join("UI");
    if ui {
        write_ui(&ui_dir);
    }
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let core =
        sonarr_core::app::AppContext::new(db.clone(), None, dir.path(), reqwest::Client::new());
    let sessions = Arc::new(FormsSessions::new(
        SessionCodec::random().unwrap(),
        &config.instance_name,
    ));
    let store = Arc::new(MemoryStore::new(config.clone()));
    let frontend = Frontend::new(Some(ui_dir))
        .with_sessions(sessions.clone())
        .with_host_config(store.clone());
    let state = AppState::new(config)
        .with_ui_sessions(sessions.clone())
        .with_core(core);
    let router = sonarr_api::router(state.clone()).layer(Extension(Arc::new(frontend)));
    TestApp {
        router,
        state,
        db,
        sessions,
        store,
        _dir: dir,
    }
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text()))
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    pub fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all("set-cookie")
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect()
    }
}

pub async fn send(router: &Router, req: Request<Body>) -> Reply {
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

pub fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}
