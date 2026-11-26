//! `Sonarr.Api.V3/Queue/*`: `GET /queue`, `GET /queue/details`,
//! `GET /queue/status`, `DELETE /queue/{id}`, `DELETE /queue/bulk`,
//! `POST /queue/grab/{id}`, `POST /queue/grab/bulk`.

use std::cmp::Ordering;

use axum::extract::State;
use axum::routing::{delete, get, post};
use axum::Router;
use sonarr_core::services::activity::queue::{QueueEntry, QueueService, RemoveOptions};

use super::common::{api_error, episode, ids, languages, protocol, quality, series};
use crate::error::ApiResult;
use crate::extract::{ApiJsonBody, IdPath};
use crate::json::{ApiJson, TimeSpan};
use crate::paging::{PagingRequest, PagingResource};
use crate::query::{invalid_value, QueryParams};
use crate::resources::{
    DownloadProtocol, QueueBulkResource, QueueResource, QueueStatus, QueueStatusResource,
    SortDirection, TrackedDownloadState, TrackedDownloadStatus, TrackedDownloadStatusMessage,
};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/queue", get(list))
        .route("/queue/details", get(details))
        .route("/queue/status", get(status))
        .route("/queue/bulk", delete(remove_bulk))
        .route("/queue/{id}", delete(remove))
        .route("/queue/grab/bulk", post(grab_bulk))
        .route("/queue/grab/{id}", post(grab))
}

fn tracked_state(s: sonarr_core::decision::ports::TrackedDownloadState) -> TrackedDownloadState {
    use sonarr_core::decision::ports::TrackedDownloadState as S;
    match s {
        S::Downloading => TrackedDownloadState::Downloading,
        S::ImportBlocked => TrackedDownloadState::ImportBlocked,
        S::ImportPending => TrackedDownloadState::ImportPending,
        S::Importing => TrackedDownloadState::Importing,
        S::Imported => TrackedDownloadState::Imported,
        S::FailedPending => TrackedDownloadState::FailedPending,
        S::Failed => TrackedDownloadState::Failed,
        S::Ignored => TrackedDownloadState::Ignored,
    }
}

/// `QueueResourceMapper.ToResource(includeSeries, includeEpisode)`.
pub fn queue_resource(
    q: &QueueEntry,
    include_series: bool,
    include_episode: bool,
) -> QueueResource {
    QueueResource {
        id: q.id,
        series_id: q.series.as_ref().map(|s| s.id.get()),
        episode_id: q.episode.as_ref().map(|e| e.id.get()),
        season_number: q.episode.as_ref().map(|e| e.season_number),
        series: q.series.as_ref().filter(|_| include_series).map(series),
        episode: q.episode.as_ref().filter(|_| include_episode).map(episode),
        languages: Some(languages(&q.languages)),
        quality: Some(quality(&q.quality)),
        custom_formats: Some(Vec::new()),
        custom_format_score: 0,
        size: q.size,
        title: Some(q.title.clone()),
        estimated_completion_time: q.estimated_completion_time,
        added: q.added,
        status: QueueStatus::from_i32(q.status.as_i32()).unwrap_or_default(),
        tracked_download_status: q
            .tracked_download_status
            .and_then(|s| TrackedDownloadStatus::from_i32(s.as_i32()))
            .unwrap_or_default(),
        tracked_download_state: q
            .tracked_download_state
            .map(tracked_state)
            .unwrap_or_default(),
        status_messages: Some(
            q.status_messages
                .iter()
                .map(|m| TrackedDownloadStatusMessage {
                    title: Some(m.title.clone()),
                    messages: Some(m.messages.clone()),
                })
                .collect(),
        ),
        error_message: q.error_message.clone(),
        download_id: q.download_id.clone(),
        protocol: protocol(q.protocol),
        download_client: q.download_client.clone(),
        download_client_has_post_import_category: q.download_client_has_post_import_category,
        indexer: q.indexer.clone(),
        output_path: q.output_path.clone(),
        episode_has_file: q.episode.as_ref().is_some_and(|e| e.has_file()),
        sizeleft: q.size_left,
        timeleft: q.time_left.map(TimeSpan),
    }
}

fn opt_cmp<T: PartialOrd>(a: Option<T>, b: Option<T>) -> Ordering {
    // TimeleftComparer / DatetimeComparer: missing values sort last.
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
    }
}

fn progress(q: &QueueEntry) -> f64 {
    if q.size == 0.0 {
        0.0
    } else {
        100.0 - (q.size_left / q.size * 100.0)
    }
}

