//! `Commands` (upstream `Messaging/Commands/CommandRepository.cs`) and
//! `ScheduledTasks` (upstream `Jobs/ScheduledTaskRepository.cs`).

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use super::base::{table_row, JsonRequired, Plain, Repository, SpanOpt, UtcOpt, Utc_};
use crate::encoding::DbDateTime;
use crate::error::DbResult;

/// `CommandStatus` values.
pub mod command_status {
    pub const QUEUED: i32 = 0;
    pub const STARTED: i32 = 1;
    pub const COMPLETED: i32 = 2;
    pub const FAILED: i32 = 3;
    pub const ABORTED: i32 = 4;
    pub const CANCELLED: i32 = 5;
    pub const ORPHANED: i32 = 6;
}

/// `CommandPriority` values.
pub mod command_priority {
    pub const LOW: i32 = -1;
    pub const NORMAL: i32 = 0;
    pub const HIGH: i32 = 1;
}

/// `CommandTrigger` values (as a column; inside `Body` the trigger is a
/// camelCase string such as `"manual"`).
pub mod command_trigger {
    pub const UNSPECIFIED: i32 = 0;
    pub const MANUAL: i32 = 1;
    pub const SCHEDULED: i32 = 2;
}

/// `CommandResult` values.
pub mod command_result {
    pub const UNKNOWN: i32 = 0;
    pub const SUCCESSFUL: i32 = 1;
    pub const UNSUCCESSFUL: i32 = 2;
    pub const INDETERMINATE: i32 = 3;
}

/// A row of `Commands` (upstream `CommandModel`; `Message` is not
/// persisted).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CommandRow {
    pub id: i32,
    /// Command name without the `Command` suffix, e.g. `RefreshSeries`.
    pub name: String,
    /// The whole command object as upstream serialises it: indented camelCase
    /// JSON with every public property, including `"name"`, which selects
    /// the `<name>Command` class when reading, and the computed ones
    /// (`sendUpdatesToClient`, `updateScheduledTask`, `completionMessage`,
    /// `requiresDiskAccess`, `isExclusive`, `isLongRunning`); `trigger` as a
    /// camelCase string, date-times as `yyyy-MM-ddTHH:mm:ssZ`, nulls
    /// omitted. The core crate owns the command types.
    pub body: Value,
    /// See [`command_priority`].
    pub priority: i32,
    /// See [`command_status`].
    pub status: i32,
    /// See [`command_result`].
    pub result: i32,
    pub queued_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    /// Stored as .NET `TimeSpan` text, e.g. `00:00:01.2345678`.
    pub duration: Option<TimeDelta>,
    pub exception: Option<String>,
    /// See [`command_trigger`].
    pub trigger: i32,
}

table_row!(CommandRow, "Commands", {
    name: "Name" => Plain,
    body: "Body" => JsonRequired,
    priority: "Priority" => Plain,
    status: "Status" => Plain,
    result: "Result" => Plain,
    queued_at: "QueuedAt" => Utc_,
    started_at: "StartedAt" => UtcOpt,
    ended_at: "EndedAt" => UtcOpt,
    duration: "Duration" => SpanOpt,
    exception: "Exception" => Plain,
    trigger: "Trigger" => Plain,
});

/// Upstream `CommandRepository`.
pub type CommandRepository = Repository<CommandRow>;

impl Repository<CommandRow> {
    /// Delete commands that ended more than a day ago (upstream `Trim`).
    pub async fn trim(&self) -> DbResult<u64> {
        self.trim_ended_before(Utc::now() - TimeDelta::days(1))
            .await
    }

    /// Delete commands with `EndedAt < cutoff`.
    pub async fn trim_ended_before(&self, cutoff: DateTime<Utc>) -> DbResult<u64> {
        let result = sqlx::query(r#"DELETE FROM "Commands" WHERE "EndedAt" < ?"#)
            .bind(DbDateTime(cutoff))
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected())
    }

