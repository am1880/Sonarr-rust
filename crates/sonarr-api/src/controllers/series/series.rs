//! `Series/SeriesController.cs`, `SeriesEditorController.cs`,
//! `SeriesLookupController.cs`, `SeriesFolderController.cs`,
//! `SeriesImportController.cs` and `SeasonPass/SeasonPassController.cs`
//! (upstream v4).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use serde_json::json;
use sonarr_core::app::{ResourceAction, ResourceEvent};
use sonarr_core::ids::{QualityProfileId, SeriesId, TagId};
use sonarr_core::services::series::{
    ApplyTags as CoreApplyTags, SeasonPassSeries, SeriesEditorChanges, SeriesService,
};
use sonarr_core::tv::monitoring::MonitoringOptions;

use super::resource::{
    api_error, load_series_resource, lookup_resource, series_resource, ResourceContext,
    SeriesEditorRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers;
use crate::resources::{ApplyTags, SeasonPassResource, SeriesResource};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/series", get(list).post(add))
        .route("/series/lookup", get(lookup))
        .route("/series/import", post(import))
        .route("/series/editor", put(editor_save).delete(editor_delete))
        .route(
            "/series/{id}",
            get(get_by_id).put(update).delete(delete_one),
        )
        .route("/series/{id}/folder", get(folder))
        .route("/seasonpass", post(season_pass))
}

/// Publishes a `series` SignalR-style change.
pub fn publish(state: &AppState, action: ResourceAction, resource: &SeriesResource) {
    if let Ok(core) = state.core() {
        core.events().publish(ResourceEvent {
            name: "series".into(),
            action,
            resource: serde_json::to_value(resource).ok(),
        });
    }
}

