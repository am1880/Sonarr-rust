//! Authentication and authorization, as upstream's
//! `Sonarr.Http/Authentication` + `Startup` policies:
//!
//! - **API policy** (fallback for every controller without
//!   `[AllowAnonymous]`, incl. `/api` and `/api/v3/*`): an API key from the
//!   `apikey` query parameter, else the `X-Api-Key` header, else
//!   `Authorization` with `"Bearer "` removed, compared in constant time.
//!   Failure is a bare 401. UI cookies do not grant API access.
//! - **UI policy** (`/initialize.json`, the frontend): authenticated by the
//!   configured method (None/External always succeed; Forms needs a UI
//!   session, Basic an `Authorization: Basic` header naming a user), or bypassed for local clients per `AuthenticationRequired`.
//!   Failure redirects to `/login` (302), or 401 for `XMLHttpRequest`.
//! - Anonymous: `/ping`, `/login`, `/loggedout`, `/content/*`.

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::config::ApiConfig;
use crate::middleware::RequestContext;
use crate::net::{is_cgnat_address, is_local_address, ClientInfo};
use crate::query::QueryParams;
use crate::resources::{AuthenticationRequiredType, AuthenticationType};
use crate::state::AppState;

/// Compares two byte strings in time independent of where they differ
/// (`CryptographicOperations.FixedTimeEquals`; unequal lengths fail
/// immediately, as there).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// `ApiKeyAuthenticationHandler.ParseApiKey` with `QueryName = "apikey"`,
/// `HeaderName = "X-Api-Key"`. A present-but-empty query value or header
/// wins over later sources, as upstream.
pub fn parse_api_key(query: Option<&str>, headers: &HeaderMap) -> Option<String> {
    let q = QueryParams::parse(query);
    if q.contains("apikey") {
        return q.get("apikey").map(str::to_string);
    }
    if let Some(v) = headers.get("x-api-key") {
        return v.to_str().ok().map(str::to_string);
    }
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.replace("Bearer ", ""))
}

/// Whether the request carries the configured API key.
pub fn has_valid_api_key(config: &ApiConfig, query: Option<&str>, headers: &HeaderMap) -> bool {
    match parse_api_key(query, headers) {
        Some(provided) if !provided.trim().is_empty() => {
            constant_time_eq(config.api_key.as_bytes(), provided.as_bytes())
        }
        _ => false,
    }
}

/// Route-layer middleware for the API policy.
pub async fn require_api_key(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let config = state.config();
    if has_valid_api_key(&config, req.uri().query(), req.headers()) {
        next.run(req).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

/// `UiAuthorizationHandler`: the `AuthenticationRequired` bypass.
pub fn local_bypass(config: &ApiConfig, client: &ClientInfo) -> bool {
    let Some(ip) = client.remote_ip else {
        return false;
    };
    match config.authentication_required {
        AuthenticationRequiredType::DisabledForLocalAddresses => {
            client.address_known()
                && (is_local_address(ip)
                    || (config.trust_cgnat_ip_addresses && is_cgnat_address(ip)))
        }
        AuthenticationRequiredType::DisabledForLocalhost => ip.is_loopback(),
        AuthenticationRequiredType::Enabled => false,
    }
}

/// Whether the UI policy admits the request.
pub async fn ui_authorized(
    state: &AppState,
    config: &ApiConfig,
    headers: &HeaderMap,
    client: &ClientInfo,
) -> bool {
    match config.effective_authentication_method() {
        AuthenticationType::None | AuthenticationType::External => true,
        AuthenticationType::Basic => {
            local_bypass(config, client) || basic_credentials_valid(state, headers).await
        }
        _ => state.ui_sessions.is_authenticated(headers) || local_bypass(config, client),
    }
}

/// `BasicAuthenticationHandler.HandleAuthenticateAsync`: an
/// `Authorization: Basic base64(user:password)` header naming a user.
async fn basic_credentials_valid(state: &AppState, headers: &HeaderMap) -> bool {
    use base64::Engine as _;
    let Some((username, password)) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once("Basic "))
        .and_then(|(_, b64)| {
            base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .ok()
        })
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|s| {
            s.split_once(':')
                .map(|(u, p)| (u.to_string(), p.to_string()))
        })
    else {
        return false;
    };
    let Ok(core) = state.core() else {
        return false;
    };
    match sonarr_core::services::auth::UserService::new(core.main_db())
        .find_user_by_credentials(&username, &password)
        .await
    {
        Ok(user) => user.is_some(),
        Err(e) => {
            tracing::error!(target: "sonarr::Auth", "Basic authentication failed: {e}");
            false
        }
    }
}

