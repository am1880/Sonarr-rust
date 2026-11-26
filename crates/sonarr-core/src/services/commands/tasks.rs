//! Upstream v4 `Jobs/TaskManager.cs` and `Jobs/Scheduler.cs`: the scheduled
//! tasks persisted in `ScheduledTasks`, and the tick that queues due ones.

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use sonarr_db::repositories::providers::{ScheduledTaskRepository, ScheduledTaskRow};

use super::catalog;
use super::clock::Clock;
use super::error::CommandError;
use super::model::{CommandModel, CommandPriority, CommandTrigger};
use super::queue::CommandQueueManager;
use crate::app::{AppContext, ResourceAction, ResourceEvent};

/// How often the scheduler looks for due tasks.
pub const SCHEDULER_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Upstream `ScheduledTask`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledTask {
    pub id: i32,
    /// Full .NET type name, e.g. `NzbDrone.Core.Indexers.RssSyncCommand`.
    pub type_name: String,
    /// Minutes; 0 disables the task.
    pub interval: i32,
    pub last_execution: DateTime<Utc>,
    /// `DateTime` upstream: a NULL column reads as `0001-01-01T00:00:00Z`.
    pub last_start_time: DateTime<Utc>,
    /// Not persisted; from the default task list.
    pub priority: CommandPriority,
}

impl ScheduledTask {
    /// Command name, e.g. `RssSync` (upstream `TaskResource.TaskName`).
    pub fn task_name(&self) -> String {
        let short = self.type_name.rsplit('.').next().unwrap_or(&self.type_name);
        short.replace("Command", "")
    }

    /// `LastExecution + Interval`.
    pub fn next_execution(&self) -> DateTime<Utc> {
        self.last_execution + TimeDelta::minutes(i64::from(self.interval))
    }

    /// `LastExecution - LastStartTime`.
    pub fn last_duration(&self) -> TimeDelta {
        self.last_execution - self.last_start_time
    }

    fn from_row(row: ScheduledTaskRow) -> Self {
        let priority = priority_for(&row.type_name);
        Self {
            id: row.id,
            type_name: row.type_name,
            interval: row.interval,
            last_execution: row.last_execution,
            last_start_time: row.last_start_time.unwrap_or_else(dotnet_min_date),
            priority,
        }
    }
}

/// .NET `default(DateTime)`.
pub fn dotnet_min_date() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(1, 1, 1, 0, 0, 0)
        .single()
        .unwrap_or(DateTime::<Utc>::MIN_UTC)
}

fn priority_for(type_name: &str) -> CommandPriority {
    if catalog::find(type_name).is_some_and(|s| s.name == "RefreshMonitoredDownloads") {
        CommandPriority::High
    } else {
        CommandPriority::Low
    }
}

/// Upstream `TaskManager`. Cheap to build; reads `ScheduledTasks` directly.
#[derive(Debug, Clone)]
pub struct TaskManager {
    ctx: AppContext,
    repo: ScheduledTaskRepository,
    clock: Arc<dyn Clock>,
}

impl TaskManager {
    pub fn new(ctx: &AppContext) -> Self {
        let clock = CommandQueueManager::for_context(ctx).clock().clone();
        Self {
            ctx: ctx.clone(),
            repo: ScheduledTaskRepository::new(ctx.main_db().pool()),
            clock,
        }
    }

    /// Upstream v4's default tasks: (command name, interval in minutes).
    pub async fn default_tasks(&self) -> Result<Vec<(&'static str, i32)>, CommandError> {
        Ok(vec![
            ("RefreshMonitoredDownloads", 1),
            ("MessagingCleanup", 5),
            ("ApplicationUpdateCheck", 6 * 60),
            ("UpdateSceneMapping", 3 * 60),
            ("CheckHealth", 6 * 60),
            ("RefreshSeries", 12 * 60),
            ("Housekeeping", 24 * 60),
            ("CleanUpRecycleBin", 24 * 60),
            ("ImportListSync", 5),
            ("Backup", self.backup_interval().await?),
            ("RssSync", self.rss_sync_interval().await?),
        ])
    }

    /// Upstream `Handle(ApplicationStartedEvent)`: deletes tasks that are not
    /// in the default list, adds missing ones (last execution now) and
    /// applies the default intervals.
    pub async fn seed(&self) -> Result<(), CommandError> {
        let defaults = self.default_tasks().await?;
        let current = self.repo.all().await?;
        let default_type_names: Vec<String> = defaults
            .iter()
            .filter_map(|(name, _)| catalog::find(name).map(|s| s.type_name()))
            .collect();

        for job in &current {
            if !default_type_names.contains(&job.type_name) {
                tracing::trace!("Removing job from database '{}'", job.type_name);
                self.repo.delete(job.id).await?;
            }
        }

        let now = self.clock.now();
        for ((_, interval), type_name) in defaults.iter().zip(&default_type_names) {
            let mut row = current
                .iter()
                .find(|c| &c.type_name == type_name)
                .cloned()
                .unwrap_or_else(|| ScheduledTaskRow {
                    type_name: type_name.clone(),
                    ..ScheduledTaskRow::default()
                });
            row.interval = *interval;
            if row.id == 0 {
                row.last_execution = now;
            }
            self.repo.upsert(&mut row).await?;
        }
        Ok(())
    }

