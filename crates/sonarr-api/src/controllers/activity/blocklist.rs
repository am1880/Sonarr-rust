//! `Sonarr.Api.V3/Blocklist/BlocklistController.cs`: `GET /blocklist`,
//! `DELETE /blocklist/{id}`, `DELETE /blocklist/bulk`.

use axum::extract::State;
use axum::routing::{delete, get};
use axum::Router;
use sonarr_core::services::activity::blocklist::{BlocklistService, BlocklistWithSeries};
use sonarr_core::services::episodes::EpisodeFileCalculator;
use sonarr_db::repositories::media::BlocklistFilter;

use super::common::{api_error, count_i32, db_spec, ids, languages, protocol, quality, series};
use crate::controllers::episodes::common::custom_format_refs;
use crate::error::ApiResult;
use crate::extract::{ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::paging::{PagingRequest, PagingResource};
use crate::query::{invalid_value, QueryParams};
use crate::resources::{BlocklistBulkResource, BlocklistResource, DownloadProtocol, SortDirection};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/blocklist", get(list))
        .route("/blocklist/bulk", delete(remove_bulk))
        .route("/blocklist/{id}", delete(remove))
}

/// `BlocklistResourceMapper.MapToResource`, custom formats from
/// `ParseCustomFormat(blocklist, series)`.
pub fn blocklist_resource(
    b: &BlocklistWithSeries,
    calc: &EpisodeFileCalculator,
) -> BlocklistResource {
    let item = &b.item;
    BlocklistResource {
        id: item.id,
        series_id: item.series_id.get(),
        episode_ids: Some(item.episode_ids.iter().map(|e| e.get()).collect()),
        source_title: Some(item.source_title.clone()),
        languages: Some(languages(&item.languages)),
        quality: Some(quality(&item.quality)),
        custom_formats: Some(custom_format_refs(&calc.blocklist_formats(item, &b.series))),
        date: item.date,
        protocol: protocol(item.protocol),
        indexer: item.indexer.clone(),
        message: item.message.clone(),
        series: Some(series(&b.series)),
    }
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<PagingResource<BlocklistResource>>> {
    let ctx = state.core()?;
    let spec = PagingRequest::from_query(&q)?.to_spec(
        &["date", "indexer", "series.sortTitle", "sourceTitle"],
        "date",
        SortDirection::Descending,
    );
    let mut protocols = Vec::new();
    for v in q.get_all("protocols") {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        let p = v
            .parse::<DownloadProtocol>()
            .map_err(|_| invalid_value("protocols", v))?;
        protocols.push(p.as_i32());
    }
    let filter = BlocklistFilter {
        series_ids: ids(&q, "seriesIds")?,
        protocols,
    };
    let calc = EpisodeFileCalculator::load(ctx).await?;
    let page = BlocklistService::new(ctx)
        .paged(&db_spec(&spec), &filter)
        .await
        .map_err(api_error)?;
    let records = page
        .records
        .iter()
        .map(|b| blocklist_resource(b, &calc))
        .collect();
    Ok(ApiJson::ok(
        spec.into_resource(count_i32(page.total_records), records),
    ))
}

/// `[RestDeleteById] void DeleteBlocklist(id)`: 200 with an empty body.
async fn remove(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<axum::http::StatusCode> {
    let ctx = state.core()?;
    BlocklistService::new(ctx)
        .delete(id)
        .await
        .map_err(api_error)?;
    Ok(axum::http::StatusCode::OK)
}

async fn remove_bulk(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<BlocklistBulkResource>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ctx = state.core()?;
    BlocklistService::new(ctx)
        .delete_many(&body.ids.unwrap_or_default())
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}
