//! `Tags/TagController.cs` and `Tags/TagDetailsController.cs`: `tag` CRUD,
//! `tag/detail` and `tag/detail/{id}`. As in upstream v4, labels are not
//! validated; they are stored lower-cased.

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sonarr_core::ids::TagId;
use sonarr_core::services::settings::{Tag, TagDetails, TagService};

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::{TagDetailsResource, TagResource};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tag", get(list).post(create))
        .route("/tag/detail", get(details))
        .route("/tag/detail/{id}", get(detail_by_id))
        .route("/tag/{id}", get(get_by_id).put(update).delete(delete))
}

fn tag_resource(t: &Tag) -> TagResource {
    TagResource {
        id: t.id.get(),
        label: Some(t.label.clone()),
    }
}

fn details_resource(d: &TagDetails) -> TagDetailsResource {
    let u = &d.usage;
    TagDetailsResource {
        id: d.tag.id.get(),
        label: Some(d.tag.label.clone()),
        delay_profile_ids: Some(u.delay_profile_ids.clone()),
        import_list_ids: Some(u.import_list_ids.clone()),
        notification_ids: Some(u.notification_ids.clone()),
        restriction_ids: Some(u.restriction_ids.clone()),
        excluded_release_profile_ids: Some(u.excluded_release_profile_ids.clone()),
        indexer_ids: Some(u.indexer_ids.clone()),
        download_client_ids: Some(u.download_client_ids.clone()),
        auto_tag_ids: Some(u.auto_tag_ids.clone()),
        series_ids: Some(u.series_ids.clone()),
    }
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<TagResource>>> {
    let all = TagService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all.iter().map(tag_resource).collect()))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<TagResource>> {
    let t = TagService::new(state.core()?)
        .get(TagId::new(id))
        .await
        .map_err(get_error)?;
    Ok(ApiJson::typed(tag_resource(&t)))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<TagResource>,
) -> ApiResult<Response> {
    let label = r.label.unwrap_or_default();
    let tag = TagService::new(state.core()?)
        .add(&label)
        .await
        .map_err(service_error)?;
    Ok(created("tag", tag.id.get(), tag_resource(&tag)))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<TagResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.finish()?;
    validate_id(id)?;
    let svc = TagService::new(state.core()?);
    svc.update(&Tag {
        id: TagId::new(r.id),
        label: r.label.unwrap_or_default(),
    })
    .await
    .map_err(service_error)?;
    let saved = svc.get(TagId::new(r.id)).await.map_err(service_error)?;
    Ok(accepted("tag", r.id, tag_resource(&saved)))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    TagService::new(state.core()?)
        .delete(TagId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}

async fn details(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<TagDetailsResource>>> {
    let all = TagService::new(state.core()?)
        .all_details()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all.iter().map(details_resource).collect()))
}

async fn detail_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<TagDetailsResource>> {
    let d = TagService::new(state.core()?)
        .details(TagId::new(id))
        .await
        .map_err(get_error)?;
    Ok(ApiJson::typed(details_resource(&d)))
}
