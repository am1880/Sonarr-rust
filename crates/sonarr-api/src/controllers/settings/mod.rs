//! Controllers for the `settings` feature area: config pages, quality
//! profiles and definitions, custom formats, delay / release profiles,
//! tags, remote path mappings, auto tagging, import list exclusions,
//! custom filters, indexer flags and naming.
//!
//! Behaviour and resource shapes follow upstream's stable (v4) branch
//! `Sonarr.Api.V3`; storage follows schema 241 (see
//! `sonarr_core::services::settings`).

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde::Serialize;
use sonarr_core::services::settings::SettingsError;

use crate::error::{ApiError, ValidationFailure};
use crate::json::ApiJson;
use crate::state::AppState;

mod auto_tagging;
mod config;
mod custom_filters;
mod custom_formats;
mod delay_profiles;
mod import_list_exclusions;
mod indexer_flags;
mod language_profiles;
mod naming;
mod quality_definitions;
mod quality_profiles;
mod release_profiles;
mod remote_path_mappings;
mod tags;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(config::routes())
        .merge(naming::routes())
        .merge(quality_profiles::routes())
        .merge(quality_definitions::routes())
        .merge(custom_formats::routes())
        .merge(auto_tagging::routes())
        .merge(delay_profiles::routes())
        .merge(release_profiles::routes())
        .merge(tags::routes())
        .merge(remote_path_mappings::routes())
        .merge(import_list_exclusions::routes())
        .merge(custom_filters::routes())
        .merge(indexer_flags::routes())
        .merge(language_profiles::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

/// Maps a service error to upstream's error pipeline response.
pub(crate) fn service_error(e: SettingsError) -> ApiError {
    match e {
        SettingsError::NotFound { .. } => ApiError::ModelNotFound(e.to_string()),
        SettingsError::QualityProfileInUse(_) => ApiError::Client {
            status: StatusCode::BAD_REQUEST,
            message: e.to_string(),
        },
        SettingsError::Conflict(m) => ApiError::Conflict(m),
        SettingsError::InvalidOperation(m) => ApiError::InvalidOperation(m),
        SettingsError::Invalid(m) => ApiError::BadRequest(m),
        SettingsError::Db(_) => ApiError::Internal(e.to_string()),
    }
}

/// `GetResourceByIdWithErrorHandler`: a missing model is a bare 404.
pub(crate) fn get_error(e: SettingsError) -> ApiError {
    match e {
        SettingsError::NotFound { .. } => ApiError::NotFound,
        other => service_error(other),
    }
}

/// Collects FluentValidation-style failures.
#[derive(Debug, Default)]
pub(crate) struct Validation(Vec<ValidationFailure>);

impl Validation {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Adds a failure with its validator name and attempted value.
    pub(crate) fn fail(
        &mut self,
        property: &str,
        message: impl Into<String>,
        code: &str,
        attempted: impl Into<serde_json::Value>,
    ) {
        let mut f = ValidationFailure::new(property, message);
        if !code.is_empty() {
            f = f.with_error_code(code);
        }
        let attempted = attempted.into();
        if !attempted.is_null() {
            f = f.with_attempted_value(attempted);
        }
        self.0.push(f);
    }

    /// `context.AddFailure(message)` on a whole-object rule (empty property
    /// name).
    pub(crate) fn custom(&mut self, message: impl Into<String>) {
        self.0.push(ValidationFailure::new("", message));
    }

    /// `NotEmpty` on a string (null, empty or whitespace).
    pub(crate) fn not_empty_str(&mut self, property: &str, display: &str, value: Option<&str>) {
        if value.is_none_or(|v| v.trim().is_empty()) {
            self.fail(
                property,
                format!("'{display}' must not be empty."),
                "NotEmptyValidator",
                value.map(serde_json::Value::from).unwrap_or_default(),
            );
        }
    }

    /// `GreaterThanOrEqualTo(min)` on an int.
    pub(crate) fn at_least(&mut self, property: &str, display: &str, value: i64, min: i64) {
        if value < min {
            self.fail(
                property,
                format!("'{display}' must be greater than or equal to '{min}'."),
                "GreaterThanOrEqualValidator",
                value,
            );
        }
    }

    pub(crate) fn extend_core(
        &mut self,
        failures: impl IntoIterator<Item = sonarr_core::custom_formats::ValidationFailure>,
    ) {
        for f in failures {
            self.0
                .push(ValidationFailure::new(f.property_name, f.error_message));
        }
    }

    /// `Err(ValidationException)` when anything failed.
    pub(crate) fn finish(self) -> Result<(), ApiError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(ApiError::Validation(self.0))
        }
    }
}

/// `RestController`'s PUT handling: the route id fills a body id of 0,
/// then upstream's `IdValidator` requires a positive id.
pub(crate) fn put_id(body_id: &mut i32, route_id: i32, validation: &mut Validation) {
    if *body_id == 0 {
        *body_id = route_id;
    }
    if *body_id <= 0 {
        validation.fail(
            "Id",
            "'Id' must be greater than '0'.",
            "GreaterThanValidator",
            *body_id,
        );
    }
}

/// `CreatedAtAction`: 201 with a `Location` header and the resource.
pub(crate) fn created<T: Serialize>(resource_path: &str, id: i32, body: T) -> Response {
    with_location(
        ApiJson::ok(body).with_status(StatusCode::CREATED),
        resource_path,
        id,
    )
}

/// `AcceptedAtAction`: 202 with a `Location` header and the resource.
pub(crate) fn accepted<T: Serialize>(resource_path: &str, id: i32, body: T) -> Response {
    with_location(
        ApiJson::ok(body).with_status(StatusCode::ACCEPTED),
        resource_path,
        id,
    )
}

fn with_location<T: Serialize>(json: ApiJson<T>, resource_path: &str, id: i32) -> Response {
    let mut res = json.into_response();
    if let Ok(v) = HeaderValue::from_str(&format!("/api/v3/{resource_path}/{id}")) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// A `void` action's response: 200 with no body.
pub(crate) fn empty_ok() -> Response {
    StatusCode::OK.into_response()
}