    /// Mark every started command as orphaned, ending now (upstream
    /// `OrphanStarted`, run at start-up).
    pub async fn orphan_started(&self) -> DbResult<u64> {
        let result =
            sqlx::query(r#"UPDATE "Commands" SET "Status" = ?, "EndedAt" = ? WHERE "Status" = ?"#)
                .bind(command_status::ORPHANED)
                .bind(DbDateTime(Utc::now()))
                .bind(command_status::STARTED)
                .execute(self.pool())
                .await?;
        Ok(result.rows_affected())
    }

    /// Queued commands, by id (upstream `Queued`).
    pub async fn queued(&self) -> DbResult<Vec<CommandRow>> {
        self.find_by_status(command_status::QUEUED).await
    }

    /// Commands with this status, by id.
    pub async fn find_by_status(&self, status: i32) -> DbResult<Vec<CommandRow>> {
        self.query_where("\"Status\" = ?", "\"Id\" ASC", |q| q.bind(status))
            .await
    }

    /// Commands with this name (e.g. `RefreshSeries`), by id.
    pub async fn find_by_name(&self, name: &str) -> DbResult<Vec<CommandRow>> {
        let name = name.to_owned();
        self.query_where("\"Name\" = ?", "\"Id\" ASC", |q| q.bind(name))
            .await
    }

    /// Write `StartedAt` and `Status` (upstream `Start`).
    pub async fn start(&self, command: &CommandRow) -> DbResult<()> {
        self.set_fields(command, &["StartedAt", "Status"]).await
    }

    /// Write `EndedAt`, `Status`, `Duration` and `Exception` (upstream
    /// `End`).
    pub async fn end(&self, command: &CommandRow) -> DbResult<()> {
        self.set_fields(command, &["EndedAt", "Status", "Duration", "Exception"])
            .await
    }
}

/// A row of `ScheduledTasks` (upstream `ScheduledTask`; `Priority` is not
/// persisted).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScheduledTaskRow {
    pub id: i32,
    /// Full .NET type name of the command, e.g.
    /// `NzbDrone.Core.Indexers.RssSyncCommand`.
    pub type_name: String,
    /// Minutes.
    pub interval: i32,
    pub last_execution: DateTime<Utc>,
    /// Nullable column (C# `DateTime`).
    pub last_start_time: Option<DateTime<Utc>>,
}

table_row!(ScheduledTaskRow, "ScheduledTasks", {
    type_name: "TypeName" => Plain,
    interval: "Interval" => Plain,
    last_execution: "LastExecution" => Utc_,
    last_start_time: "LastStartTime" => UtcOpt,
});

/// Upstream `ScheduledTaskRepository`.
pub type ScheduledTaskRepository = Repository<ScheduledTaskRow>;

impl Repository<ScheduledTaskRow> {
    /// The task for this type name, if any (exact match).
    pub async fn find_definition(&self, type_name: &str) -> DbResult<Option<ScheduledTaskRow>> {
        let type_name = type_name.to_owned();
        Ok(self
            .query_where("\"TypeName\" = ?", "", |q| q.bind(type_name))
            .await?
            .into_iter()
            .next())
    }

    /// The task for this type name; `sqlx::Error::RowNotFound` if there is
    /// none (upstream `GetDefinition`, which uses `Single()`).
    pub async fn get_definition(&self, type_name: &str) -> DbResult<ScheduledTaskRow> {
        self.find_definition(type_name)
            .await?
            .ok_or(sqlx::Error::RowNotFound.into())
    }

    /// Write `LastExecution` and `LastStartTime` of task `id` (upstream
    /// `SetLastExecutionTime`).
    pub async fn set_last_execution_time(
        &self,
        id: i32,
        execution_time: DateTime<Utc>,
        start_time: DateTime<Utc>,
    ) -> DbResult<()> {
        let row = ScheduledTaskRow {
            id,
            last_execution: execution_time,
            last_start_time: Some(start_time),
            ..ScheduledTaskRow::default()
        };
        self.set_fields(&row, &["LastExecution", "LastStartTime"])
            .await
    }
}
