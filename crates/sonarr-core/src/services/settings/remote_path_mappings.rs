//! `RemotePathMappings/RemotePathMappingService.cs` over
//! `RemotePathMappings` (CRUD and validation; remapping is
//! [`crate::disk::remote_path_mapping`]).

use sonarr_db::repositories::profiles::{RemotePathMappingRepository, RemotePathMappingRow};

use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::disk::remote_path_mapping::{normalize_mapping, validate_mapping};
use crate::disk::{OsPath, RemotePathMapping, RemotePathMappingError};
use crate::ids::RemotePathMappingId;

fn to_model(row: RemotePathMappingRow) -> RemotePathMapping {
    RemotePathMapping {
        id: RemotePathMappingId::new(row.id),
        host: row.host,
        remote_path: row.remote_path,
        local_path: row.local_path,
    }
}

fn to_row(m: &RemotePathMapping) -> RemotePathMappingRow {
    RemotePathMappingRow {
        id: m.id.get(),
        host: m.host.clone(),
        remote_path: m.remote_path.clone(),
        local_path: m.local_path.clone(),
    }
}

fn mapping_error(e: RemotePathMappingError) -> SettingsError {
    match e {
        RemotePathMappingError::AlreadyConfigured => SettingsError::InvalidOperation(e.to_string()),
        other => SettingsError::Invalid(other.to_string()),
    }
}

/// Whether `path` is an existing directory (off the async runtime).
pub(crate) async fn folder_exists(path: &str) -> bool {
    tokio::fs::metadata(path)
        .await
        .map(|m| m.is_dir())
        .unwrap_or(false)
}

/// Upstream `RemotePathMappingService`.
#[derive(Debug, Clone)]
pub struct RemotePathMappingService {
    ctx: AppContext,
    repo: RemotePathMappingRepository,
}

impl RemotePathMappingService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: RemotePathMappingRepository::new(ctx.main_db().pool()),
        }
    }

    pub async fn all(&self) -> SettingsResult<Vec<RemotePathMapping>> {
        Ok(self.repo.all().await?.into_iter().map(to_model).collect())
    }

    pub async fn get(&self, id: RemotePathMappingId) -> SettingsResult<RemotePathMapping> {
        Ok(to_model(self.repo.get(id.get()).await?))
    }

    async fn validate(
        &self,
        existing: &[RemotePathMapping],
        mapping: &RemotePathMapping,
    ) -> SettingsResult<()> {
        let local = OsPath::new(&mapping.local_path);
        let exists = folder_exists(local.full_path()).await;
        validate_mapping(existing, mapping, |_| exists).map_err(mapping_error)
    }

    /// Upstream `Add`: both paths normalised as directories, validated
    /// against the existing mappings.
    pub async fn add(&self, mapping: &RemotePathMapping) -> SettingsResult<RemotePathMapping> {
        let mapping = normalize_mapping(mapping);
        let all = self.all().await?;
        self.validate(&all, &mapping).await?;
        let mut row = to_row(&mapping);
        row.id = 0;
        let saved = to_model(self.repo.insert(row).await?);
        publish(
            &self.ctx,
            "remotepathmapping",
            ResourceAction::Created,
            None,
        );
        Ok(saved)
    }

    /// Upstream `Update` (no normalisation, as upstream).
    pub async fn update(&self, mapping: &RemotePathMapping) -> SettingsResult<RemotePathMapping> {
        let others: Vec<RemotePathMapping> = self
            .all()
            .await?
            .into_iter()
            .filter(|m| m.id != mapping.id)
            .collect();
        self.validate(&others, mapping).await?;
        self.repo.update(&to_row(mapping)).await?;
        publish(
            &self.ctx,
            "remotepathmapping",
            ResourceAction::Updated,
            None,
        );
        Ok(mapping.clone())
    }

    /// Upstream `Remove`.
    pub async fn remove(&self, id: RemotePathMappingId) -> SettingsResult<()> {
        self.repo.delete(id.get()).await?;
        publish(
            &self.ctx,
            "remotepathmapping",
            ResourceAction::Deleted,
            None,
        );
        Ok(())
    }
}
