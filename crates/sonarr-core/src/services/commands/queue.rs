//! Upstream `CommandQueueManager` + `CommandQueue`: the in-memory queue of
//! queued, started and recently finished commands, persisted to `Commands`.
//!
//! One instance per application, kept in [`AppContext::extensions`]; get it
//! with [`CommandQueueManager::for_context`].

use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, TimeDelta, Utc};
use sonarr_db::repositories::providers::{CommandRepository, CommandRow};

use super::clock::{Clock, SystemClock};
use super::equality::commands_equal;
use super::error::CommandError;
use super::model::{
    CommandBody, CommandModel, CommandPriority, CommandResult, CommandStatus, CommandTrigger,
};
use super::resource::command_resource_json;
use crate::app::{AppContext, EventBus, ResourceAction, ResourceEvent};
use crate::ids::CommandId;

/// The command queue.
pub struct CommandQueueManager {
    repo: CommandRepository,
    events: EventBus,
    clock: Arc<dyn Clock>,
    items: Mutex<Vec<CommandModel>>,
    /// Serialises pushes (upstream `lock (_commandQueue)`), held across the
    /// database insert.
    push_lock: tokio::sync::Mutex<()>,
    notify: tokio::sync::Notify,
}

impl std::fmt::Debug for CommandQueueManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandQueueManager")
            .field("len", &self.lock().len())
            .finish_non_exhaustive()
    }
}

impl CommandQueueManager {
    /// The application's queue, created (with the system clock) on first use.
    pub fn for_context(ctx: &AppContext) -> Arc<Self> {
        ctx.extensions()
            .get_or_init(|| Self::new(ctx, Arc::new(SystemClock)))
    }

    /// Creates the application's queue with this clock. Call before anything
    /// else uses the queue (tests); an existing queue is returned unchanged.
    pub fn install(ctx: &AppContext, clock: Arc<dyn Clock>) -> Arc<Self> {
        ctx.extensions().get_or_init(|| Self::new(ctx, clock))
    }

    fn new(ctx: &AppContext, clock: Arc<dyn Clock>) -> Self {
        Self {
            repo: CommandRepository::new(ctx.main_db().pool()),
            events: ctx.events().clone(),
            clock,
            items: Mutex::new(Vec::new()),
            push_lock: tokio::sync::Mutex::new(()),
            notify: tokio::sync::Notify::new(),
        }
    }

