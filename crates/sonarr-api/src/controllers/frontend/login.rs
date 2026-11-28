//! Forms login, upstream v4 `Sonarr.Http/Authentication/AuthenticationController`
//! + `AuthenticationService`: `POST /login`, `GET /logout`.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Form};
use chrono::Utc;
use serde::Deserialize;
use sonarr_core::services::auth::{SessionTicket, UserService};

use super::context::{append_set_cookie, Frontend};
use crate::auth::percent_encode;
use crate::middleware::RequestContext;
use crate::net::ClientInfo;
use crate::resources::AuthenticationType;
use crate::state::AppState;

/// `LoginResource` (form fields).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LoginForm {
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(rename = "rememberMe")]
    pub remember_me: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ReturnUrl {
    #[serde(rename = "returnUrl")]
    pub return_url: Option<String>,
}

/// `IUrlHelper.IsLocalUrl`.
pub fn is_local_url(url: &str) -> bool {
    let b = url.as_bytes();
    match b {
        [] => false,
        [b'/'] => true,
        [b'/', second, ..] => *second != b'/' && *second != b'\\',
        [b'~', b'/', ..] => true,
        [b'~'] => false,
        _ => false,
    }
}

/// v4 `Login`'s redirect target after a successful sign-in.
pub fn redirect_target(url_base: &str, return_url: Option<&str>) -> String {
    match return_url.filter(|u| !u.trim().is_empty() && is_local_url(u)) {
        None => format!("{url_base}/"),
        Some(u) if url_base.is_empty() || u.starts_with(url_base) => u.to_string(),
        Some(u) => format!("{url_base}{u}"),
    }
}

pub(crate) fn redirect(location: &str) -> Response {
    let mut res = StatusCode::FOUND.into_response();
    if let Ok(v) = HeaderValue::from_str(location) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

fn remote_ip(client: &ClientInfo) -> String {
    client
        .remote_ip
        .map(|ip| ip.to_string())
        .unwrap_or_default()
}

/// `POST /login`.
pub async fn login(
    State(state): State<AppState>,
    frontend: Option<Extension<Arc<Frontend>>>,
    ctx: Option<Extension<RequestContext>>,
    client: Option<Extension<ClientInfo>>,
    Query(query): Query<ReturnUrl>,
    Form(form): Form<LoginForm>,
) -> Response {
    let config = state.config();
    let path_base = ctx.map(|c| c.0.path_base).unwrap_or_default();
    let client = client.map(|c| c.0).unwrap_or_default();
    let return_url = query.return_url.unwrap_or_default();
    let failed = || {
        redirect(&format!(
            "{path_base}/login?returnUrl={}&loginFailed=true",
            percent_encode(&return_url)
        ))
    };

    let Some(sessions) = frontend.as_ref().and_then(|f| f.sessions().cloned()) else {
        tracing::error!(target: "sonarr::Auth", "Forms login is not available: no session store");
        return failed();
    };
    // v4 `AuthenticationService.Login`: no login when the method is None.
    if config.authentication_method == AuthenticationType::None {
        return failed();
    }
    let Ok(core) = state.core() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let users = UserService::new(core.main_db());
    let password = form.password.unwrap_or_default();
    // The sign-in page asks for the password only (there is one account):
    // without a username, the account's own name is used. Clients that
    // send a username, as upstream's page does, are checked against it.
    let username = match form.username.filter(|u| !u.trim().is_empty()) {
        Some(u) => u,
        None => match users.find_user().await {
            Ok(user) => user.map(|u| u.username).unwrap_or_default(),
            Err(e) => {
                tracing::error!(target: "sonarr::Auth", "Login failed: {e}");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        },
    };
    let user = match users.find_user_by_credentials(&username, &password).await {
        Ok(u) => u,
        Err(e) => {
            tracing::error!(target: "sonarr::Auth", "Login failed: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let Some(user) = user else {
        tracing::warn!(
            target: "sonarr::Auth",
            "Auth-Failure ip {} username '{}'",
            remote_ip(&client),
            username
        );
        return failed();
    };
    tracing::info!(
        target: "sonarr::Auth",
        "Auth-Success ip {} username '{}'",
        remote_ip(&client),
        username
    );

    let persistent = form.remember_me.as_deref() == Some("on");
    let ticket = SessionTicket::new(&user.username, &user.identifier, persistent, Utc::now());
    let mut res = redirect(&redirect_target(
        &config.url_base,
        Some(return_url.as_str()),
    ));
    append_set_cookie(
        res.headers_mut(),
        &sessions.set_cookie(&ticket, &path_base, client.scheme == "https"),
    );
    res
}

/// `GET /logout`.
pub async fn logout(
    State(state): State<AppState>,
    frontend: Option<Extension<Arc<Frontend>>>,
    ctx: Option<Extension<RequestContext>>,
    client: Option<Extension<ClientInfo>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let config = state.config();
    let path_base = ctx.map(|c| c.0.path_base).unwrap_or_default();
    let client = client.map(|c| c.0).unwrap_or_default();
    let mut res = redirect(&format!("{}/", config.url_base));
    if let Some(sessions) = frontend.as_ref().and_then(|f| f.sessions()) {
        if config.authentication_method != AuthenticationType::None {
            if let Some(t) = sessions.ticket(&headers, Utc::now()) {
                tracing::info!(
                    target: "sonarr::Auth",
                    "Auth-Logout ip {} username '{}'",
                    remote_ip(&client),
                    t.username
                );
            }
        }
        append_set_cookie(
            res.headers_mut(),
            &sessions.delete_cookie(&path_base, client.scheme == "https"),
        );
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_urls() {
        assert!(is_local_url("/"));
        assert!(is_local_url("/series"));
        assert!(is_local_url("~/x"));
        assert!(!is_local_url("//evil.com"));
        assert!(!is_local_url("/\\evil.com"));
        assert!(!is_local_url("https://evil.com"));
        assert!(!is_local_url(""));
    }

    #[test]
    fn redirect_targets() {
        assert_eq!(redirect_target("", None), "/");
        assert_eq!(redirect_target("/tv", None), "/tv/");
        assert_eq!(redirect_target("/tv", Some("https://x")), "/tv/");
        assert_eq!(redirect_target("", Some("/series")), "/series");
        assert_eq!(redirect_target("/tv", Some("/tv/series")), "/tv/series");
        assert_eq!(redirect_target("/tv", Some("/series")), "/tv/series");
    }
}
