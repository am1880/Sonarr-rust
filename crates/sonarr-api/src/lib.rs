//! HTTP API for Sonarr: `axum` routes and API v3 resource types (DTOs),
//! wire-compatible with upstream `Sonarr.Api.V3` (`/api/v3/...`, `X-Api-Key`
//! auth, identical JSON field names and casing).
//!
//! Owner: the API module (this whole crate). Resource types stay in this
//! crate; never serialise domain or database types directly to the wire.

/// Errors produced while handling API requests.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// The request was malformed or failed validation.
    #[error("bad request: {0}")]
    BadRequest(String),

    /// Missing or wrong API key / credentials.
    #[error("unauthorized")]
    Unauthorized,

    /// The requested resource does not exist.
    #[error("not found")]
    NotFound,

    /// Any other failure.
    #[error("internal error: {0}")]
    Internal(String),
}
