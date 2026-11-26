//! Application context shared by every service: the open databases, the
//! data folder, an HTTP client and the event bus.
//!
//! Services are cheap to build from a context (`SeriesService::new(&ctx)`),
//! so controllers and jobs construct the ones they need per call instead of
//! each being registered in shared state.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sonarr_db::Database;
use tokio::sync::broadcast;

/// What happened to a resource; the frontend's SignalR `action` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceAction {
    Created,
    Updated,
    Deleted,
    Sync,
}

impl ResourceAction {
    /// The string upstream sends in SignalR messages.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
            Self::Sync => "sync",
        }
    }
}

/// A change to broadcast to connected clients (upstream `SignalRMessage`):
/// `name` is the resource name ("series", "episode", "command", "queue",
/// "health", ...) and `resource` the API resource JSON, when there is one.
#[derive(Debug, Clone)]
pub struct ResourceEvent {
    pub name: String,
    pub action: ResourceAction,
    pub resource: Option<serde_json::Value>,
}

/// In-process fan-out of [`ResourceEvent`]s. Publishing never blocks and is
/// a no-op when nobody listens.
#[derive(Debug, Clone)]
pub struct EventBus {
    sender: broadcast::Sender<ResourceEvent>,
}

impl EventBus {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(1024);
        Self { sender }
    }

    pub fn publish(&self, event: ResourceEvent) {
        // An error only means there are no subscribers right now.
        let _ = self.sender.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ResourceEvent> {
        self.sender.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

struct Inner {
    main_db: Database,
    log_db: Option<Database>,
    app_data: PathBuf,
    http: reqwest::Client,
    events: EventBus,
}

/// Shared application context. Cloning is cheap.
#[derive(Clone)]
pub struct AppContext {
    inner: Arc<Inner>,
}

impl AppContext {
    pub fn new(
        main_db: Database,
        log_db: Option<Database>,
        app_data: impl Into<PathBuf>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                main_db,
                log_db,
                app_data: app_data.into(),
                http,
                events: EventBus::new(),
            }),
        }
    }

    /// The main database (`sonarr.db`).
    pub fn main_db(&self) -> &Database {
        &self.inner.main_db
    }

    /// The log database (`logs.db`); `None` when it is disabled.
    pub fn log_db(&self) -> Option<&Database> {
        self.inner.log_db.as_ref()
    }

    /// The application data folder (`/config` in the container).
    pub fn app_data(&self) -> &Path {
        &self.inner.app_data
    }

    /// Shared HTTP client for outbound requests.
    pub fn http(&self) -> &reqwest::Client {
        &self.inner.http
    }

    pub fn events(&self) -> &EventBus {
        &self.inner.events
    }
}

impl std::fmt::Debug for AppContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppContext")
            .field("app_data", &self.inner.app_data)
            .finish_non_exhaustive()
    }
}
