//! HTTP API for Sonarr: `axum` routes and API v3 resource types (DTOs),
//! wire-compatible with upstream `Sonarr.Api.V3` (`/api/v3/...`, `X-Api-Key`
//! auth, identical JSON field names and casing).
//!
//! Owner: the API module (this whole crate). Resource types stay in this
//! crate; never serialise domain or database types directly to the wire.
//!
//! Entry point: [`router`] with an [`AppState`] built from an
//! [`ApiConfig`] and the service handles in [`services`]. Serve it with
//! `into_make_service_with_connect_info::<SocketAddr>()` so the
//! local-address authentication bypass can see the client address.

#[macro_use]
pub mod json;

pub mod auth;
pub mod config;
pub mod controllers;
pub mod error;
pub mod extract;
pub mod middleware;
pub mod net;
pub mod paging;
pub mod query;
pub mod resources;
pub mod services;
pub mod state;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::Router;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};

pub use config::ApiConfig;
pub use error::{ApiError, ApiResult};
pub use state::AppState;

/// Builds the whole HTTP application.
///
/// Pipeline (outermost first): gzip → [`middleware::prepare_request`]
/// (forwarded headers, URL base, API path normalisation, starting-up 503,
/// version and cache headers) → routing → per group: CORS (API only) →
/// authorization → URL-base redirect → handler.
pub fn router(state: AppState) -> Router {
    let redirect = from_fn_with_state(state.clone(), middleware::redirect_outside_url_base);

    // `VersionedApiControllerAttribute.API_CORS_POLICY`: any origin, method
    // and header. Preflight requests are answered before authorization.
    let api_cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let api = Router::new()
        .nest("/api/v3", controllers::v3_routes())
        .merge(controllers::api_routes())
        .route_layer(redirect.clone())
        .route_layer(from_fn_with_state(state.clone(), auth::require_api_key))
        .layer(api_cors);

    let ui = controllers::ui_routes()
        .route_layer(redirect.clone())
        .route_layer(from_fn_with_state(state.clone(), auth::require_ui));

    let anonymous = controllers::anonymous_routes().route_layer(redirect);

    let app = Router::new()
        .merge(api)
        .merge(ui)
        .merge(anonymous)
        .fallback(fallback)
        .with_state(state.clone());

    Router::new()
        .fallback_service(app)
        .layer(from_fn_with_state(state, middleware::prepare_request))
        .layer(CompressionLayer::new())
}

/// Unmatched requests. `/api/*` and `/feed/*` are excluded from upstream's
/// static-file catch-all, so they are a bare 404. Other paths fall to the
/// frontend catch-all (UI policy): outside the URL base they get the
/// URL-base redirect after the UI check, otherwise
/// [`controllers::frontend::dispatch`] serves them.
async fn fallback(State(state): State<AppState>, req: Request) -> Response {
    let Some(ctx) = req
        .extensions()
        .get::<middleware::RequestContext>()
        .cloned()
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let excluded = ctx.is_api || middleware::strip_segments(&ctx.path, "/feed").is_some();
    if excluded {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !ctx.outside_url_base {
        return controllers::frontend::dispatch(state, req).await;
    }
    let config = state.config();
    let client = req
        .extensions()
        .get::<net::ClientInfo>()
        .cloned()
        .unwrap_or_default();
    if !auth::ui_authorized(&state, &config, req.headers(), &client).await {
        return auth::ui_challenge(
            &config,
            Some(&ctx),
            &client,
            req.uri().query(),
            req.headers(),
        );
    }
    middleware::url_base_redirect(&format!("{}{}", config.url_base, ctx.path_and_query()))
}

#[cfg(test)]
mod tests;
