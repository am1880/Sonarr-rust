//! `ImportLists/ImportListExclusionController.cs`: `importlistexclusion`
//! CRUD (the plain list is deprecated upstream), `GET
//! importlistexclusion/paged` and `DELETE importlistexclusion/bulk`.

use axum::extract::{RawQuery, State};
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete as delete_route, get};
use axum::Router;
use sonarr_core::services::settings::{
    ExclusionSortKey, ImportListExclusion, ImportListExclusionId, ImportListExclusionService,
};

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::paging::{PagingRequest, PagingResource};
use crate::query::QueryParams;
use crate::resources::{
    ImportListExclusionBulkResource, ImportListExclusionResource, SortDirection,
};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/importlistexclusion", get(list).post(create))
        .route("/importlistexclusion/paged", get(paged))
        .route("/importlistexclusion/bulk", delete_route(bulk_delete))
        .route(
            "/importlistexclusion/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

fn to_resource(e: &ImportListExclusion) -> ImportListExclusionResource {
    ImportListExclusionResource {
        id: e.id.0,
        tvdb_id: e.tvdb_id,
        title: Some(e.title.clone()),
    }
}

fn from_resource(r: &ImportListExclusionResource) -> ImportListExclusion {
    ImportListExclusion {
        id: ImportListExclusionId(r.id),
        tvdb_id: r.tvdb_id,
        title: r.title.clone().unwrap_or_default(),
    }
}

async fn validate(
    svc: &ImportListExclusionService,
    r: &ImportListExclusionResource,
    v: &mut Validation,
) -> ApiResult<()> {
    if r.tvdb_id == 0 {
        v.fail(
            "TvdbId",
            "'Tvdb Id' must not be empty.",
            "NotEmptyValidator",
            r.tvdb_id,
        );
    } else if svc
        .all()
        .await
        .map_err(service_error)?
        .iter()
        .any(|e| e.tvdb_id == r.tvdb_id && e.id.0 != r.id)
    {
        v.fail(
            "TvdbId",
            "This exclusion has already been added.",
            "ImportListExclusionExistsValidator",
            r.tvdb_id,
        );
    }
    v.not_empty_str("Title", "Title", r.title.as_deref());
    Ok(())
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<ImportListExclusionResource> {
    let e = ImportListExclusionService::new(state.core()?)
        .get(ImportListExclusionId(id))
        .await
        .map_err(get_error)?;
    Ok(to_resource(&e))
}

/// Deprecated upstream (`[Obsolete]`): answered with `Deprecation: true`.
async fn list(State(state): State<AppState>) -> ApiResult<Response> {
    let all = ImportListExclusionService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    let body: Vec<ImportListExclusionResource> = all.iter().map(to_resource).collect();
    let mut res = ApiJson::ok(body).into_response();
    res.headers_mut()
        .insert("Deprecation", HeaderValue::from_static("true"));
    Ok(res)
}

async fn paged(
    State(state): State<AppState>,
    RawQuery(query): RawQuery,
) -> ApiResult<ApiJson<PagingResource<ImportListExclusionResource>>> {
    let q = QueryParams::parse(query.as_deref());
    let spec = PagingRequest::from_query(&q)?.to_spec(
        &["id", "title", "tvdbId"],
        "id",
        SortDirection::Descending,
    );
    let key = ExclusionSortKey::parse(&spec.sort_key).unwrap_or(ExclusionSortKey::Id);
    let ascending = spec.sort_direction == SortDirection::Ascending;
    let (rows, total) = ImportListExclusionService::new(state.core()?)
        .paged(key, ascending, spec.page, spec.page_size)
        .await
        .map_err(service_error)?;
    let records = rows.iter().map(to_resource).collect();
    Ok(ApiJson::ok(spec.into_resource(
        i32::try_from(total).unwrap_or(i32::MAX),
        records,
    )))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<ImportListExclusionResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<ImportListExclusionResource>,
) -> ApiResult<Response> {
    let svc = ImportListExclusionService::new(state.core()?);
    let mut v = Validation::new();
    validate(&svc, &r, &mut v).await?;
    v.finish()?;
    let saved = svc.add(&from_resource(&r)).await.map_err(service_error)?;
    Ok(created(
        "importlistexclusion",
        saved.id.0,
        to_resource(&saved),
    ))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<ImportListExclusionResource>,
) -> ApiResult<Response> {
    let svc = ImportListExclusionService::new(state.core()?);
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate(&svc, &r, &mut v).await?;
    v.finish()?;
    validate_id(id)?;
    svc.update(&from_resource(&r))
        .await
        .map_err(service_error)?;
    Ok(accepted(
        "importlistexclusion",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    ImportListExclusionService::new(state.core()?)
        .delete(ImportListExclusionId(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}

async fn bulk_delete(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<ImportListExclusionBulkResource>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ids: Vec<ImportListExclusionId> = r
        .ids
        .unwrap_or_default()
        .into_iter()
        .map(ImportListExclusionId)
        .collect();
    ImportListExclusionService::new(state.core()?)
        .delete_many(&ids)
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}
