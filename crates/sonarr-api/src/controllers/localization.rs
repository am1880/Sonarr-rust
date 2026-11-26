//! `Sonarr.Api.V3/Localization/LocalizationController.cs`:
//! `GET /api/v3/localization`, `/localization/{id}` (same dictionary) and
//! `/localization/language`.

use axum::extract::State;
use axum::routing::get;
use axum::Router;

use crate::error::ApiResult;
use crate::extract::IdPath;
use crate::json::ApiJson;
use crate::resources::{LocalizationLanguageResource, LocalizationResource};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/localization", get(localization))
        .route("/localization/language", get(language))
        .route("/localization/{id}", get(by_id))
}

async fn resource(state: &AppState) -> ApiResult<LocalizationResource> {
    let strings = state.localization.strings().await?;
    Ok(LocalizationResource {
        id: 0,
        strings: Some(strings.into_iter().map(|(k, v)| (k, Some(v))).collect()),
    })
}

async fn localization(State(state): State<AppState>) -> ApiResult<ApiJson<LocalizationResource>> {
    Ok(ApiJson::ok(resource(&state).await?))
}

async fn by_id(
    State(state): State<AppState>,
    IdPath(_id): IdPath,
) -> ApiResult<ApiJson<LocalizationResource>> {
    Ok(ApiJson::typed(resource(&state).await?))
}

async fn language(
    State(state): State<AppState>,
) -> ApiResult<ApiJson<LocalizationLanguageResource>> {
    let identifier = state.localization.language_identifier().await?;
    Ok(ApiJson::ok(LocalizationLanguageResource {
        identifier: Some(identifier),
    }))
}
