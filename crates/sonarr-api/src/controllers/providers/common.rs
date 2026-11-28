//! Upstream `Sonarr.Api.V3/ProviderControllerBase.cs` and
//! `ProviderResource.cs`, written once and instantiated per provider kind
//! through [`ProviderApi`].

use std::collections::BTreeSet;

use async_trait::async_trait;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sonarr_core::app::{ResourceAction, ResourceEvent};
use sonarr_core::services::providers::{
    info_link, FieldSelectOption, ImplementationInfo, ProviderDefinition, ProviderError,
    ProviderFailure, ProviderField, ProviderKind, ProviderMessageKind, ProviderService,
    SubmittedField,
};

use crate::error::{ApiError, ApiResult, ValidationFailure};
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::{
    ApplyTags, Field, PrivacyLevel, ProviderMessage, ProviderMessageType, SelectOption,
};
use crate::state::AppState;

/// The provider fields every resource shares (upstream
/// `ProviderResource<T>`).
#[derive(Debug, Clone, Default)]
pub struct CommonResource {
    pub id: i32,
    pub name: Option<String>,
    pub fields: Option<Vec<Field>>,
    pub implementation_name: Option<String>,
    pub implementation: Option<String>,
    pub config_contract: Option<String>,
    pub info_link: Option<String>,
    pub message: Option<ProviderMessage>,
    pub tags: Option<Vec<i32>>,
}

/// Upstream `ProviderBulkResource<T>`.
#[derive(Debug, Clone, Default)]
pub struct CommonBulk {
    pub ids: Vec<i32>,
    pub tags: Option<Vec<i32>>,
    pub apply_tags: ApplyTags,
}

/// Bulk body of kinds without bulk endpoints.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NoBulk {}

/// One provider controller: the resource type and its mapping.
#[async_trait]
pub trait ProviderApi: Send + Sync + 'static {
    type Kind: ProviderKind;
    type Resource: Serialize + DeserializeOwned + Default + Clone + Send + Sync + 'static;
    type Bulk: DeserializeOwned + Send + Sync + 'static;

    /// Whether `PUT /bulk` and `DELETE /bulk` exist (not for notifications
    /// and metadata, whose upstream overrides are `[NonAction]`).
    const HAS_BULK: bool;

    fn common(resource: &Self::Resource) -> CommonResource;

    /// The resource of `definition`, given the shared fields already mapped.
    fn to_resource(
        common: CommonResource,
        definition: &ProviderDefinition<<Self::Kind as ProviderKind>::Extra>,
        info: Option<&ImplementationInfo>,
    ) -> Self::Resource;

    fn set_presets(resource: &mut Self::Resource, presets: Vec<Self::Resource>);

    /// The kind-specific definition fields from the resource (upstream
    /// `ToModel` overrides).
    fn extra(
        resource: &Self::Resource,
        existing: Option<&<Self::Kind as ProviderKind>::Extra>,
    ) -> <Self::Kind as ProviderKind>::Extra;

    /// The controller's extra `SharedValidator` rules.
    async fn validate_resource(
        _state: &AppState,
        _resource: &Self::Resource,
    ) -> ApiResult<Vec<ValidationFailure>> {
        Ok(Vec::new())
    }

    fn bulk_common(_bulk: &Self::Bulk) -> CommonBulk {
        CommonBulk::default()
    }

    /// Upstream `ProviderBulkResourceMapper.UpdateModel`.
    fn apply_bulk(_bulk: &Self::Bulk, _extra: &mut <Self::Kind as ProviderKind>::Extra) {}
}

type Def<A> = ProviderDefinition<<<A as ProviderApi>::Kind as ProviderKind>::Extra>;

/// The routes of one provider controller, mounted at `/{resource}`.
pub fn routes<A: ProviderApi>() -> Router<AppState> {
    let base = format!("/{}", A::Kind::RESOURCE);
    let mut router = Router::new()
        .route(&base, get(list::<A>).post(create::<A>))
        .route(&format!("{base}/schema"), get(schema::<A>))
        .route(&format!("{base}/test"), post(test::<A>))
        .route(&format!("{base}/testall"), post(test_all::<A>))
        .route(&format!("{base}/action/{{name}}"), post(action::<A>))
        .route(
            &format!("{base}/{{id}}"),
            get(get_one::<A>).put(update::<A>).delete(delete_one::<A>),
        );
    if A::HAS_BULK {
        router = router.route(
            &format!("{base}/bulk"),
            put(bulk_update::<A>).delete(bulk_delete::<A>),
        );
    }
    router
}

