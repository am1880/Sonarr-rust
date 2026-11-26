//! Upstream `IExecute<TCommand>`: command handlers, registered by command
//! name at start-up.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;

use super::catalog;
use super::error::CommandError;
use super::model::CommandModel;
use crate::app::AppContext;

/// Executes one kind of command.
///
/// `command` is a snapshot taken when the command started; report progress
/// with [`super::CommandQueueManager::set_message`] /
/// [`super::CommandQueueManager::set_result`] on
/// `CommandQueueManager::for_context(ctx)` using `command.id`.
///
/// Return [`CommandError::Failed`] for a failure with a message the user
/// should see (upstream `CommandFailedException`), anything else for
/// `"Failed"`.
#[async_trait]
pub trait CommandHandler: Send + Sync {
    async fn execute(&self, ctx: &AppContext, command: &CommandModel) -> Result<(), CommandError>;
}

type BoxFuture = Pin<Box<dyn Future<Output = Result<(), CommandError>> + Send>>;

/// A handler from an async function (`|ctx, command| async move { .. }`).
struct FnHandler<F>(F);

#[async_trait]
impl<F> CommandHandler for FnHandler<F>
where
    F: Fn(AppContext, CommandModel) -> BoxFuture + Send + Sync,
{
    async fn execute(&self, ctx: &AppContext, command: &CommandModel) -> Result<(), CommandError> {
        (self.0)(ctx.clone(), command.clone()).await
    }
}

/// Command name → handler. Names are matched case-insensitively and may be
/// given with or without the `Command` suffix.
#[derive(Clone, Default)]
pub struct HandlerRegistry {
    handlers: HashMap<String, Arc<dyn CommandHandler>>,
}

impl std::fmt::Debug for HandlerRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names: Vec<_> = self.handlers.keys().collect();
        names.sort();
        f.debug_struct("HandlerRegistry")
            .field("handlers", &names)
            .finish()
    }
}

impl HandlerRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry holding this area's own handlers (`MessagingCleanup`,
    /// `CheckHealth`, `Housekeeping`, `Test`).
    pub fn with_builtin() -> Self {
        let mut registry = Self::new();
        super::builtin::register(&mut registry);
        registry
    }

    fn key(name: &str) -> String {
        catalog::find(name)
            .map(|spec| spec.name)
            .unwrap_or(name)
            .to_ascii_lowercase()
    }

    /// Registers (or replaces) the handler for a command.
    pub fn register(&mut self, name: &str, handler: Arc<dyn CommandHandler>) -> &mut Self {
        if catalog::find(name).is_none() {
            tracing::warn!("Registering a handler for unknown command {name}");
        }
        self.handlers.insert(Self::key(name), handler);
        self
    }

    /// Registers an async function as the handler for a command.
    pub fn register_fn<F, Fut>(&mut self, name: &str, f: F) -> &mut Self
    where
        F: Fn(AppContext, CommandModel) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), CommandError>> + Send + 'static,
    {
        let boxed = move |ctx: AppContext, command: CommandModel| -> BoxFuture {
            Box::pin(f(ctx, command))
        };
        self.register(name, Arc::new(FnHandler(boxed)))
    }

    /// The handler for a command name.
    pub fn get(&self, name: &str) -> Option<Arc<dyn CommandHandler>> {
        self.handlers.get(&Self::key(name)).cloned()
    }

    /// Whether a handler is registered.
    pub fn contains(&self, name: &str) -> bool {
        self.handlers.contains_key(&Self::key(name))
    }

    /// Adds every handler of `other`, replacing existing ones.
    pub fn merge(&mut self, other: HandlerRegistry) -> &mut Self {
        self.handlers.extend(other.handlers);
        self
    }
}
