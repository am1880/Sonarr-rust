//! Service handles the HTTP layer calls into. The binary wires real
//! implementations (backed by `sonarr-core` / `sonarr-db`); the simple
//! implementations here serve tests and defaults.
//!
//! Traits return plain service-level types (not wire DTOs); controllers map
//! them to resources.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};

use crate::resources::{DatabaseType, HealthCheckResult, RuntimeMode, UpdateMechanism};

/// Error from a service call; mapped to a 500 [`crate::ApiError`] unless
/// the service returns a more specific `ApiError` itself.
pub type ServiceError = crate::error::ApiError;

/// Runtime / platform / database facts for `GET /api/v3/system/status`
/// (upstream `IAppFolderInfo`, `IRuntimeInfo`, `IOsInfo`, `IPlatformInfo`,
/// `IMainDatabase`, `IDeploymentInfoProvider`). Settings that come from
/// `config.xml` (instance name, branch, URL base, auth) are taken from
/// [`crate::ApiConfig`] instead.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemInfo {
    pub app_name: String,
    pub startup_path: String,
    pub app_data: String,
    pub os_name: String,
    pub os_version: String,
    pub is_admin: bool,
    pub is_user_interactive: bool,
    pub is_linux: bool,
    pub is_osx: bool,
    pub is_windows: bool,
    pub is_docker: bool,
    pub is_containerized: bool,
    pub mode: RuntimeMode,
    pub runtime_name: String,
    pub runtime_version: String,
    pub start_time: DateTime<Utc>,
    pub database_type: DatabaseType,
    /// SQLite version string, e.g. `3.45.1`.
    pub database_version: Option<String>,
    /// Latest applied migration (`VersionInfo`).
    pub migration_version: i32,
    pub package_version: Option<String>,
    pub package_author: Option<String>,
    pub package_update_mechanism: UpdateMechanism,
    pub package_update_mechanism_message: Option<String>,
}

impl Default for SystemInfo {
    fn default() -> Self {
        Self {
            app_name: "Sonarr".to_string(),
            startup_path: String::new(),
            app_data: String::new(),
            os_name: std::env::consts::OS.to_string(),
            os_version: String::new(),
            is_admin: false,
            is_user_interactive: false,
            is_linux: cfg!(target_os = "linux"),
            is_osx: cfg!(target_os = "macos"),
            is_windows: cfg!(target_os = "windows"),
            is_docker: false,
            is_containerized: false,
            mode: RuntimeMode::Console,
            runtime_name: "Rust".to_string(),
            runtime_version: String::new(),
            start_time: Utc::now(),
            database_type: DatabaseType::SQLite,
            database_version: None,
            migration_version: 0,
            package_version: None,
            package_author: None,
            package_update_mechanism: UpdateMechanism::BuiltIn,
            package_update_mechanism_message: None,
        }
    }
}

/// Supplies [`SystemInfo`] and the `/ping` database check.
#[async_trait]
pub trait SystemInfoProvider: Send + Sync {
    /// Current runtime facts.
    async fn system_info(&self) -> Result<SystemInfo, ServiceError>;

    /// Upstream `PingController` reads the `Config` table (cached for 5 s);
    /// an error makes `/ping` answer 500 `{"status":"Error"}`.
    async fn ping(&self) -> Result<(), ServiceError> {
        Ok(())
    }
}

/// A [`SystemInfoProvider`] returning a fixed value.
#[derive(Debug, Clone, Default)]
pub struct StaticSystemInfo(pub SystemInfo);

#[async_trait]
impl SystemInfoProvider for StaticSystemInfo {
    async fn system_info(&self) -> Result<SystemInfo, ServiceError> {
        Ok(self.0.clone())
    }
}

/// One health check result (upstream `HealthCheck`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCheck {
    /// Name of the check class, e.g. `IndexerStatusCheck`.
    pub source: String,
    pub kind: HealthCheckResult,
    pub message: String,
    /// Full wiki URL (`WikiUrl.FullUri`).
    pub wiki_url: Option<String>,
}

/// Current health check results (`IHealthCheckService.Results()`).
#[async_trait]
pub trait HealthProvider: Send + Sync {
    async fn health_checks(&self) -> Result<Vec<HealthCheck>, ServiceError>;
}

/// An in-memory [`HealthProvider`]; empty by default.
#[derive(Debug, Default)]
pub struct InMemoryHealth {
    checks: RwLock<Vec<HealthCheck>>,
}

impl InMemoryHealth {
    /// Replaces the stored results.
    pub fn set(&self, checks: Vec<HealthCheck>) {
        match self.checks.write() {
            Ok(mut guard) => *guard = checks,
            Err(poisoned) => *poisoned.into_inner() = checks,
        }
    }
}

#[async_trait]
impl HealthProvider for InMemoryHealth {
    async fn health_checks(&self) -> Result<Vec<HealthCheck>, ServiceError> {
        Ok(match self.checks.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        })
    }
}

/// UI translations (`ILocalizationService`).
#[async_trait]
pub trait LocalizationProvider: Send + Sync {
    /// The merged dictionary for the configured UI language.
    async fn strings(&self) -> Result<BTreeMap<String, String>, ServiceError>;

    /// The configured UI language's identifier, e.g. `en`.
    async fn language_identifier(&self) -> Result<String, ServiceError>;
}

/// Upstream's English UI strings (`Localization/Core/en.json`).
pub const ENGLISH_STRINGS_JSON: &str = include_str!("../assets/localization/en.json");

/// A [`LocalizationProvider`] serving upstream's English strings.
#[derive(Debug, Clone)]
pub struct EnglishLocalization {
    strings: Arc<BTreeMap<String, String>>,
}

impl EnglishLocalization {
    pub fn new() -> Self {
        let strings: BTreeMap<String, String> = serde_json::from_str(ENGLISH_STRINGS_JSON)
            .unwrap_or_else(|e| {
                tracing::error!("bundled en.json is invalid: {e}");
                BTreeMap::new()
            });
        Self {
            strings: Arc::new(strings),
        }
    }
}

impl Default for EnglishLocalization {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl LocalizationProvider for EnglishLocalization {
    async fn strings(&self) -> Result<BTreeMap<String, String>, ServiceError> {
        Ok((*self.strings).clone())
    }

    async fn language_identifier(&self) -> Result<String, ServiceError> {
        Ok("en".to_string())
    }
}

/// Validates UI sessions for Forms authentication (upstream's
/// `{instanceName}Auth` cookie).
///
/// The binary installs
/// [`FormsSessions`](crate::controllers::frontend::FormsSessions), which
/// `POST /login` issues cookies for. The default [`NoUiSessions`] accepts
/// no session, so with Forms auth the UI is then only reachable through the
/// local-address bypass.
pub trait UiSessionValidator: Send + Sync {
    /// Whether the request carries a valid, unexpired UI session.
    fn is_authenticated(&self, headers: &HeaderMap) -> bool;
}

/// A [`UiSessionValidator`] that accepts nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoUiSessions;

impl UiSessionValidator for NoUiSessions {
    fn is_authenticated(&self, _headers: &HeaderMap) -> bool {
        false
    }
}
