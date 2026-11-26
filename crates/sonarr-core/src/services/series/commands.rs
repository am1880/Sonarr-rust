//! `Commands` rows for the commands the series area queues
//! (`RefreshSeries`, `MoveSeries`, `BulkMoveSeries`, searches).
//!
//! The bodies are what upstream's `CommandQueueManager.Push` stores: every
//! public property of the command class, camelCase, with the computed
//! `Command` members. The commands area executes them; this module only
//! writes and reads queued rows (duplicating a sliver of upstream's
//! `CommandQueueManager` until the commands area exposes a queue port).

use async_trait::async_trait;
use chrono::Utc;
use serde_json::{json, Value};
use sonarr_db::repositories::providers::{
    command_priority, command_status, command_trigger, CommandRepository, CommandRow,
};
use sqlx::SqlitePool;

use crate::ids::{EpisodeId, SeriesId};
use crate::tv::commands::{
    BulkMoveSeries, BulkMoveSeriesCommand, CommandTrigger, MoveSeriesCommand, RefreshSeriesCommand,
    TvCommand,
};
use crate::tv::ports::TvCommandQueue;
use crate::tv::{TvError, TvResult};

fn port<E: std::fmt::Display>(e: E) -> TvError {
    TvError::Port(e.to_string())
}

fn trigger_name(trigger: CommandTrigger) -> &'static str {
    match trigger {
        CommandTrigger::Unspecified => "unspecified",
        CommandTrigger::Manual => "manual",
        CommandTrigger::Scheduled => "scheduled",
    }
}

fn trigger_value(trigger: CommandTrigger) -> i32 {
    match trigger {
        CommandTrigger::Unspecified => command_trigger::UNSPECIFIED,
        CommandTrigger::Manual => command_trigger::MANUAL,
        CommandTrigger::Scheduled => command_trigger::SCHEDULED,
    }
}

/// The command-specific properties plus `Command`'s computed members.
fn command_body(command: &TvCommand, trigger: CommandTrigger) -> Value {
    let ids = |v: &[SeriesId]| v.iter().map(|i| i.get()).collect::<Vec<_>>();
    let (mut body, update_scheduled_task, requires_disk_access, is_long_running) = match command {
        TvCommand::RefreshSeries(c) => (
            json!({"seriesIds": ids(&c.series_ids), "isNewSeries": c.is_new_series}),
            c.updates_scheduled_task(),
            false,
            true,
        ),
        TvCommand::MoveSeries(c) => (
            json!({
                "seriesId": c.series_id.get(),
                "sourcePath": c.source_path,
                "destinationPath": c.destination_path,
            }),
            false,
            true,
            false,
        ),
        TvCommand::BulkMoveSeries(c) => (
            json!({
                "series": c.series.iter().map(|s| json!({
                    "seriesId": s.series_id.get(),
                    "sourcePath": s.source_path,
                })).collect::<Vec<_>>(),
                "destinationRootFolder": c.destination_root_folder,
            }),
            false,
            true,
            false,
        ),
        TvCommand::SeriesSearch { series_id } => {
            (json!({"seriesId": series_id.get()}), false, false, false)
        }
        TvCommand::MissingEpisodeSearch { series_id }
        | TvCommand::CutoffUnmetEpisodeSearch { series_id } => (
            json!({"seriesId": series_id.get(), "monitored": true}),
            false,
            false,
            false,
        ),
        TvCommand::EpisodeSearch { episode_ids } => (
            json!({"episodeIds": episode_ids.iter().map(|e| e.get()).collect::<Vec<_>>()}),
            false,
            false,
            false,
        ),
    };
    if let Value::Object(map) = &mut body {
        map.insert("sendUpdatesToClient".into(), json!(true));
        map.insert("updateScheduledTask".into(), json!(update_scheduled_task));
        map.insert("completionMessage".into(), json!("Completed"));
        map.insert("requiresDiskAccess".into(), json!(requires_disk_access));
        map.insert("isExclusive".into(), json!(false));
        map.insert("isTypeExclusive".into(), json!(false));
        map.insert("isLongRunning".into(), json!(is_long_running));
        map.insert("name".into(), json!(command.name()));
        map.insert("trigger".into(), json!(trigger_name(trigger)));
        map.insert("suppressMessages".into(), json!(false));
    }
    body
}

