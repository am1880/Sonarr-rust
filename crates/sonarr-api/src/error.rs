//! Upstream's error model (`Sonarr.Http/ErrorManagement`, `REST/*Exception`,
//! FluentValidation failures).
//!
//! | upstream                                   | here                          | response                               |
//! |--------------------------------------------|-------------------------------|----------------------------------------|
//! | `BadRequestException(content)`             | [`ApiError::BadRequest`]      | 400 `{"message":"BadRequest: ..","content":..}` |
//! | `NotFoundException(content)`               | [`ApiError::NotFoundMessage`] | 404 `{"message":"NotFound: ..",..}`    |
//! | `TypedResults.NotFound()` / no route       | [`ApiError::NotFound`]        | 404, empty body                        |
//! | `MethodNotAllowedException`                | [`ApiError::MethodNotAllowed`]| 405 `{"message":"MethodNotAllowed",..}`|
//! | `ValidationException`                      | [`ApiError::Validation`]      | 400 `[{"propertyName",..}]`            |
//! | `NzbDroneClientException(status, msg)`     | [`ApiError::Client`]          | status `{"message":..}`                |
//! | `ModelNotFoundException`                   | [`ApiError::ModelNotFound`]   | 404 `{"message":..}`                   |
//! | `ModelConflictException`                   | [`ApiError::Conflict`]        | 409 `{"message":..}`                   |
//! | `InvalidOperationException`                | [`ApiError::InvalidOperation`]| 400 `{"message":..,"description":..}`  |
//! | API-key challenge                          | [`ApiError::Unauthorized`]    | 401, empty body                        |
//! | anything else                              | [`ApiError::Internal`]        | 500 `{"message":..,"description":..}`  |

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::json::JSON_CONTENT_TYPE;

/// Upstream `ErrorModel`: `{"message", "description", "content"}`, nulls
/// omitted.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ErrorModel {
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "description", skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "content", skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
}

impl ErrorModel {
    /// The model upstream builds from an `ApiException`: the message is the
    /// .NET `HttpStatusCode` name, followed by `": {content}"` when there is
    /// content.
    pub fn from_api_exception(status: StatusCode, content: Option<Value>) -> Self {
        let mut message = status_code_name(status).to_string();
        if let Some(c) = &content {
            let text = match c {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            message = format!("{message}: {text}");
        }
        Self {
            message: Some(message),
            description: None,
            content,
        }
    }
}

crate::api_enum! {
    /// FluentValidation `Severity`.
    pub enum Severity {
        Error = ("error", 0),
        Warning = ("warning", 1),
        Info = ("info", 2),
    }
}

/// A validation failure as upstream writes it (FluentValidation
/// `ValidationFailure` plus Sonarr's `NzbDroneValidationFailure` members,
/// which the frontend reads as `isWarning`, `infoLink`,
/// `detailedDescription`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ValidationFailure {
    #[serde(rename = "isWarning")]
    pub is_warning: bool,
    #[serde(rename = "propertyName", skip_serializing_if = "Option::is_none")]
    pub property_name: Option<String>,
    #[serde(rename = "errorMessage", skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(rename = "attemptedValue", skip_serializing_if = "Option::is_none")]
    pub attempted_value: Option<Value>,
    #[serde(rename = "customState", skip_serializing_if = "Option::is_none")]
    pub custom_state: Option<Value>,
    #[serde(rename = "severity")]
    pub severity: Severity,
    #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(
        rename = "formattedMessagePlaceholderValues",
        skip_serializing_if = "Option::is_none"
    )]
    pub formatted_message_placeholder_values: Option<serde_json::Map<String, Value>>,
    #[serde(rename = "infoLink", skip_serializing_if = "Option::is_none")]
    pub info_link: Option<String>,
    #[serde(
        rename = "detailedDescription",
        skip_serializing_if = "Option::is_none"
    )]
    pub detailed_description: Option<String>,
}