    /// The queue's clock.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// Now, by the queue's clock.
    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<CommandModel>> {
        match self.items.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn wake(&self) {
        self.notify.notify_waiters();
    }

    /// Upstream `Push`: queues the command unless an equal one is already
    /// queued or started, in which case that one is returned.
    pub async fn push(
        &self,
        mut body: CommandBody,
        priority: CommandPriority,
        trigger: CommandTrigger,
    ) -> Result<CommandModel, CommandError> {
        body.trigger = trigger;
        let _guard = self.push_lock.lock().await;

        let existing = self
            .lock()
            .iter()
            .filter(|c| is_queued_or_started(c) && c.name == body.name)
            .find(|c| commands_equal(&c.body, &body))
            .cloned();
        if let Some(existing) = existing {
            tracing::trace!("Command is already in progress: {}", body.name);
            return Ok(existing);
        }

        let mut model = self.new_model(body, priority, trigger);
        let mut row = model.to_row();
        let id = self.repo.insert(&mut row).await?;
        model.id = CommandId::new(id);
        self.lock().push(model.clone());
        self.wake();
        self.broadcast(&model);
        Ok(model)
    }

    /// Upstream `PushMany`: queues every command that is not a duplicate
    /// (normal priority, unspecified trigger).
    pub async fn push_many(
        &self,
        bodies: Vec<CommandBody>,
    ) -> Result<Vec<CommandModel>, CommandError> {
        let _guard = self.push_lock.lock().await;
        let existing: Vec<CommandModel> = self
            .lock()
            .iter()
            .filter(|c| is_queued_or_started(c))
            .cloned()
            .collect();

        let mut models = Vec::new();
        for body in bodies {
            if existing
                .iter()
                .any(|c| c.name == body.name && commands_equal(&c.body, &body))
            {
                continue;
            }
            models.push(self.new_model(body, CommandPriority::Normal, CommandTrigger::Unspecified));
        }
        let mut rows: Vec<CommandRow> = models.iter().map(CommandModel::to_row).collect();
        self.repo.insert_many(&mut rows).await?;
        for (model, row) in models.iter_mut().zip(&rows) {
            model.id = CommandId::new(row.id);
        }
        self.lock().extend(models.iter().cloned());
        self.wake();
        for model in &models {
            self.broadcast(model);
        }
        Ok(models)
    }

    /// Upstream `Push(string commandName, ...)`: a command by name (bare,
    /// class or full type name) with default properties, as the scheduler
    /// queues it.
    pub async fn push_named(
        &self,
        name: &str,
        last_execution_time: Option<DateTime<Utc>>,
        last_start_time: Option<DateTime<Utc>>,
        priority: CommandPriority,
        trigger: CommandTrigger,
    ) -> Result<CommandModel, CommandError> {
        let mut body = CommandBody::new(name)?;
        body.last_execution_time = last_execution_time;
        body.last_start_time = last_start_time;
        self.push(body, priority, trigger).await
    }

    fn new_model(
        &self,
        body: CommandBody,
        priority: CommandPriority,
        trigger: CommandTrigger,
    ) -> CommandModel {
        CommandModel {
            id: CommandId::new(0),
            name: body.name.clone(),
            body,
            priority,
            status: CommandStatus::Queued,
            result: CommandResult::Unknown,
            queued_at: self.now(),
            started_at: None,
            ended_at: None,
            duration: None,
            exception: None,
            trigger,
            message: None,
        }
    }

    /// Every command in memory (queued, started and recently finished), in
    /// queue order.
    pub fn all(&self) -> Vec<CommandModel> {
        self.lock().clone()
    }

    /// Upstream `GetStartedCommands` order for `GET /command`: started
    /// first, then by status, then by priority (descending); stable.
    pub fn all_for_display(&self) -> Vec<CommandModel> {
        let mut all = self.all();
        all.sort_by(|a, b| {
            status_order(a.status)
                .cmp(&status_order(b.status))
                .then_with(|| b.priority.as_i32().cmp(&a.priority.as_i32()))
        });
        all
    }

    /// A command from memory, else from the database.
    pub async fn get(&self, id: CommandId) -> Result<Option<CommandModel>, CommandError> {
        if let Some(found) = self.find(id) {
            return Ok(Some(found));
        }
        Ok(self
            .repo
            .find(id.get())
            .await?
            .as_ref()
            .map(CommandModel::from_row))
    }

    /// A command from memory.
    pub fn find(&self, id: CommandId) -> Option<CommandModel> {
        self.lock().iter().find(|c| c.id == id).cloned()
    }

    /// Started commands.
    pub fn started(&self) -> Vec<CommandModel> {
        self.lock()
            .iter()
            .filter(|c| c.status == CommandStatus::Started)
            .cloned()
            .collect()
    }

    fn update<F: FnOnce(&mut CommandModel)>(&self, id: CommandId, f: F) -> Option<CommandModel> {
        let mut items = self.lock();
        let item = items.iter_mut().find(|c| c.id == id)?;
        f(item);
        Some(item.clone())
    }

    /// Upstream `SetMessage` (progress message, not persisted). Broadcasts
    /// the change when the command sends updates.
    pub fn set_message(&self, id: CommandId, message: impl Into<String>) {
        let message = message.into();
        if let Some(model) = self.update(id, |c| c.message = Some(message)) {
            self.broadcast(&model);
        }
    }

    /// Upstream `SetResult`.
    pub fn set_result(&self, id: CommandId, result: CommandResult) {
        self.update(id, |c| c.result = result);
    }

    /// Upstream `CommandQueue.TryGet`: the next command allowed to start,
    /// marked started in memory.
    pub fn try_take_next(&self) -> Option<CommandModel> {
        let now = self.now();
        let mut items = self.lock();
        let started: Vec<&CommandModel> = items
            .iter()
            .filter(|c| c.status == CommandStatus::Started)
            .collect();
        let any_disk = started.iter().any(|c| c.body.requires_disk_access());
        let any_long = started.iter().any(|c| c.body.is_long_running());
        let any_exclusive = started.iter().any(|c| c.body.is_exclusive());
        let any_started = !started.is_empty();

        let mut best: Option<usize> = None;
        for (i, c) in items.iter().enumerate() {
            if c.status != CommandStatus::Queued {
                continue;
            }
            // While a disk command runs, skip other disk commands; while a
            // long-running one runs, skip exclusive commands.
            if any_disk {
                if c.body.requires_disk_access() {
                    continue;
                }
            } else if any_long && c.body.is_exclusive() {
                continue;
            }
            let better = match best {
                None => true,
                Some(b) => {
                    let current = &items[b];
                    c.priority.as_i32() > current.priority.as_i32()
                        || (c.priority.as_i32() == current.priority.as_i32()
                            && c.queued_at < current.queued_at)
                }
            };
            if better {
                best = Some(i);
            }
        }

        let index = best?;
        if any_exclusive || (items[index].body.is_exclusive() && any_started) {
            return None;
        }
        let item = &mut items[index];
        item.started_at = Some(now);
        item.status = CommandStatus::Started;
        Some(item.clone())
    }

    /// Waits until the queue changes (a push, a completion, a cancel).
    /// Create the future before checking the queue to not miss a wake-up.
    pub fn changed(&self) -> tokio::sync::futures::Notified<'_> {
        self.notify.notified()
    }

