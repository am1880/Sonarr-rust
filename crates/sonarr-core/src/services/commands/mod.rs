//! Commands: the command queue, its executor, the scheduler and the
//! scheduled tasks (upstream `Messaging/Commands/*` and `Jobs/*`).
//!
//! - [`CommandBody`] / [`CommandModel`]: a command and its tracking row
//!   (`Commands`); [`catalog`] lists every command class of upstream v4 and
//!   [`types`] their typed bodies.
//! - [`CommandQueueManager`]: the in-memory queue (one per application, in
//!   [`crate::app::AppContext::extensions`]), de-duplication, exclusivity
//!   rules, persistence and `command` broadcasts.
//! - [`CommandHandler`] / [`HandlerRegistry`]: handlers by command name.
//!   Commands without a handler fail with "<name> is not implemented yet".
//! - [`CommandRuntime`]: the three executor workers and the 30-second
//!   scheduler tick; [`CommandRuntime::on_startup`] does the start-up
//!   clean-up and seeds `ScheduledTasks`.
//! - [`TaskManager`]: the scheduled tasks.

pub mod builtin;
pub mod catalog;
pub mod clock;
mod equality;
mod error;
mod handler;
mod model;
mod queue;
pub mod resource;
mod runtime;
mod tasks;
pub mod types;

pub use clock::{Clock, ManualClock, SystemClock};
pub use equality::commands_equal;
pub use error::CommandError;
pub use handler::{CommandHandler, HandlerRegistry};
pub use model::{
    split_camel_case, CommandBody, CommandModel, CommandPriority, CommandResult, CommandStatus,
    CommandTrigger,
};
pub use queue::CommandQueueManager;
pub use resource::command_resource_json;
pub use runtime::{execute, CommandRuntime, SHUTDOWN_GRACE, WORKER_COUNT};
pub use tasks::{dotnet_min_date, ScheduledTask, TaskManager, SCHEDULER_INTERVAL};
