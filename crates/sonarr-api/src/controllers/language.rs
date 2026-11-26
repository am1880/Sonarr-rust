//! `Sonarr.Api.V3/Profiles/Languages/LanguageController.cs`:
//! `GET /api/v3/language`, `GET /api/v3/language/{id}`.

use axum::routing::get;
use axum::Router;
use sonarr_core::Language;

use crate::error::{ApiError, ApiResult};
use crate::extract::IdPath;
use crate::json::ApiJson;
use crate::resources::LanguageResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/language", get(list))
        .route("/language/{id}", get(get_by_id))
}

/// `LanguageResource` for a language (`nameLower` is computed upstream).
pub fn language_resource(language: &Language) -> LanguageResource {
    LanguageResource {
        id: language.id,
        name: Some(language.name.to_string()),
        name_lower: Some(language.name.to_lowercase()),
    }
}

/// All languages ordered as upstream: ids `<= 0` first, then by name.
pub fn all_language_resources() -> Vec<LanguageResource> {
    let mut all: Vec<&Language> = Language::all().iter().collect();
    all.sort_by(|a, b| (a.id > 0).cmp(&(b.id > 0)).then_with(|| a.name.cmp(b.name)));
    all.into_iter().map(language_resource).collect()
}

async fn list() -> ApiJson<Vec<LanguageResource>> {
    ApiJson::ok(all_language_resources())
}

async fn get_by_id(IdPath(id): IdPath) -> ApiResult<ApiJson<LanguageResource>> {
    // `(Language)id` throws `ArgumentException` for an unknown id, which
    // upstream's error pipeline turns into a 500.
    let language = Language::find_by_id(id).ok_or_else(|| {
        ApiError::Internal("ID does not match a known language (Parameter 'id')".into())
    })?;
    Ok(ApiJson::typed(language_resource(&language)))
}