fn service(state: &AppState) -> ApiResult<SeriesService> {
    super::install_hooks(state);
    Ok(SeriesService::new(state.core()?))
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<SeriesResource>>> {
    let svc = service(&state)?;
    let include_images = q.bool("includeSeasonImages", false)?;
    let series = match q.parse_opt::<i32>("tvdbId")? {
        Some(tvdb) => svc
            .find_by_tvdb_id(tvdb)
            .await
            .map_err(api_error)?
            .into_iter()
            .collect(),
        None => svc.all().await.map_err(api_error)?,
    };
    let rc = ResourceContext::load(&svc, &state.config().url_base, &series).await?;
    let mut out = Vec::with_capacity(series.len());
    for s in &series {
        out.push(series_resource(svc.context(), &rc, s, include_images).await);
    }
    Ok(ApiJson::ok(out))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    q: QueryParams,
) -> ApiResult<ApiJson<SeriesResource>> {
    validate_id(id)?;
    let svc = service(&state)?;
    let include_images = q.bool("includeSeasonImages", false)?;
    let Some(series) = svc.find(SeriesId::new(id)).await.map_err(api_error)? else {
        return Err(ApiError::NotFound);
    };
    let resource =
        load_series_resource(&svc, &state.config().url_base, &series, include_images).await?;
    Ok(ApiJson::ok(resource))
}

async fn add(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<SeriesResource>,
) -> ApiResult<ApiJson<SeriesResource>> {
    let svc = service(&state)?;
    let model = mappers::series_from_resource(&body)?;
    let failures = svc.validate_new(&model).await.map_err(api_error)?;
    if !failures.is_empty() {
        return Err(api_error(
            sonarr_core::services::series::SeriesError::Validation(failures),
        ));
    }
    let added = svc.add(model).await.map_err(api_error)?;
    let resource = load_series_resource(&svc, &state.config().url_base, &added, false).await?;
    publish(&state, ResourceAction::Created, &resource);
    Ok(ApiJson::ok(resource).with_status(StatusCode::CREATED))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    q: QueryParams,
    ApiJsonBody(mut body): ApiJsonBody<SeriesResource>,
) -> ApiResult<ApiJson<SeriesResource>> {
    // `RestPutById`: the route id wins over a missing body id.
    if body.id == 0 {
        body.id = id;
    }
    validate_id(body.id)?;
    let move_files = q.bool("moveFiles", false)?;
    let svc = service(&state)?;
    let model = mappers::series_from_resource(&body)?;
    let updated = svc.update(model, move_files).await.map_err(api_error)?;
    let resource = load_series_resource(&svc, &state.config().url_base, &updated, false).await?;
    publish(&state, ResourceAction::Updated, &resource);
    Ok(ApiJson::ok(resource).with_status(StatusCode::ACCEPTED))
}

async fn delete_one(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    q: QueryParams,
) -> ApiResult<Response> {
    validate_id(id)?;
    let delete_files = q.bool("deleteFiles", false)?;
    let exclusion = q.bool("addImportListExclusion", false)?;
    let svc = service(&state)?;
    let series = svc.get(SeriesId::new(id)).await.map_err(api_error)?;
    let resource = load_series_resource(&svc, &state.config().url_base, &series, false).await?;
    svc.delete(&[series.id], delete_files, exclusion)
        .await
        .map_err(api_error)?;
    publish(&state, ResourceAction::Deleted, &resource);
    Ok(StatusCode::OK.into_response())
}

async fn lookup(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<SeriesResource>>> {
    let term = q.get("term").unwrap_or_default().to_string();
    if term.trim().is_empty() {
        return Ok(ApiJson::ok(Vec::new()));
    }
    let svc = service(&state)?;
    let results = svc.lookup(&term).await.map_err(api_error)?;
    let url_base = state.config().url_base.clone();
    let mut out = Vec::with_capacity(results.len());
    for s in &results {
        out.push(lookup_resource(&svc, &url_base, s).await?);
    }
    Ok(ApiJson::ok(out))
}

async fn import(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<Vec<SeriesResource>>,
) -> ApiResult<ApiJson<Vec<SeriesResource>>> {
    let svc = service(&state)?;
    let models = body
        .iter()
        .map(mappers::series_from_resource)
        .collect::<Result<Vec<_>, _>>()?;
    let added = svc.import(models).await.map_err(api_error)?;
    let url_base = state.config().url_base.clone();
    let mut out = Vec::with_capacity(added.len());
    for s in &added {
        let resource = super::resource::base_resource(svc.context(), &url_base, s, false).await;
        publish(&state, ResourceAction::Created, &resource);
        out.push(resource);
    }
    Ok(ApiJson::ok(out))
}

async fn folder(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let svc = service(&state)?;
    let series = svc.get(SeriesId::new(id)).await.map_err(api_error)?;
    let folder = svc.series_folder(&series).await.map_err(api_error)?;
    Ok(ApiJson::ok(json!({ "folder": folder })))
}

fn editor_changes(r: &SeriesEditorRequest) -> SeriesEditorChanges {
    SeriesEditorChanges {
        series_ids: r.series_ids.iter().copied().map(SeriesId::new).collect(),
        monitored: r.monitored,
        monitor_new_items: r.monitor_new_items.map(mappers::new_item_monitor_from_api),
        quality_profile_id: r.quality_profile_id.map(QualityProfileId::new),
        series_type: r.series_type.map(mappers::series_type_from_api),
        season_folder: r.season_folder,
        root_folder_path: r.root_folder_path.clone(),
        tags: r
            .tags
            .as_ref()
            .map(|t| t.iter().copied().map(TagId::new).collect()),
        apply_tags: match r.apply_tags {
            ApplyTags::Add => CoreApplyTags::Add,
            ApplyTags::Remove => CoreApplyTags::Remove,
            ApplyTags::Replace => CoreApplyTags::Replace,
        },
        move_files: r.move_files,
    }
}

async fn editor_save(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<SeriesEditorRequest>,
) -> ApiResult<ApiJson<Vec<SeriesResource>>> {
    let svc = service(&state)?;
    let updated = svc
        .bulk_edit(editor_changes(&body))
        .await
        .map_err(api_error)?;
    let rc = ResourceContext::load(&svc, &state.config().url_base, &updated).await?;
    let mut out = Vec::with_capacity(updated.len());
    for s in &updated {
        let resource = series_resource(svc.context(), &rc, s, false).await;
        publish(&state, ResourceAction::Updated, &resource);
        out.push(resource);
    }
    Ok(ApiJson::ok(out).with_status(StatusCode::ACCEPTED))
}

async fn editor_delete(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<SeriesEditorRequest>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let svc = service(&state)?;
    let ids: Vec<SeriesId> = body.series_ids.iter().copied().map(SeriesId::new).collect();
    let deleted = svc
        .delete(&ids, body.delete_files, body.add_import_list_exclusion)
        .await
        .map_err(api_error)?;
    let url_base = state.config().url_base.clone();
    for s in &deleted {
        let resource = super::resource::base_resource(svc.context(), &url_base, s, false).await;
        publish(&state, ResourceAction::Deleted, &resource);
    }
    Ok(ApiJson::ok(json!({})))
}

async fn season_pass(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<SeasonPassResource>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let svc = service(&state)?;
    let updates = body
        .series
        .iter()
        .flatten()
        .map(|s| SeasonPassSeries {
            id: SeriesId::new(s.id),
            monitored: s.monitored,
            seasons: s
                .seasons
                .iter()
                .flatten()
                .map(|season| (season.season_number, season.monitored))
                .collect(),
        })
        .collect();
    let monitoring = body.monitoring_options.as_ref().map(|o| MonitoringOptions {
        ignore_episodes_with_files: o.ignore_episodes_with_files,
        ignore_episodes_without_files: o.ignore_episodes_without_files,
        monitor: mappers::monitor_type_from_api(o.monitor),
    });
    let updated = svc
        .season_pass(updates, monitoring)
        .await
        .map_err(api_error)?;
    let rc = ResourceContext::load(&svc, &state.config().url_base, &updated).await?;
    for s in &updated {
        let resource = series_resource(svc.context(), &rc, s, false).await;
        publish(&state, ResourceAction::Updated, &resource);
    }
    Ok(ApiJson::ok(json!({})).with_status(StatusCode::ACCEPTED))
}
