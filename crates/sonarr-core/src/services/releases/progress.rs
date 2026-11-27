//! Upstream `Logger.ProgressInfo`: a log line that also becomes the running
//! command's message.

use std::sync::Arc;

use crate::app::AppContext;
use crate::ids::CommandId;
use crate::services::commands::{CommandModel, CommandQueueManager};

/// Where progress messages go: the log, and the command being executed
/// when there is one.
#[derive(Clone, Default)]
pub struct Progress {
    command: Option<(Arc<CommandQueueManager>, CommandId)>,
}

impl std::fmt::Debug for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Progress")
            .field("command", &self.command.as_ref().map(|(_, id)| *id))
            .finish()
    }
}

impl Progress {
    /// Log only (API requests).
    pub fn none() -> Self {
        Self::default()
    }

    /// Messages for `command`.
    pub fn for_command(ctx: &AppContext, command: &CommandModel) -> Self {
        Self {
            command: Some((CommandQueueManager::for_context(ctx), command.id)),
        }
    }

    /// `ProgressInfo`.
    pub fn info(&self, message: impl Into<String>) {
        let message = message.into();
        tracing::info!("{message}");
        self.set(message);
    }

    /// `ProgressDebug`.
    pub fn debug(&self, message: impl Into<String>) {
        let message = message.into();
        tracing::debug!("{message}");
        self.set(message);
    }

    fn set(&self, message: String) {
        if let Some((queue, id)) = &self.command {
            queue.set_message(*id, message);
        }
    }
}
