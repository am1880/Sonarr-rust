//! The commands the series area queues (`RefreshSeries`, `MoveSeries`,
//! `BulkMoveSeries`, searches, `RescanSeries`), pushed through the
//! application's [`CommandQueueManager`] so they run right away and show in
//! the UI.
//!
//! [`ManagedCommandQueue`] implements the `tv` area's [`TvCommandQueue`]
//! port on top of it; [`tv_command_to_body`] / [`tv_command_from_body`]
//! convert between `tv`'s plain commands and the typed bodies of
//! [`crate::services::commands::types`].

use async_trait::async_trait;
use sonarr_db::repositories::providers::{CommandRepository, CommandRow};

use crate::app::AppContext;
use crate::services::commands::{
    self as cmd, types, CommandBody, CommandModel, CommandPriority, CommandQueueManager,
    CommandStatus,
};
use crate::tv::commands::{
    BulkMoveSeries, BulkMoveSeriesCommand, CommandTrigger, MoveSeriesCommand, RefreshSeriesCommand,
    TvCommand,
};
use crate::tv::ports::TvCommandQueue;
use crate::tv::{TvError, TvResult};

fn port<E: std::fmt::Display>(e: E) -> TvError {
    TvError::Port(e.to_string())
}

/// `tv`'s trigger → the command queue's.
pub fn queue_trigger(trigger: CommandTrigger) -> cmd::CommandTrigger {
    match trigger {
        CommandTrigger::Unspecified => cmd::CommandTrigger::Unspecified,
        CommandTrigger::Manual => cmd::CommandTrigger::Manual,
        CommandTrigger::Scheduled => cmd::CommandTrigger::Scheduled,
    }
}

/// The command queue's trigger → `tv`'s.
pub fn tv_trigger(trigger: cmd::CommandTrigger) -> CommandTrigger {
    match trigger {
        cmd::CommandTrigger::Unspecified => CommandTrigger::Unspecified,
        cmd::CommandTrigger::Manual => CommandTrigger::Manual,
        cmd::CommandTrigger::Scheduled => CommandTrigger::Scheduled,
    }
}

/// The typed command body of a `tv` command.
pub fn tv_command_to_body(command: &TvCommand) -> Result<CommandBody, cmd::CommandError> {
    match command {
        TvCommand::RefreshSeries(c) => CommandBody::from_typed(&types::RefreshSeries {
            series_ids: c.series_ids.clone(),
            is_new_series: c.is_new_series,
        }),
        TvCommand::MoveSeries(c) => CommandBody::from_typed(&types::MoveSeries {
            series_id: c.series_id,
            source_path: Some(c.source_path.clone()),
            destination_path: Some(c.destination_path.clone()),
        }),
        TvCommand::BulkMoveSeries(c) => CommandBody::from_typed(&types::BulkMoveSeries {
            series: Some(
                c.series
                    .iter()
                    .map(|s| types::BulkMoveSeriesItem {
                        series_id: s.series_id,
                        source_path: Some(s.source_path.clone()),
                    })
                    .collect(),
            ),
            destination_root_folder: Some(c.destination_root_folder.clone()),
        }),
        TvCommand::SeriesSearch { series_id } => CommandBody::from_typed(&types::SeriesSearch {
            series_id: *series_id,
        }),
        TvCommand::MissingEpisodeSearch { series_id } => {
            CommandBody::from_typed(&types::MissingEpisodeSearch {
                series_id: Some(*series_id),
                monitored: true,
            })
        }
        TvCommand::CutoffUnmetEpisodeSearch { series_id } => {
            CommandBody::from_typed(&types::CutoffUnmetEpisodeSearch {
                series_id: Some(*series_id),
                monitored: true,
            })
        }
        TvCommand::EpisodeSearch { episode_ids } => {
            CommandBody::from_typed(&types::EpisodeSearch {
                episode_ids: Some(episode_ids.clone()),
            })
        }
    }
}

