//! System utilities used by the UI:
//! - `DiskSpace/DiskSpaceController.cs`: `GET /diskspace`;
//! - `FileSystem/FileSystemController.cs`: `GET /filesystem`,
//!   `GET /filesystem/type`, `GET /filesystem/mediafiles`;
//! - `Update/UpdateController.cs`: `GET /update` (always empty: updates
//!   come with the container image);
//! - `System/Backup/BackupController.cs`: `GET /system/backup`,
//!   `DELETE /system/backup/{id}` (creating and restoring are not done),
//!   plus the `/backup/{type}/{name}` download route (`BackupFileMapper`);
//! - `MediaCovers/MediaCoverController.cs`: `GET /mediacover/{seriesId}/{filename}`,
//!   plus the UI's `/MediaCover/{seriesId}/{filename}` (`MediaCoverMapper`).

use std::path::Path;

use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::Router;
use serde_json::{json, Map, Value};
use sonarr_core::services::activity::backups::{
    backup_folder, delete_backup, list_backups, BackupType as CoreBackupType,
};
use sonarr_core::services::activity::disk_space::free_space;
use sonarr_core::services::activity::filesystem::{
    entity_type, lookup_contents, media_files, FileSystemModel,
};
use sonarr_core::services::activity::media_cover::{content_type, cover_file};

use super::common::api_error;
use crate::error::ApiResult;
use crate::extract::IdPath;
use crate::json::{format_utc, ApiJson};
use crate::query::QueryParams;
use crate::resources::{BackupResource, BackupType, DiskSpaceResource, UpdateResource};
use crate::state::AppState;

pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .route("/diskspace", get(disk_space))
        .route("/filesystem", get(filesystem))
        .route("/filesystem/type", get(filesystem_type))
        .route("/filesystem/mediafiles", get(filesystem_media_files))
        .route("/update", get(updates))
        .route("/system/backup", get(backups))
        .route("/system/backup/{id}", delete(remove_backup))
        .route("/mediacover/{series_id}/{filename}", get(media_cover))
}

pub fn ui_routes() -> Router<AppState> {
    Router::new()
        .route("/MediaCover/{series_id}/{filename}", get(media_cover))
        .route("/mediacover/{series_id}/{filename}", get(media_cover))
        .route("/backup/{kind}/{name}", get(backup_file))
}

async fn disk_space(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<DiskSpaceResource>>> {
    let ctx = state.core()?;
    let spaces = free_space(ctx).await.map_err(api_error)?;
    Ok(ApiJson::ok(
        spaces
            .into_iter()
            .map(|d| DiskSpaceResource {
                id: 0,
                path: Some(d.path),
                label: d.label,
                free_space: d.free_space,
                total_space: d.total_space,
            })
            .collect(),
    ))
}

fn fs_model(m: &FileSystemModel) -> Value {
    let mut o = Map::new();
    o.insert("type".into(), json!(m.kind.as_str()));
    o.insert("name".into(), json!(m.name));
    o.insert("path".into(), json!(m.path));
    if let Some(ext) = &m.extension {
        o.insert("extension".into(), json!(ext));
    }
    o.insert("size".into(), json!(m.size));
    if let Some(t) = &m.last_modified {
        o.insert("lastModified".into(), json!(format_utc(t)));
    }
    Value::Object(o)
}

async fn filesystem(q: QueryParams) -> ApiResult<ApiJson<Value>> {
    let path = q.get("path").unwrap_or("").to_string();
    let include_files = q.bool("includeFiles", false)?;
    let allow = q.bool("allowFoldersWithoutTrailingSlashes", false)?;
    let result = lookup_contents(&path, include_files, allow)
        .await
        .map_err(api_error)?;
    let mut o = Map::new();
    if let Some(parent) = result.parent {
        o.insert("parent".into(), json!(parent));
    }
    o.insert(
        "directories".into(),
        Value::Array(result.directories.iter().map(fs_model).collect()),
    );
    o.insert(
        "files".into(),
        Value::Array(result.files.iter().map(fs_model).collect()),
    );
    Ok(ApiJson::ok(Value::Object(o)))
}

async fn filesystem_type(q: QueryParams) -> ApiJson<Value> {
    let path = q.get("path").unwrap_or("");
    ApiJson::ok(json!({ "type": entity_type(path).await }))
}

async fn filesystem_media_files(q: QueryParams) -> ApiResult<ApiJson<Value>> {
    let path = q.get("path").unwrap_or("");
    let files = media_files(path).await.map_err(api_error)?;
    Ok(ApiJson::ok(Value::Array(
        files
            .into_iter()
            .map(|f| json!({ "path": f.path, "relativePath": f.relative_path, "name": f.name }))
            .collect(),
    )))
}

async fn updates() -> ApiJson<Vec<UpdateResource>> {
    ApiJson::ok(Vec::new())
}

fn backup_type(t: CoreBackupType) -> BackupType {
    match t {
        CoreBackupType::Scheduled => BackupType::Scheduled,
        CoreBackupType::Manual => BackupType::Manual,
        CoreBackupType::Update => BackupType::Update,
    }
}

async fn backups(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<BackupResource>>> {
    let ctx = state.core()?;
    let list = list_backups(ctx).await.map_err(api_error)?;
    Ok(ApiJson::ok(
        list.into_iter()
            .map(|b| BackupResource {
                id: b.id,
                path: Some(format!("/backup/{}/{}", b.backup_type.folder(), b.name)),
                name: Some(b.name),
                r#type: backup_type(b.backup_type),
                size: b.size,
                time: b.time,
            })
            .collect(),
    ))
}

async fn remove_backup(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    delete_backup(ctx, id).await.map_err(api_error)?;
    Ok(ApiJson::ok(json!({})))
}

async fn file_response(path: &Path, content_type: &'static str) -> Response {
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let mut res = (StatusCode::OK, bytes).into_response();
            res.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            res
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn backup_file(
    State(state): State<AppState>,
    UrlPath((kind, name)): UrlPath<(String, String)>,
) -> ApiResult<Response> {
    let ctx = state.core()?;
    let valid_kind = CoreBackupType::ALL.iter().any(|t| t.folder() == kind);
    let valid_name = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.contains("..");
    if !valid_kind || !valid_name {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let path = backup_folder(ctx).await.join(&kind).join(&name);
    Ok(file_response(&path, "application/zip").await)
}

async fn media_cover(
    State(state): State<AppState>,
    UrlPath((series_id, filename)): UrlPath<(String, String)>,
) -> ApiResult<Response> {
    let ctx = state.core()?;
    let Ok(series_id) = series_id.parse::<i32>() else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    match cover_file(ctx, series_id, &filename)
        .await
        .map_err(api_error)?
    {
        Some(path) => Ok(file_response(&path, content_type(&path)).await),
        None => Ok(StatusCode::NOT_FOUND.into_response()),
    }
}
