//! `RemotePathMappings/RemotePathMappingController.cs`: `remotepathmapping`
//! CRUD.

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sonarr_core::disk::path_ext::is_path_valid;
use sonarr_core::disk::{PathValidation, RemotePathMapping};
use sonarr_core::ids::RemotePathMappingId;
use sonarr_core::services::settings::RemotePathMappingService;

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::RemotePathMappingResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/remotepathmapping", get(list).post(create))
        .route(
            "/remotepathmapping/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

fn to_resource(m: &RemotePathMapping) -> RemotePathMappingResource {
    RemotePathMappingResource {
        id: m.id.get(),
        host: Some(m.host.clone()),
        remote_path: Some(m.remote_path.clone()),
        local_path: Some(m.local_path.clone()),
    }
}

fn from_resource(r: &RemotePathMappingResource) -> RemotePathMapping {
    RemotePathMapping {
        id: RemotePathMappingId::new(r.id),
        host: r.host.clone().unwrap_or_default(),
        remote_path: r.remote_path.clone().unwrap_or_default(),
        local_path: r.local_path.clone().unwrap_or_default(),
    }
}

/// The controller's `SharedValidator` (v4): host and remote path not
/// empty; local path a valid, existing folder (cascade stops at the
/// first failure).
async fn validate(r: &RemotePathMappingResource, v: &mut Validation) {
    v.not_empty_str("Host", "Host", r.host.as_deref());
    v.not_empty_str("RemotePath", "Remote Path", r.remote_path.as_deref());
    let local = r.local_path.as_deref().unwrap_or("");
    if !is_path_valid(local, PathValidation::CurrentOs) {
        v.fail(
            "LocalPath",
            format!("Invalid Path: '{local}'"),
            "PathValidator",
            local,
        );
    } else if tokio::fs::metadata(local).await.is_err() {
        v.fail(
            "LocalPath",
            format!("Path '{local}' does not exist"),
            "PathExistsValidator",
            local,
        );
    }
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<RemotePathMappingResource> {
    let m = RemotePathMappingService::new(state.core()?)
        .get(RemotePathMappingId::new(id))
        .await
        .map_err(get_error)?;
    Ok(to_resource(&m))
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<RemotePathMappingResource>>> {
    let all = RemotePathMappingService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all.iter().map(to_resource).collect()))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<RemotePathMappingResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<RemotePathMappingResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    validate(&r, &mut v).await;
    v.finish()?;
    let saved = RemotePathMappingService::new(state.core()?)
        .add(&from_resource(&r))
        .await
        .map_err(service_error)?;
    Ok(created(
        "remotepathmapping",
        saved.id.get(),
        to_resource(&saved),
    ))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<RemotePathMappingResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate(&r, &mut v).await;
    v.finish()?;
    validate_id(id)?;
    let saved = RemotePathMappingService::new(state.core()?)
        .update(&from_resource(&r))
        .await
        .map_err(service_error)?;
    let id = saved.id.get();
    Ok(accepted(
        "remotepathmapping",
        id,
        resource_for(&state, id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    RemotePathMappingService::new(state.core()?)
        .remove(RemotePathMappingId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}
