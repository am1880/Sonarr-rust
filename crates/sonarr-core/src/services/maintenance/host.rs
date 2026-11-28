//! What maintenance needs to know about the host process that lives
//! outside the database: the `config.xml` settings, the folders, whether we
//! run in a container, the version, and the instance name.
//!
//! The binary provides them: [`install`] stores a [`HostIdentity`] in the
//! context and a [`HostSettingsSource`] for the health checks.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::app::AppContext;

/// The `config.xml` settings and host facts the health checks read.
/// Contains the API key and the OIDC client secret: never log it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HostSettings {
    pub api_key: String,
    pub allowed_hosts: String,
    /// Upstream enum name: `None`, `Basic`, `Forms`, `External`, `Oidc`.
    pub authentication_method: String,
    /// Upstream enum name: `Enabled`, `DisabledForLocalAddresses`, ...
    pub authentication_required: String,
    /// `SONARR__AUTH__RESETTOKEN`, when set.
    pub reset_token: Option<String>,
    pub oidc_authority: String,
    pub oidc_client_id: String,
    pub oidc_client_secret: String,
    pub oidc_user_identifier: String,
    pub oidc_scopes: String,
    pub update_automatically: bool,
    /// Upstream enum name: `BuiltIn`, `Script`, `External`, `Apt`, `Docker`.
    pub update_mechanism: String,
    /// Folder of the executable (upstream `AppFolderInfo.StartUpFolder`).
    pub startup_folder: PathBuf,
    /// Data folder (upstream `AppFolderInfo.AppDataFolder`).
    pub app_data: PathBuf,
    pub is_docker: bool,
    /// Upstream `OsInfo.Name`.
    pub os_name: String,
    /// `package_info`'s `PackageGlobalMessage`.
    pub package_global_message: Option<String>,
    pub user_name: String,
}

impl std::fmt::Debug for HostSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostSettings")
            .field("app_data", &self.app_data)
            .field("is_docker", &self.is_docker)
            .finish_non_exhaustive()
    }
}

/// Supplies [`HostSettings`] (read per check run, so `config.xml` changes
/// are seen). `None` skips the checks that need them.
#[async_trait]
pub trait HostSettingsSource: Send + Sync {
    async fn settings(&self) -> Option<HostSettings>;
}

/// No host settings: the `config.xml` checks report ok.
pub struct NoHostSettings;

#[async_trait]
impl HostSettingsSource for NoHostSettings {
    async fn settings(&self) -> Option<HostSettings> {
        None
    }
}

/// Fixed host settings (tests).
pub struct StaticHostSettings(pub HostSettings);

#[async_trait]
impl HostSettingsSource for StaticHostSettings {
    async fn settings(&self) -> Option<HostSettings> {
        Some(self.0.clone())
    }
}

/// The running application's identity.
#[derive(Debug, Clone)]
pub struct HostIdentity {
    /// `InstanceName` from `config.xml` (notifications use it).
    pub instance_name: String,
    /// `UrlBase` from `config.xml` (`""` or `"/sonarr"`): notifications
    /// that carry local media cover URLs prefix it.
    pub url_base: String,
    /// Reported version (`BuildInfo.Version`), used in backup names.
    pub version: String,
    pub build_time: DateTime<Utc>,
    pub is_docker: bool,
}

impl Default for HostIdentity {
    fn default() -> Self {
        Self {
            instance_name: "Sonarr".into(),
            url_base: String::new(),
            version: "4.0.0.0".into(),
            build_time: DateTime::<Utc>::default(),
            is_docker: false,
        }
    }
}

#[derive(Default)]
struct IdentitySlot(RwLock<Option<HostIdentity>>);

/// Records the host identity for this application.
pub fn set_identity(ctx: &AppContext, identity: HostIdentity) {
    let slot = ctx.extensions().get_or_init(IdentitySlot::default);
    match slot.0.write() {
        Ok(mut g) => *g = Some(identity),
        Err(p) => *p.into_inner() = Some(identity),
    };
}

/// The recorded host identity, or defaults.
pub fn identity(ctx: &AppContext) -> HostIdentity {
    let slot = ctx.extensions().get_or_init(IdentitySlot::default);
    let guard = match slot.0.read() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    guard.clone().unwrap_or_default()
}

/// Installs the host side: identity and the settings source the health
/// checks read.
pub fn install(ctx: &AppContext, identity: HostIdentity, settings: Arc<dyn HostSettingsSource>) {
    set_identity(ctx, identity);
    super::health::HealthCheckService::for_context(ctx).set_env(super::health::HealthEnv {
        host: settings,
        ..Default::default()
    });
}
