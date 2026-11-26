//! `Profiles/Delay/DelayProfileController.cs`: `delayprofile` CRUD and
//! `PUT delayprofile/reorder/{id}?after=`.

use std::collections::BTreeSet;

use axum::extract::{RawQuery, State};
use axum::response::Response;
use axum::routing::{get, put};
use axum::Router;
use sonarr_core::ids::DelayProfileId;
use sonarr_core::services::settings::DelayProfileService;

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::{ApiError, ApiResult};
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers::{delay_profile_from_resource, delay_profile_resource};
use crate::resources::DelayProfileResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/delayprofile", get(list).post(create))
        .route("/delayprofile/reorder/{id}", put(reorder))
        .route(
            "/delayprofile/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

const DEFAULT_ID: i32 = DelayProfileService::DEFAULT_ID.get();

async fn validate(state: &AppState, r: &DelayProfileResource, v: &mut Validation) -> ApiResult<()> {
    let tags: BTreeSet<i32> = r.tags.iter().flatten().copied().collect();
    if r.id != DEFAULT_ID && tags.is_empty() {
        v.fail(
            "Tags",
            "'Tags' must not be empty.",
            "NotEmptyValidator",
            serde_json::Value::Null,
        );
    }
    if r.id == DEFAULT_ID && !tags.is_empty() {
        v.fail(
            "Tags",
            "Collection Must Be Empty",
            "EmptyCollectionValidator`1",
            serde_json::Value::Null,
        );
    }
    if !tags.is_empty() {
        let all = DelayProfileService::new(state.core()?)
            .all()
            .await
            .map_err(service_error)?;
        if all
            .iter()
            .any(|d| d.id.get() != r.id && d.tags.iter().any(|t| tags.contains(&t.get())))
        {
            v.fail(
                "Tags",
                "One or more tags is used in another profile",
                "DelayProfileTagInUseValidator",
                serde_json::Value::Null,
            );
        }
    }
    v.at_least("UsenetDelay", "Usenet Delay", r.usenet_delay.into(), 0);
    v.at_least("TorrentDelay", "Torrent Delay", r.torrent_delay.into(), 0);
    if !r.enable_usenet && !r.enable_torrent {
        v.custom("Either Usenet or Torrent should be enabled");
    }
    Ok(())
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<DelayProfileResource> {
    let p = DelayProfileService::new(state.core()?)
        .get(DelayProfileId::new(id))
        .await
        .map_err(get_error)?;
    Ok(delay_profile_resource(&p))
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<DelayProfileResource>>> {
    let all = DelayProfileService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(
        all.iter().map(delay_profile_resource).collect(),
    ))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<DelayProfileResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<DelayProfileResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    validate(&state, &r, &mut v).await?;
    v.finish()?;
    let saved = DelayProfileService::new(state.core()?)
        .add(&delay_profile_from_resource(&r))
        .await
        .map_err(service_error)?;
    let id = saved.id.get();
    Ok(created("delayprofile", id, resource_for(&state, id).await?))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<DelayProfileResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate(&state, &r, &mut v).await?;
    v.finish()?;
    validate_id(id)?;
    DelayProfileService::new(state.core()?)
        .update(&delay_profile_from_resource(&r))
        .await
        .map_err(service_error)?;
    Ok(accepted(
        "delayprofile",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    if id == DEFAULT_ID {
        return Err(ApiError::MethodNotAllowed(Some(
            "Cannot delete global delay profile".into(),
        )));
    }
    DelayProfileService::new(state.core()?)
        .delete(DelayProfileId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}

/// `PUT delayprofile/reorder/{id}?after={afterId}`.
async fn reorder(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    RawQuery(query): RawQuery,
) -> ApiResult<ApiJson<Vec<DelayProfileResource>>> {
    validate_id(id)?;
    let after: Option<i32> = QueryParams::parse(query.as_deref()).parse_opt("after")?;
    let all = DelayProfileService::new(state.core()?)
        .reorder(DelayProfileId::new(id), after.map(DelayProfileId::new))
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(
        all.iter().map(delay_profile_resource).collect(),
    ))
}
