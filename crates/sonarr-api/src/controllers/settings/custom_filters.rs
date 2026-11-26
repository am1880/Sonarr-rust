//! `CustomFilters/CustomFilterController.cs`: `customfilter` CRUD.

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sonarr_core::services::settings::{CustomFilter, CustomFilterId, CustomFilterService};

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::CustomFilterResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/customfilter", get(list).post(create))
        .route(
            "/customfilter/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

fn to_resource(f: &CustomFilter) -> CustomFilterResource {
    CustomFilterResource {
        id: f.id.0,
        r#type: Some(f.filter_type.clone()),
        label: Some(f.label.clone()),
        filters: Some(f.filters.clone()),
    }
}

fn from_resource(r: &CustomFilterResource) -> CustomFilter {
    CustomFilter {
        id: CustomFilterId(r.id),
        filter_type: r.r#type.clone().unwrap_or_default(),
        label: r.label.clone().unwrap_or_default(),
        filters: r.filters.clone().unwrap_or_default(),
    }
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<CustomFilterResource> {
    let f = CustomFilterService::new(state.core()?)
        .get(CustomFilterId(id))
        .await
        .map_err(get_error)?;
    Ok(to_resource(&f))
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<CustomFilterResource>>> {
    let all = CustomFilterService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all.iter().map(to_resource).collect()))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<CustomFilterResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<CustomFilterResource>,
) -> ApiResult<Response> {
    let saved = CustomFilterService::new(state.core()?)
        .add(&from_resource(&r))
        .await
        .map_err(service_error)?;
    Ok(created("customfilter", saved.id.0, to_resource(&saved)))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<CustomFilterResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.finish()?;
    validate_id(id)?;
    CustomFilterService::new(state.core()?)
        .update(&from_resource(&r))
        .await
        .map_err(service_error)?;
    Ok(accepted(
        "customfilter",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    CustomFilterService::new(state.core()?)
        .delete(CustomFilterId(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}
