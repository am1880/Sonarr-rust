//! The running application: databases, API state, HTTP server and shutdown
//! (upstream `Bootstrap.CreateConsoleHostBuilder` + `Startup` + the host
//! lifetime).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use sonarr_api::config::{anonymous_token, ApiConfig};
use sonarr_api::net::IpNetwork;
use sonarr_api::resources::{
    AuthenticationRequiredType as ApiAuthRequired, AuthenticationType as ApiAuthType,
};
use sonarr_api::AppState;
use sonarr_db::{Database, DbError, SchemaOrigin};

use crate::config::{AppConfig, AuthenticationRequiredType, AuthenticationType, LoadedConfig};
use crate::health::ConfigHostSettings;
use crate::server::{self, BindError};
use crate::system::{HostInfo, RuntimeSystemInfo};

/// How long in-flight requests may take to finish after SIGTERM/SIGINT.
/// Docker sends SIGKILL 10 s after SIGTERM, so stay well below that.
/// Upstream logs host lifetime messages as `Microsoft.Hosting.Lifetime`.
const LIFETIME: &str = "sonarr::Microsoft.Hosting.Lifetime";

pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// The version reported by this build: `<workspace version>.<build number>`
/// or `SONARR_VERSION` (see `build.rs`). API clients (Prowlarr, Overseerr,
/// the frontend) parse it as a .NET `Version` and gate features on it being
/// 4 or later, so it must stay a dotted number.
pub const DEFAULT_VERSION: &str = env!("SONARR_BUILD_VERSION");

/// Upstream's exit codes (`NzbDrone.Console.ConsoleApp.ExitCodes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    Normal = 0,
    UnknownFailure = 1,
    RecoverableFailure = 2,
    NonRecoverableFailure = 3,
}

/// A startup failure with the exit code upstream would use.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Fatal {
    pub code: ExitCode,
    pub message: String,
}

impl Fatal {
    pub fn non_recoverable(message: impl Into<String>) -> Self {
        Self {
            code: ExitCode::NonRecoverableFailure,
            message: message.into(),
        }
    }
}

/// `BuildInfo`: version and build time.
#[derive(Debug, Clone)]
pub struct BuildInfo {
    pub version: String,
    pub build_time: DateTime<Utc>,
}

impl BuildInfo {
    pub fn current() -> Self {
        Self {
            version: reported_version(Some(DEFAULT_VERSION)),
            build_time: env!("SONARR_BUILD_EPOCH")
                .parse::<i64>()
                .ok()
                .and_then(|s| Utc.timestamp_opt(s, 0).single())
                .unwrap_or_default(),
        }
    }
}

/// `build` when it is a dotted number with 2–4 parts, else
/// [`DEFAULT_VERSION`].
pub fn reported_version(build: Option<&str>) -> String {
    match build.map(str::trim) {
        Some(v)
            if (2..=4).contains(&v.split('.').count())
                && v.split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) =>
        {
            v.to_string()
        }
        _ => DEFAULT_VERSION.to_string(),
    }
}

fn api_auth_type(t: AuthenticationType) -> ApiAuthType {
    match t {
        AuthenticationType::None => ApiAuthType::None,
        AuthenticationType::Basic => ApiAuthType::Basic,
        AuthenticationType::Forms => ApiAuthType::Forms,
        AuthenticationType::External => ApiAuthType::External,
        AuthenticationType::Oidc => ApiAuthType::Oidc,
    }
}

fn api_auth_required(t: AuthenticationRequiredType) -> ApiAuthRequired {
    match t {
        AuthenticationRequiredType::Enabled => ApiAuthRequired::Enabled,
        AuthenticationRequiredType::DisabledForLocalAddresses => {
            ApiAuthRequired::DisabledForLocalAddresses
        }
        AuthenticationRequiredType::DisabledForLocalhost => ApiAuthRequired::DisabledForLocalhost,
    }
}

