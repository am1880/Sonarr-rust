//! `Sonarr.Api.V3/System/Tasks/TaskController.cs`: `GET /system/task`,
//! `GET /system/task/{id}`.

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use sonarr_core::services::commands::{split_camel_case, ScheduledTask, TaskManager};

use crate::error::{ApiError, ApiResult};
use crate::extract::IdPath;
use crate::json::{ApiJson, TimeSpan};
use crate::resources::TaskResource;
use crate::state::AppState;

use super::command::command_error;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system/task", get(list))
        .route("/system/task/{id}", get(get_by_id))
}

/// Upstream `ConvertToResource`.
pub fn task_resource(task: &ScheduledTask) -> TaskResource {
    let task_name = task.task_name();
    TaskResource {
        id: task.id,
        name: Some(split_camel_case(&task_name)),
        task_name: Some(task_name),
        interval: task.interval,
        last_execution: task.last_execution,
        last_start_time: task.last_start_time,
        next_execution: task.next_execution(),
        // A negative span cannot be represented; upstream would write
        // "-hh:mm:ss", which only happens with a clock change.
        last_duration: TimeSpan(task.last_duration().to_std().unwrap_or_default()),
    }
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<TaskResource>>> {
    let tasks = TaskManager::new(state.core()?)
        .all()
        .await
        .map_err(command_error)?;
    let mut resources: Vec<TaskResource> = tasks.iter().map(task_resource).collect();
    resources.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ApiJson::ok(resources))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<TaskResource>> {
    let task = TaskManager::new(state.core()?)
        .find(id)
        .await
        .map_err(command_error)?
        .ok_or(ApiError::NotFound)?;
    Ok(ApiJson::ok(task_resource(&task)))
}
