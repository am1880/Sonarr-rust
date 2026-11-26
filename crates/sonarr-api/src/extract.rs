//! Request extractors with upstream's rejection behaviour.

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::header;
use axum::http::request::Parts;
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// An `{id:int}` route segment. A non-integer segment is a 404 with an
/// empty body, as when ASP.NET's route constraint does not match.
///
/// Register the route as `/{id}`; the extractor reads the last path
/// parameter named `id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdPath(pub i32);

impl<S: Send + Sync> FromRequestParts<S> for IdPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let params =
            axum::extract::Path::<std::collections::HashMap<String, String>>::from_request_parts(
                parts, state,
            )
            .await
            .map_err(|_| ApiError::NotFound)?;
        params
            .get("id")
            .and_then(|v| v.parse::<i32>().ok())
            .map(IdPath)
            .ok_or(ApiError::NotFound)
    }
}

/// `RestController.ValidateId`: ids must be positive, else
/// `BadRequestException("{id} is not a valid ID")`.
pub fn validate_id(id: i32) -> Result<(), ApiError> {
    if id <= 0 {
        Err(ApiError::BadRequest(format!("{id} is not a valid ID")))
    } else {
        Ok(())
    }
}

/// A JSON request body bound like ASP.NET's `[FromBody]`: a non-JSON
/// content type is a 415, an empty or malformed body a 400
/// `ValidationProblemDetails`.
#[derive(Debug, Clone)]
pub struct ApiJsonBody<T>(pub T);

impl<S, T> FromRequest<S> for ApiJsonBody<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let is_json = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|ct| {
                let mime = ct
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                mime == "application/json" || mime == "text/json" || mime.ends_with("+json")
            })
            .unwrap_or(false);
        if !is_json {
            return Err(ApiError::UnsupportedMediaType);
        }
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|e| ApiError::ModelBinding(vec![("$".into(), e.body_text())]))?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Err(ApiError::ModelBinding(vec![(
                String::new(),
                "A non-empty request body is required.".into(),
            )]));
        }
        serde_json::from_slice(&bytes)
            .map(ApiJsonBody)
            .map_err(|e| ApiError::ModelBinding(vec![("$".into(), e.to_string())]))
    }
}
