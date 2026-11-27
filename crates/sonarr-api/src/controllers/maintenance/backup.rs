//! `Sonarr.Api.V3/System/Backup/BackupController.cs`: `GET /system/backup`,
//! `DELETE /system/backup/{id}`, `POST /system/backup/restore/{id}` and
//! `POST /system/backup/restore/upload` (multipart, first file; `.zip`,
//! `.db` or `.xml`). Restores are staged and applied at the restart the
//! response asks for (`{"restartRequired": true}`); see
//! `sonarr_core::services::maintenance::backup`.

use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::Router;
use serde_json::{json, Value};
use sonarr_core::services::activity::backups::BackupType as CoreBackupType;
use sonarr_core::services::maintenance::backup::{BackupError, BackupService};
use tokio::io::AsyncWriteExt;

use crate::error::{ApiError, ApiResult};
use crate::extract::IdPath;
use crate::json::ApiJson;
use crate::resources::{BackupResource, BackupType};
use crate::state::AppState;

/// Upstream `[RequestFormLimits(MultipartBodyLengthLimit = 500000000)]`.
pub const UPLOAD_LIMIT: usize = 500_000_000;

const VALID_EXTENSIONS: [&str; 3] = [".zip", ".db", ".xml"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system/backup", get(list))
        .route("/system/backup/{id}", delete(remove))
        .route("/system/backup/restore/{id}", post(restore))
        .route(
            "/system/backup/restore/upload",
            post(upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
}

/// Maps a backup error to upstream's response.
pub fn backup_error(e: BackupError) -> ApiError {
    match e {
        BackupError::NotFound(m) if m.is_empty() => ApiError::Client {
            status: StatusCode::NOT_FOUND,
            message: "NotFound".into(),
        },
        BackupError::NotFound(m) => ApiError::Client {
            status: StatusCode::NOT_FOUND,
            message: m,
        },
        BackupError::Invalid(m) => ApiError::BadRequest(m),
        other => ApiError::Internal(other.to_string()),
    }
}

fn backup_type(t: CoreBackupType) -> BackupType {
    match t {
        CoreBackupType::Scheduled => BackupType::Scheduled,
        CoreBackupType::Manual => BackupType::Manual,
        CoreBackupType::Update => BackupType::Update,
    }
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<BackupResource>>> {
    let ctx = state.core()?;
    let backups = BackupService::new(ctx).list().await.map_err(backup_error)?;
    Ok(ApiJson::ok(
        backups
            .into_iter()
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

async fn remove(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    BackupService::new(ctx)
        .delete(id)
        .await
        .map_err(backup_error)?;
    Ok(ApiJson::ok(json!({})))
}

async fn restore(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    BackupService::new(ctx)
        .restore_id(id)
        .await
        .map_err(backup_error)?;
    Ok(ApiJson::ok(json!({ "restartRequired": true })))
}

fn extension(file_name: &str) -> String {
    std::path::Path::new(file_name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default()
}

async fn upload(State(state): State<AppState>, mut form: Multipart) -> ApiResult<ApiJson<Value>> {
    let ctx = state.core()?;
    let mut field = loop {
        match form.next_field().await {
            Ok(Some(f)) if f.file_name().is_some() => break f,
            Ok(Some(_)) => continue,
            Ok(None) => return Err(ApiError::BadRequest("file must be provided".into())),
            Err(e) => return Err(ApiError::BadRequest(e.to_string())),
        }
    };
    let ext = extension(field.file_name().unwrap_or_default());
    if !VALID_EXTENSIONS.contains(&ext.as_str()) {
        return Err(ApiError::Client {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            message: format!(
                "Invalid extension, must be one of: {}",
                VALID_EXTENSIONS.join(", ")
            ),
        });
    }
    let dir = std::env::temp_dir().join("sonarr");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let path = dir.join(format!(
        "sonarr_backup_restore_{}{ext}",
        uuid::Uuid::new_v4().simple()
    ));
    let write = async {
        let mut file = tokio::fs::File::create(&path).await?;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?
        {
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok::<_, std::io::Error>(())
    };
    if let Err(e) = write.await {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(ApiError::BadRequest(format!(
            "Unable to read the upload: {e}"
        )));
    }
    let result = BackupService::new(ctx).restore_file(&path).await;
    // Clean up the uploaded file whatever happened.
    let _ = tokio::fs::remove_file(&path).await;
    result.map_err(backup_error)?;
    Ok(ApiJson::ok(json!({ "restartRequired": true })))
}
