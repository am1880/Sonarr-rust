//! Wiring for the web UI and Forms authentication: where the UI bundle
//! lives, the session key, the `config.xml` store behind `config/host`,
//! and upstream's start-up user migration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sonarr_api::controllers::frontend::{FormsSessions, Frontend, HostConfigStore};
use sonarr_api::{ApiConfig, ApiError};
use sonarr_core::services::auth::{SessionCodec, UserService};
use sonarr_db::Database;

use crate::app::{api_config, BuildInfo};
use crate::config::{ConfigFile, Env};

/// Environment variable that overrides the UI folder (development).
pub const UI_FOLDER_ENV: &str = "SONARR_UI_FOLDER";

/// Upstream `GetUiFolder()` for release builds: `<startup folder>/UI`,
/// unless `SONARR_UI_FOLDER` is set.
pub fn ui_folder(env: &Env, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = env.get(UI_FOLDER_ENV).filter(|v| !v.trim().is_empty()) {
        return Some(PathBuf::from(dir.trim()));
    }
    exe.and_then(Path::parent).map(|dir| dir.join("UI"))
}

/// `config.xml` as the `config/host` store.
pub struct ConfigFileStore {
    file: Arc<Mutex<ConfigFile>>,
    build: BuildInfo,
}

impl ConfigFileStore {
    pub fn new(file: ConfigFile, build: BuildInfo) -> Self {
        Self {
            file: Arc::new(Mutex::new(file)),
            build,
        }
    }
}

fn lock(file: &Mutex<ConfigFile>) -> std::sync::MutexGuard<'_, ConfigFile> {
    match file.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

#[async_trait]
impl HostConfigStore for ConfigFileStore {
    async fn values(&self) -> Result<BTreeMap<String, String>, ApiError> {
        let file = lock(&self.file);
        Ok(file
            .config()
            .to_upstream_dictionary()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect())
    }

    async fn save(&self, values: BTreeMap<String, String>) -> Result<ApiConfig, ApiError> {
        let file = self.file.clone();
        let build = self.build.clone();
        tokio::task::spawn_blocking(move || {
            let mut file = lock(&file);
            let known = file.config().to_upstream_dictionary();
            // `SaveConfigDictionary` ignores names it does not know.
            let values: Vec<(String, String)> = values
                .into_iter()
                .filter(|(k, _)| known.iter().any(|(n, _)| n.eq_ignore_ascii_case(k)))
                .collect();
            file.save_values(values)
                .map_err(|e| ApiError::BadRequest(e.to_string()))?;
            Ok(api_config(file.config(), &build))
        })
        .await
        .map_err(|e| ApiError::Internal(format!("saving config.xml failed: {e}")))?
    }

    async fn reset_api_key(&self) -> Result<ApiConfig, ApiError> {
        let file = self.file.clone();
        let build = self.build.clone();
        tokio::task::spawn_blocking(move || {
            let mut file = lock(&file);
            file.reset_api_key()
                .map_err(|e| ApiError::Internal(format!("saving config.xml failed: {e}")))?;
            Ok(api_config(file.config(), &build))
        })
        .await
        .map_err(|e| ApiError::Internal(format!("saving config.xml failed: {e}")))?
    }
}

/// Builds the [`Frontend`] extension and the session validator.
pub async fn build(
    file: &ConfigFile,
    app_data: &Path,
    ui_folder: Option<PathBuf>,
    build: &BuildInfo,
) -> anyhow::Result<(Arc<Frontend>, Arc<FormsSessions>)> {
    let dir = app_data.to_path_buf();
    let codec = tokio::task::spawn_blocking(move || SessionCodec::load_or_create(&dir))
        .await
        .map_err(|e| anyhow::anyhow!("session key task failed: {e}"))?;
    let codec = match codec {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                target: "sonarr::Auth",
                "Unable to persist the session key ({e}); sessions will end on restart"
            );
            SessionCodec::random()?
        }
    };
    let sessions = Arc::new(FormsSessions::new(codec, &file.config().instance_name));
    let store = Arc::new(ConfigFileStore::new(file.clone(), build.clone()));
    match &ui_folder {
        Some(dir) if dir.join("index.html").is_file() => {
            tracing::info!(target: "sonarr::Bootstrap", "Serving the web UI from {}", dir.display());
        }
        Some(dir) => tracing::warn!(
            target: "sonarr::Bootstrap",
            "Web UI not found in {} (set {UI_FOLDER_ENV} to the built frontend); the API is still available",
            dir.display()
        ),
        None => {}
    }
    let frontend = Frontend::new(ui_folder)
        .with_sessions(sessions.clone())
        .with_host_config(store);
    Ok((Arc::new(frontend), sessions))
}

