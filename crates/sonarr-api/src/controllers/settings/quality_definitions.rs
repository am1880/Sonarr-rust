//! `Qualities/QualityDefinitionController.cs`: `qualitydefinition`
//! (`GET`, `GET /{id}`, `PUT /{id}`), `PUT qualitydefinition/update` and
//! `GET qualitydefinition/limits`.
//!
//! Sizes are presented per definition as the v4 API does; see
//! `sonarr_core::services::settings::QualityDefinitionService` for how
//! they map onto quality profile items at schema 241.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::Router;
use sonarr_core::ids::QualityDefinitionId;
use sonarr_core::services::settings::QualityDefinitionService;

use super::{accepted, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::mappers::{quality_definition_from_resource, quality_definition_resource};
use crate::resources::{QualityDefinitionLimitsResource, QualityDefinitionResource};
use crate::state::AppState;

/// `QualityDefinitionLimits.Min` (MB per minute).
const QUALITY_DEFINITION_LIMIT_MIN: i32 = 0;
/// `QualityDefinitionLimits.Max` (MB per minute).
const QUALITY_DEFINITION_LIMIT_MAX: i32 = 1000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/qualitydefinition", get(list))
        .route("/qualitydefinition/update", put(update_many))
        .route("/qualitydefinition/limits", get(limits))
        .route("/qualitydefinition/{id}", get(get_by_id).put(update))
}

fn num(v: f64) -> serde_json::Value {
    serde_json::Value::from(v)
}

fn check(
    v: &mut Validation,
    property: &str,
    display: &str,
    value: Option<f64>,
    min: f64,
    max: f64,
) {
    let Some(value) = value else { return };
    if value < min {
        v.fail(
            property,
            format!("'{display}' must be greater than or equal to '{min}'."),
            "GreaterThanOrEqualTo",
            num(value),
        );
    }
    if value > max {
        v.fail(
            property,
            format!("'{display}' must be less than or equal to '{max}'."),
            "LessThanOrEqualTo",
            num(value),
        );
    }
}

/// `QualityDefinitionResourceValidator`.
fn validate(r: &QualityDefinitionResource, v: &mut Validation) {
    let lo = f64::from(QUALITY_DEFINITION_LIMIT_MIN);
    let hi = f64::from(QUALITY_DEFINITION_LIMIT_MAX);
    check(
        v,
        "MinSize",
        "Min Size",
        r.min_size,
        lo,
        r.preferred_size.unwrap_or(hi),
    );
    check(
        v,
        "PreferredSize",
        "Preferred Size",
        r.preferred_size,
        r.min_size.unwrap_or(lo),
        r.max_size.unwrap_or(hi),
    );
    check(
        v,
        "MaxSize",
        "Max Size",
        r.max_size,
        r.preferred_size.unwrap_or(lo),
        hi,
    );
}

async fn all(state: &AppState) -> ApiResult<Vec<QualityDefinitionResource>> {
    Ok(QualityDefinitionService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?
        .iter()
        .map(quality_definition_resource)
        .collect())
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<QualityDefinitionResource>>> {
    Ok(ApiJson::ok(all(&state).await?))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<QualityDefinitionResource>> {
    let d = QualityDefinitionService::new(state.core()?)
        .get(QualityDefinitionId::new(id))
        .await
        .map_err(get_error)?;
    Ok(ApiJson::typed(quality_definition_resource(&d)))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<QualityDefinitionResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate(&r, &mut v);
    v.finish()?;
    validate_id(id)?;
    let model = quality_definition_from_resource(&r)?;
    let svc = QualityDefinitionService::new(state.core()?);
    svc.update(&model).await.map_err(service_error)?;
    let saved = svc.get(model.id).await.map_err(service_error)?;
    Ok(accepted(
        "qualitydefinition",
        r.id,
        quality_definition_resource(&saved),
    ))
}

async fn update_many(
    State(state): State<AppState>,
    ApiJsonBody(resources): ApiJsonBody<Vec<QualityDefinitionResource>>,
) -> ApiResult<Response> {
    for r in &resources {
        let mut v = Validation::new();
        validate(r, &mut v);
        v.finish()?;
    }
    let models = resources
        .iter()
        .map(quality_definition_from_resource)
        .collect::<ApiResult<Vec<_>>>()?;
    QualityDefinitionService::new(state.core()?)
        .update_many(&models)
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(all(&state).await?)
        .with_status(StatusCode::ACCEPTED)
        .into_response())
}

async fn limits() -> ApiJson<QualityDefinitionLimitsResource> {
    ApiJson::ok(QualityDefinitionLimitsResource {
        min: QUALITY_DEFINITION_LIMIT_MIN,
        max: QUALITY_DEFINITION_LIMIT_MAX,
    })
}
