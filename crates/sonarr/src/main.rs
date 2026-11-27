//! Sonarr binary: startup, configuration and wiring.
//!
//! Startup follows upstream's `NzbDrone.Console.ConsoleApp` and
//! `NzbDrone.Host.Bootstrap`:
//!
//! 1. parse the arguments (`--help` / `--version` print and exit);
//! 2. resolve the app data folder (`-data=`), create it and load (or create)
//!    `config.xml`, applying `SONARR__SECTION__KEY` overrides;
//! 3. set up logging (console, rolling files under `<data>/logs`, secrets
//!    scrubbed);
//! 4. take the data folder's single-instance lock and write `sonarr.pid`
//!    (see [`instance`]);
//! 5. open `sonarr.db` and `logs.db` (refusing Postgres and upstream
//!    databases we cannot handle), and start writing log events to the
//!    `Logs` table;
//! 6. build the API state, bind `BindAddress:Port` (and, with `EnableSsl`,
//!    `BindAddress:SslPort` for HTTPS) and serve until SIGTERM or SIGINT,
//!    then drain requests and close the databases.
//!
//! Exit codes are upstream's: 0 normal, 1 unknown failure, 2 recoverable
//! (e.g. port in use), 3 non-recoverable (bad config or database). As
//! upstream, a non-recoverable failure waits (up to an hour, or until
//! SIGTERM/SIGINT) before exiting unless `-exitimmediately` is given, so a
//! container restart policy does not spin.

mod app;
mod config;
mod frontend;
mod health;
mod instance;
mod logging;
mod server;
mod system;
mod tls;

use std::time::Duration;

use chrono::Utc;

use app::{ExitCode, Fatal};

const NON_RECOVERABLE_WAIT: Duration = Duration::from_secs(3600);

fn main() -> std::process::ExitCode {
    let start_time = Utc::now();
    let parsed = config::StartupArgs::from_process();
    let env = config::Env::from_process();

    let loaded = match config::load(&parsed.args, &env) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("[Fatal] Bootstrap: {e}");
            return exit_code(ExitCode::NonRecoverableFailure);
        }
    };

    let settings =
        logging::LogSettings::from_config(loaded.file.config(), loaded.folders.log_folder());
    let log = match logging::init(&settings) {
        Ok(guard) => guard,
        Err(e) => {
            eprintln!("Failed to initialise logging: {e}");
            return exit_code(ExitCode::UnknownFailure);
        }
    };

    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    tracing::info!(
        target: "sonarr::Bootstrap",
        "Starting Sonarr - {exe} - Version {}",
        app::BuildInfo::current().version
    );
    tracing::info!(
        target: "sonarr::Bootstrap",
        "Data directory: {}",
        loaded.folders.app_data().display()
    );
    for ignored in &parsed.ignored {
        tracing::debug!(target: "sonarr::StartupContext", "Ignoring unknown argument: {ignored}");
    }
    if parsed.args.install_service || parsed.args.uninstall_service || parsed.args.register_url {
        tracing::warn!(
            target: "sonarr::Bootstrap",
            "Windows service / URL registration options are ignored on this platform"
        );
    }

    let instance = match instance::acquire(
        loaded.folders.app_data(),
        instance::Policy {
            no_single_instance_check: parsed.args.no_single_instance_check,
            terminate_existing: parsed.args.terminate_existing,
        },
    ) {
        Ok(guard) => guard,
        Err(instance::InstanceError::AlreadyRunning { .. }) => {
            // Upstream's TerminateApplicationException: logged, normal exit.
            tracing::info!(target: "sonarr::Bootstrap", "Another instance is already running");
            log.flush();
            return exit_code(ExitCode::Normal);
        }
        Err(e) => {
            tracing::error!(target: "sonarr::ConsoleApp", "{e}");
            log.flush();
            return exit_code(ExitCode::NonRecoverableFailure);
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!(target: "sonarr::Bootstrap", "Failed to start the async runtime: {e}");
            log.flush();
            return exit_code(ExitCode::UnknownFailure);
        }
    };

    let exit_immediately = parsed.args.exit_immediately;
    let code = runtime.block_on(async move {
        match app::run(loaded, start_time, app::shutdown_signal(), instance).await {
            Ok(()) => ExitCode::Normal,
            Err(e) => {
                let code = match e.downcast_ref::<Fatal>() {
                    Some(fatal) => {
                        tracing::error!(target: "sonarr::ConsoleApp", "{}", fatal.message);
                        fatal.code
                    }
                    None => {
                        tracing::error!(target: "sonarr::ConsoleApp", "EPIC FAIL! {e:#}");
                        ExitCode::UnknownFailure
                    }
                };
                if code == ExitCode::NonRecoverableFailure && !exit_immediately {
                    tracing::info!(
                        target: "sonarr::ConsoleApp",
                        "Non-recoverable failure, waiting for user intervention (stop the \
                         process or container; start with -exitimmediately to exit at once)"
                    );
                    let _ =
                        tokio::time::timeout(NON_RECOVERABLE_WAIT, app::shutdown_signal()).await;
                }
                code
            }
        }
    });

    tracing::info!(target: "sonarr::ConsoleApp", "Exiting main.");
    log.flush();
    runtime.shutdown_timeout(Duration::from_secs(1));
    if code == ExitCode::Normal && app::exec_on_exit_requested() {
        let e = app::exec_self();
        eprintln!("[Error] Bootstrap: Failed to restart: {e}");
        return exit_code(ExitCode::UnknownFailure);
    }
    exit_code(code)
}

fn exit_code(code: ExitCode) -> std::process::ExitCode {
    std::process::ExitCode::from(code as u8)
}
