//! `Config/NamingConfigController.cs`: `config/naming` (`GET`, `GET /{id}`,
//! `PUT /{id}`) and `GET config/naming/examples`.

use axum::extract::{RawQuery, State};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde::Serialize;
use sonarr_core::models::{ColonReplacementFormat, NamingConfig};
use sonarr_core::naming::validation::{self, FormatKind};
use sonarr_core::naming::FileNameSampleService;
use sonarr_core::services::settings::NamingConfigService;

use super::{accepted, put_id, service_error, Validation};
use crate::error::{ApiError, ApiResult, ValidationFailure};
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers::{naming_config_from_resource, naming_config_resource};
use crate::resources::NamingConfigResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/config/naming", get(get_config))
        .route("/config/naming/examples", get(examples))
        .route("/config/naming/{id}", get(get_by_id).put(update))
}

/// Upstream `NamingExampleResource` (not in the openapi document: the
/// action returns `object`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct NamingExampleResource {
    #[serde(
        rename = "singleEpisodeExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub single_episode_example: Option<String>,
    #[serde(
        rename = "multiEpisodeExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub multi_episode_example: Option<String>,
    #[serde(
        rename = "dailyEpisodeExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub daily_episode_example: Option<String>,
    #[serde(
        rename = "animeEpisodeExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub anime_episode_example: Option<String>,
    #[serde(
        rename = "animeMultiEpisodeExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub anime_multi_episode_example: Option<String>,
    #[serde(
        rename = "seriesFolderExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub series_folder_example: Option<String>,
    #[serde(
        rename = "seasonFolderExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub season_folder_example: Option<String>,
    #[serde(
        rename = "specialsFolderExample",
        skip_serializing_if = "Option::is_none"
    )]
    pub specials_folder_example: Option<String>,
}

async fn current(state: &AppState) -> ApiResult<NamingConfig> {
    NamingConfigService::new(state.core()?)
        .get()
        .await
        .map_err(service_error)
}

async fn get_config(State(state): State<AppState>) -> ApiResult<ApiJson<NamingConfigResource>> {
    Ok(ApiJson::ok(naming_config_resource(&current(&state).await?)))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(_): IdPath,
) -> ApiResult<ApiJson<NamingConfigResource>> {
    Ok(ApiJson::typed(naming_config_resource(
        &current(&state).await?,
    )))
}

/// The controller's `SharedValidator` rules.
fn validate_resource(r: &NamingConfigResource, v: &mut Validation) {
    if !(0..=5).contains(&r.multi_episode_style) {
        v.fail(
            "MultiEpisodeStyle",
            format!(
                "'Multi Episode Style' must be between 0 and 5. You entered {}.",
                r.multi_episode_style
            ),
            "InclusiveBetweenValidator",
            r.multi_episode_style,
        );
    }
    let mut check = |property: &str, kind: FormatKind, value: &Option<String>| {
        let text = value.as_deref().unwrap_or("");
        for message in validation::validate_format(kind, text) {
            v.fail(property, message, "", text);
        }
    };
    check(
        "StandardEpisodeFormat",
        FormatKind::StandardEpisode,
        &r.standard_episode_format,
    );
    check(
        "DailyEpisodeFormat",
        FormatKind::DailyEpisode,
        &r.daily_episode_format,
    );
    check(
        "AnimeEpisodeFormat",
        FormatKind::AnimeEpisode,
        &r.anime_episode_format,
    );
    check(
        "SeriesFolderFormat",
        FormatKind::SeriesFolder,
        &r.series_folder_format,
    );
    check(
        "SeasonFolderFormat",
        FormatKind::SeasonFolder,
        &r.season_folder_format,
    );
    check(
        "SpecialsFolderFormat",
        FormatKind::SpecialsFolder,
        &r.specials_folder_format,
    );
    if r.colon_replacement_format == ColonReplacementFormat::Custom.as_i32() {
        check(
            "CustomColonReplacementFormat",
            FormatKind::CustomColonReplacement,
            &r.custom_colon_replacement_format,
        );
    }
}