/// The `tv` command a queued body stands for, if it is one of its kinds.
pub fn tv_command_from_body(body: &CommandBody) -> Option<TvCommand> {
    Some(match body.name.as_str() {
        "RefreshSeries" => {
            let b: types::RefreshSeries = body.typed().ok()?;
            TvCommand::RefreshSeries(RefreshSeriesCommand::new(b.series_ids, b.is_new_series))
        }
        "MoveSeries" => {
            let b: types::MoveSeries = body.typed().ok()?;
            TvCommand::MoveSeries(MoveSeriesCommand {
                series_id: b.series_id,
                source_path: b.source_path.unwrap_or_default(),
                destination_path: b.destination_path.unwrap_or_default(),
            })
        }
        "BulkMoveSeries" => {
            let b: types::BulkMoveSeries = body.typed().ok()?;
            TvCommand::BulkMoveSeries(BulkMoveSeriesCommand {
                series: b
                    .series
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| BulkMoveSeries {
                        series_id: s.series_id,
                        source_path: s.source_path.unwrap_or_default(),
                    })
                    .collect(),
                destination_root_folder: b.destination_root_folder.unwrap_or_default(),
            })
        }
        "SeriesSearch" => {
            let b: types::SeriesSearch = body.typed().ok()?;
            TvCommand::SeriesSearch {
                series_id: b.series_id,
            }
        }
        "MissingEpisodeSearch" => {
            let b: types::MissingEpisodeSearch = body.typed().ok()?;
            TvCommand::MissingEpisodeSearch {
                series_id: b.series_id?,
            }
        }
        "CutoffUnmetEpisodeSearch" => {
            let b: types::CutoffUnmetEpisodeSearch = body.typed().ok()?;
            TvCommand::CutoffUnmetEpisodeSearch {
                series_id: b.series_id?,
            }
        }
        "EpisodeSearch" => {
            let b: types::EpisodeSearch = body.typed().ok()?;
            TvCommand::EpisodeSearch {
                episode_ids: b.episode_ids.unwrap_or_default(),
            }
        }
        _ => return None,
    })
}

/// A stored `Commands` row as a `tv` command, if it is one of its kinds.
pub fn parse_command(row: &CommandRow) -> Option<TvCommand> {
    tv_command_from_body(&CommandBody::from_stored(&row.name, &row.body))
}

/// [`TvCommandQueue`] over the application's [`CommandQueueManager`].
#[derive(Clone)]
pub struct ManagedCommandQueue {
    ctx: AppContext,
}

impl std::fmt::Debug for ManagedCommandQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManagedCommandQueue")
            .finish_non_exhaustive()
    }
}

impl ManagedCommandQueue {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    /// Pushes any typed command (normal priority).
    pub async fn push_body(
        &self,
        body: CommandBody,
        trigger: cmd::CommandTrigger,
    ) -> TvResult<CommandModel> {
        CommandQueueManager::for_context(&self.ctx)
            .push(body, CommandPriority::Normal, trigger)
            .await
            .map_err(port)
    }
}

#[async_trait]
impl TvCommandQueue for ManagedCommandQueue {
    async fn active(&self) -> TvResult<Vec<TvCommand>> {
        let mut active: Vec<TvCommand> = CommandQueueManager::for_context(&self.ctx)
            .all()
            .iter()
            .filter(|c| matches!(c.status, CommandStatus::Queued | CommandStatus::Started))
            .filter_map(|c| tv_command_from_body(&c.body))
            .collect();
        // Queued rows not loaded into memory yet (start-up, before the
        // queue re-queues them).
        let rows = CommandRepository::new(self.ctx.main_db().pool())
            .queued()
            .await
            .map_err(port)?;
        for command in rows.iter().filter_map(parse_command) {
            if !active.contains(&command) {
                active.push(command);
            }
        }
        Ok(active)
    }

    async fn push(&self, command: TvCommand, trigger: CommandTrigger) -> TvResult<()> {
        let body = tv_command_to_body(&command).map_err(port)?;
        self.push_body(body, queue_trigger(trigger)).await?;
        Ok(())
    }
}
