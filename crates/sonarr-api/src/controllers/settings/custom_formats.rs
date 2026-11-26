//! `CustomFormats/CustomFormatController.cs`: `customformat` CRUD,
//! `GET customformat/schema`, `PUT/DELETE customformat/bulk`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use sonarr_core::custom_formats::{self as cf, Specification};
use sonarr_core::ids::CustomFormatId;
use sonarr_core::models::CustomFormat;
use sonarr_core::services::settings::CustomFormatService;

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::{ApiError, ApiResult};
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::mappers::{custom_format_resource, SpecificationSchema};
use crate::resources::{
    CustomFormatBulkResource, CustomFormatResource, CustomFormatSpecificationSchema, Field,
};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/customformat", get(list).post(create))
        .route("/customformat/schema", get(schema))
        .route(
            "/customformat/bulk",
            axum::routing::put(bulk_update).delete(bulk_delete),
        )
        .route(
            "/customformat/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

/// Core field schema → API `Field` (same camelCase wire shape).
pub(crate) fn api_fields(fields: &[cf::Field]) -> Vec<Field> {
    fields
        .iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

/// API `Field`s → core field schema.
pub(crate) fn core_fields(fields: Option<&Vec<Field>>) -> ApiResult<Vec<cf::Field>> {
    fields
        .into_iter()
        .flatten()
        .map(|f| {
            let v = serde_json::to_value(f).map_err(|e| ApiError::BadRequest(e.to_string()))?;
            serde_json::from_value(v).map_err(|e| ApiError::BadRequest(e.to_string()))
        })
        .collect()
}

fn describe(spec: &Specification) -> SpecificationSchema {
    let schema = cf::to_schema(spec);
    SpecificationSchema {
        implementation_name: schema.implementation_name,
        info_link: schema.info_link,
        fields: api_fields(&schema.fields),
    }
}

fn to_resource(format: &CustomFormat) -> CustomFormatResource {
    custom_format_resource(format, true, &describe)
}

fn schema_to_api(s: &cf::SpecificationSchema) -> CustomFormatSpecificationSchema {
    CustomFormatSpecificationSchema {
        id: 0,
        name: s.name.clone(),
        implementation: Some(s.implementation.clone()),
        implementation_name: s.implementation_name.clone(),
        info_link: s.info_link.clone(),
        negate: s.negate,
        required: s.required,
        fields: Some(api_fields(&s.fields)),
        presets: s
            .presets
            .as_ref()
            .map(|p| p.iter().map(schema_to_api).collect()),
    }
}

/// `CustomFormatResourceMapper.MapSpecification`.
fn spec_from_api(s: &CustomFormatSpecificationSchema) -> ApiResult<Specification> {
    let schema = cf::SpecificationSchema {
        name: s.name.clone(),
        implementation: s.implementation.clone().unwrap_or_default(),
        implementation_name: s.implementation_name.clone(),
        info_link: s.info_link.clone(),
        negate: s.negate,
        required: s.required,
        fields: core_fields(s.fields.as_ref())?,
        presets: None,
    };
    cf::from_schema(&schema).map_err(|e| ApiError::BadRequest(e.to_string()))
}

fn from_resource(r: &CustomFormatResource) -> ApiResult<CustomFormat> {
    Ok(CustomFormat {
        id: CustomFormatId::new(r.id),
        name: r.name.clone().unwrap_or_default(),
        include_custom_format_when_renaming: r.include_custom_format_when_renaming.unwrap_or(false),
        specifications: r
            .specifications
            .iter()
            .flatten()
            .map(spec_from_api)
            .collect::<ApiResult<_>>()?,
    })
}

/// The controller's `SharedValidator`, then each specification's own
/// validation (`Validate(model)`), as two separate failures.
async fn validate(state: &AppState, r: &CustomFormatResource) -> ApiResult<CustomFormat> {
    let mut v = Validation::new();
    v.not_empty_str("Name", "Name", r.name.as_deref());
    let all = CustomFormatService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    let name = r.name.clone().unwrap_or_default();
    if all.iter().any(|f| f.name == name && f.id.get() != r.id) {
        v.fail(
            "Name",
            "Must be unique.",
            "PredicateValidator",
            name.as_str(),
        );
    }
    let specs = r.specifications.as_deref().unwrap_or(&[]);
    if specs.is_empty() {
        v.fail(
            "Specifications",
            "'Specifications' must not be empty.",
            "NotEmptyValidator",
            serde_json::Value::Null,
        );
        v.custom("Must contain at least one Condition");
    }
    if specs
        .iter()
        .any(|s| s.name.as_deref().is_none_or(|n| n.trim().is_empty()))
    {
        v.custom("Condition name(s) cannot be empty or consist of only spaces");
    }
    v.finish()?;

    let model = from_resource(r)?;
    for spec in &model.specifications {
        let mut v = Validation::new();
        v.extend_core(spec.validate());
        v.finish()?;
    }
    Ok(model)
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<CustomFormatResource>>> {
    let all = CustomFormatService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all.iter().map(to_resource).collect()))
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<CustomFormatResource> {
    let f = CustomFormatService::new(state.core()?)
        .get(CustomFormatId::new(id))
        .await
        .map_err(get_error)?;
    Ok(to_resource(&f))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<CustomFormatResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<CustomFormatResource>,
) -> ApiResult<Response> {
    let model = validate(&state, &r).await?;
    let saved = CustomFormatService::new(state.core()?)
        .insert(&model)
        .await
        .map_err(service_error)?;
    Ok(created("customformat", saved.id.get(), to_resource(&saved)))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<CustomFormatResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.finish()?;
    let model = validate(&state, &r).await?;
    validate_id(id)?;
    CustomFormatService::new(state.core()?)
        .update(&model)
        .await
        .map_err(service_error)?;
    Ok(accepted(
        "customformat",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    CustomFormatService::new(state.core()?)
        .delete(CustomFormatId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}

async fn bulk_update(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<CustomFormatBulkResource>,
) -> ApiResult<Response> {
    let ids = r.ids.unwrap_or_default();
    if ids.is_empty() {
        return Err(ApiError::BadRequest("ids must be provided".into()));
    }
    let svc = CustomFormatService::new(state.core()?);
    let mut formats = Vec::with_capacity(ids.len());
    for id in ids {
        let mut f = svc
            .get(CustomFormatId::new(id))
            .await
            .map_err(service_error)?;
        if let Some(include) = r.include_custom_format_when_renaming {
            f.include_custom_format_when_renaming = include;
        }
        formats.push(f);
    }
    svc.update_many(&formats).await.map_err(service_error)?;
    let body: Vec<CustomFormatResource> = formats.iter().map(to_resource).collect();
    Ok(ApiJson::ok(body)
        .with_status(StatusCode::ACCEPTED)
        .into_response())
}

async fn bulk_delete(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<CustomFormatBulkResource>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ids: Vec<CustomFormatId> = r
        .ids
        .unwrap_or_default()
        .into_iter()
        .map(CustomFormatId::new)
        .collect();
    CustomFormatService::new(state.core()?)
        .delete_many(&ids)
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}

/// `GET customformat/schema`.
async fn schema(
    State(state): State<AppState>,
) -> ApiResult<ApiJson<Vec<CustomFormatSpecificationSchema>>> {
    let all = CustomFormatService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(
        cf::schema_templates(&all)
            .iter()
            .map(schema_to_api)
            .collect(),
    ))
}
