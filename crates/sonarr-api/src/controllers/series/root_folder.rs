//! `RootFolders/RootFolderController.cs`: `GET/POST /rootfolder`,
//! `GET/DELETE /rootfolder/{id}`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use sonarr_core::app::{ResourceAction, ResourceEvent};
use sonarr_core::services::series::RootFolderService;

use super::resource::{api_error, root_folder_resource};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::RootFolderResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/rootfolder", get(list).post(create))
        .route("/rootfolder/{id}", get(get_by_id).delete(remove))
}

fn publish(state: &AppState, action: ResourceAction, resource: Option<&RootFolderResource>) {
    if let Ok(core) = state.core() {
        core.events().publish(ResourceEvent {
            name: "rootfolder".into(),
            action,
            resource: resource.and_then(|r| serde_json::to_value(r).ok()),
        });
    }
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<RootFolderResource>>> {
    let folders = RootFolderService::new(state.core()?)
        .all_with_unmapped_folders()
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(
        folders.iter().map(root_folder_resource).collect(),
    ))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    q: QueryParams,
) -> ApiResult<ApiJson<RootFolderResource>> {
    validate_id(id)?;
    let timeout = q.bool("timeout", true)?;
    let folder = RootFolderService::new(state.core()?)
        .get(id, timeout)
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(root_folder_resource(&folder)))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<RootFolderResource>,
) -> ApiResult<ApiJson<RootFolderResource>> {
    let path = body.path.unwrap_or_default();
    let folder = RootFolderService::new(state.core()?)
        .add(&path)
        .await
        .map_err(api_error)?;
    let resource = root_folder_resource(&folder);
    publish(&state, ResourceAction::Created, Some(&resource));
    Ok(ApiJson::ok(resource).with_status(StatusCode::CREATED))
}

async fn remove(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    RootFolderService::new(state.core()?)
        .remove(id)
        .await
        .map_err(api_error)?;
    let resource = RootFolderResource {
        id,
        ..Default::default()
    };
    publish(&state, ResourceAction::Deleted, Some(&resource));
    Ok(StatusCode::OK.into_response())
}