fn service<A: ProviderApi>(state: &AppState) -> ApiResult<ProviderService<A::Kind>> {
    let ctx = state.core()?;
    Ok(ProviderService::<A::Kind>::new(ctx)
        .with_instance_name(state.config().instance_name.clone()))
}

pub(crate) fn provider_error(e: ProviderError) -> ApiError {
    match e {
        ProviderError::NotFound { .. } => ApiError::NotFound,
        ProviderError::UnknownImplementation { .. } | ProviderError::Invalid(_) => {
            ApiError::BadRequest(e.to_string())
        }
        other => ApiError::Internal(other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Mapping
// ---------------------------------------------------------------------------

/// A core field as the wire `Field`.
pub fn field_resource(f: ProviderField) -> Field {
    Field {
        order: f.order,
        name: Some(f.name),
        label: f.label,
        unit: f.unit,
        help_text: f.help_text,
        help_text_warning: f.help_text_warning,
        help_link: f.help_link,
        value: if f.value.is_null() {
            None
        } else {
            Some(f.value)
        },
        r#type: Some(f.field_type),
        advanced: f.advanced,
        select_options: f
            .select_options
            .map(|o| o.into_iter().map(select_option).collect()),
        select_options_provider_action: f.select_options_provider_action,
        section: f.section,
        hidden: f.hidden,
        privacy: PrivacyLevel::from_name(&f.privacy).unwrap_or_default(),
        placeholder: f.placeholder,
        is_float: f.is_float,
    }
}

fn select_option(o: FieldSelectOption) -> SelectOption {
    SelectOption {
        value: o.value,
        name: Some(o.name),
        order: o.order,
        hint: o.hint,
    }
}

fn message(info: Option<&ImplementationInfo>) -> Option<ProviderMessage> {
    info.and_then(|i| i.message.as_ref())
        .map(|m| ProviderMessage {
            message: Some(m.message.clone()),
            r#type: match m.kind {
                ProviderMessageKind::Info => ProviderMessageType::Info,
                ProviderMessageKind::Warning => ProviderMessageType::Warning,
                ProviderMessageKind::Error => ProviderMessageType::Error,
            },
        })
}

/// Upstream `ProviderResourceMapper.ToResource` (after
/// `SetProviderCharacteristics`).
pub fn resource<A: ProviderApi>(svc: &ProviderService<A::Kind>, d: &Def<A>) -> A::Resource {
    let info = svc.implementation_info(&d.implementation);
    let common = CommonResource {
        id: d.id,
        name: Some(d.name.clone()),
        fields: Some(svc.fields(d).into_iter().map(field_resource).collect()),
        implementation_name: Some(
            info.as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_else(|| d.implementation.clone()),
        ),
        implementation: Some(d.implementation.clone()),
        config_contract: Some(d.config_contract.clone()),
        info_link: Some(info_link(&d.implementation)),
        message: message(info.as_ref()),
        tags: Some(d.tags.iter().copied().collect()),
    };
    A::to_resource(common, d, info.as_ref())
}

/// Upstream `ProviderResourceMapper.ToModel`.
fn to_model<A: ProviderApi>(
    svc: &ProviderService<A::Kind>,
    r: &A::Resource,
    existing: Option<&Def<A>>,
) -> Def<A> {
    let common = A::common(r);
    let implementation = common.implementation.clone().unwrap_or_default();
    let submitted: Vec<SubmittedField> = common
        .fields
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| {
            Some(SubmittedField {
                name: f.name?,
                value: f.value.unwrap_or(Value::Null),
            })
        })
        .collect();
    let settings = svc.read_settings(&implementation, &submitted, existing);
    ProviderDefinition {
        id: common.id,
        name: common.name.unwrap_or_default(),
        implementation,
        config_contract: common.config_contract.unwrap_or_default(),
        settings,
        tags: common.tags.unwrap_or_default().into_iter().collect(),
        extra: A::extra(r, existing.map(|e| &e.extra)),
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// FluentValidation's display name of a property (`"ConfigContract"` ->
/// `"Config Contract"`).
pub fn display_name(property: &str) -> String {
    let mut out = String::new();
    for (i, c) in property.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// FluentValidation `NotEmpty`.
pub fn not_empty(property: &str, value: Option<&str>) -> Option<ValidationFailure> {
    if value.is_some_and(|v| !v.trim().is_empty()) {
        return None;
    }
    let mut f = ValidationFailure::new(
        property,
        format!("'{}' must not be empty.", display_name(property)),
    )
    .with_error_code("NotEmptyValidator");
    f.attempted_value = Some(
        value
            .map(|v| Value::String(v.into()))
            .unwrap_or(Value::Null),
    );
    Some(f)
}

/// FluentValidation `GreaterThan(0)` (upstream `ValidId`).
pub fn valid_id(property: &str, value: i32) -> Option<ValidationFailure> {
    (value <= 0).then(|| {
        ValidationFailure::new(
            property,
            format!("'{}' must be greater than '0'.", display_name(property)),
        )
        .with_attempted_value(value)
        .with_error_code("GreaterThanValidator")
    })
}

async fn shared_validation<A: ProviderApi>(
    state: &AppState,
    svc: &ProviderService<A::Kind>,
    r: &A::Resource,
) -> ApiResult<Vec<ValidationFailure>> {
    let c = A::common(r);
    let mut failures = Vec::new();
    failures.extend(not_empty("Name", c.name.as_deref()));
    if let Some(name) = c.name.as_deref() {
        let all = svc.all().await.map_err(provider_error)?;
        if all
            .iter()
            .any(|p| p.name.to_lowercase() == name.to_lowercase() && p.id != c.id)
        {
            failures.push(
                ValidationFailure::new("Name", "Should be unique")
                    .with_attempted_value(name)
                    .with_error_code("PredicateValidator"),
            );
        }
    }
    failures.extend(not_empty("Implementation", c.implementation.as_deref()));
    failures.extend(not_empty("ConfigContract", c.config_contract.as_deref()));
    failures.extend(A::validate_resource(state, r).await?);
    Ok(failures)
}

fn wire_failure(f: ProviderFailure) -> ValidationFailure {
    let mut v = ValidationFailure::new(f.property_name, f.error_message);
    if f.is_warning {
        v = v.warning();
    }
    v.detailed_description = f.detailed_description;
    v.info_link = f.info_link;
    v
}

/// Upstream `VerifyValidationResult`.
fn verify(failures: Vec<ProviderFailure>, include_warnings: bool) -> ApiResult<()> {
    let has_errors = failures.iter().any(|f| !f.is_warning);
    if include_warnings && !failures.is_empty() {
        return Err(ApiError::Validation(
            failures.into_iter().map(wire_failure).collect(),
        ));
    }
    if has_errors {
        return Err(ApiError::Validation(
            failures
                .into_iter()
                .filter(|f| !f.is_warning)
                .map(wire_failure)
                .collect(),
        ));
    }
    Ok(())
}

async fn run_test<A: ProviderApi>(
    svc: &ProviderService<A::Kind>,
    d: &Def<A>,
    include_warnings: bool,
) -> ApiResult<()> {
    let failures = svc.test(d).await.map_err(provider_error)?;
    verify(failures, include_warnings)
}

fn known_implementation<A: ProviderApi>(
    svc: &ProviderService<A::Kind>,
    d: &Def<A>,
) -> ApiResult<()> {
    if svc.implementation_info(&d.implementation).is_none() {
        return Err(ApiError::Validation(vec![ValidationFailure::new(
            "Implementation",
            format!("Unknown implementation '{}'", d.implementation),
        )
        .with_attempted_value(d.implementation.clone())]));
    }
    Ok(())
}

fn publish(state: &AppState, name: &str, action: ResourceAction, resource: Option<Value>) {
    if let Ok(ctx) = state.core() {
        ctx.events().publish(ResourceEvent {
            name: name.to_string(),
            action,
            resource,
        });
    }
}

fn force(query: &QueryParams, key: &str) -> ApiResult<bool> {
    query.bool(key, false)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn list<A: ProviderApi>(
    State(state): State<AppState>,
) -> ApiResult<ApiJson<Vec<A::Resource>>> {
    let svc = service::<A>(&state)?;
    let mut all: Vec<(String, A::Resource)> = svc
        .all()
        .await
        .map_err(provider_error)?
        .iter()
        .map(|d| (d.name.to_lowercase(), resource::<A>(&svc, d)))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(ApiJson::ok(all.into_iter().map(|(_, r)| r).collect()))
}

async fn get_one<A: ProviderApi>(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<A::Resource>> {
    let svc = service::<A>(&state)?;
    let d = svc
        .find(id)
        .await
        .map_err(provider_error)?
        .ok_or(ApiError::NotFound)?;
    Ok(ApiJson::ok(resource::<A>(&svc, &d)))
}

async fn schema<A: ProviderApi>(
    State(state): State<AppState>,
) -> ApiResult<ApiJson<Vec<A::Resource>>> {
    let svc = service::<A>(&state)?;
    let out = svc
        .default_definitions()
        .into_iter()
        .map(|(_, template, presets)| {
            let mut r = resource::<A>(&svc, &template);
            A::set_presets(
                &mut r,
                presets.iter().map(|p| resource::<A>(&svc, p)).collect(),
            );
            r
        })
        .collect();
    Ok(ApiJson::ok(out))
}

async fn create<A: ProviderApi>(
    State(state): State<AppState>,
    query: QueryParams,
    ApiJsonBody(body): ApiJsonBody<A::Resource>,
) -> ApiResult<Response> {
    let force_save = force(&query, "forceSave")?;
    let svc = service::<A>(&state)?;
    let mut failures = shared_validation::<A>(&state, &svc, &body).await?;
    if A::common(&body).fields.is_none() {
        failures.push(
            ValidationFailure::new("Fields", "'Fields' must not be empty.")
                .with_error_code("NotNullValidator"),
        );
    }
    if !failures.is_empty() {
        return Err(ApiError::Validation(failures));
    }
    let mut d = to_model::<A>(&svc, &body, None);
    known_implementation::<A>(&svc, &d)?;
    if ProviderService::<A::Kind>::is_enabled(&d) {
        verify(svc.validate_settings(&d).await, !force_save)?;
        d.id = 0;
        run_test::<A>(&svc, &d, !force_save).await?;
    }
    let created = svc.create(d).await.map_err(provider_error)?;
    let created = svc.get(created.id).await.map_err(provider_error)?;
    let r = resource::<A>(&svc, &created);
    publish(
        &state,
        A::Kind::RESOURCE,
        ResourceAction::Created,
        serde_json::to_value(&r).ok(),
    );
    Ok(ApiJson::ok(r)
        .with_status(StatusCode::CREATED)
        .into_response())
}

async fn update<A: ProviderApi>(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: QueryParams,
    ApiJsonBody(mut body): ApiJsonBody<A::Resource>,
) -> ApiResult<Response> {
    let id: i32 = id.parse().map_err(|_| ApiError::NotFound)?;
    let force_save = force(&query, "forceSave")?;
    let svc = service::<A>(&state)?;
    let body_id = A::common(&body).id;
    if body_id == 0 {
        body = with_id::<A>(body, id)?;
    }
    let body_id = A::common(&body).id;
    let mut failures = shared_validation::<A>(&state, &svc, &body).await?;
    failures.extend(valid_id("Id", body_id));
    if !failures.is_empty() {
        return Err(ApiError::Validation(failures));
    }
    let existing = match svc.find(id).await.map_err(provider_error)? {
        Some(e) => Some(e),
        None => svc.find(body_id).await.map_err(provider_error)?,
    };
    let Some(existing) = existing else {
        return Err(ApiError::NotFound);
    };
    let mut d = to_model::<A>(&svc, &body, Some(&existing));
    d.id = existing.id;
    known_implementation::<A>(&svc, &d)?;
    let enabled = ProviderService::<A::Kind>::is_enabled(&d);
    if enabled {
        verify(svc.validate_settings(&d).await, !force_save)?;
    }
    let changed = svc.has_changed(&d, &existing);
    if enabled && !force_save && changed {
        run_test::<A>(&svc, &d, true).await?;
    }
    if changed {
        svc.update(&d).await.map_err(provider_error)?;
    }
    let saved = svc.get(existing.id).await.map_err(provider_error)?;
    let r = resource::<A>(&svc, &saved);
    if changed {
        publish(
            &state,
            A::Kind::RESOURCE,
            ResourceAction::Updated,
            serde_json::to_value(&r).ok(),
        );
    }
    Ok(ApiJson::ok(r)
        .with_status(StatusCode::ACCEPTED)
        .into_response())
}

/// The resource with `id` set (route id mapped onto the body, upstream
/// `RestController.OnActionExecuting`).
fn with_id<A: ProviderApi>(body: A::Resource, id: i32) -> ApiResult<A::Resource> {
    let mut v = serde_json::to_value(&body).map_err(|e| ApiError::Internal(e.to_string()))?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("id".into(), json!(id));
    }
    serde_json::from_value(v).map_err(|e| ApiError::Internal(e.to_string()))
}

async fn delete_one<A: ProviderApi>(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<Value>> {
    validate_id(id)?;
    let svc = service::<A>(&state)?;
    svc.delete(id).await.map_err(provider_error)?;
    publish(
        &state,
        A::Kind::RESOURCE,
        ResourceAction::Deleted,
        Some(json!({ "id": id })),
    );
    Ok(ApiJson::ok(json!({})))
}

async fn test<A: ProviderApi>(
    State(state): State<AppState>,
    query: QueryParams,
    ApiJsonBody(body): ApiJsonBody<A::Resource>,
) -> ApiResult<ApiJson<Value>> {
    let force_test = force(&query, "forceTest")?;
    let svc = service::<A>(&state)?;
    let failures = shared_validation::<A>(&state, &svc, &body).await?;
    if !failures.is_empty() {
        return Err(ApiError::Validation(failures));
    }
    let c = A::common(&body);
    let existing = if c.id > 0 {
        svc.find(c.id).await.map_err(provider_error)?
    } else {
        None
    };
    let d = to_model::<A>(&svc, &body, existing.as_ref());
    known_implementation::<A>(&svc, &d)?;
    verify(svc.validate_settings(&d).await, !force_test)?;
    run_test::<A>(&svc, &d, true).await?;
    Ok(ApiJson::ok(json!({})))
}

/// Upstream `ProviderTestAllResult`.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderTestAllResult {
    pub id: i32,
    #[serde(rename = "isValid")]
    pub is_valid: bool,
    #[serde(rename = "validationFailures")]
    pub validation_failures: Vec<ValidationFailure>,
}

async fn test_all<A: ProviderApi>(State(state): State<AppState>) -> ApiResult<Response> {
    let svc = service::<A>(&state)?;
    let results: Vec<ProviderTestAllResult> = svc
        .test_all()
        .await
        .map_err(provider_error)?
        .into_iter()
        .map(|r| ProviderTestAllResult {
            id: r.id,
            is_valid: r.is_valid(),
            validation_failures: r
                .validation_failures
                .into_iter()
                .map(wire_failure)
                .collect(),
        })
        .collect();
    let status = if results.iter().any(|r| !r.is_valid) {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    };
    Ok(ApiJson::ok(results).with_status(status).into_response())
}

async fn action<A: ProviderApi>(
    State(state): State<AppState>,
    Path(name): Path<String>,
    query: QueryParams,
    ApiJsonBody(body): ApiJsonBody<A::Resource>,
) -> ApiResult<ApiJson<Value>> {
    let svc = service::<A>(&state)?;
    let c = A::common(&body);
    let existing = if c.id > 0 {
        svc.find(c.id).await.map_err(provider_error)?
    } else {
        None
    };
    let d = to_model::<A>(&svc, &body, existing.as_ref());
    let data = svc
        .request_action(&d, &name, query.pairs())
        .await
        .map_err(provider_error)?;
    Ok(ApiJson::ok(data.unwrap_or_else(|| json!({}))))
}

/// Bulk bodies that are not an object are a model-binding error; this
/// reads the shared fields.
async fn bulk_update<A: ProviderApi>(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<A::Bulk>,
) -> ApiResult<Response> {
    let c = A::bulk_common(&body);
    if c.ids.is_empty() {
        return Err(ApiError::BadRequest("ids must be provided".into()));
    }
    let svc = service::<A>(&state)?;
    let mut definitions = svc.get_many(&c.ids).await.map_err(|e| match e {
        ProviderError::NotFound { .. } => ApiError::ModelNotFound(e.to_string()),
        other => provider_error(other),
    })?;
    for d in &mut definitions {
        if let Some(tags) = &c.tags {
            match c.apply_tags {
                ApplyTags::Add => d.tags.extend(tags.iter().copied()),
                ApplyTags::Remove => {
                    for t in tags {
                        d.tags.remove(t);
                    }
                }
                ApplyTags::Replace => d.tags = tags.iter().copied().collect::<BTreeSet<i32>>(),
            }
        }
        A::apply_bulk(&body, &mut d.extra);
    }
    svc.update_many(&definitions)
        .await
        .map_err(provider_error)?;
    let resources: Vec<A::Resource> = definitions.iter().map(|d| resource::<A>(&svc, d)).collect();
    for r in &resources {
        publish(
            &state,
            A::Kind::RESOURCE,
            ResourceAction::Updated,
            serde_json::to_value(r).ok(),
        );
    }
    Ok(ApiJson::ok(resources)
        .with_status(StatusCode::ACCEPTED)
        .into_response())
}

async fn bulk_delete<A: ProviderApi>(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<A::Bulk>,
) -> ApiResult<ApiJson<Value>> {
    let c = A::bulk_common(&body);
    let svc = service::<A>(&state)?;
    svc.delete_many(&c.ids).await.map_err(provider_error)?;
    for id in &c.ids {
        publish(
            &state,
            A::Kind::RESOURCE,
            ResourceAction::Deleted,
            Some(json!({ "id": id })),
        );
    }
    Ok(ApiJson::ok(json!({})))
}
