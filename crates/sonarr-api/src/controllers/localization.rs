//! `Sonarr.Api.V3/Localization/LocalizationController.cs`:
//! `GET /api/v3/localization`, `/localization/{id}` (same dictionary) and
//! `/localization/language`.
//!
//! As upstream's `LocalizationService`, the dictionary for the configured
//! UI language is English with the language's base file (`pt` for
//! `pt_BR`) and then its own file copied over it.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use sonarr_core::services::maintenance::strings::ui_language_identifier;
use sonarr_core::services::settings::ConfigService;

use super::localization_files::TRANSLATIONS;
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

/// `GetLanguageIdentifier()` from the stored `UILanguage`, else the
/// provider's (no database in some tests).
async fn identifier(state: &AppState) -> ApiResult<String> {
    if let Ok(core) = state.core() {
        if let Ok(config) = ConfigService::new(core).load().await {
            return Ok(ui_language_identifier(config.ui_language));
        }
    }
    state.localization.language_identifier().await
}

/// `GetResourceFilename`: `pt_br` → `pt_BR`, `de` → `de`.
fn resource_name(culture: &str) -> String {
    match culture.split_once('_') {
        Some((lang, country)) => format!("{}_{}", lang.to_lowercase(), country.to_uppercase()),
        None => culture.to_lowercase(),
    }
}

fn copy_into(dictionary: &mut BTreeMap<String, String>, name: &str) {
    let Some((_, json)) = TRANSLATIONS.iter().find(|(n, _)| *n == name) else {
        // Upstream logs this once per cache fill; `de_DE` is expected to
        // be missing (`de` is copied first).
        tracing::debug!("Missing translation/culture resource: {name}.json");
        return;
    };
    match serde_json::from_str::<BTreeMap<String, String>>(json) {
        Ok(strings) => dictionary.extend(strings),
        Err(e) => tracing::error!("Invalid translation resource {name}.json: {e}"),
    }
}

/// The dictionary for a language identifier (`GetDictionary`).
pub fn dictionary(english: BTreeMap<String, String>, identifier: &str) -> BTreeMap<String, String> {
    let culture = identifier.replace('-', "_").to_lowercase();
    let mut dictionary = english;
    if let Some((base, _)) = culture.split_once('_') {
        copy_into(&mut dictionary, &resource_name(base));
    }
    copy_into(&mut dictionary, &resource_name(&culture));
    dictionary
}

async fn resource(state: &AppState) -> ApiResult<LocalizationResource> {
    let english = state.localization.strings().await?;
    let strings = dictionary(english, &identifier(state).await?);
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
    Ok(ApiJson::ok(LocalizationLanguageResource {
        identifier: Some(identifier(&state).await?),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english() -> BTreeMap<String, String> {
        [("Series", "Series"), ("OnlyInEnglish", "Only")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn language_files_override_english() {
        let de = dictionary(english(), "de-DE");
        assert_eq!(de["Series"], "Serien");
        assert_eq!(de["OnlyInEnglish"], "Only", "English fills the gaps");
        let pt_br = dictionary(english(), "pt-BR");
        assert_eq!(pt_br["Series"], "Séries");
        assert_eq!(dictionary(english(), "en"), english());
        assert_eq!(dictionary(english(), "xx"), english());
    }

    #[test]
    fn every_bundled_translation_parses() {
        for (name, json) in TRANSLATIONS {
            serde_json::from_str::<BTreeMap<String, String>>(json)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
