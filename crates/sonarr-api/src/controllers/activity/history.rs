//! `Sonarr.Api.V3/History/HistoryController.cs`: `GET /history`,
//! `GET /history/since`, `GET /history/series`, `POST /history/failed/{id}`.

use axum::extract::State;
use axum::routing::{get, post};
use axum::Router;
use sonarr_core::decision::ports::EpisodeHistoryEventType as CoreEventType;
use sonarr_core::ids::SeriesId;
use sonarr_core::services::activity::failed::mark_as_failed_history;
use sonarr_core::services::activity::history::{EpisodeHistory, HistoryService, HistoryWithSeries};
use sonarr_core::services::activity::lookup::DbSeriesFinder;
use sonarr_core::services::episodes::EpisodeFileCalculator;
use sonarr_db::repositories::media::HistoryFilter;

use super::common::{api_error, count_i32, db_spec, episode, ids, languages, quality, series};
use crate::controllers::episodes::common::custom_format_refs;
use crate::error::{ApiError, ApiResult};
use crate::extract::IdPath;
use crate::json::{parse_utc, ApiJson};
use crate::paging::{PagingRequest, PagingResource};
use crate::query::{invalid_value, QueryParams};
use crate::resources::{EpisodeHistoryEventType, HistoryResource, SortDirection};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/history", get(list))
        .route("/history/since", get(since))
        .route("/history/series", get(by_series))
        .route("/history/failed/{id}", post(mark_failed))
}

/// `HistoryResourceMapper.ToResource` without the values that need the
/// series (custom formats, score, cutoff): empty / `0` / `false`.
pub fn history_resource(h: &EpisodeHistory) -> HistoryResource {
    HistoryResource {
        id: h.id,
        episode_id: h.episode_id.get(),
        series_id: h.series_id.get(),
        source_title: Some(h.source_title.clone()),
        languages: Some(languages(&h.languages)),
        quality: Some(quality(&h.quality)),
        custom_formats: Some(Vec::new()),
        custom_format_score: 0,
        quality_cutoff_not_met: false,
        date: h.date,
        download_id: h.download_id.clone(),
        event_type: EpisodeHistoryEventType::from_i32(h.event_type.as_i32()).unwrap_or_default(),
        data: Some(h.data.clone()),
        episode: None,
        series: None,
    }
}

/// `HistoryController.MapToResource`: custom formats and score from
/// `ParseCustomFormat(history, series)`, `qualityCutoffNotMet` from the
/// series' quality profile.
fn with_relations(
    h: &HistoryWithSeries,
    calc: &EpisodeFileCalculator,
    include_series: bool,
    include_episode: bool,
) -> HistoryResource {
    let mut r = history_resource(&h.history);
    let details = calc.history_details(&h.history, &h.series);
    r.custom_formats = Some(custom_format_refs(&details.custom_formats));
    r.custom_format_score = details.custom_format_score;
    r.quality_cutoff_not_met = details.quality_cutoff_not_met;
    if include_series {
        r.series = Some(series(&h.series));
    }
    if include_episode {
        r.episode = Some(episode(&h.episode));
    }
    r
}

fn event_type(q: &QueryParams, key: &str) -> ApiResult<Option<CoreEventType>> {
    match q.get(key).map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => v
            .parse::<EpisodeHistoryEventType>()
            .ok()
            .and_then(|e| CoreEventType::from_i32(e.as_i32()))
            .map(Some)
            .ok_or_else(|| invalid_value(key, v)),
    }
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<PagingResource<HistoryResource>>> {
    let ctx = state.core()?;
    let spec = PagingRequest::from_query(&q)?.to_spec(
        &["date", "series.sortTitle"],
        "date",
        SortDirection::Descending,
    );
    let include_series = q.bool("includeSeries", false)?;
    let include_episode = q.bool("includeEpisode", false)?;
    let mut event_types = Vec::new();
    for v in q.get_all("eventType") {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        let parsed = v
            .parse::<EpisodeHistoryEventType>()
            .map_err(|_| invalid_value("eventType", v))?;
        event_types.push(parsed.as_i32());
    }
    let filter = HistoryFilter {
        event_types,
        episode_id: q.parse_opt("episodeId")?,
        download_id: q
            .get("downloadId")
            .filter(|d| !d.trim().is_empty())
            .map(str::to_string),
        series_ids: ids(&q, "seriesIds")?,
        languages: ids(&q, "languages")?,
        qualities: ids(&q, "quality")?,
    };
    let calc = EpisodeFileCalculator::load(ctx).await?;
    let page = HistoryService::new(ctx)
        .paged(&db_spec(&spec), &filter)
        .await
        .map_err(api_error)?;
    let records = page
        .records
        .iter()
        .map(|h| with_relations(h, &calc, include_series, include_episode))
        .collect();
    Ok(ApiJson::ok(
        spec.into_resource(count_i32(page.total_records), records),
    ))
}

async fn since(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<HistoryResource>>> {
    let ctx = state.core()?;
    let date = match q.get("date").map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => parse_utc(d).ok_or_else(|| invalid_value("date", d))?,
        None => chrono::DateTime::<chrono::Utc>::MIN_UTC,
    };
    let include_series = q.bool("includeSeries", false)?;
    let include_episode = q.bool("includeEpisode", false)?;
    let calc = EpisodeFileCalculator::load(ctx).await?;
    let items = HistoryService::new(ctx)
        .since(date, event_type(&q, "eventType")?)
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(
        items
            .iter()
            .map(|h| with_relations(h, &calc, include_series, include_episode))
            .collect(),
    ))
}

async fn by_series(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<HistoryResource>>> {
    let ctx = state.core()?;
    let series_id: i32 = q.parse_opt("seriesId")?.unwrap_or(0);
    let season_number: Option<i32> = q.parse_opt("seasonNumber")?;
    let event = event_type(&q, "eventType")?;
    let include_series = q.bool("includeSeries", false)?;
    let include_episode = q.bool("includeEpisode", false)?;
    // `GetSeries(seriesId)` throws for an unknown series.
    let found = DbSeriesFinder::new(ctx)
        .series_by_ids(&[series_id])
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if found.is_empty() {
        return Err(ApiError::ModelNotFound(format!(
            "Series with ID {series_id} does not exist"
        )));
    }
    let calc = EpisodeFileCalculator::load(ctx).await?;
    let service = HistoryService::new(ctx);
    let sid = SeriesId::new(series_id);
    let items = match season_number {
        Some(season) => service.get_by_season(sid, season, event).await,
        None => service.get_by_series(sid, event).await,
    }
    .map_err(api_error)?;
    Ok(ApiJson::ok(
        items
            .iter()
            .map(|h| with_relations(h, &calc, include_series, include_episode))
            .collect(),
    ))
}

async fn mark_failed(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ctx = state.core()?;
    mark_as_failed_history(ctx, id, None, None, false)
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}