    /// Upstream `Start`: writes `StartedAt` and `Status` (the queue marked
    /// it started already) and broadcasts.
    pub async fn start(&self, id: CommandId) -> Result<(), CommandError> {
        let Some(model) = self.find(id) else {
            return Ok(());
        };
        self.repo.start(&model.to_row()).await?;
        self.broadcast(&model);
        Ok(())
    }

    /// Upstream `Complete`: completed, result successful unless set.
    pub async fn complete(
        &self,
        id: CommandId,
        message: Option<String>,
    ) -> Result<Option<CommandModel>, CommandError> {
        let now = self.now();
        let model = self.update(id, |c| {
            if c.result == CommandResult::Unknown {
                c.result = CommandResult::Successful;
            }
            finish(c, CommandStatus::Completed, message, now);
        });
        self.persist_end(model).await
    }

    /// Upstream `Fail`.
    pub async fn fail(
        &self,
        id: CommandId,
        message: impl Into<String>,
        exception: impl Into<String>,
    ) -> Result<Option<CommandModel>, CommandError> {
        let now = self.now();
        let message = message.into();
        let exception = exception.into();
        let model = self.update(id, |c| {
            c.exception = Some(exception);
            finish(c, CommandStatus::Failed, Some(message), now);
        });
        self.persist_end(model).await
    }

    async fn persist_end(
        &self,
        model: Option<CommandModel>,
    ) -> Result<Option<CommandModel>, CommandError> {
        self.wake();
        let Some(model) = model else {
            return Ok(None);
        };
        self.repo.end(&model.to_row()).await?;
        self.broadcast(&model);
        if model.name == "MessagingCleanup" && model.status == CommandStatus::Completed {
            self.events.publish(ResourceEvent {
                name: "command".into(),
                action: ResourceAction::Sync,
                resource: None,
            });
        }
        Ok(Some(model))
    }

    /// Upstream `Requeue`: loads the queued rows into memory.
    pub async fn requeue(&self) -> Result<usize, CommandError> {
        let rows = self.repo.queued().await?;
        let count = rows.len();
        {
            let mut items = self.lock();
            for row in &rows {
                let model = CommandModel::from_row(row);
                if !items.iter().any(|c| c.id == model.id) {
                    items.push(model);
                }
            }
        }
        self.wake();
        Ok(count)
    }

    /// Upstream `OrphanStarted` + `Requeue`, run once at start-up.
    pub async fn on_startup(&self) -> Result<(), CommandError> {
        tracing::trace!("Orphaning incomplete commands");
        self.repo.orphan_started().await?;
        self.requeue().await?;
        Ok(())
    }

    /// Upstream `Cancel`: removes a queued command from memory, else
    /// [`CommandError::CannotCancel`]. As upstream, the row is left as is.
    pub fn cancel(&self, id: CommandId) -> Result<(), CommandError> {
        let mut items = self.lock();
        match items.iter().position(|c| c.id == id) {
            Some(i) if items[i].status == CommandStatus::Queued => {
                items.remove(i);
                drop(items);
                self.wake();
                Ok(())
            }
            _ => Err(CommandError::CannotCancel),
        }
    }

    /// Upstream `CleanCommands`: drops commands that ended more than five
    /// minutes ago from memory and trims the table (ended over a day ago).
    pub async fn clean_commands(&self) -> Result<u64, CommandError> {
        let now = self.now();
        let cutoff = now - TimeDelta::minutes(5);
        self.lock()
            .retain(|c| !c.ended_at.is_some_and(|ended| ended < cutoff));
        self.wake();
        Ok(self
            .repo
            .trim_ended_before(now - TimeDelta::days(1))
            .await?)
    }

    /// Broadcasts the command's resource when it sends updates to clients
    /// (upstream `CommandUpdatedEvent` → `CommandController`).
    pub fn broadcast(&self, model: &CommandModel) {
        if model.body.send_updates_to_client() {
            self.events.publish(ResourceEvent {
                name: "command".into(),
                action: ResourceAction::Updated,
                resource: Some(command_resource_json(model)),
            });
        }
    }
}

fn is_queued_or_started(c: &CommandModel) -> bool {
    matches!(c.status, CommandStatus::Queued | CommandStatus::Started)
}

/// Upstream `CommandPriorityComparer`: started first, then by status value.
fn status_order(status: CommandStatus) -> (u8, i32) {
    if status == CommandStatus::Started {
        (0, 0)
    } else {
        (1, status.as_i32())
    }
}

fn finish(
    c: &mut CommandModel,
    status: CommandStatus,
    message: Option<String>,
    now: DateTime<Utc>,
) {
    c.message = message;
    c.ended_at = Some(now);
    c.duration = Some(now - c.started_at.unwrap_or(now));
    c.status = status;
}
