//! Controllers for the `maintenance` feature area: backups
//! ([`backup`]), shutdown / restart ([`lifecycle`]), the health provider
//! over the core health service (in `controllers::health`), and
//! [`spawn_config_watcher`], which persists the UI theme and re-runs the
//! `config.xml` health checks when the configuration changes.
//!
//! `GET /system/routes` is not served: upstream returns ASP.NET's endpoint
//! graph, which has no equivalent here.

pub mod backup;
pub mod lifecycle;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use sonarr_core::services::maintenance::health::{HealthCheckService, HealthEvent};

use crate::controllers::frontend::HostConfigStore;
use crate::error::ApiError;
use crate::state::AppState;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(backup::routes())
        .merge(lifecycle::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

/// How often the configuration snapshot is compared.
pub const CONFIG_WATCH_INTERVAL: Duration = Duration::from_secs(1);

/// `ConfigFileProvider.Execute(ResetApiKeyCommand)`: a new API key in
/// `config.xml`, required from the next request on (the URL base still
/// changes only at a restart).
pub async fn reset_api_key(state: &AppState, store: &dyn HostConfigStore) -> Result<(), ApiError> {
    let mut config = store.reset_api_key().await?;
    config.url_base = state.config().url_base.clone();
    state.set_config(config);
    tracing::info!("API key reset");
    Ok(())
}

/// Watches the running configuration (`AppState::config`):
///
/// - a changed `theme` (set by `PUT /config/ui`) is written to `config.xml`
///   through `store` (upstream `UiConfigController` saves `Theme` with the
///   config file provider);
/// - any change (`PUT /config/host` too) is upstream's
///   `ConfigFileSavedEvent`: the health checks tied to it are re-run.
pub fn spawn_config_watcher(
    state: AppState,
    store: Option<Arc<dyn HostConfigStore>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last = state.config();
        let mut persisted_theme = last.theme.clone();
        let mut tick = tokio::time::interval(CONFIG_WATCH_INTERVAL);
        loop {
            tick.tick().await;
            let current = state.config();
            if Arc::ptr_eq(&current, &last) {
                continue;
            }
            last = current.clone();
            if current.theme != persisted_theme {
                if let Some(store) = &store {
                    let values = BTreeMap::from([("Theme".to_string(), current.theme.clone())]);
                    match store.save(values).await {
                        Ok(_) => persisted_theme = current.theme.clone(),
                        Err(e) => tracing::warn!("Unable to save the theme to config.xml: {e}"),
                    }
                }
            }
            if let Ok(ctx) = state.core() {
                HealthCheckService::for_context(ctx)
                    .handle_event(ctx, HealthEvent::ConfigFileSaved)
                    .await;
            }
        }
    })
}