/// The UI policy's challenge for the configured method: Basic answers 401
/// with `WWW-Authenticate` (`BasicAuthenticationHandler.HandleChallengeAsync`),
/// Forms redirects to the login page ([`login_challenge`]).
pub fn ui_challenge(
    config: &ApiConfig,
    ctx: Option<&RequestContext>,
    client: &ClientInfo,
    query: Option<&str>,
    headers: &HeaderMap,
) -> Response {
    if config.effective_authentication_method() == AuthenticationType::Basic {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Basic realm=\"Sonarr\"")],
        )
            .into_response();
    }
    login_challenge(ctx, client, query, headers)
}

/// Route-layer middleware for the UI policy.
pub async fn require_ui(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let config = state.config();
    let client = req
        .extensions()
        .get::<ClientInfo>()
        .cloned()
        .unwrap_or_default();
    if ui_authorized(&state, &config, req.headers(), &client).await {
        return next.run(req).await;
    }
    let ctx = req.extensions().get::<RequestContext>().cloned();
    ui_challenge(
        &config,
        ctx.as_ref(),
        &client,
        req.uri().query(),
        req.headers(),
    )
}

/// The cookie handler's challenge: `Location` is
/// `{scheme}://{host}{pathBase}/login?returnUrl={pathBase}{path}{query}`;
/// XHR requests get 401 with that `Location`, others a 302.
pub fn login_challenge(
    ctx: Option<&RequestContext>,
    client: &ClientInfo,
    query: Option<&str>,
    headers: &HeaderMap,
) -> Response {
    let (path_base, return_url) = match ctx {
        Some(c) => (
            c.path_base.clone(),
            format!("{}{}", c.path_base, c.path_and_query()),
        ),
        None => (String::new(), "/".to_string()),
    };
    let login = format!(
        "{path_base}/login?returnUrl={}",
        percent_encode(&return_url)
    );
    let location = match &client.host {
        Some(host) => format!("{}://{host}{login}", client.scheme),
        None => login,
    };

    let xhr_query = QueryParams::parse(query)
        .get("X-Requested-With")
        .is_some_and(|v| v == "XMLHttpRequest");
    let xhr_header = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == "XMLHttpRequest");
    let status = if xhr_query || xhr_header {
        StatusCode::UNAUTHORIZED
    } else {
        StatusCode::FOUND
    };
    let mut res = status.into_response();
    if let Ok(v) = HeaderValue::from_str(&location) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// `UrlEncoder.Default`-style escaping of a query value.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_comparison() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }

    #[test]
    fn api_key_sources_in_upstream_order() {
        let mut h = HeaderMap::new();
        h.insert("x-api-key", HeaderValue::from_static("header"));
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer bearer"),
        );
        assert_eq!(
            parse_api_key(Some("ApiKey=query"), &h).as_deref(),
            Some("query")
        );
        assert_eq!(parse_api_key(Some("apikey="), &h).as_deref(), Some(""));
        assert_eq!(parse_api_key(None, &h).as_deref(), Some("header"));
        h.remove("x-api-key");
        assert_eq!(parse_api_key(None, &h).as_deref(), Some("bearer"));
        assert_eq!(parse_api_key(None, &HeaderMap::new()), None);
    }

    #[test]
    fn bypass_rules() {
        let mut config = ApiConfig {
            authentication_required: AuthenticationRequiredType::DisabledForLocalAddresses,
            ..Default::default()
        };
        let client = |ip: &str, forwarded: bool| ClientInfo {
            remote_ip: Some(ip.parse().unwrap()),
            unconsumed_forwarded_for: forwarded,
            ..Default::default()
        };
        assert!(local_bypass(&config, &client("192.168.1.2", false)));
        assert!(!local_bypass(&config, &client("192.168.1.2", true)));
        assert!(!local_bypass(&config, &client("8.8.8.8", false)));
        assert!(!local_bypass(&config, &client("100.64.1.1", false)));
        config.trust_cgnat_ip_addresses = true;
        assert!(local_bypass(&config, &client("100.64.1.1", false)));

        config.authentication_required = AuthenticationRequiredType::DisabledForLocalhost;
        assert!(local_bypass(&config, &client("127.0.0.1", true)));
        assert!(!local_bypass(&config, &client("192.168.1.2", false)));

        config.authentication_required = AuthenticationRequiredType::Enabled;
        assert!(!local_bypass(&config, &client("127.0.0.1", false)));
    }

    #[test]
    fn encoding() {
        assert_eq!(
            percent_encode("/sonarr/a b?c=1"),
            "%2Fsonarr%2Fa%20b%3Fc%3D1"
        );
    }
}
