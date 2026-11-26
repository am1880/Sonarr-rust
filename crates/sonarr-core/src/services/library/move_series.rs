//! `MoveSeries` / `BulkMoveSeries` (upstream `Tv/MoveSeriesService.cs`)
//! through [`crate::tv::move_series::MoveSeriesService`], moving folders
//! with [`DiskTransferService`]. A failed move leaves the files where the
//! transfer's own rollback put them and reverts the series path.

use std::sync::Arc;

use async_trait::async_trait;

use super::refresh::{failed, publish_tv_events};
use crate::app::AppContext;
use crate::disk::{DiskProvider, DiskTransferService, LocalDiskProvider, TransferMode};
use crate::services::commands::{CommandError, CommandModel};
use crate::services::series::commands::tv_command_from_body;
use crate::services::series::{CollectingEvents, SeriesService};
use crate::tv::commands::TvCommand;
use crate::tv::move_series::{MoveOutcome, MoveSeriesService};
use crate::tv::ports::SeriesMoveFs;
use crate::tv::{TvError, TvResult};

/// [`SeriesMoveFs`] on the local disk (blocking work on the blocking pool).
pub struct LocalMoveFs {
    transfer: Arc<DiskTransferService>,
}

impl LocalMoveFs {
    pub fn new() -> Self {
        let disk: Arc<dyn DiskProvider> = Arc::new(LocalDiskProvider::new());
        Self {
            transfer: Arc::new(DiskTransferService::new(disk)),
        }
    }

    /// With a custom transfer service (tests).
    pub fn with_transfer(transfer: Arc<DiskTransferService>) -> Self {
        Self { transfer }
    }
}

impl Default for LocalMoveFs {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SeriesMoveFs for LocalMoveFs {
    async fn folder_exists(&self, path: &str) -> bool {
        matches!(tokio::fs::metadata(path).await, Ok(m) if m.is_dir())
    }

    async fn create_folder(&self, path: &str) -> TvResult<()> {
        tokio::fs::create_dir_all(path)
            .await
            .map_err(|e| TvError::Port(format!("Unable to create {path}: {e}")))
    }

    async fn move_folder(&self, source: &str, destination: &str) -> TvResult<()> {
        self.transfer
            .transfer_folder_async(
                source.to_string(),
                destination.to_string(),
                TransferMode::MOVE,
            )
            .await
            .map(|_| ())
            .map_err(|e| TvError::Port(e.to_string()))
    }
}

/// Runs a `MoveSeries` or `BulkMoveSeries` command with `fs`.
pub async fn execute_move(
    ctx: &AppContext,
    command: &CommandModel,
    fs: Arc<dyn SeriesMoveFs>,
) -> Result<Vec<MoveOutcome>, CommandError> {
    let tv_command = tv_command_from_body(&command.body)
        .ok_or_else(|| CommandError::InvalidBody(command.name.clone()))?;
    let svc = SeriesService::new(ctx);
    let events = CollectingEvents::default();
    let service = MoveSeriesService {
        series_service: svc.tv_service(&events).await.map_err(failed)?,
        fs,
        namer: svc.folder_namer().await.map_err(failed)?.into_arc(),
    };
    let result = match &tv_command {
        TvCommand::MoveSeries(c) => service.execute_move(c).await.map(|o| vec![o]),
        TvCommand::BulkMoveSeries(c) => service.execute_bulk_move(c).await,
        _ => return Err(CommandError::InvalidBody(command.name.clone())),
    };
    publish_tv_events(ctx, events.take()).await;
    let outcomes = result.map_err(failed)?;
    Ok(outcomes)
}

/// The `MoveSeries` / `BulkMoveSeries` handler.
pub async fn move_series(ctx: &AppContext, command: &CommandModel) -> Result<(), CommandError> {
    execute_move(ctx, command, Arc::new(LocalMoveFs::new())).await?;
    Ok(())
}