    /// Every task (upstream `GetAll`), by id.
    pub async fn all(&self) -> Result<Vec<ScheduledTask>, CommandError> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(ScheduledTask::from_row)
            .collect())
    }

    /// One task.
    pub async fn find(&self, id: i32) -> Result<Option<ScheduledTask>, CommandError> {
        Ok(self.repo.find(id).await?.map(ScheduledTask::from_row))
    }

    /// Upstream `GetPending`: enabled tasks whose next execution has passed.
    pub async fn pending(&self) -> Result<Vec<ScheduledTask>, CommandError> {
        let now = self.clock.now();
        Ok(self
            .all()
            .await?
            .into_iter()
            .filter(|t| t.interval > 0 && t.next_execution() < now)
            .collect())
    }

    /// Upstream `GetNextExecution` for a command name.
    pub async fn next_execution(&self, name: &str) -> Result<Option<DateTime<Utc>>, CommandError> {
        let Some(spec) = catalog::find(name) else {
            return Ok(None);
        };
        Ok(self
            .repo
            .find_definition(&spec.type_name())
            .await?
            .map(|row| ScheduledTask::from_row(row).next_execution()))
    }

    /// Upstream `Scheduler.ExecuteCommands`: queues every pending task as a
    /// scheduled command. Returns the queued (or already running) commands.
    pub async fn tick(&self) -> Result<Vec<CommandModel>, CommandError> {
        let tasks = self.pending().await?;
        tracing::trace!("Pending Tasks: {}", tasks.len());
        let queue = CommandQueueManager::for_context(&self.ctx);
        let mut queued = Vec::new();
        for task in tasks {
            match queue
                .push_named(
                    &task.type_name,
                    Some(task.last_execution),
                    Some(task.last_start_time),
                    task.priority,
                    CommandTrigger::Scheduled,
                )
                .await
            {
                Ok(model) => queued.push(model),
                Err(e) => tracing::error!("Unable to queue scheduled task {}: {e}", task.type_name),
            }
        }
        Ok(queued)
    }

    /// Upstream `Handle(CommandExecutedEvent)`: records the run of the
    /// matching task, then broadcasts a `system/task` sync.
    pub async fn on_command_executed(&self, command: &CommandModel) -> Result<(), CommandError> {
        if command.body.update_scheduled_task() {
            if let Some(task) = self
                .repo
                .find_definition(&command.body.type_name())
                .await?
            {
                tracing::trace!("Updating last run time for: {}", task.type_name);
                let start = command.started_at.unwrap_or_else(|| self.clock.now());
                self.repo
                    .set_last_execution_time(task.id, self.clock.now(), start)
                    .await?;
            }
        }
        self.ctx.events().publish(ResourceEvent {
            name: "system/task".into(),
            action: ResourceAction::Sync,
            resource: None,
        });
        Ok(())
    }

    /// Upstream `HandleAsync(ConfigSavedEvent)`: re-reads the RSS sync and
    /// backup intervals. The settings area calls this after saving config.
    pub async fn refresh_intervals(&self) -> Result<(), CommandError> {
        for (name, interval) in [
            ("RssSync", self.rss_sync_interval().await?),
            ("Backup", self.backup_interval().await?),
        ] {
            let Some(spec) = catalog::find(name) else {
                continue;
            };
            let mut row = self.repo.get_definition(&spec.type_name()).await?;
            row.interval = interval;
            self.repo.update(&row).await?;
        }
        Ok(())
    }

    async fn config_int(&self, key: &str, default: i32) -> Result<i32, CommandError> {
        let value: Option<String> =
            sqlx::query_scalar(r#"SELECT "Value" FROM "Config" WHERE "Key" = ?"#)
                .bind(key)
                .fetch_optional(self.ctx.main_db().pool())
                .await?;
        Ok(value
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(default))
    }

    /// Upstream `GetRssSyncInterval`: `rsssyncinterval` (default 15),
    /// 1–9 raised to 10, negative to 0 (disabled).
    pub async fn rss_sync_interval(&self) -> Result<i32, CommandError> {
        let interval = self.config_int("rsssyncinterval", 15).await?;
        Ok(match interval {
            i if i < 0 => 0,
            i if i > 0 && i < 10 => 10,
            i => i,
        })
    }

    /// Upstream `GetBackupInterval`: `backupinterval` days (default 7,
    /// clamped to 1–7) in minutes.
    pub async fn backup_interval(&self) -> Result<i32, CommandError> {
        let days = self.config_int("backupinterval", 7).await?.clamp(1, 7);
        Ok(days * 60 * 24)
    }
}