/// `HashUtil.AnonymousToken()` inputs: processor count, `OSVersion.Platform`
/// (`Unix` off Windows), machine name and user name.
fn user_hash() -> String {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let machine = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let user = std::env::var("USER").unwrap_or_default();
    let platform = if cfg!(windows) { "Win32NT" } else { "Unix" };
    anonymous_token(cpus, platform, &machine, &user)
}

/// The HTTP layer's view of the configuration.
pub fn api_config(config: &AppConfig, build: &BuildInfo) -> ApiConfig {
    ApiConfig {
        api_key: config.api_key.expose().to_string(),
        url_base: config.url_base.clone(),
        instance_name: config.instance_name.clone(),
        authentication_method: api_auth_type(config.authentication_method),
        authentication_required: api_auth_required(config.authentication_required),
        trust_cgnat_ip_addresses: config.trust_cgnat_ip_addresses,
        trusted_networks: IpNetwork::parse_list(&config.trusted_networks),
        version: build.version.clone(),
        branch: config.branch.clone(),
        build_time: build.build_time,
        is_debug: cfg!(debug_assertions),
        is_production: true,
        theme: config.theme.clone(),
        analytics_enabled: config.analytics_enabled,
        user_hash: user_hash(),
    }
}

/// Opened databases; closed (WAL checkpointed) on shutdown.
pub struct Databases {
    pub main: Database,
    /// `None` when `LogDbEnabled` is false (upstream's dummy log database).
    pub log: Option<Database>,
}

impl Databases {
    pub async fn open(loaded: &LoadedConfig) -> anyhow::Result<Self> {
        let config = loaded.file.config();
        if config.postgres.is_configured() {
            return Err(Fatal::non_recoverable(
                "PostgreSQL is configured (PostgresHost or a Postgres connection string is set in \
                 config.xml or SONARR__POSTGRES__* variables), but this build supports SQLite only. \
                 Remove the Postgres settings to use sonarr.db in the data folder, or keep using \
                 upstream Sonarr for a Postgres setup.",
            )
            .into());
        }
        let dir = loaded.folders.app_data();
        let main = open_db(Database::open_main(dir).await, "sonarr.db")?;
        let log = if config.log_db_enabled {
            Some(open_db(Database::open_log(dir).await, "logs.db")?)
        } else {
            tracing::debug!(target: "sonarr::Bootstrap", "Log database disabled (LogDbEnabled=False)");
            None
        };
        Ok(Self { main, log })
    }

    /// Checkpoints the WAL into the database files and closes every pool.
    pub async fn close(&self) {
        for db in std::iter::once(&self.main).chain(self.log.as_ref()) {
            if let Err(e) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
                .execute(db.pool())
                .await
            {
                tracing::warn!(target: "sonarr::Database", "WAL checkpoint failed: {e}");
            }
            db.close().await;
        }
    }
}

fn open_db(result: Result<Database, DbError>, name: &str) -> anyhow::Result<Database> {
    match result {
        Ok(db) => {
            // sonarr-db logs the creation of a new database itself.
            if db.origin() == SchemaOrigin::Adopted {
                tracing::info!(target: "sonarr::Database", "Opened existing database {name}");
            }
            if let Some(backup) = db.backup_written() {
                tracing::info!(
                    target: "sonarr::Database",
                    "{name}: backup written to {} before migrating",
                    backup.display()
                );
            }
            Ok(db)
        }
        Err(
            e @ (DbError::UpstreamSchemaTooOld { .. }
            | DbError::UpstreamSchemaTooNew { .. }
            | DbError::NotSonarrDatabase { .. }
            | DbError::UpstreamUpgradeFailed { .. }
            | DbError::UpstreamHistoryIncomplete { .. }),
        ) => Err(Fatal::non_recoverable(e.to_string()).into()),
        Err(e) => Err(Fatal::non_recoverable(format!("Unable to open {name}: {e}")).into()),
    }
}

/// Everything the HTTP server needs, ready to serve.
pub struct Prepared {
    pub state: AppState,
    pub databases: Databases,
    /// UI folder, sessions and the `config/host` store (an axum extension).
    pub frontend: Arc<sonarr_api::controllers::frontend::Frontend>,
    /// Databases, event bus and per-process services.
    pub core: sonarr_core::app::AppContext,
}

