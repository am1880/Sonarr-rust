//! `Parse/ParseController.cs` (`GET /parse`). `GET /release`, `GET /rename`
//! and `GET /manualimport` live in the releases, library and imports
//! controllers.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use sonarr_core::custom_formats::{custom_format_score, parse_custom_formats, CustomFormatInput};
use sonarr_core::models::ParsedEpisodeInfo;
use sonarr_core::services::activity::parse::parse;
use sonarr_core::services::episodes::EpisodeFileCalculator;

use super::common::{api_error, episode, languages, quality, series};
use crate::controllers::episodes::common::custom_format_refs;
use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::resources::mappers::release_type_to_api;
use crate::resources::{ParseResource, ParsedEpisodeInfoResource, SeriesTitleInfo};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/parse", get(parse_title))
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
            // Upstream leaves `AllTitles` null (omitted) unless the title
            // carried alternatives.
            all_titles: (!p.series_title_info.all_titles.is_empty())
                .then(|| p.series_title_info.all_titles.clone()),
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
        // Upstream's title parser sets an empty hash when there is none.
        release_hash: Some(p.release_hash.clone().unwrap_or_default()),
        release_type: release_type_to_api(p.release_type()),
        season_part: p.season_part,
        release_tokens: p.release_tokens.clone(),
        daily_part: p.daily_part,
        is_daily: p.is_daily(),
        is_absolute_numbering: p.is_absolute_numbering(),
        is_possible_special_episode: p.is_possible_special_episode(),
        is_possible_scene_season_special: p.is_possible_scene_season_special(),
    }
}

async fn parse_title(State(state): State<AppState>, q: QueryParams) -> ApiResult<Response> {
    let ctx = state.core()?;
    let Some(title) = q.get("title").filter(|t| !t.trim().is_empty()) else {
        // `return null` from an MVC action is a 204 with no body upstream.
        return Ok(StatusCode::NO_CONTENT.into_response());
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
            // `ParseCustomFormat(remoteEpisode, 0)` and the series profile's score.
            let calc = EpisodeFileCalculator::load(ctx).await?;
            let formats = parse_custom_formats(
                &CustomFormatInput::from_remote_episode(remote, 0),
                calc.formats(),
            );
            resource.custom_format_score = remote
                .series
                .as_ref()
                .and_then(|s| calc.profile(s.quality_profile_id))
                .map(|p| custom_format_score(p, &formats))
                .unwrap_or(0);
            resource.custom_formats = Some(custom_format_refs(&formats));
        }
        (None, Some(parsed)) => resource.parsed_episode_info = Some(parsed_resource(parsed)),
        (None, None) => {}
    }
    Ok(ApiJson::ok(resource).into_response())
}