impl ValidationFailure {
    /// An error-level failure for `property` (upstream property names are
    /// PascalCase, e.g. `"Name"`).
    pub fn new(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            property_name: Some(property.into()),
            error_message: Some(message.into()),
            ..Default::default()
        }
    }

    /// Adds the value that failed validation.
    pub fn with_attempted_value(mut self, value: impl Into<Value>) -> Self {
        self.attempted_value = Some(value.into());
        self
    }

    /// Adds the FluentValidation validator name (`errorCode`, e.g.
    /// `"NotEmptyValidator"`).
    pub fn with_error_code(mut self, code: impl Into<String>) -> Self {
        self.error_code = Some(code.into());
        self
    }

    /// Marks the failure as a warning (`NzbDroneValidationState.IsWarning`).
    pub fn warning(mut self) -> Self {
        self.is_warning = true;
        self.severity = Severity::Warning;
        self
    }
}

/// Errors produced while handling API requests.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ApiError {
    /// `BadRequestException(content)`: 400 with an [`ErrorModel`].
    #[error("bad request: {0}")]
    BadRequest(String),

    /// Missing or wrong API key / credentials: 401, empty body (upstream's
    /// API-key handler only sets the status code).
    #[error("unauthorized")]
    Unauthorized,

    /// 404 with an empty body (`TypedResults.NotFound()`, unknown route).
    #[error("not found")]
    NotFound,

    /// `NotFoundException(content)`: 404 with an [`ErrorModel`].
    #[error("not found: {0}")]
    NotFoundMessage(String),

    /// `ModelNotFoundException` reaching the error pipeline: 404 with
    /// `{"message","description"}`.
    #[error("{0}")]
    ModelNotFound(String),

    /// `MethodNotAllowedException(content)`.
    #[error("method not allowed")]
    MethodNotAllowed(Option<String>),

    /// `ModelConflictException`: 409.
    #[error("{0}")]
    Conflict(String),

    /// `InvalidOperationException`: 400 with `{"message","description"}`.
    #[error("{0}")]
    InvalidOperation(String),

    /// `NzbDroneClientException`: the given status with `{"message","description"}`.
    #[error("{message}")]
    Client { status: StatusCode, message: String },

    /// FluentValidation failures: 400 with the failure array.
    #[error("validation failed")]
    Validation(Vec<ValidationFailure>),

    /// Any other failure: 500 with `{"message","description"}`.
    #[error("internal error: {0}")]
    Internal(String),

    /// ASP.NET `[ApiController]` model-binding failure (unparsable query
    /// value or JSON body): 400 `application/problem+json`
    /// `ValidationProblemDetails` with `(key, message)` errors.
    #[error("model binding failed")]
    ModelBinding(Vec<(String, String)>),

    /// ASP.NET's 415 for a body that is not JSON.
    #[error("unsupported media type")]
    UnsupportedMediaType,
}

impl ApiError {
    /// A single validation failure.
    pub fn validation(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Validation(vec![ValidationFailure::new(property, message)])
    }

    /// Status code upstream responds with.
    pub fn status(&self) -> StatusCode {
        match self {
            ApiError::BadRequest(_)
            | ApiError::InvalidOperation(_)
            | ApiError::Validation(_)
            | ApiError::ModelBinding(_) => StatusCode::BAD_REQUEST,
            ApiError::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::NotFound | ApiError::NotFoundMessage(_) | ApiError::ModelNotFound(_) => {
                StatusCode::NOT_FOUND
            }
            ApiError::MethodNotAllowed(_) => StatusCode::METHOD_NOT_ALLOWED,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::Client { status, .. } => *status,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// The JSON body upstream writes, if any.
    pub fn body(&self) -> Option<Value> {
        let exception = |message: &str| ErrorModel {
            message: Some(message.to_string()),
            description: Some(message.to_string()),
            content: None,
        };
        let model = match self {
            ApiError::Unauthorized | ApiError::NotFound => return None,
            ApiError::Validation(failures) => return serde_json::to_value(failures).ok(),
            ApiError::ModelBinding(errors) => {
                let mut map = serde_json::Map::new();
                for (key, message) in errors {
                    let entry = map
                        .entry(key.clone())
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let Value::Array(list) = entry {
                        list.push(Value::String(message.clone()));
                    }
                }
                return Some(serde_json::json!({
                    "type": "https://tools.ietf.org/html/rfc9110#section-15.5.1",
                    "title": "One or more validation errors occurred.",
                    "status": 400,
                    "errors": map,
                }));
            }
            ApiError::UnsupportedMediaType => {
                return Some(serde_json::json!({
                    "type": "https://tools.ietf.org/html/rfc9110#section-15.5.16",
                    "title": "Unsupported Media Type",
                    "status": 415,
                }));
            }
            ApiError::BadRequest(content) | ApiError::NotFoundMessage(content) => {
                ErrorModel::from_api_exception(self.status(), Some(Value::String(content.clone())))
            }
            ApiError::MethodNotAllowed(content) => {
                ErrorModel::from_api_exception(self.status(), content.clone().map(Value::String))
            }
            ApiError::ModelNotFound(m)
            | ApiError::Conflict(m)
            | ApiError::InvalidOperation(m)
            | ApiError::Internal(m) => exception(m),
            ApiError::Client { message, .. } => exception(message),
        };
        serde_json::to_value(model).ok()
    }
}

/// Response extension marking a 500 caused by a SQLite constraint failure;
/// [`crate::middleware::prepare_request`] turns it into upstream's 409 for
/// PUT and POST.
#[derive(Debug, Clone, Copy)]
pub struct ConstraintFailure;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let constraint = matches!(&self, ApiError::Internal(m) if m.contains("constraint failed"));
        let mut res = self.into_response_inner();
        if constraint {
            res.extensions_mut().insert(ConstraintFailure);
        }
        res
    }
}

