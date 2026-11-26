//! Upstream `Tv/MoveSeriesService.cs`: executes `MoveSeriesCommand` and
//! `BulkMoveSeriesCommand`.

use std::sync::Arc;

use super::commands::{BulkMoveSeriesCommand, MoveSeriesCommand};
use super::error::TvResult;
use super::events::TvEvent;
use super::ports::{SeriesFolderNamer, SeriesMoveFs};
use super::series_service::SeriesService;
use crate::disk::path_ext::{combine, get_parent_path, is_path_valid, path_equals, PathValidation};
use crate::ids::SeriesId;
use crate::models::Series;

/// What a move should do, decided from the paths and which folders exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MovePlan {
    /// The source path is invalid: set the path to the destination.
    InvalidSource,
    /// The source is gone but the destination exists: assume done.
    AlreadyMoved,
    /// Neither exists: set the path to the destination anyway.
    NothingToMove,
    /// Source and destination are the same folder.
    SameLocation,
    /// Move the folder (creating `parent` first).
    Move { parent: Option<String> },
}

/// The pure decision of upstream `MoveSingleSeries`.
pub fn plan_move(
    source_path: &str,
    destination_path: &str,
    source_exists: bool,
    destination_exists: bool,
) -> MovePlan {
    if !is_path_valid(source_path, PathValidation::CurrentOs) {
        return MovePlan::InvalidSource;
    }

    if !source_exists {
        return if destination_exists {
            MovePlan::AlreadyMoved
        } else {
            MovePlan::NothingToMove
        };
    }

    if path_equals(source_path, destination_path) {
        return MovePlan::SameLocation;
    }

    MovePlan::Move {
        parent: get_parent_path(destination_path),
    }
}

/// Upstream `Execute(BulkMoveSeriesCommand)`'s destination: the root folder
/// plus the series folder name.
pub fn bulk_destination_path(
    destination_root_folder: &str,
    series: &Series,
    namer: &dyn SeriesFolderNamer,
) -> String {
    combine(destination_root_folder, &namer.series_folder(series))
}

/// Result of moving one series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveOutcome {
    pub series_id: SeriesId,
    pub plan: MovePlan,
    /// The path stored on the series afterwards.
    pub final_path: String,
    /// The move itself failed (path reverted to the source).
    pub error: Option<String>,
}

/// Upstream `MoveSeriesService`.
pub struct MoveSeriesService {
    pub series_service: Arc<SeriesService>,
    pub fs: Arc<dyn SeriesMoveFs>,
    pub namer: Arc<dyn SeriesFolderNamer>,
}

impl MoveSeriesService {
    async fn update_path(&self, series_id: SeriesId, path: &str) -> TvResult<()> {
        let mut series = self.series_service.get_series(series_id).await?;
        series.path = path.to_string();
        series.pending_path = None;
        self.series_service
            .update_series(series, true, true)
            .await?;
        Ok(())
    }

    async fn move_single(
        &self,
        series: &Series,
        source_path: &str,
        destination_path: &str,
    ) -> TvResult<MoveOutcome> {
        let source_exists = self.fs.folder_exists(source_path).await;
        let destination_exists = if source_exists {
            false
        } else {
            self.fs.folder_exists(destination_path).await
        };
        let plan = plan_move(
            source_path,
            destination_path,
            source_exists,
            destination_exists,
        );

        let mut outcome = MoveOutcome {
            series_id: series.id,
            plan: plan.clone(),
            final_path: destination_path.to_string(),
            error: None,
        };

        match &plan {
            MovePlan::InvalidSource => {
                tracing::warn!(
                    "Folder '{}' for '{}' is invalid, unable to move series. Try moving files manually",
                    source_path,
                    series.title
                );
            }
            MovePlan::AlreadyMoved => {
                tracing::debug!(
                    "Folder '{}' for '{}' does not exist, but '{}' does, assuming the move already completed.",
                    source_path,
                    series.title,
                    destination_path
                );
            }
            MovePlan::NothingToMove => {
                tracing::warn!(
                    "Folder '{}' for '{}' does not exist and '{}' was not found either, updating the series path anyway. Try moving files manually",
                    source_path,
                    series.title,
                    destination_path
                );
            }
            MovePlan::SameLocation => {
                tracing::info!(
                    "{} is already in the specified location '{}'.",
                    series,
                    destination_path
                );
            }
            MovePlan::Move { parent } => {
                tracing::info!(
                    "Moving {} from '{}' to '{}'",
                    series.title,
                    source_path,
                    destination_path
                );

                let result = async {
                    if let Some(parent) = parent {
                        self.fs.create_folder(parent).await?;
                    }
                    self.fs.move_folder(source_path, destination_path).await
                }
                .await;

                match result {
                    Ok(()) => {
                        tracing::info!(
                            "{} moved successfully to {}",
                            series.title,
                            destination_path
                        );
                        self.update_path(series.id, destination_path).await?;
                        self.series_service.events.publish(TvEvent::SeriesMoved {
                            series: series.clone(),
                            source_path: source_path.to_string(),
                            destination_path: destination_path.to_string(),
                        });
                        return Ok(outcome);
                    }
                    Err(e) => {
                        tracing::error!(
                            "Unable to move series from '{}' to '{}'. Try moving files manually: {}",
                            source_path,
                            destination_path,
                            e
                        );
                        outcome.final_path = source_path.to_string();
                        outcome.error = Some(e.to_string());
                    }
                }
            }
        }

        self.update_path(series.id, &outcome.final_path).await?;
        Ok(outcome)
    }

    /// Upstream `Execute(MoveSeriesCommand)`.
    pub async fn execute_move(&self, command: &MoveSeriesCommand) -> TvResult<MoveOutcome> {
        let series = self.series_service.get_series(command.series_id).await?;
        self.move_single(&series, &command.source_path, &command.destination_path)
            .await
    }

    /// Upstream `Execute(BulkMoveSeriesCommand)`.
    pub async fn execute_bulk_move(
        &self,
        command: &BulkMoveSeriesCommand,
    ) -> TvResult<Vec<MoveOutcome>> {
        tracing::info!(
            "Moving {} series to '{}'",
            command.series.len(),
            command.destination_root_folder
        );

        let mut outcomes = Vec::with_capacity(command.series.len());
        for item in &command.series {
            let series = self.series_service.get_series(item.series_id).await?;
            let destination = bulk_destination_path(
                &command.destination_root_folder,
                &series,
                self.namer.as_ref(),
            );
            outcomes.push(
                self.move_single(&series, &item.source_path, &destination)
                    .await?,
            );
        }

        tracing::info!(
            "Finished moving {} series to '{}'",
            command.series.len(),
            command.destination_root_folder
        );
        Ok(outcomes)
    }
}
