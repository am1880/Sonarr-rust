//! `Sonarr.Api.V3/Logs/*`: `GET /log`, `GET /log/file`,
//! `GET /log/file/{filename}`, `GET /log/file/update`,
//! `GET /log/file/update/{filename}`, plus the UI download routes
//! `/logfile/{filename}` and `/updatelogfile/{filename}`
//! (`LogFileMapper`, `UpdateLogFileMapper`).

use std::path::{Path, PathBuf};

use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use sonarr_core::services::activity::logs::{
    list_log_files, log_file_path, log_folder, update_log_folder, LogService,
};
use sonarr_db::repositories::providers::{PagingSpec as LogPagingSpec, SortDirection as LogSort};

use super::common::{api_error, count_i32};
use crate::error::{ApiError, ApiResult};
use crate::json::ApiJson;
use crate::paging::{PagingRequest, PagingResource};
use crate::query::QueryParams;
use crate::resources::{LogFileResource, LogResource, SortDirection};
use crate::state::AppState;

pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .route("/log", get(list))
        .route("/log/file", get(files))
        .route("/log/file/update", get(update_files))
        .route("/log/file/update/{filename}", get(update_file))
        .route("/log/file/{filename}", get(file))
}

pub fn ui_routes() -> Router<AppState> {
    Router::new()
        .route("/logfile/{filename}", get(file))
        .route("/updatelogfile/{filename}", get(update_file))
}

async fn list(
    State(state): State<AppState>,
    q: QueryParams,
) -> ApiResult<ApiJson<PagingResource<LogResource>>> {
    let ctx = state.core()?;
    let service = LogService::new(ctx);
    if !service.enabled() {
        // `new PagingResource<LogResource>()`.
        return Ok(ApiJson::ok(PagingResource::default()));
    }
    let mut spec =
        PagingRequest::from_query(&q)?.to_spec(&["id", "time"], "id", SortDirection::Ascending);
    if spec.sort_key.eq_ignore_ascii_case("time") {
        spec.sort_key = "id".into();
    }
    let level = q.get("level").filter(|l| !l.trim().is_empty());
    let db_spec = LogPagingSpec {
        page: u32::try_from(spec.page.max(1)).unwrap_or(1),
        page_size: u32::try_from(spec.page_size.max(0)).unwrap_or(0),
        sort_key: Some("Id".into()),
        sort_direction: if spec.sort_direction == SortDirection::Descending {
            LogSort::Descending
        } else {
            LogSort::Ascending
        },
    };
    let page = service
        .paged(&db_spec, level)
        .await
        .map_err(api_error)?
        .ok_or_else(|| ApiError::Internal("log database unavailable".into()))?;
    let records = page
        .records
        .into_iter()
        .map(|r| LogResource {
            id: r.id,
            time: r.time,
            exception: r.exception,
            exception_type: r.exception_type,
            level: Some(r.level.to_lowercase()),
            logger: Some(r.logger),
            message: Some(r.message),
            method: None,
        })
        .collect();
    if spec.sort_key == "id" {
        spec.sort_key = "time".into();
    }
    Ok(ApiJson::ok(
        spec.into_resource(count_i32(page.total_records), records),
    ))
}

async fn file_resources(
    state: &AppState,
    folder: PathBuf,
    resource: &str,
    download_root: &str,
    only_log_names: bool,
) -> ApiResult<Vec<LogFileResource>> {
    let url_base = state.config().url_base.clone();
    let files = list_log_files(&folder, only_log_names)
        .await
        .map_err(api_error)?;
    let mut out: Vec<LogFileResource> = files
        .into_iter()
        .enumerate()
        .map(|(i, f)| LogFileResource {
            id: i32::try_from(i + 1).unwrap_or(i32::MAX),
            contents_url: Some(format!("{url_base}/api/v1/{resource}/{}", f.filename)),
            download_url: Some(format!("{url_base}/{download_root}/{}", f.filename)),
            filename: Some(f.filename),
            last_write_time: f.last_write_time,
        })
        .collect();
    out.sort_by_key(|f| std::cmp::Reverse(f.last_write_time));
    Ok(out)
}

async fn files(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<LogFileResource>>> {
    let folder = log_folder(state.core()?);
    Ok(ApiJson::ok(
        file_resources(&state, folder, "", "logfile", false).await?,
    ))
}

async fn update_files(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<LogFileResource>>> {
    let folder = update_log_folder(state.core()?);
    Ok(ApiJson::ok(
        file_resources(&state, folder, "update", "updatelogfile", true).await?,
    ))
}

async fn serve(folder: &Path, filename: &str) -> Response {
    let Some(path) = log_file_path(folder, filename).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let mut res = (StatusCode::OK, bytes).into_response();
            res.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
            res
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn file(
    State(state): State<AppState>,
    UrlPath(filename): UrlPath<String>,
) -> ApiResult<Response> {
    Ok(serve(&log_folder(state.core()?), &filename).await)
}

async fn update_file(
    State(state): State<AppState>,
    UrlPath(filename): UrlPath<String>,
) -> ApiResult<Response> {
    Ok(serve(&update_log_folder(state.core()?), &filename).await)
}