impl ApiError {
    fn into_response_inner(self) -> Response {
        let status = self.status();
        if status.is_server_error() {
            tracing::error!(error = %self, "request failed");
        } else if matches!(self, ApiError::Validation(_)) {
            tracing::warn!("invalid request: {self}");
        }
        match self.body() {
            None => status.into_response(),
            Some(body) => {
                let problem = matches!(
                    self,
                    ApiError::ModelBinding(_) | ApiError::UnsupportedMediaType
                );
                let bytes = serde_json::to_vec_pretty(&body).unwrap_or_default();
                let mut res = (status, bytes).into_response();
                res.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(if problem {
                        "application/problem+json; charset=utf-8"
                    } else {
                        JSON_CONTENT_TYPE
                    }),
                );
                res
            }
        }
    }
}

/// Convenience alias for handler results.
pub type ApiResult<T> = Result<T, ApiError>;

/// The .NET `HttpStatusCode` enum member name for a status code.
pub fn status_code_name(status: StatusCode) -> &'static str {
    match status.as_u16() {
        400 => "BadRequest",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "NotFound",
        405 => "MethodNotAllowed",
        406 => "NotAcceptable",
        409 => "Conflict",
        410 => "Gone",
        415 => "UnsupportedMediaType",
        422 => "UnprocessableEntity",
        429 => "TooManyRequests",
        500 => "InternalServerError",
        501 => "NotImplemented",
        502 => "BadGateway",
        503 => "ServiceUnavailable",
        504 => "GatewayTimeout",
        _ => status.canonical_reason().unwrap_or("Unknown"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn api_exception_message_includes_status_name_and_content() {
        let body = ApiError::BadRequest("0 is not a valid ID".into())
            .body()
            .unwrap();
        assert_eq!(
            body,
            json!({"message": "BadRequest: 0 is not a valid ID", "content": "0 is not a valid ID"})
        );
        let body = ApiError::MethodNotAllowed(None).body().unwrap();
        assert_eq!(body, json!({"message": "MethodNotAllowed"}));
    }

    #[test]
    fn validation_failures_serialise_as_array() {
        let body = ApiError::Validation(vec![ValidationFailure::new("Name", "Should be unique")
            .with_attempted_value("x")
            .with_error_code("PredicateValidator")])
        .body()
        .unwrap();
        assert_eq!(
            body,
            json!([{
                "isWarning": false,
                "propertyName": "Name",
                "errorMessage": "Should be unique",
                "attemptedValue": "x",
                "severity": "error",
                "errorCode": "PredicateValidator"
            }])
        );
    }

    #[test]
    fn empty_bodies_for_challenge_and_typed_not_found() {
        assert!(ApiError::Unauthorized.body().is_none());
        assert!(ApiError::NotFound.body().is_none());
        assert_eq!(
            ApiError::Conflict("x".into()).status(),
            StatusCode::CONFLICT
        );
    }
}
