//! Controllers for the `frontend` feature area: the web UI bundle
//! (upstream `StaticResourceController` and mappers), Forms login
//! (`AuthenticationController`) and `config/host`.
//!
//! Routing: `GET`/`POST /login` and `GET /logout` are explicit anonymous
//! routes. Every other unmatched path reaches the router's fallback, which
//! keeps `/api/*` and `/feed/*` a bare 404, handles requests outside the URL
//! base, and hands the rest to [`dispatch`]: upstream's static-resource
//! catch-all, applying the per-route policy itself (`/login` and
//! `/content/**` anonymous, everything else under the UI policy), since
//! ASP.NET matches those routes case-insensitively. Routes registered by
//! other controllers (e.g. `/initialize.json`, `/MediaCover/*`) win.

pub mod context;
pub mod host_config;
pub mod login;
pub mod static_files;

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use chrono::Utc;

pub use context::{FormsSessions, Frontend, HostConfigStore};

use crate::auth::{ui_authorized, ui_challenge};
use crate::middleware::{strip_segments, RequestContext};
use crate::net::ClientInfo;
use crate::state::AppState;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    host_config::routes()
}

/// Routes under the UI policy (frontend pages and assets). The UI pages
/// are served by the catch-all in [`anonymous_routes`], which checks the
/// UI policy itself.
pub fn ui_routes() -> Router<AppState> {
    Router::new()
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
        .route("/login", get(login_page).post(login::login))
        .route("/logout", get(login::logout))
}

async fn login_page(State(state): State<AppState>, req: Request) -> Response {
    dispatch(state, req).await
}

/// The static-resource catch-all for unmatched paths inside the URL base
/// (called from the router's fallback).
pub async fn dispatch(state: AppState, req: Request) -> Response {
    let frontend = req.extensions().get::<Arc<Frontend>>().cloned();
    let Some(ctx) = req.extensions().get::<RequestContext>().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // `{**path:regex(^(?!(api|feed)/).*)}`, and unknown API routes.
    if ctx.is_api || strip_segments(&ctx.path, "/feed").is_some() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return StatusCode::NOT_FOUND.into_response();
    }
    let config = state.config();
    let path = ctx.path.clone();

    // `[AllowAnonymous] login` and `/content/{**path}`.
    if path.eq_ignore_ascii_case("/login") || path.eq_ignore_ascii_case("/login/") {
        return static_files::map_resource(frontend.as_deref(), &config, "login").await;
    }
    if let Some(rest) = strip_segments(&path, "/content") {
        let rest = rest.trim_start_matches('/');
        return static_files::map_resource(
            frontend.as_deref(),
            &config,
            &format!("Content/{rest}"),
        )
        .await;
    }

    // `Index` under the UI policy.
    let client = req
        .extensions()
        .get::<ClientInfo>()
        .cloned()
        .unwrap_or_default();
    if !ui_authorized(&state, &config, req.headers(), &client).await {
        return ui_challenge(
            &config,
            Some(&ctx),
            &client,
            req.uri().query(),
            req.headers(),
        );
    }
    let mut res = static_files::map_resource(frontend.as_deref(), &config, &path).await;

    // Sliding expiration: re-issue the session cookie past its half-life.
    if let Some(sessions) = frontend.as_ref().and_then(|f| f.sessions()) {
        let now = Utc::now();
        if let Some(ticket) = sessions.ticket(req.headers(), now) {
            if ticket.needs_renewal(now) {
                let cookie = sessions.set_cookie(
                    &ticket.renewed(now),
                    &ctx.path_base,
                    client.scheme == "https",
                );
                context::append_set_cookie(res.headers_mut(), &cookie);
            }
        }
    }
    res
}
