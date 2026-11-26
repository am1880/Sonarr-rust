//! Shutdown and restart requests (upstream `Lifecycle/LifecycleService.cs`
//! with `ShutdownCommand` / `RestartCommand`).
//!
//! A request only records what is wanted and wakes the binary, which runs
//! the same graceful shutdown as on SIGTERM (drain HTTP requests, stop the
//! command workers, close the databases) and then, for a restart, starts a
//! new process, or in Docker exits and leaves the restart to the
//! container's restart policy.

use std::sync::Arc;

use tokio::sync::watch;

use crate::app::AppContext;

/// What was requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleRequest {
    Shutdown,
    Restart,
}

/// The application's lifecycle requests.
pub struct Lifecycle {
    tx: watch::Sender<Option<LifecycleRequest>>,
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            tx: watch::channel(None).0,
        }
    }
}

impl Lifecycle {
    /// The application's lifecycle.
    pub fn for_context(ctx: &AppContext) -> Arc<Self> {
        ctx.extensions().get_or_init(Lifecycle::default)
    }

    /// Upstream `Shutdown()`.
    pub fn shutdown(&self) {
        tracing::info!("Shutdown requested.");
        self.request(LifecycleRequest::Shutdown);
    }

    /// Upstream `Restart()`.
    pub fn restart(&self) {
        tracing::info!("Restart requested.");
        self.request(LifecycleRequest::Restart);
    }

    /// Records a request; a restart is never downgraded to a shutdown.
    pub fn request(&self, request: LifecycleRequest) {
        self.tx.send_modify(|current| {
            if *current != Some(LifecycleRequest::Restart) {
                *current = Some(request);
            }
        });
    }

    /// The request made so far, if any.
    pub fn requested(&self) -> Option<LifecycleRequest> {
        *self.tx.borrow()
    }

    /// Resolves once a request is made.
    pub async fn wait(&self) -> LifecycleRequest {
        let mut rx = self.tx.subscribe();
        loop {
            if let Some(r) = *rx.borrow_and_update() {
                return r;
            }
            if rx.changed().await.is_err() {
                return LifecycleRequest::Shutdown;
            }
        }
    }
}
