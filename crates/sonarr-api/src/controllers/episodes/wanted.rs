//! `Sonarr.Api.V3/Wanted/MissingController.cs` and `CutoffController.cs`:
//! `GET /wanted/missing[/{id}]`, `GET /wanted/cutoff[/{id}]`.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use sonarr_core::ids::EpisodeId;
use sonarr_core::models::{Episode, EpisodeFile};
use sonarr_core::services::episodes::{EpisodeService, MonitoredFilter};

use super::common::{episode_resource_with, episode_resources, wanted_spec, Includes};
use crate::error::ApiResult;
use crate::extract::IdPath;
use crate::json::ApiJson;
use crate::paging::{PagingRequest, PagingResource};
use crate::query::QueryParams;
use crate::resources::EpisodeResource;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/wanted/missing", get(missing))
        .route("/wanted/missing/{id}", get(get_by_id))
        .route("/wanted/cutoff", get(cutoff))
        .route("/wanted/cutoff/{id}", get(get_by_id))
}

fn monitored_filter(q: &QueryParams) -> ApiResult<MonitoredFilter> {
    Ok(if q.bool("monitored", true)? {
        MonitoredFilter::Monitored
    } else {
        MonitoredFilter::Unmonitored
    })
}

fn total(n: i64) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

async fn missing(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<PagingResource<EpisodeResource>>> {
    let ctx = state.core()?;
    let request = PagingRequest::from_query(&q)?;
    let includes = Includes {
        series: q.bool("includeSeries", false)?,
        episode_file: false,
        images: q.bool("includeImages", false)?,
    };
    let (spec, db_spec) = wanted_spec(&request);
    let page = EpisodeService::new(ctx)
        .missing(&db_spec, monitored_filter(&q)?)
        .await?;

    let total_records = page.total_records;
    let mut series = BTreeMap::new();
    let episodes: Vec<Episode> = page
        .records
        .into_iter()
        .map(|r| {
            series.entry(r.series.id).or_insert(r.series);
            r.episode
        })
        .collect();
    let records = episode_resources(ctx, &episodes, series, BTreeMap::new(), includes).await?;
    Ok(ApiJson::ok(
        spec.into_resource(total(total_records), records),
    ))
}

async fn cutoff(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<PagingResource<EpisodeResource>>> {
    let ctx = state.core()?;
    let request = PagingRequest::from_query(&q)?;
    let includes = Includes {
        series: q.bool("includeSeries", false)?,
        episode_file: q.bool("includeEpisodeFile", false)?,
        images: q.bool("includeImages", false)?,
    };
    let (spec, db_spec) = wanted_spec(&request);
    let page = EpisodeService::new(ctx)
        .cutoff_unmet(&db_spec, monitored_filter(&q)?)
        .await?;

    let total_records = page.total_records;
    let mut series = BTreeMap::new();
    let mut files: BTreeMap<_, EpisodeFile> = BTreeMap::new();
    let episodes: Vec<Episode> = page
        .records
        .into_iter()
        .map(|r| {
            series.entry(r.series.id).or_insert(r.series);
            if let Some(f) = r.episode_file {
                files.insert(f.id, f);
            }
            r.episode
        })
        .collect();
    let records = episode_resources(ctx, &episodes, series, files, includes).await?;
    Ok(ApiJson::ok(
        spec.into_resource(total(total_records), records),
    ))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<EpisodeResource>> {
    let ctx = state.core()?;
    let episode = EpisodeService::new(ctx).get(EpisodeId::new(id)).await?;
    Ok(ApiJson::ok(
        episode_resource_with(ctx, &episode, Includes::ALL).await?,
    ))
}