impl Prepared {
    /// The HTTP application.
    pub fn router(&self) -> axum::Router {
        sonarr_api::router(self.state.clone()).layer(axum::Extension(self.frontend.clone()))
    }
}

/// Opens the databases and builds the API state.
pub async fn prepare(loaded: &LoadedConfig, start_time: DateTime<Utc>) -> anyhow::Result<Prepared> {
    let config = loaded.file.config();
    let build = BuildInfo::current();
    apply_pending_restore(loaded.folders.app_data()).await;
    let databases = Databases::open(loaded).await?;

    let host = HostInfo::detect(loaded.folders.app_data(), start_time);
    tracing::debug!(
        target: "sonarr::OsInfo",
        "OS: {} {} (docker: {}, containerized: {})",
        host.os.name,
        host.os.version,
        host.os.is_docker,
        host.os.is_containerized
    );
    let host_identity = sonarr_core::services::maintenance::host::HostIdentity {
        instance_name: config.instance_name.clone(),
        url_base: config.url_base.clone(),
        version: build.version.clone(),
        build_time: build.build_time,
        is_docker: host.os.is_docker,
    };
    let host_facts = host.clone();
    let system = match RuntimeSystemInfo::new(host, databases.main.clone()).await {
        Ok(s) => s,
        Err(e) => {
            databases.close().await;
            return Err(e);
        }
    };

    let http = reqwest::Client::builder()
        .user_agent(format!("Sonarr/{}", build.version))
        .build()
        .map_err(|e| anyhow::anyhow!("failed to build the HTTP client: {e}"))?;
    let core = sonarr_core::app::AppContext::new(
        databases.main.clone(),
        databases.log.clone(),
        loaded.folders.app_data(),
        http,
    );

    if let Err(e) = seed_and_recover(&core).await {
        databases.close().await;
        return Err(e);
    }

    crate::frontend::ensure_initial_user(&loaded.file, &databases.main).await;
    let exe = std::env::current_exe().ok();
    let ui = crate::frontend::ui_folder(&crate::config::Env::from_process(), exe.as_deref());
    let (frontend, sessions) =
        match crate::frontend::build(&loaded.file, loaded.folders.app_data(), ui, &build).await {
            Ok(f) => f,
            Err(e) => {
                databases.close().await;
                return Err(e);
            }
        };

    sonarr_core::services::maintenance::host::install(
        &core,
        host_identity,
        Arc::new(ConfigHostSettings::new(
            config,
            &host_facts,
            frontend.host_config().cloned(),
        )),
    );
    let state = AppState::new(api_config(config, &build))
        .with_system(Arc::new(system))
        .with_health(Arc::new(sonarr_api::controllers::health::CoreHealth::new(
            core.clone(),
        )))
        .with_ui_sessions(sessions)
        .with_core(core.clone());
    Ok(Prepared {
        state,
        databases,
        frontend,
        core,
    })
}

/// Start-up work upstream does on `ApplicationStartedEvent`: seeds default
/// quality definitions, profiles and metadata consumers, clears stale state
/// and recovers the command queue.
async fn seed_and_recover(core: &sonarr_core::app::AppContext) -> anyhow::Result<()> {
    use sonarr_core::services;
    services::settings::on_startup(core)
        .await
        .map_err(|e| anyhow::anyhow!("failed to seed default settings: {e}"))?;
    services::series::on_startup(core)
        .await
        .map_err(|e| anyhow::anyhow!("failed to clear stale series state: {e}"))?;
    services::providers::on_startup(core)
        .await
        .map_err(|e| anyhow::anyhow!("failed to initialise providers: {e}"))?;
    services::activity::on_startup(core).await;
    services::import_lists::start(core).await;
    services::extras::start(core).await;
    services::commands::CommandRuntime::on_startup(core)
        .await
        .map_err(|e| anyhow::anyhow!("failed to recover the command queue: {e}"))?;
    Ok(())
}

