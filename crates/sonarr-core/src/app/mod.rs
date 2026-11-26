//! Application context shared by every service: the open databases, the
//! data folder, an HTTP client and the event bus.
//!
//! Services are cheap to build from a context (`SeriesService::new(&ctx)`),
//! so controllers and jobs construct the ones they need per call instead of
//! each being registered in shared state.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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

/// Process-lifetime singletons owned by feature areas (the command queue,
/// provider instance caches, tracked downloads...), one value per type.
#[derive(Default)]
pub struct Extensions {
    values: Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>,
}

impl Extensions {
    /// The stored value of type `T`, created with `init` on first use.
    pub fn get_or_init<T, F>(&self, init: F) -> Arc<T>
    where
        T: Any + Send + Sync,
        F: FnOnce() -> T,
    {
        let mut values = match self.values.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(existing) = values
            .get(&TypeId::of::<T>())
            .and_then(|value| value.clone().downcast::<T>().ok())
        {
            return existing;
        }
        let created = Arc::new(init());
        values.insert(TypeId::of::<T>(), created.clone());
        created
    }

    /// The stored value of type `T`, if one was created.
    pub fn get<T: Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let values = match self.values.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        values
            .get(&TypeId::of::<T>())
            .and_then(|value| value.clone().downcast::<T>().ok())
    }
}

struct Inner {
    main_db: Database,
    log_db: Option<Database>,
    app_data: PathBuf,
    http: reqwest::Client,
    events: EventBus,
    cloud_urls: sonarr_metadata::CloudUrls,
    extensions: Arc<Extensions>,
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
                cloud_urls: sonarr_metadata::CloudUrls::default(),
                extensions: Arc::new(Extensions::default()),
            }),
        }
    }

    /// Same context with different metadata service base URLs; tests point
    /// these at a mock server. Call it before the context is shared: the
    /// event bus and everything else are carried over.
    pub fn with_cloud_urls(self, cloud_urls: sonarr_metadata::CloudUrls) -> Self {
        Self {
            inner: Arc::new(Inner {
                main_db: self.inner.main_db.clone(),
                log_db: self.inner.log_db.clone(),
                app_data: self.inner.app_data.clone(),
                http: self.inner.http.clone(),
                events: self.inner.events.clone(),
                cloud_urls,
                extensions: self.inner.extensions.clone(),
            }),
        }
    }

    /// Base URLs of the metadata services (SkyHook, services, TheXEM).
    pub fn cloud_urls(&self) -> &sonarr_metadata::CloudUrls {
        &self.inner.cloud_urls
    }

    /// Per-process singletons shared by every clone of this context.
    pub fn extensions(&self) -> &Extensions {
        &self.inner.extensions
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
