//! `Parse/ParseController.cs` (`GET /parse`), plus minimal versions of
//! `GET /release` (interactive search is not available yet: always an empty
//! list), `GET /manualimport` (the video files of a folder with their
//! parse results; no import decisions) and `GET /rename` (no previews yet).

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use serde_json::Value;
use sonarr_core::models::ParsedEpisodeInfo;
use sonarr_core::services::activity::parse::{manual_import_candidates, parse};

use super::common::{api_error, episode, languages, quality, series};
use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers;
use crate::resources::{
    ManualImportResource, ParseResource, ParsedEpisodeInfoResource, RenameEpisodeResource,
    SeriesTitleInfo,
};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/parse", get(parse_title))
        .route("/release", get(releases))
        .route("/manualimport", get(manual_import))
        .route("/rename", get(rename))
}

/// `ParsedEpisodeInfo` as the API writes it.
pub fn parsed_resource(p: &ParsedEpisodeInfo) -> ParsedEpisodeInfoResource {
    ParsedEpisodeInfoResource {
        release_title: Some(p.release_title.clone()),
        series_title: Some(p.series_title.clone()),
        series_title_info: Some(SeriesTitleInfo {
            title: Some(p.series_title_info.title.clone()),
            title_without_year: Some(p.series_title_info.title_without_year.clone()),
            year: p.series_title_info.year,
            all_titles: Some(p.series_title_info.all_titles.clone()),
        }),
        quality: Some(quality(&p.quality)),
        season_numbers: Some(p.season_numbers.clone()),
        season_number: p.season_number(),
        episode_numbers: Some(p.episode_numbers.clone()),
        absolute_episode_numbers: Some(p.absolute_episode_numbers.clone()),
        special_absolute_episode_numbers: Some(p.special_absolute_episode_numbers.clone()),
        air_date: p.air_date.clone(),
        languages: Some(languages(&p.languages)),
        full_season: p.full_season,
        is_partial_season: p.is_partial_season,
        is_multi_season: p.is_multi_season(),
        is_season_extra: p.is_season_extra,
        is_split_episode: p.is_split_episode,
        is_mini_series: p.is_mini_series,
        special: p.special,
        release_group: p.release_group.clone(),
        release_hash: p.release_hash.clone(),
        season_part: p.season_part,
        release_tokens: p.release_tokens.clone(),
        daily_part: p.daily_part,
        is_daily: p.is_daily(),
        is_absolute_numbering: p.is_absolute_numbering(),
        is_possible_special_episode: p.is_possible_special_episode(),
        is_possible_scene_season_special: p.is_possible_scene_season_special(),
        ..Default::default()
    }
}

async fn parse_title(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Option<ParseResource>>> {
    let ctx = state.core()?;
    let Some(title) = q.get("title").filter(|t| !t.trim().is_empty()) else {
        // `return null` from an MVC action is a 204 upstream; the UI never
        // calls it without a title.
        return Ok(ApiJson::ok(None));
    };
    let outcome = parse(ctx, title, q.get("path")).await.map_err(api_error)?;
    let mut resource = ParseResource {
        title: Some(title.to_string()),
        ..Default::default()
    };
    match (&outcome.remote_episode, &outcome.parsed) {
        (Some(remote), _) => {
            resource.parsed_episode_info = Some(parsed_resource(&remote.parsed_episode_info));
            resource.series = remote.series.as_ref().map(series);
            resource.episodes = Some(remote.episodes.iter().map(episode).collect());
            resource.languages = Some(languages(&remote.languages));
            resource.custom_formats = Some(Vec::new());
            resource.custom_format_score = 0;
        }
        (None, Some(parsed)) => resource.parsed_episode_info = Some(parsed_resource(parsed)),
        (None, None) => {}
    }
    Ok(ApiJson::ok(Some(resource)))
}

async fn releases() -> ApiJson<Vec<Value>> {
    ApiJson::ok(Vec::new())
}

async fn manual_import(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<ManualImportResource>>> {
    let ctx = state.core()?;
    let Some(folder) = q.get("folder").filter(|f| !f.trim().is_empty()) else {
        return Ok(ApiJson::ok(Vec::new()));
    };
    let candidates = manual_import_candidates(ctx, folder)
        .await
        .map_err(api_error)?;
    let resources = candidates
        .iter()
        .map(|c| {
            let remote = c.remote_episode.as_ref();
            let parsed = c.parsed.as_ref();
            ManualImportResource {
                id: sonarr_core::services::activity::hash::hash_int31(&c.path),
                path: Some(c.path.clone()),
                relative_path: Some(c.relative_path.clone()),
                folder_name: Some(c.folder_name.clone()),
                name: Some(c.name.clone()),
                size: c.size,
                series: remote.and_then(|r| r.series.as_ref()).map(series),
                season_number: parsed.and_then(|p| p.season_numbers.first().copied()),
                episodes: Some(
                    remote
                        .map(|r| r.episodes.iter().map(episode).collect())
                        .unwrap_or_default(),
                ),
                release_group: parsed.and_then(|p| p.release_group.clone()),
                quality: parsed.map(|p| quality(&p.quality)),
                languages: parsed.map(|p| languages(&p.languages)),
                custom_formats: Some(Vec::new()),
                release_type: mappers::release_type_to_api(
                    parsed.map(|p| p.release_type()).unwrap_or_default(),
                ),
                rejections: Some(Vec::new()),
                ..Default::default()
            }
        })
        .collect();
    Ok(ApiJson::ok(resources))
}

async fn rename() -> ApiJson<Vec<RenameEpisodeResource>> {
    ApiJson::ok(Vec::new())
}