/// Swaps in a restore staged by `POST /system/backup/restore/*` (normally
/// applied at shutdown; this covers a process that was killed first).
async fn apply_pending_restore(app_data: &std::path::Path) {
    let dir = app_data.to_path_buf();
    let applied = tokio::task::spawn_blocking(move || {
        sonarr_core::services::maintenance::backup::apply_pending_restore(&dir)
    })
    .await;
    match applied {
        Ok(Ok(outcome)) if outcome.config => tracing::warn!(
            target: "sonarr::Bootstrap",
            "A restored config.xml was applied after the configuration was loaded; it takes effect at the next start"
        ),
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            tracing::error!(target: "sonarr::Bootstrap", "Failed to restore the backup: {e}")
        }
        Err(e) => tracing::error!(target: "sonarr::Bootstrap", "Restore task failed: {e}"),
    }
}

/// Commands that need the running HTTP state and `config.xml`
/// (`ResetApiKey`).
fn register_config_handlers(
    registry: &mut sonarr_core::services::commands::HandlerRegistry,
    prepared: &Prepared,
) {
    use sonarr_core::services::commands::CommandError;
    if let Some(store) = prepared.frontend.host_config().cloned() {
        let state = prepared.state.clone();
        registry.register_fn("ResetApiKey", move |_, _| {
            let (state, store) = (state.clone(), store.clone());
            async move {
                sonarr_api::controllers::maintenance::reset_api_key(&state, store.as_ref())
                    .await
                    .map_err(|e| CommandError::Failed(e.to_string()))
            }
        });
    }
}

/// Handlers for the commands whose work exists so far; every other command
/// fails with a "not implemented yet" message the UI shows.
fn command_handlers() -> sonarr_core::services::commands::HandlerRegistry {
    use sonarr_core::services::activity;
    use sonarr_core::services::commands::{CommandError, HandlerRegistry};

    fn failed(e: impl std::fmt::Display) -> CommandError {
        CommandError::Failed(e.to_string())
    }

    let mut registry = HandlerRegistry::with_builtin();
    registry.register_fn("RefreshMonitoredDownloads", |ctx, _| async move {
        activity::refresh_monitored_downloads(&ctx)
            .await
            .map_err(failed)
    });
    registry.register_fn("CheckForFinishedDownload", |ctx, _| async move {
        activity::refresh_monitored_downloads(&ctx)
            .await
            .map_err(failed)
    });
    registry.register_fn("ClearBlocklist", |ctx, _| async move {
        activity::clear_blocklist(&ctx).await.map_err(failed)
    });
    registry.register_fn("ClearLog", |ctx, _| async move {
        activity::clear_log(&ctx).await.map_err(failed)
    });
    registry.register_fn("DeleteLogFiles", |ctx, _| async move {
        activity::delete_log_files(&ctx).await.map_err(failed)
    });
    registry.register_fn("DeleteUpdateLogFiles", |ctx, _| async move {
        activity::delete_update_log_files(&ctx)
            .await
            .map_err(failed)
    });
    sonarr_core::services::library::register_handlers(&mut registry);
    sonarr_core::services::releases::register_handlers(&mut registry);
    sonarr_core::services::imports::register_handlers(&mut registry);
    sonarr_core::services::maintenance::register_handlers(&mut registry);
    sonarr_core::services::import_lists::register_handlers(&mut registry);
    sonarr_core::services::extras::register_handlers(&mut registry);
    sonarr_core::services::scene_mappings::register_handlers(&mut registry);
    registry
}

