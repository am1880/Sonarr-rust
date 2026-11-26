//! Shared state handed to every handler.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::config::ApiConfig;
use crate::services::{
    EnglishLocalization, HealthProvider, InMemoryHealth, LocalizationProvider, NoUiSessions,
    StaticSystemInfo, SystemInfoProvider, UiSessionValidator,
};

/// Application state: configuration plus service handles.
///
/// Later controllers add their service handle here (a field plus a
/// `with_*` builder) and read it in their module.
#[derive(Clone)]
pub struct AppState {
    config: Arc<RwLock<Arc<ApiConfig>>>,
    starting: Arc<AtomicBool>,
    /// `GET /api/v3/system/status`, `/ping`.
    pub system: Arc<dyn SystemInfoProvider>,
    /// `GET /api/v3/health`.
    pub health: Arc<dyn HealthProvider>,
    /// `GET /api/v3/localization`.
    pub localization: Arc<dyn LocalizationProvider>,
    /// Forms-auth UI sessions.
    pub ui_sessions: Arc<dyn UiSessionValidator>,
    /// Databases, event bus and data folder; absent in tests that only
    /// exercise the HTTP foundation.
    core: Option<sonarr_core::app::AppContext>,
}

impl AppState {
    /// State with the given configuration and the simple default services.
    pub fn new(config: ApiConfig) -> Self {
        Self {
            config: Arc::new(RwLock::new(Arc::new(config))),
            starting: Arc::new(AtomicBool::new(false)),
            system: Arc::new(StaticSystemInfo::default()),
            health: Arc::new(InMemoryHealth::default()),
            localization: Arc::new(EnglishLocalization::new()),
            ui_sessions: Arc::new(NoUiSessions),
            core: None,
        }
    }

    /// Current configuration snapshot.
    pub fn config(&self) -> Arc<ApiConfig> {
        match self.config.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Replaces the configuration (e.g. after `PUT /api/v3/config/host`).
    /// The URL base is read per request, but upstream only applies a new
    /// URL base after a restart.
    pub fn set_config(&self, config: ApiConfig) {
        let config = Arc::new(config);
        match self.config.write() {
            Ok(mut guard) => *guard = config,
            Err(poisoned) => *poisoned.into_inner() = config,
        }
    }

    /// While set, every request gets upstream's 503 "starting up" answer
    /// (`StartingUpMiddleware`).
    pub fn set_starting(&self, starting: bool) {
        self.starting.store(starting, Ordering::SeqCst);
    }

    /// See [`AppState::set_starting`].
    pub fn is_starting(&self) -> bool {
        self.starting.load(Ordering::SeqCst)
    }

    /// Attaches the application context controllers build services from.
    pub fn with_core(mut self, core: sonarr_core::app::AppContext) -> Self {
        self.core = Some(core);
        self
    }

    /// The application context, or a 500 when the state was built without
    /// one.
    pub fn core(&self) -> Result<&sonarr_core::app::AppContext, crate::error::ApiError> {
        self.core.as_ref().ok_or_else(|| {
            crate::error::ApiError::Internal("application context is not available".into())
        })
    }

    pub fn with_system(mut self, system: Arc<dyn SystemInfoProvider>) -> Self {
        self.system = system;
        self
    }

    pub fn with_health(mut self, health: Arc<dyn HealthProvider>) -> Self {
        self.health = health;
        self
    }

    pub fn with_localization(mut self, localization: Arc<dyn LocalizationProvider>) -> Self {
        self.localization = localization;
        self
    }

    pub fn with_ui_sessions(mut self, ui_sessions: Arc<dyn UiSessionValidator>) -> Self {
        self.ui_sessions = ui_sessions;
        self
    }
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the configuration: it holds the API key.
        f.debug_struct("AppState")
            .field("starting", &self.is_starting())
            .finish_non_exhaustive()
    }
}
