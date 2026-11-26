//! `AutoTagging/AutoTaggingController.cs`: `autotagging` CRUD and
//! `GET autotagging/schema`.

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sonarr_core::ids::{AutoTaggingId, TagId};
use sonarr_core::services::settings::{
    auto_tagging_implementations, AutoTag, AutoTagSpecification, AutoTaggingService,
};

use super::custom_formats::{api_fields, core_fields};
use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::{AutoTaggingResource, AutoTaggingSpecificationSchema};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/autotagging", get(list).post(create))
        .route("/autotagging/schema", get(schema))
        .route(
            "/autotagging/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

fn spec_schema(s: &AutoTagSpecification) -> AutoTaggingSpecificationSchema {
    AutoTaggingSpecificationSchema {
        id: 0,
        name: (!s.name.is_empty()).then(|| s.name.clone()),
        implementation: Some(s.kind.type_name().to_owned()),
        implementation_name: Some(s.kind.implementation_name().to_owned()),
        negate: s.negate,
        required: s.required,
        fields: Some(api_fields(&s.fields())),
    }
}

/// `AutoTaggingResourceMapper.ToResource`.
fn to_resource(t: &AutoTag) -> AutoTaggingResource {
    AutoTaggingResource {
        id: t.id.get(),
        name: Some(t.name.clone()),
        remove_tags_automatically: t.remove_tags_automatically,
        tags: Some(t.tags.iter().map(|t| t.get()).collect()),
        specifications: Some(t.specifications.iter().map(spec_schema).collect()),
    }
}

/// `AutoTaggingResourceMapper.ToModel`.
fn from_resource(r: &AutoTaggingResource) -> ApiResult<AutoTag> {
    let specifications = r
        .specifications
        .iter()
        .flatten()
        .map(|s| {
            AutoTagSpecification::from_fields(
                s.implementation.as_deref().unwrap_or(""),
                s.name.clone().unwrap_or_default(),
                s.negate,
                s.required,
                &core_fields(s.fields.as_ref())?,
            )
            .map_err(service_error)
        })
        .collect::<ApiResult<_>>()?;
    Ok(AutoTag {
        id: AutoTaggingId::new(r.id),
        name: r.name.clone().unwrap_or_default(),
        remove_tags_automatically: r.remove_tags_automatically,
        tags: r.tags.iter().flatten().map(|t| TagId::new(*t)).collect(),
        specifications,
    })
}

async fn validate(state: &AppState, r: &AutoTaggingResource) -> ApiResult<AutoTag> {
    let mut v = Validation::new();
    v.not_empty_str("Name", "Name", r.name.as_deref());
    let all = AutoTaggingService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    let name = r.name.clone().unwrap_or_default();
    if all.iter().any(|t| t.name == name && t.id.get() != r.id) {
        v.fail(
            "Name",
            "Must be unique.",
            "PredicateValidator",
            name.as_str(),
        );
    }
    if r.tags.as_ref().is_none_or(Vec::is_empty) {
        v.fail(
            "Tags",
            "'Tags' must not be empty.",
            "NotEmptyValidator",
            serde_json::Value::Null,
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

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<AutoTaggingResource>>> {
    let all = AutoTaggingService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all.iter().map(to_resource).collect()))
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<AutoTaggingResource> {
    let t = AutoTaggingService::new(state.core()?)
        .get(AutoTaggingId::new(id))
        .await
        .map_err(get_error)?;
    Ok(to_resource(&t))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<AutoTaggingResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<AutoTaggingResource>,
) -> ApiResult<Response> {
    let model = validate(&state, &r).await?;
    let saved = AutoTaggingService::new(state.core()?)
        .insert(&model)
        .await
        .map_err(service_error)?;
    Ok(created("autotagging", saved.id.get(), to_resource(&saved)))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<AutoTaggingResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    v.finish()?;
    let model = validate(&state, &r).await?;
    validate_id(id)?;
    AutoTaggingService::new(state.core()?)
        .update(&model)
        .await
        .map_err(service_error)?;
    Ok(accepted(
        "autotagging",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    AutoTaggingService::new(state.core()?)
        .delete(AutoTaggingId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}

/// `GET autotagging/schema`: one default specification per implementation.
async fn schema() -> ApiJson<Vec<AutoTaggingSpecificationSchema>> {
    ApiJson::ok(
        auto_tagging_implementations()
            .into_iter()
            .map(|kind| {
                spec_schema(&AutoTagSpecification {
                    name: String::new(),
                    negate: false,
                    required: false,
                    kind,
                })
            })
            .collect(),
    )
}