/// Resolves when SIGTERM or SIGINT arrives.
///
/// The handlers are installed by the call itself, not by the first poll of
/// the returned future: a signal that arrives while the app is still
/// starting must shut it down cleanly, not kill it.
pub fn shutdown_signal() -> impl std::future::Future<Output = ()> + Send + 'static {
    #[cfg(unix)]
    let (mut interrupt, mut terminate) = {
        use tokio::signal::unix::{signal, SignalKind};
        (
            signal(SignalKind::interrupt()).ok(),
            signal(SignalKind::terminate()).ok(),
        )
    };
    async move {
        #[cfg(unix)]
        {
            let interrupt = async {
                match interrupt.as_mut() {
                    Some(s) => {
                        s.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            let terminate = async {
                match terminate.as_mut() {
                    Some(s) => {
                        s.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                _ = interrupt => {},
                _ = terminate => {},
            }
        }
        #[cfg(not(unix))]
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// The HTTPS certificate, when `EnableSsl` is set (upstream only adds the
/// `https://` URL when `SslCertPath` is set too; config loading turns
/// `EnableSsl` off without one). A certificate that cannot be used is
/// fatal, as upstream's `ValidateSslCertificate`.
fn tls_config(config: &AppConfig) -> anyhow::Result<Option<Arc<rustls::ServerConfig>>> {
    if !config.enable_ssl || config.ssl_cert_path.trim().is_empty() {
        return Ok(None);
    }
    crate::tls::load(
        &config.ssl_cert_path,
        &config.ssl_key_path,
        config.ssl_cert_password.expose(),
    )
    .map(Some)
    .map_err(|e| Fatal::non_recoverable(format!("Sonarr failed to start: {e}")).into())
}

fn bind_failure(e: BindError) -> anyhow::Error {
    let code = match e {
        BindError::InvalidBindAddress(_) => ExitCode::NonRecoverableFailure,
        _ => ExitCode::RecoverableFailure,
    };
    Fatal {
        code,
        message: format!(
            "{e} This can happen if another instance of Sonarr is already running another \
             application is using the same port (default: 8989) or the user has \
             insufficient permissions"
        ),
    }
    .into()
}

/// Binds `http://{BindAddress}:{Port}` and, with a certificate,
/// `https://{BindAddress}:{SslPort}`.
fn bind_listeners(
    config: &AppConfig,
    tls: bool,
) -> anyhow::Result<(tokio::net::TcpListener, Option<tokio::net::TcpListener>)> {
    let http =
        server::bind_scheme("http", &config.bind_address, config.port).map_err(bind_failure)?;
    let https = if tls {
        Some(
            server::bind_scheme("https", &config.bind_address, config.ssl_port)
                .map_err(bind_failure)?,
        )
    } else {
        None
    };
    Ok((
        tokio::net::TcpListener::from_std(http)?,
        https.map(tokio::net::TcpListener::from_std).transpose()?,
    ))
}

/// Starts the application and serves until `shutdown` resolves.
///
/// `instance` (the single-instance lock and PID file) is released before a
/// requested restart starts the new process.
pub async fn run(
    loaded: LoadedConfig,
    start_time: DateTime<Utc>,
    shutdown: impl std::future::Future<Output = ()>,
    instance: crate::instance::InstanceGuard,
) -> anyhow::Result<()> {
    let config = loaded.file.config().clone();
    let tls = tls_config(&config)?;
    let prepared = prepare(&loaded, start_time).await?;
    crate::logging::attach_log_database(prepared.databases.log.as_ref());

    let (listener, tls_listener) = match bind_listeners(&config, tls.is_some()) {
        Ok(l) => l,
        Err(e) => {
            crate::logging::detach_log_database().await;
            prepared.databases.close().await;
            return Err(e);
        }
    };
    let local = listener.local_addr()?;

    let app = prepared
        .router()
        .into_make_service_with_connect_info::<SocketAddr>();
    let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        let _ = stop_rx.wait_for(|stop| *stop).await;
    });
    let mut handle = tokio::spawn(std::future::IntoFuture::into_future(server));

    tracing::info!(target: LIFETIME, "Now listening on: http://{}", server::display_addr(&local));
    let tls_handle = match (tls_listener, tls) {
        (Some(listener), Some(tls)) => {
            let local = listener.local_addr()?;
            let handle = tokio::spawn(crate::tls::serve(
                listener,
                tls,
                prepared.router(),
                stop_tx.subscribe(),
            ));
            tracing::info!(target: LIFETIME, "Now listening on: https://{}", server::display_addr(&local));
            Some(handle)
        }
        _ => None,
    };
    let tls_abort = tls_handle.as_ref().map(|h| h.abort_handle());
    let mut tls_handle = tls_handle;
    if !config.url_base.is_empty() {
        tracing::info!(target: LIFETIME, "URL base: {}", config.url_base);
    }
    let commands = sonarr_core::services::commands::CommandRuntime::start(
        &prepared.core,
        {
            let mut registry = command_handlers();
            register_config_handlers(&mut registry, &prepared);
            registry
        },
        std::future::pending::<()>(),
    );
    tracing::info!(target: LIFETIME, "Application started. Press Ctrl+C to shut down.");
    let maintenance = sonarr_core::services::maintenance::start(&prepared.core);
    let config_watcher = sonarr_api::controllers::maintenance::spawn_config_watcher(
        prepared.state.clone(),
        prepared.frontend.host_config().cloned(),
    );
    let lifecycle =
        sonarr_core::services::maintenance::lifecycle::Lifecycle::for_context(&prepared.core);

    let served = tokio::select! {
        result = &mut handle => Some(result),
        () = shutdown => None,
        _ = lifecycle.wait() => None,
    };
    let result = match served {
        Some(result) => {
            // The server stopped by itself: an accept loop failure.
            let message = match result {
                Ok(Ok(())) => "the HTTP server stopped unexpectedly".to_string(),
                Ok(Err(e)) => format!("the HTTP server failed: {e}"),
                Err(e) => format!("the HTTP server task failed: {e}"),
            };
            Err(anyhow::anyhow!(message))
        }
        None => {
            tracing::info!(target: LIFETIME, "Application is shutting down...");
            let _ = stop_tx.send(true);
            let drained = tokio::time::timeout(DRAIN_TIMEOUT, async {
                let _ = (&mut handle).await;
                if let Some(tls) = tls_handle.take() {
                    let _ = tls.await;
                }
            })
            .await;
            if drained.is_err() {
                tracing::warn!(
                    target: LIFETIME,
                    "In-flight requests did not finish within {} s; closing them",
                    DRAIN_TIMEOUT.as_secs()
                );
                handle.abort();
            }
            Ok(())
        }
    };
    let _ = stop_tx.send(true);
    if let Some(tls) = tls_abort {
        // Connections still open after the drain time (no-op when done).
        tls.abort();
    }

    config_watcher.abort();
    let _ = config_watcher.await;
    maintenance.stop().await;
    commands.stop().await;
    crate::logging::detach_log_database().await;
    prepared.databases.close().await;
    apply_pending_restore(loaded.folders.app_data()).await;
    if result.is_ok() {
        tracing::info!(target: "sonarr::Bootstrap", "Sonarr has shut down completely");
    }
    // Release the instance lock and PID file before a new process starts.
    drop(instance);
    if result.is_ok()
        && lifecycle.requested()
            == Some(sonarr_core::services::maintenance::lifecycle::LifecycleRequest::Restart)
    {
        restart_process(
            sonarr_core::services::maintenance::host::identity(&prepared.core).is_docker,
        );
    }
    result
}

/// How a requested restart starts Sonarr again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartAction {
    /// Start a new process with the same arguments, then exit (upstream
    /// `AppLifetime.OnAppStopped` -> `SpawnNewProcess`).
    Spawn,
    /// Replace this process with a fresh copy of itself (`execve`) once
    /// `main` has flushed the logs and stopped the runtime. Used in Docker:
    /// the linuxserver and hotio images supervise Sonarr with s6, so
    /// *System -> Restart* works there whatever the container's restart
    /// policy is (`restart: "no"` and `on-failure` included). Exiting instead
    /// would leave the container stopped under those policies; exec keeps
    /// the same PID under tini, so nothing outside notices.
    ExecInPlace,
}

pub fn restart_action(is_docker: bool) -> RestartAction {
    if is_docker {
        RestartAction::ExecInPlace
    } else {
        RestartAction::Spawn
    }
}

static EXEC_ON_EXIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether `run` asked `main` to re-exec the process on the way out.
pub fn exec_on_exit_requested() -> bool {
    EXEC_ON_EXIT.load(std::sync::atomic::Ordering::SeqCst)
}

/// Replace the process with a new copy of the executable and its arguments.
/// Only returns on failure.
#[cfg(unix)]
pub fn exec_self() -> std::io::Error {
    use std::os::unix::process::CommandExt;
    match std::env::current_exe() {
        Ok(exe) => std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .exec(),
        Err(e) => e,
    }
}

#[cfg(not(unix))]
pub fn exec_self() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, "exec is not available")
}

/// Upstream `AppLifetime.OnAppStopped` with a pending restart.
fn restart_process(is_docker: bool) {
    if restart_action(is_docker) == RestartAction::ExecInPlace {
        tracing::info!(target: "sonarr::Bootstrap", "Attempting restart");
        EXEC_ON_EXIT.store(true, std::sync::atomic::Ordering::SeqCst);
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        tracing::error!(target: "sonarr::Bootstrap", "Restart requested, but the executable path is unknown");
        return;
    };
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    tracing::info!(target: "sonarr::Bootstrap", "Attempting restart");
    if let Err(e) = std::process::Command::new(exe).args(args).spawn() {
        tracing::error!(target: "sonarr::Bootstrap", "Failed to restart: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_restart_replaces_the_process_instead_of_exiting() {
        // Exiting would leave the container stopped unless its restart
        // policy is `always` / `unless-stopped`.
        assert_eq!(restart_action(true), RestartAction::ExecInPlace);
        assert_eq!(restart_action(false), RestartAction::Spawn);
    }

    #[test]
    fn version_validation() {
        assert_eq!(reported_version(Some("4.0.12.2823")), "4.0.12.2823");
        assert_eq!(reported_version(Some("5.0")), "5.0");
        assert_eq!(reported_version(Some("dev")), DEFAULT_VERSION);
        assert_eq!(reported_version(Some("1.2.3.4.5")), DEFAULT_VERSION);
        assert_eq!(reported_version(Some("1..2")), DEFAULT_VERSION);
        assert_eq!(reported_version(None), DEFAULT_VERSION);
    }

    /// A scheduled task whose command has no handler fails "<name> is not
    /// implemented yet" every time it runs (UpdateSceneMapping,
    /// CleanUpRecycleBin and ApplicationUpdateCheck did; upstream 4.0.20
    /// completes all of them).
    #[test]
    fn every_scheduled_task_has_a_handler() {
        let registry = command_handlers();
        for task in [
            "RefreshMonitoredDownloads",
            "MessagingCleanup",
            "ApplicationUpdateCheck",
            "UpdateSceneMapping",
            "CheckHealth",
            "RefreshSeries",
            "Housekeeping",
            "CleanUpRecycleBin",
            "ImportListSync",
            "Backup",
            "RssSync",
        ] {
            assert!(registry.get(task).is_some(), "{task}");
        }
    }

    #[test]
    fn build_info_is_sane() {
        let b = BuildInfo::current();
        let major: u32 = b.version.split('.').next().unwrap().parse().unwrap();
        assert!(major >= 4, "{}", b.version);
        assert_eq!(b.version.split('.').count(), 4, "{}", b.version);
        assert!(b.build_time.timestamp() > 1_600_000_000);
    }

    #[test]
    fn api_config_from_app_config() {
        let dir = tempfile::tempdir().unwrap();
        let file = crate::config::ConfigFile::load(
            dir.path().join("config.xml"),
            &crate::config::Env::from_pairs([("SONARR__SERVER__URLBASE", "/tv/")]),
        )
        .unwrap();
        let c = api_config(file.config(), &BuildInfo::current());
        assert_eq!(c.api_key, file.config().api_key.expose());
        assert_eq!(c.url_base, "/tv");
        assert_eq!(c.instance_name, "Sonarr");
        assert_eq!(c.branch, "main");
        assert_eq!(c.user_hash.len(), 8);
    }
}