/// Upstream v4 `UserService.Handle(ApplicationStartedEvent)`: with no user
/// yet, a `Username` + `Password` pair left in `config.xml` by old versions
/// becomes the user. When Forms authentication is on and there is still no
/// user, `SONARR__AUTH__INITIALUSERNAME` / `INITIALPASSWORD` create one
/// (a generated password is never created or logged here).
pub async fn ensure_initial_user(file: &ConfigFile, db: &Database) {
    let users = UserService::new(db);
    match users.find_user().await {
        Ok(Some(_)) => return,
        Ok(None) => {}
        Err(e) => {
            tracing::error!(target: "sonarr::UserService", "Unable to read users: {e}");
            return;
        }
    }
    let doc = file.document();
    let legacy = match (doc.get("Username"), doc.get("Password")) {
        (Some(u), Some(p)) if !u.trim().is_empty() && !p.trim().is_empty() => {
            Some((u.to_string(), p.to_string()))
        }
        _ => None,
    };
    let config = file.config();
    let initial = config.initial_password.as_ref().map(|p| {
        let name = config
            .initial_username
            .clone()
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| "sonarr".to_string());
        (name, p.expose().to_string())
    });
    let forms = matches!(
        config.authentication_method,
        crate::config::AuthenticationType::Forms | crate::config::AuthenticationType::Basic
    );
    let (username, password, source) = match (legacy, initial) {
        (Some((u, p)), _) => (u, p, "config.xml"),
        (None, Some((u, p))) if forms => (u, p, "SONARR__AUTH__INITIALPASSWORD"),
        _ => {
            if forms {
                tracing::warn!(
                    target: "sonarr::Auth",
                    "Authentication is enabled but no user exists. Set SONARR__AUTH__INITIALUSERNAME \
                     and SONARR__AUTH__INITIALPASSWORD to create one, or set the authentication \
                     method to None temporarily and create a user under Settings: General"
                );
            }
            return;
        }
    };
    match users.add(&username, &password).await {
        Ok(_) => tracing::info!(
            target: "sonarr::Auth",
            "No user existed, created '{}' from {source}",
            username.to_lowercase()
        ),
        Err(e) => tracing::error!(target: "sonarr::Auth", "Failed to create the initial user: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_folder_resolution() {
        let env = Env::from_pairs([("SONARR_UI_FOLDER", "/dev/ui")]);
        assert_eq!(
            ui_folder(&env, Some(Path::new("/app/bin/sonarr"))),
            Some(PathBuf::from("/dev/ui"))
        );
        let env = Env::from_pairs::<&str, &str>([]);
        assert_eq!(
            ui_folder(&env, Some(Path::new("/app/bin/sonarr"))),
            Some(PathBuf::from("/app/bin/UI"))
        );
        assert_eq!(ui_folder(&env, None), None);
    }

    #[tokio::test]
    async fn store_round_trip_and_legacy_user() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.xml");
        std::fs::write(
            &path,
            "<Config><Port>8989</Port><Username>Admin</Username><Password>pw</Password></Config>",
        )
        .unwrap();
        let file = ConfigFile::load(&path, &Env::from_pairs::<&str, &str>([])).unwrap();
        let db = Database::open_in_memory(sonarr_db::DbKind::Main)
            .await
            .unwrap();
        ensure_initial_user(&file, &db).await;
        let users = UserService::new(&db);
        assert!(users
            .find_user_by_credentials("admin", "pw")
            .await
            .unwrap()
            .is_some());

        let store = ConfigFileStore::new(file, BuildInfo::current());
        let values = store.values().await.unwrap();
        assert_eq!(values.get("Port").map(String::as_str), Some("8989"));
        let mut changes = BTreeMap::new();
        changes.insert("Port".to_string(), "9000".to_string());
        changes.insert("InstanceName".to_string(), "Sonarr 4K".to_string());
        changes.insert("NotAKey".to_string(), "x".to_string());
        let cfg = store.save(changes).await.unwrap();
        assert_eq!(cfg.instance_name, "Sonarr 4K");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("<Port>9000</Port>"));
        assert!(text.contains("<InstanceName>Sonarr 4K</InstanceName>"));
    }

    /// `PUT /api/v3/config/host/1` through the real router writes
    /// `config.xml`, and `GET` reads it back.
    #[tokio::test]
    async fn host_config_round_trip_through_the_router() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.xml");
        let file = ConfigFile::load(&path, &Env::from_pairs::<&str, &str>([])).unwrap();
        let key = file.config().api_key.expose().to_string();
        let build = BuildInfo::current();
        let db = Database::open_in_memory(sonarr_db::DbKind::Main)
            .await
            .unwrap();
        let core =
            sonarr_core::app::AppContext::new(db.clone(), None, dir.path(), reqwest::Client::new());
        let (frontend, sessions) = build_frontend(&file, dir.path(), &build).await;
        let state = sonarr_api::AppState::new(api_config(file.config(), &build))
            .with_ui_sessions(sessions)
            .with_core(core);
        let app = sonarr_api::router(state).layer(axum::Extension(frontend));

        let call = |method: &str, body: Option<String>| {
            let b = Request::builder()
                .method(method)
                .uri(if method == "GET" {
                    "/api/v3/config/host"
                } else {
                    "/api/v3/config/host/1"
                })
                .header("X-Api-Key", key.as_str());
            match body {
                Some(b2) => b
                    .header("Content-Type", "application/json")
                    .body(Body::from(b2))
                    .unwrap(),
                None => b.body(Body::empty()).unwrap(),
            }
        };
        let res = app.clone().oneshot(call("GET", None)).await.unwrap();
        assert_eq!(res.status(), 200);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["authenticationMethod"], "none");
        assert_eq!(v["port"], 8989);
        v["authenticationMethod"] = "forms".into();
        v["username"] = "Admin".into();
        v["password"] = "pw123456".into();
        v["passwordConfirmation"] = "pw123456".into();
        v["port"] = 9090.into();
        v["instanceName"] = "Sonarr TV".into();
        let res = app
            .clone()
            .oneshot(call("PUT", Some(v.to_string())))
            .await
            .unwrap();
        assert_eq!(res.status(), 202);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("<AuthenticationMethod>Forms</AuthenticationMethod>"));
        assert!(text.contains("<Port>9090</Port>"));
        assert!(text.contains("<InstanceName>Sonarr TV</InstanceName>"));
        assert!(text.contains(&format!("<ApiKey>{key}</ApiKey>")));
        assert!(
            !text.contains("pw123456"),
            "the password is not in config.xml"
        );
        assert!(UserService::new(&db)
            .find_user_by_credentials("admin", "pw123456")
            .await
            .unwrap()
            .is_some());

        let res = app.oneshot(call("GET", None)).await.unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["port"], 9090);
        assert_eq!(v["password"], "********");
    }

    /// `ResetApiKey` (General settings → Reset API key): a new key in
    /// `config.xml` that the API accepts at once; the old one stops working.
    #[tokio::test]
    async fn reset_api_key_command_applies_a_new_key() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.xml");
        let file = ConfigFile::load(&path, &Env::from_pairs::<&str, &str>([])).unwrap();
        let old = file.config().api_key.expose().to_string();
        let build_info = BuildInfo::current();
        let (frontend, _) = build_frontend(&file, dir.path(), &build_info).await;
        let state = sonarr_api::AppState::new(api_config(file.config(), &build_info));
        let store = frontend.host_config().cloned().unwrap();
        sonarr_api::controllers::maintenance::reset_api_key(&state, store.as_ref())
            .await
            .unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let new = text
            .split("<ApiKey>")
            .nth(1)
            .and_then(|t| t.split("</ApiKey>").next())
            .unwrap()
            .to_string();
        assert_ne!(new, old);
        assert_eq!(new.len(), 32);
        assert_eq!(state.config().api_key, new);
        let app = sonarr_api::router(state);
        let status = |key: String| {
            let app = app.clone();
            async move {
                app.oneshot(
                    Request::get("/api/v3/system/status")
                        .header("X-Api-Key", key)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
            }
        };
        assert_eq!(status(old).await, 401);
        assert_ne!(status(new).await, 401);
    }

    async fn build_frontend(
        file: &ConfigFile,
        dir: &Path,
        build_info: &BuildInfo,
    ) -> (Arc<Frontend>, Arc<FormsSessions>) {
        build(file, dir, None, build_info).await.unwrap()
    }
}
