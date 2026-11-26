//! Upstream `CommandExecutor` (three worker loops pulling from the queue)
//! and `Scheduler` (a 30-second tick queuing due tasks).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::error::CommandError;
use super::handler::HandlerRegistry;
use super::model::CommandModel;
use super::queue::CommandQueueManager;
use super::tasks::{TaskManager, SCHEDULER_INTERVAL};
use crate::app::AppContext;

/// Upstream `CommandExecutor.THREAD_LIMIT`.
pub const WORKER_COUNT: usize = 3;

/// How long [`CommandRuntime::stop`] waits for running commands.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// The running executor workers and scheduler.
#[derive(Debug)]
pub struct CommandRuntime {
    stop: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl CommandRuntime {
    /// Start-up work before [`CommandRuntime::start`] (upstream's
    /// `ApplicationStartedEvent` handlers): orphans commands left started by
    /// a previous run, re-queues queued ones and seeds the scheduled tasks.
    pub async fn on_startup(ctx: &AppContext) -> Result<(), CommandError> {
        CommandQueueManager::for_context(ctx).on_startup().await?;
        TaskManager::new(ctx).seed().await?;
        Ok(())
    }

    /// Spawns the workers and the scheduler. They stop when `shutdown`
    /// resolves or [`CommandRuntime::stop`] is called; a running command is
    /// allowed to finish.
    pub fn start(
        ctx: &AppContext,
        registry: HandlerRegistry,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        Self::start_with(ctx, registry, shutdown, Some(SCHEDULER_INTERVAL))
    }

    /// [`CommandRuntime::start`] with a custom scheduler interval; `None`
    /// runs no scheduler (tests drive [`TaskManager::tick`] themselves).
    pub fn start_with(
        ctx: &AppContext,
        registry: HandlerRegistry,
        shutdown: impl Future<Output = ()> + Send + 'static,
        scheduler_interval: Option<Duration>,
    ) -> Self {
        let (stop, _) = watch::channel(false);
        let registry = Arc::new(registry);
        let mut tasks = Vec::new();

        for _ in 0..WORKER_COUNT {
            tasks.push(tokio::spawn(worker(
                ctx.clone(),
                registry.clone(),
                stop.subscribe(),
            )));
        }
        if let Some(interval) = scheduler_interval {
            tasks.push(tokio::spawn(scheduler(
                ctx.clone(),
                interval,
                stop.subscribe(),
            )));
        }

        let signal = stop.clone();
        tokio::spawn(async move {
            let mut rx = signal.subscribe();
            tokio::select! {
                () = shutdown => {
                    tracing::info!("Shutting down task execution");
                    let _ = signal.send(true);
                }
                () = stopped(&mut rx) => {}
            }
        });

        Self { stop, tasks }
    }

    /// Signals shutdown and waits (up to [`SHUTDOWN_GRACE`]) for the workers
    /// and scheduler to finish.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        self.join().await;
    }

    /// Waits for the workers and scheduler to finish after shutdown was
    /// signalled; aborts what is still running after [`SHUTDOWN_GRACE`].
    pub async fn join(self) {
        let aborts: Vec<_> = self.tasks.iter().map(JoinHandle::abort_handle).collect();
        let all = futures_join(self.tasks);
        if tokio::time::timeout(SHUTDOWN_GRACE, all).await.is_err() {
            tracing::warn!("Commands still running at shutdown were aborted");
            for abort in aborts {
                abort.abort();
            }
        }
    }
}

/// Resolves once shutdown has been signalled.
async fn stopped(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|s| *s).await;
}

async fn futures_join(tasks: Vec<JoinHandle<()>>) {
    for task in tasks {
        let _ = task.await;
    }
}

async fn worker(ctx: AppContext, registry: Arc<HandlerRegistry>, mut stop: watch::Receiver<bool>) {
    let queue = CommandQueueManager::for_context(&ctx);
    loop {
        if *stop.borrow() {
            break;
        }
        let changed = queue.changed();
        tokio::pin!(changed);
        changed.as_mut().enable();

        if let Some(command) = queue.try_take_next() {
            execute(&ctx, &queue, &registry, command).await;
            continue;
        }
        tokio::select! {
            () = &mut changed => {}
            () = stopped(&mut stop) => break,
        }
    }
    tracing::trace!("Stopped one command execution pipeline");
}

/// Runs one started command to completion (upstream `ExecuteCommand`).
pub async fn execute(
    ctx: &AppContext,
    queue: &CommandQueueManager,
    registry: &HandlerRegistry,
    command: CommandModel,
) {
    let id = command.id;
    let handler = if command.body.is_unknown() {
        None
    } else {
        registry.get(&command.name)
    };

    if let Err(e) = queue.start(id).await {
        tracing::error!("Unable to mark command {} as started: {e}", command.name);
    }

    let outcome = if command.body.is_unknown() {
        tracing::debug!("Ignoring unknown command {}", command.name);
        Ok(())
    } else if let Some(handler) = handler {
        let task_ctx = ctx.clone();
        let snapshot = command.clone();
        // A panicking handler fails its command instead of the worker.
        match tokio::spawn(async move { handler.execute(&task_ctx, &snapshot).await }).await {
            Ok(result) => result,
            Err(join) => Err(CommandError::Other(format!("handler panicked: {join}"))),
        }
    } else {
        Err(CommandError::NotImplemented(command.name.clone()))
    };

    let finished = match outcome {
        Ok(()) => {
            let message = command
                .body
                .completion_message()
                .map(str::to_string)
                .or_else(|| queue.find(id).and_then(|c| c.message));
            queue.complete(id, message).await
        }
        Err(e) => {
            match &e {
                CommandError::NotImplemented(_) => {
                    tracing::warn!("{e}");
                }
                _ => tracing::error!("Error occurred while executing task {}: {e}", command.name),
            }
            queue.fail(id, e.status_message(), e.to_string()).await
        }
    };

    match finished {
        Ok(Some(model)) => {
            if let Err(e) = TaskManager::new(ctx).on_command_executed(&model).await {
                tracing::error!("Unable to update scheduled task for {}: {e}", model.name);
            }
        }
        Ok(None) => {}
        Err(e) => tracing::error!("Unable to record the end of command {}: {e}", command.name),
    }
}

async fn scheduler(ctx: AppContext, interval: Duration, mut stop: watch::Receiver<bool>) {
    let tasks = TaskManager::new(&ctx);
    let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = timer.tick() => {
                if let Err(e) = tasks.tick().await {
                    tracing::error!("Scheduler failed: {e}");
                }
            }
            () = stopped(&mut stop) => break,
        }
    }
    tracing::info!("Shutting down scheduler");
}