/// The command-specific part of a body, for duplicate detection.
fn identity(body: &Value) -> Value {
    let mut body = body.clone();
    if let Value::Object(map) = &mut body {
        map.remove("trigger");
        map.remove("lastExecutionTime");
        map.remove("lastStartTime");
        map.remove("clientUserAgent");
    }
    body
}

/// Queues `command` as a `Commands` row (status queued) unless an identical
/// one is already queued, as upstream's `Push` does. Returns the row id.
pub async fn enqueue(
    pool: &SqlitePool,
    command: &TvCommand,
    trigger: CommandTrigger,
) -> TvResult<i32> {
    let repo = CommandRepository::new(pool);
    let body = command_body(command, trigger);
    let queued = repo.queued().await.map_err(port)?;
    if let Some(existing) = queued
        .iter()
        .find(|c| c.name == command.name() && identity(&c.body) == identity(&body))
    {
        return Ok(existing.id);
    }
    let mut row = CommandRow {
        id: 0,
        name: command.name().to_string(),
        body,
        priority: command_priority::NORMAL,
        status: command_status::QUEUED,
        result: 0,
        queued_at: Utc::now(),
        started_at: None,
        ended_at: None,
        duration: None,
        exception: None,
        trigger: trigger_value(trigger),
    };
    repo.insert(&mut row).await.map_err(port)
}

fn int(v: &Value, key: &str) -> i32 {
    v.get(key)
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or_default()
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn int_list(v: &Value, key: &str) -> Vec<i32> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_i64)
                .filter_map(|n| i32::try_from(n).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// A stored command of a kind the series area understands.
pub fn parse_command(row: &CommandRow) -> Option<TvCommand> {
    let b = &row.body;
    Some(match row.name.as_str() {
        "RefreshSeries" => TvCommand::RefreshSeries(RefreshSeriesCommand {
            series_ids: int_list(b, "seriesIds")
                .into_iter()
                .map(SeriesId::new)
                .collect(),
            is_new_series: b
                .get("isNewSeries")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        "MoveSeries" => TvCommand::MoveSeries(MoveSeriesCommand {
            series_id: SeriesId::new(int(b, "seriesId")),
            source_path: text(b, "sourcePath"),
            destination_path: text(b, "destinationPath"),
        }),
        "BulkMoveSeries" => TvCommand::BulkMoveSeries(BulkMoveSeriesCommand {
            series: b
                .get("series")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|s| BulkMoveSeries {
                            series_id: SeriesId::new(int(s, "seriesId")),
                            source_path: text(s, "sourcePath"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            destination_root_folder: text(b, "destinationRootFolder"),
        }),
        "SeriesSearch" => TvCommand::SeriesSearch {
            series_id: SeriesId::new(int(b, "seriesId")),
        },
        "MissingEpisodeSearch" => TvCommand::MissingEpisodeSearch {
            series_id: SeriesId::new(int(b, "seriesId")),
        },
        "CutoffUnmetEpisodeSearch" => TvCommand::CutoffUnmetEpisodeSearch {
            series_id: SeriesId::new(int(b, "seriesId")),
        },
        "EpisodeSearch" => TvCommand::EpisodeSearch {
            episode_ids: int_list(b, "episodeIds")
                .into_iter()
                .map(EpisodeId::new)
                .collect(),
        },
        _ => return None,
    })
}

/// [`TvCommandQueue`] over the `Commands` table.
#[derive(Debug, Clone)]
pub struct DbCommandQueue {
    pool: SqlitePool,
}

impl DbCommandQueue {
    pub fn new(pool: &SqlitePool) -> Self {
        Self { pool: pool.clone() }
    }
}

#[async_trait]
impl TvCommandQueue for DbCommandQueue {
    async fn active(&self) -> TvResult<Vec<TvCommand>> {
        let repo = CommandRepository::new(&self.pool);
        let mut rows = repo
            .find_by_status(command_status::QUEUED)
            .await
            .map_err(port)?;
        rows.extend(
            repo.find_by_status(command_status::STARTED)
                .await
                .map_err(port)?,
        );
        Ok(rows.iter().filter_map(parse_command).collect())
    }

    async fn push(&self, command: TvCommand, trigger: CommandTrigger) -> TvResult<()> {
        enqueue(&self.pool, &command, trigger).await.map(|_| ())
    }
}
