//! `Profiles/Release/ReleaseProfileController.cs`: `releaseprofile` CRUD.
//!
//! The resource keeps schema 241's extra fields (`airDateRestriction`,
//! `airDateGracePeriod`, `allowSeasonPackWithoutAllEpisodesAired`,
//! `excludedTags`); v4 clients omit them, which reads as off/empty.

use std::collections::BTreeSet;

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sonarr_core::ids::{IndexerId, ReleaseProfileId, TagId};
use sonarr_core::services::settings::{ReleaseProfileService, TagService};

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::mappers::{
    parse_term_list, release_profile_from_resource, release_profile_resource,
};
use crate::resources::ReleaseProfileResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/releaseprofile", get(list).post(create))
        .route(
            "/releaseprofile/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

async fn validate(
    state: &AppState,
    r: &ReleaseProfileResource,
    v: &mut Validation,
) -> ApiResult<()> {
    let required = parse_term_list(r.required.as_ref(), "required")?;
    let ignored = parse_term_list(r.ignored.as_ref(), "ignored")?;
    let raw = |value: &Option<serde_json::Value>| -> Vec<String> {
        match value {
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        }
    };
    if required.is_empty()
        && ignored.is_empty()
        && !r.air_date_restriction
        && !r.allow_season_pack_without_all_episodes_aired
    {
        v.fail(
            "Required",
            "'Must contain' or 'Must not contain' is required",
            "",
            serde_json::Value::Null,
        );
    }
    if raw(&r.required).iter().any(|t| t.trim().is_empty()) {
        v.fail(
            "Required",
            "'Must contain' should not contain whitespaces or an empty string",
            "",
            serde_json::Value::Null,
        );
    }
    if raw(&r.ignored).iter().any(|t| t.trim().is_empty()) {
        v.fail(
            "Ignored",
            "'Must not contain' should not contain whitespaces or an empty string",
            "",
            serde_json::Value::Null,
        );
    }
    let ctx = state.core()?;
    if r.enabled
        && r.indexer_id != 0
        && !ReleaseProfileService::new(ctx)
            .indexer_exists(IndexerId::new(r.indexer_id))
            .await
            .map_err(service_error)?
    {
        v.fail(
            "IndexerId",
            "Indexer does not exist",
            "",
            serde_json::Value::Null,
        );
    }
    let tags: BTreeSet<i32> = r.tags.iter().flatten().copied().collect();
    let both: Vec<i32> = r
        .excluded_tags
        .iter()
        .flatten()
        .copied()
        .filter(|t| tags.contains(t))
        .collect();
    if !both.is_empty() {
        let tag_service = TagService::new(ctx);
        let mut labels = Vec::new();
        for id in &both {
            if let Ok(tag) = tag_service.get(TagId::new(*id)).await {
                labels.push(tag.label);
            }
        }
        v.fail(
            "ExcludedTags",
            format!(
                "'{}' cannot be in both 'Tags' and 'Excluded Tags'",
                labels.join(", ")
            ),
            "EmptyValidator",
            serde_json::Value::Null,
        );
    }
    Ok(())
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<ReleaseProfileResource> {
    let p = ReleaseProfileService::new(state.core()?)
        .get(ReleaseProfileId::new(id))
        .await
        .map_err(get_error)?;
    Ok(release_profile_resource(&p))
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<ReleaseProfileResource>>> {
    let all = ReleaseProfileService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(
        all.iter().map(release_profile_resource).collect(),
    ))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<ReleaseProfileResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<ReleaseProfileResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    validate(&state, &r, &mut v).await?;
    v.finish()?;
    let saved = ReleaseProfileService::new(state.core()?)
        .add(&release_profile_from_resource(&r)?)
        .await
        .map_err(service_error)?;
    let id = saved.id.get();
    Ok(created(
        "releaseprofile",
        id,
        resource_for(&state, id).await?,
    ))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<ReleaseProfileResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate(&state, &r, &mut v).await?;
    v.finish()?;
    validate_id(id)?;
    ReleaseProfileService::new(state.core()?)
        .update(&release_profile_from_resource(&r)?)
        .await
        .map_err(service_error)?;
    Ok(accepted(
        "releaseprofile",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    ReleaseProfileService::new(state.core()?)
        .delete(ReleaseProfileId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}