fn status_name(s: QueueStatus) -> String {
    // `QueueStatus.ToString()`: PascalCase names.
    let n = s.as_str();
    let mut c = n.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn compare(key: &str, a: &QueueEntry, b: &QueueEntry) -> Ordering {
    let ci = |x: &Option<String>, y: &Option<String>| {
        x.as_deref()
            .unwrap_or("")
            .to_lowercase()
            .cmp(&y.as_deref().unwrap_or("").to_lowercase())
    };
    match key.to_ascii_lowercase().as_str() {
        "estimatedcompletiontime" => {
            opt_cmp(a.estimated_completion_time, b.estimated_completion_time)
        }
        "added" => opt_cmp(a.added, b.added),
        "protocol" => a.protocol.as_i32().cmp(&b.protocol.as_i32()),
        "indexer" => ci(&a.indexer, &b.indexer),
        "downloadclient" => ci(&a.download_client, &b.download_client),
        "quality" => (
            a.quality.quality.id,
            a.quality.revision.version,
            a.quality.revision.real,
        )
            .cmp(&(
                b.quality.quality.id,
                b.quality.revision.version,
                b.quality.revision.real,
            )),
        "language" | "languages" => {
            let ids = |q: &QueueEntry| q.languages.iter().map(|l| l.id).collect::<Vec<_>>();
            ids(a).cmp(&ids(b))
        }
        "status" => status_name(QueueStatus::from_i32(a.status.as_i32()).unwrap_or_default()).cmp(
            &status_name(QueueStatus::from_i32(b.status.as_i32()).unwrap_or_default()),
        ),
        "series.sorttitle" => {
            let t = |q: &QueueEntry| {
                q.series
                    .as_ref()
                    .map(|s| s.sort_title.clone())
                    .unwrap_or_else(|| q.title.clone())
            };
            t(a).cmp(&t(b))
        }
        "title" => a.title.cmp(&b.title),
        "episode" | "episode.airdateutc" | "episodes.airdateutc" => {
            let d = |q: &QueueEntry| q.episode.as_ref().and_then(|e| e.air_date_utc);
            d(a).cmp(&d(b))
        }
        "episode.title" | "episodes.title" => {
            let t = |q: &QueueEntry| {
                q.episode
                    .as_ref()
                    .map(|e| e.title.clone())
                    .unwrap_or_default()
            };
            t(a).cmp(&t(b))
        }
        "size" => a.size.partial_cmp(&b.size).unwrap_or(Ordering::Equal),
        "progress" => progress(a)
            .partial_cmp(&progress(b))
            .unwrap_or(Ordering::Equal),
        _ => opt_cmp(a.time_left, b.time_left),
    }
}

/// Upstream's in-memory filter, sort and page of the queue.
fn page_queue(
    mut queue: Vec<QueueEntry>,
    sort_key: &str,
    ascending: bool,
    page: i32,
    page_size: i32,
) -> (Vec<QueueEntry>, i32, i32) {
    queue.sort_by(|a, b| {
        let primary = compare(sort_key, a, b);
        let primary = if ascending {
            primary
        } else {
            primary.reverse()
        };
        primary.then_with(|| {
            progress(b)
                .partial_cmp(&progress(a))
                .unwrap_or(Ordering::Equal)
        })
    });
    let total = i32::try_from(queue.len()).unwrap_or(i32::MAX);
    let size = page_size.max(0);
    let take = |p: i32| -> Vec<QueueEntry> {
        let skip = usize::try_from((p.max(1) - 1).saturating_mul(size)).unwrap_or(usize::MAX);
        queue
            .iter()
            .skip(skip)
            .take(usize::try_from(size).unwrap_or(0))
            .cloned()
            .collect()
    };
    let mut page = page;
    let mut records = take(page);
    if records.is_empty() && page > 1 && size > 0 {
        // `Math.Max(Math.Ceiling((decimal)(total / pageSize)), 1)` with
        // integer division, as upstream.
        page = (total / size).max(1);
        records = take(page);
    }
    (records, total, page)
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<PagingResource<QueueResource>>> {
    let ctx = state.core()?;
    let spec = PagingRequest::from_query(&q)?.to_spec(
        &[
            "added",
            "downloadClient",
            "episode",
            "episode.airDateUtc",
            "episode.title",
            "episodes.airDateUtc",
            "episodes.title",
            "estimatedCompletionTime",
            "indexer",
            "language",
            "languages",
            "progress",
            "protocol",
            "quality",
            "series.sortTitle",
            "size",
            "status",
            "timeleft",
            "title",
        ],
        "timeleft",
        SortDirection::Ascending,
    );
    let include_unknown = q.bool("includeUnknownSeriesItems", false)?;
    let include_series = q.bool("includeSeries", false)?;
    let include_episode = q.bool("includeEpisode", false)?;
    let series_ids = ids(&q, "seriesIds")?;
    let protocol_filter: Option<DownloadProtocol> = q.parse_opt("protocol")?;
    let language_ids = ids(&q, "languages")?;
    let quality_ids = ids(&q, "quality")?;
    let mut statuses = Vec::new();
    for v in q.get_all("status") {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        statuses.push(
            v.parse::<QueueStatus>()
                .map_err(|_| invalid_value("status", v))?,
        );
    }

    let service = QueueService::new(ctx);
    let mut queue = service.tracked_queue();
    if !include_unknown {
        queue.retain(|e| e.series.is_some());
    }
    queue.extend(service.pending_queue().await.map_err(api_error)?);
    queue.retain(|e| {
        (series_ids.is_empty()
            || e.series
                .as_ref()
                .is_some_and(|s| series_ids.contains(&s.id.get())))
            && protocol_filter.is_none_or(|p| p.as_i32() == e.protocol.as_i32())
            && (language_ids.is_empty() || e.languages.iter().any(|l| language_ids.contains(&l.id)))
            && (quality_ids.is_empty() || quality_ids.contains(&e.quality.quality.id))
            && (statuses.is_empty() || statuses.iter().any(|s| s.as_i32() == e.status.as_i32()))
    });

    let ascending = spec.sort_direction == SortDirection::Ascending;
    let (records, total, page) =
        page_queue(queue, &spec.sort_key, ascending, spec.page, spec.page_size);
    let mut spec = spec;
    spec.page = page;
    let records = records
        .iter()
        .map(|e| queue_resource(e, include_series, include_episode))
        .collect();
    Ok(ApiJson::ok(spec.into_resource(total, records)))
}

async fn details(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<Vec<QueueResource>>> {
    let ctx = state.core()?;
    let series_id: Option<i32> = q.parse_opt("seriesId")?;
    let episode_ids = ids(&q, "episodeIds")?;
    let include_series = q.bool("includeSeries", false)?;
    let include_episode = q.bool("includeEpisode", false)?;
    let mut queue = QueueService::new(ctx)
        .full_queue()
        .await
        .map_err(api_error)?;
    if let Some(sid) = series_id {
        queue.retain(|e| e.series.as_ref().is_some_and(|s| s.id.get() == sid));
    } else if !episode_ids.is_empty() {
        queue.retain(|e| {
            e.episode
                .as_ref()
                .is_some_and(|ep| episode_ids.contains(&ep.id.get()))
        });
    }
    Ok(ApiJson::ok(
        queue
            .iter()
            .map(|e| queue_resource(e, include_series, include_episode))
            .collect(),
    ))
}

async fn status(State(state): State<AppState>) -> ApiResult<ApiJson<QueueStatusResource>> {
    let ctx = state.core()?;
    let s = QueueService::new(ctx).status().await.map_err(api_error)?;
    Ok(ApiJson::ok(QueueStatusResource {
        id: 0,
        total_count: s.total_count,
        count: s.count,
        unknown_count: s.unknown_count,
        errors: s.errors,
        warnings: s.warnings,
        unknown_errors: s.unknown_errors,
        unknown_warnings: s.unknown_warnings,
    }))
}

fn remove_options(q: &QueryParams) -> ApiResult<RemoveOptions> {
    Ok(RemoveOptions {
        remove_from_client: q.bool("removeFromClient", true)?,
        blocklist: q.bool("blocklist", false)?,
        skip_redownload: q.bool("skipRedownload", false)?,
        change_category: q.bool("changeCategory", false)?,
    })
}

async fn remove(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    q: QueryParams,
) -> ApiResult<axum::http::StatusCode> {
    let ctx = state.core()?;
    QueueService::new(ctx)
        .remove(id, remove_options(&q)?)
        .await
        .map_err(api_error)?;
    Ok(axum::http::StatusCode::OK)
}

async fn remove_bulk(
    State(state): State<AppState>,
    q: QueryParams,
    ApiJsonBody(body): ApiJsonBody<QueueBulkResource>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ctx = state.core()?;
    QueueService::new(ctx)
        .remove_many(&body.ids.unwrap_or_default(), remove_options(&q)?)
        .await
        .map_err(api_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}

async fn grab(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ctx = state.core()?;
    QueueService::new(ctx).grab(id).await.map_err(api_error)?;
    Ok(ApiJson::ok(serde_json::json!({})))
}

async fn grab_bulk(
    State(state): State<AppState>,
    ApiJsonBody(body): ApiJsonBody<QueueBulkResource>,
) -> ApiResult<ApiJson<serde_json::Value>> {
    let ctx = state.core()?;
    let service = QueueService::new(ctx);
    for id in body.ids.unwrap_or_default() {
        service.grab(id).await.map_err(api_error)?;
    }
    Ok(ApiJson::ok(serde_json::json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i32, time_left: Option<u64>, size: f64, left: f64) -> QueueEntry {
        QueueEntry {
            id,
            time_left: time_left.map(std::time::Duration::from_secs),
            size,
            size_left: left,
            ..Default::default()
        }
    }

    #[test]
    fn sorts_by_timeleft_with_unknown_last_and_pages() {
        let q = vec![
            entry(1, None, 0.0, 0.0),
            entry(2, Some(50), 10.0, 5.0),
            entry(3, Some(5), 10.0, 1.0),
        ];
        let (records, total, page) = page_queue(q.clone(), "timeleft", true, 1, 10);
        assert_eq!(
            records.iter().map(|e| e.id).collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
        assert_eq!((total, page), (3, 1));
        let (records, _, page) = page_queue(q, "timeleft", true, 5, 2);
        assert_eq!(page, 1);
        assert_eq!(records.len(), 2);
    }
}