/// Upstream `ValidateFormatResult`: every sample must parse back.
fn sample_failures(config: &NamingConfig) -> Vec<ValidationFailure> {
    let samples = FileNameSampleService::new();
    let results = [
        validation::validate_standard_filename(&samples.standard_sample(config)),
        validation::validate_standard_filename(&samples.multi_episode_sample(config)),
        validation::validate_daily_filename(&samples.daily_sample(config)),
        validation::validate_anime_filename(&samples.anime_sample(config)),
        validation::validate_anime_filename(&samples.anime_multi_episode_sample(config)),
    ];
    let mut failures: Vec<ValidationFailure> = Vec::new();
    for f in results.into_iter().flatten() {
        if !failures
            .iter()
            .any(|e| e.property_name.as_deref() == Some(f.property_name.as_str()))
        {
            failures.push(ValidationFailure::new(f.property_name, f.error_message));
        }
    }
    failures
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<NamingConfigResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate_resource(&r, &mut v);
    v.finish()?;
    validate_id(id)?;

    let model = naming_config_from_resource(&r)?;
    let check = model.clone();
    let failures = tokio::task::spawn_blocking(move || sample_failures(&check))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if !failures.is_empty() {
        return Err(ApiError::Validation(failures));
    }
    let svc = NamingConfigService::new(state.core()?);
    svc.save(&model).await.map_err(service_error)?;
    let saved = svc.get().await.map_err(service_error)?;
    Ok(accepted(
        "config/naming",
        r.id,
        naming_config_resource(&saved),
    ))
}

/// Binds `NamingConfigResource` from the query string (`[FromQuery]`).
fn resource_from_query(q: &QueryParams) -> ApiResult<NamingConfigResource> {
    let text = |key: &str| q.get(key).map(str::to_owned);
    Ok(NamingConfigResource {
        id: q.parse_opt("id")?.unwrap_or(0),
        rename_episodes: q.bool("renameEpisodes", false)?,
        replace_illegal_characters: q.bool("replaceIllegalCharacters", false)?,
        colon_replacement_format: q.parse_opt("colonReplacementFormat")?.unwrap_or(0),
        custom_colon_replacement_format: text("customColonReplacementFormat"),
        multi_episode_style: q.parse_opt("multiEpisodeStyle")?.unwrap_or(0),
        standard_episode_format: text("standardEpisodeFormat"),
        daily_episode_format: text("dailyEpisodeFormat"),
        anime_episode_format: text("animeEpisodeFormat"),
        series_folder_format: text("seriesFolderFormat"),
        season_folder_format: text("seasonFolderFormat"),
        specials_folder_format: text("specialsFolderFormat"),
    })
}

fn build_examples(config: &NamingConfig) -> NamingExampleResource {
    let samples = FileNameSampleService::new();
    let single = samples.standard_sample(config);
    let multi = samples.multi_episode_sample(config);
    let daily = samples.daily_sample(config);
    let anime = samples.anime_sample(config);
    let anime_multi = samples.anime_multi_episode_sample(config);
    let keep = |ok: bool, name: String| ok.then_some(name);
    NamingExampleResource {
        single_episode_example: keep(
            validation::validate_standard_filename(&single).is_none(),
            single.file_name.clone(),
        ),
        multi_episode_example: keep(
            validation::validate_standard_filename(&multi).is_none(),
            multi.file_name.clone(),
        ),
        daily_episode_example: keep(
            validation::validate_daily_filename(&daily).is_none(),
            daily.file_name.clone(),
        ),
        anime_episode_example: keep(
            validation::validate_anime_filename(&anime).is_none(),
            anime.file_name.clone(),
        ),
        anime_multi_episode_example: keep(
            validation::validate_anime_filename(&anime_multi).is_none(),
            anime_multi.file_name.clone(),
        ),
        series_folder_example: (!config.series_folder_format.trim().is_empty())
            .then(|| samples.series_folder_sample(config)),
        season_folder_example: (!config.season_folder_format.trim().is_empty())
            .then(|| samples.season_folder_sample(config)),
        specials_folder_example: (!config.specials_folder_format.trim().is_empty())
            .then(|| samples.specials_folder_sample(config)),
    }
}

/// `GET config/naming/examples`: sample names for the given settings (the
/// stored ones when the query has no `id`).
async fn examples(
    State(state): State<AppState>,
    RawQuery(query): RawQuery,
) -> ApiResult<ApiJson<NamingExampleResource>> {
    let q = QueryParams::parse(query.as_deref());
    let resource = resource_from_query(&q)?;
    let config = if resource.id == 0 {
        current(&state).await?
    } else {
        naming_config_from_resource(&resource)?
    };
    let examples = tokio::task::spawn_blocking(move || build_examples(&config))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(ApiJson::ok(examples))
}
