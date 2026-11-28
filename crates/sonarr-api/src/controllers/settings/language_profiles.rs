//! `Profiles/Languages/LanguageProfileController.cs` and
//! `LanguageProfileSchemaController.cs`: deprecated (`[Obsolete]`) since v4
//! replaced language profiles with per-profile languages. Upstream keeps
//! the endpoints so v3-era clients (Overseerr, LunaSea, nzb360, ...) still
//! work: every read answers one fixed "Deprecated" profile, writes echo the
//! body with 202, and every answer carries `Deprecation: true`.

use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJsonBody;
use crate::json::ApiJson;
use crate::resources::{Language, LanguageProfileItemResource, LanguageProfileResource};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/languageprofile", get(list).post(echo))
        .route("/languageprofile/schema", get(schema))
        .route(
            "/languageprofile/{id}",
            get(by_id).put(update).delete(delete),
        )
}

/// The single profile upstream returns (`Language.English`, allowed).
pub fn deprecated_profile() -> LanguageProfileResource {
    let english = Language {
        id: 1,
        name: Some("English".into()),
    };
    LanguageProfileResource {
        id: 1,
        name: Some("Deprecated".into()),
        upgrade_allowed: true,
        cutoff: Some(english.clone()),
        languages: Some(vec![LanguageProfileItemResource {
            id: 0,
            language: Some(english),
            allowed: true,
        }]),
    }
}

fn deprecated(res: impl IntoResponse) -> Response {
    let mut res = res.into_response();
    res.headers_mut()
        .insert("Deprecation", HeaderValue::from_static("true"));
    res
}

async fn list() -> Response {
    deprecated(ApiJson::ok(vec![deprecated_profile()]))
}

async fn schema() -> Response {
    deprecated(ApiJson::ok(deprecated_profile()))
}

/// `GetResourceById`: the same profile whatever the id.
async fn by_id(Path(_id): Path<String>) -> Response {
    deprecated(ApiJson::ok(deprecated_profile()))
}

/// `Create`: `Accepted(resource)`, nothing stored.
async fn echo(ApiJsonBody(r): ApiJsonBody<LanguageProfileResource>) -> Response {
    deprecated(ApiJson::ok(r).with_status(StatusCode::ACCEPTED))
}

/// `Update`: `Accepted(resource)` (the route id fills a zero body id).
async fn update(
    Path(id): Path<String>,
    ApiJsonBody(mut r): ApiJsonBody<LanguageProfileResource>,
) -> Response {
    if r.id == 0 {
        r.id = id.parse().unwrap_or(0);
    }
    deprecated(ApiJson::ok(r).with_status(StatusCode::ACCEPTED))
}

/// `DeleteProfile(int id)`: `ValidateId`, then nothing.
async fn delete(Path(id): Path<String>) -> ApiResult<Response> {
    let id: i32 = id.parse().unwrap_or(0);
    if id <= 0 {
        return Err(ApiError::BadRequest(format!("{id} is not a valid ID")));
    }
    Ok(deprecated(StatusCode::OK))
}
