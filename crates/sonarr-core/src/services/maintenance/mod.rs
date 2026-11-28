//! Services for the `maintenance` feature area: health checks, notification
//! dispatch, backups and restore, shutdown / restart.
//!
//! - [`health`]: every upstream health check that existing services can
//!   back, the result cache behind `GET /api/v3/health`, and when checks
//!   run (start-up, `CheckHealth`, events, after the grace period).
//! - [`notifications`]: [`notifications::NotificationDispatcher`], one
//!   function per upstream notification event; **other areas call it**
//!   (see that module's table).
//! - [`backup`]: the `Backup` command, listing, deleting and restoring.
//! - [`lifecycle`]: shutdown and restart requests.
//! - [`host`]: what the binary tells this area about the host (`config.xml`
//!   settings, folders, version, instance name).
//!
//! The binary calls [`register_handlers`] when building the command
//! registry and [`start`] once the application has started.

pub mod backup;
pub mod health;
pub mod host;
pub mod lifecycle;
pub mod notifications;
pub mod strings;

use crate::app::AppContext;
use crate::services::activity::backups::BackupType;
use crate::services::commands::{CommandError, CommandTrigger, HandlerRegistry};

/// Registers this area's command handlers: `CheckHealth` (replacing the
/// built-in one), `Backup`, `Shutdown`, `Restart` and
/// `ApplicationUpdateCheck`.
pub fn register_handlers(registry: &mut HandlerRegistry) {
    registry.register_fn("CheckHealth", |ctx, command| async move {
        let manual = command.trigger == CommandTrigger::Manual;
        health::HealthCheckService::for_context(&ctx)
            .run_command(&ctx, manual)
            .await;
        Ok(())
    });
    registry.register_fn("Backup", |ctx, command| async move {
        let backup_type = match command.body.fields.get("type").and_then(|v| v.as_str()) {
            Some(t) if t.eq_ignore_ascii_case("update") => BackupType::Update,
            _ if command.trigger == CommandTrigger::Scheduled => BackupType::Scheduled,
            _ => BackupType::Manual,
        };
        backup::BackupService::new(&ctx)
            .backup(backup_type)
            .await
            .map(|_| ())
            .map_err(|e| CommandError::Failed(e.to_string()))
    });
    registry.register_fn("Shutdown", |ctx, _| async move {
        lifecycle::Lifecycle::for_context(&ctx).shutdown();
        Ok(())
    });
    registry.register_fn("Restart", |ctx, _| async move {
        lifecycle::Lifecycle::for_context(&ctx).restart();
        Ok(())
    });
    // Upstream `InstallUpdateService.Execute(ApplicationUpdateCheckCommand)`
    // with an external update mechanism: nothing is installed in-app (this
    // build is updated by pulling a new image), and the scheduled task
    // completes instead of failing every six hours.
    registry.register_fn("ApplicationUpdateCheck", |ctx, command| async move {
        let message =
            "Built-In updater disabled, please update the container image to install updates";
        tracing::debug!("{message}");
        crate::services::commands::CommandQueueManager::for_context(&ctx)
            .set_message(command.id, message);
        Ok(())
    });
}

/// Background work of this area; aborted on drop.
pub struct MaintenanceTasks {
    ctx: AppContext,
    handles: Vec<tokio::task::JoinHandle<()>>,
}

impl MaintenanceTasks {
    pub fn abort(&self) {
        for h in &self.handles {
            h.abort();
        }
    }

    /// Aborts the tasks and waits until they are gone (call before the
    /// databases are closed).
    pub async fn stop(mut self) {
        self.abort();
        for h in std::mem::take(&mut self.handles) {
            let _ = h.await;
        }
        health::HealthCheckService::for_context(&self.ctx)
            .cancel_pending()
            .await;
    }
}

impl Drop for MaintenanceTasks {
    fn drop(&mut self) {
        self.abort();
    }
}

/// Upstream's `ApplicationStartedEvent` for this area: runs the start-up
/// health checks and starts the event-driven re-checks.
pub fn start(ctx: &AppContext) -> MaintenanceTasks {
    let listener = health::spawn_event_listener(ctx);
    let startup_ctx = ctx.clone();
    let startup = tokio::spawn(async move {
        health::HealthCheckService::for_context(&startup_ctx)
            .run_startup(&startup_ctx)
            .await;
    });
    MaintenanceTasks {
        ctx: ctx.clone(),
        handles: vec![listener, startup],
    }
}
