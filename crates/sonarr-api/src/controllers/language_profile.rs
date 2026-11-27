//! `Sonarr.Api.V3/Profiles/Languages/LanguageProfileController.cs` and
//! `LanguageProfileSchemaController.cs`: the deprecated v3 language
//! profile endpoints, which upstream v4 still serves as a fixed
//! "Deprecated" profile. Third-party clients written for Sonarr v3
//! (Overseerr / Jellyseerr's Sonarr test, for example) still call
//! `GET /languageprofile` and fail on a 404.

use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Value};

use crate::extract::{ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/languageprofile", get(list).post(echo))
        .route("/languageprofile/schema", get(schema))
        .route(
            "/languageprofile/{id}",
            get(by_id).put(echo_by_id).delete(delete),
        )
}

/// The profile every endpoint returns.
pub fn deprecated_profile() -> Value {
    json!({
        "name": "Deprecated",
        "upgradeAllowed": true,
        "cutoff": {"id": 1, "name": "English"},
        "languages": [{"language": {"id": 1, "name": "English"}, "allowed": true}],
        "id": 1
    })
}

async fn list() -> ApiJson<Vec<Value>> {
    ApiJson::ok(vec![deprecated_profile()])
}

async fn schema() -> ApiJson<Value> {
    ApiJson::ok(deprecated_profile())
}

async fn by_id(IdPath(_id): IdPath) -> ApiJson<Value> {
    ApiJson::ok(deprecated_profile())
}

/// `Create` / `Update`: nothing is stored; 202 with the request body.
async fn echo(ApiJsonBody(body): ApiJsonBody<Value>) -> ApiJson<Value> {
    ApiJson::ok(body).with_status(StatusCode::ACCEPTED)
}

async fn echo_by_id(IdPath(_id): IdPath, ApiJsonBody(body): ApiJsonBody<Value>) -> ApiJson<Value> {
    ApiJson::ok(body).with_status(StatusCode::ACCEPTED)
}

/// `DeleteProfile`: a no-op, 200 with an empty body.
async fn delete(IdPath(_id): IdPath) -> StatusCode {
    StatusCode::OK
}
