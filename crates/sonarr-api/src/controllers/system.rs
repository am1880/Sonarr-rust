//! `Sonarr.Api.V3/System/SystemController.cs`: `GET /api/v3/system/status`.
//!
//! TODO (later waves): `system/routes`, `system/routes/duplicate`,
//! `POST system/shutdown|restart` (need a lifecycle service).

use axum::extract::State;
use axum::routing::get;
use axum::Router;

use crate::config::ApiConfig;
use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::resources::SystemResource;
use crate::services::SystemInfo;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/system/status", get(status))
}

async fn status(State(state): State<AppState>) -> ApiResult<ApiJson<SystemResource>> {
    let info = state.system.system_info().await?;
    Ok(ApiJson::ok(system_resource(&info, &state.config())))
}

/// Builds `SystemResource` as upstream `GetStatus` does. `sqliteVersion`
/// is never set upstream (so it is omitted); `isNetCore` is always true.
pub fn system_resource(info: &SystemInfo, config: &ApiConfig) -> SystemResource {
    SystemResource {
        app_name: Some(info.app_name.clone()),
        instance_name: Some(config.instance_name.clone()),
        version: Some(config.version.clone()),
        build_time: config.build_time,
        is_debug: config.is_debug,
        is_production: config.is_production,
        is_admin: info.is_admin,
        is_user_interactive: info.is_user_interactive,
        startup_path: Some(info.startup_path.clone()),
        app_data: Some(info.app_data.clone()),
        os_name: Some(info.os_name.clone()),
        os_version: Some(info.os_version.clone()),
        is_net_core: true,
        is_linux: info.is_linux,
        is_osx: info.is_osx,
        is_windows: info.is_windows,
        is_docker: info.is_docker,
        is_containerized: info.is_containerized,
        mode: info.mode,
        branch: Some(config.branch.clone()),
        authentication: config.authentication_method,
        sqlite_version: None,
        migration_version: info.migration_version,
        url_base: Some(config.url_base.clone()),
        runtime_version: Some(info.runtime_version.clone()),
        runtime_name: Some(info.runtime_name.clone()),
        start_time: info.start_time,
        package_version: info.package_version.clone(),
        package_author: info.package_author.clone(),
        package_update_mechanism: info.package_update_mechanism,
        package_update_mechanism_message: info.package_update_mechanism_message.clone(),
        database_version: info.database_version.clone(),
        database_type: info.database_type,
    }
}
