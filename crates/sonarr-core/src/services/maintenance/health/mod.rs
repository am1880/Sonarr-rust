//! Health checks (upstream `HealthCheck/*`): the checks in [`checks`], the
//! result cache and when the checks run.
//!
//! [`HealthCheckService`] (one per application, in the context's
//! extensions) runs
//!
//! - every check marked `check_on_startup` once the application has started
//!   ([`HealthCheckService::run_startup`]);
//! - on the `CheckHealth` command: every check when triggered manually, the
//!   `check_on_schedule` ones when scheduled (every 6 hours);
//! - the checks tied to an event when it happens ([`HealthEvent`], upstream
//!   `[CheckOn(typeof(...))]`), debounced by 5 seconds. Resource changes on
//!   the event bus are translated by [`spawn_event_listener`]; other areas
//!   report the events the bus does not carry with
//!   [`HealthCheckService::handle_event`] (`EpisodeImportFailed`,
//!   `ProviderStatusChanged`, `SeriesRefreshComplete`, `SeriesMoved`);
//! - once more 15 minutes after start-up (upstream's grace period), when
//!   failures found during the grace period are sent as notifications.
//!
//! A check turning from ok to failing sends `OnHealthIssue`, back to ok
//! `OnHealthRestored` (outside the grace period); every run ends with a
//! `health` sync broadcast (upstream `HealthCheckCompleteEvent`) and the
//! notifications' `ProcessQueue`.

pub mod checks;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};

use super::host::{HostSettingsSource, NoHostSettings};
use super::notifications::NotificationDispatcher;
use crate::app::{AppContext, ResourceAction, ResourceEvent};
use crate::disk::{DiskProvider, LocalDiskProvider};

pub use sonarr_notify::{HealthCheck, HealthCheckResult};

/// Upstream `HealthCheck.MakeWikiUrl` base.
pub const WIKI_BASE: &str = "https://wiki.servarr.com/sonarr/system";

/// How long after start-up health notifications are held back.
pub const STARTUP_GRACE_PERIOD: TimeDelta = TimeDelta::minutes(15);

/// Upstream's event-driven debounce.
pub const DEBOUNCE: Duration = Duration::from_secs(5);

/// The longest a single check may take before its previous result is kept.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(90);

/// An ok result (upstream `new HealthCheck(GetType())`).
pub fn ok(source: &str) -> HealthCheck {
    HealthCheck {
        source: source.to_string(),
        kind: HealthCheckResult::Ok,
        message: String::new(),
        wiki_url: None,
    }
}

/// A failing result with its wiki fragment (`#...`); without one the
/// fragment is made from the message, as upstream `MakeWikiFragment`.
pub fn failed(
    source: &str,
    kind: HealthCheckResult,
    message: String,
    fragment: Option<&str>,
) -> HealthCheck {
    let fragment = match fragment {
        Some(f) => f.to_string(),
        None => {
            let cleaned: String = message
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_lowercase() || *c == ' ')
                .collect();
            format!("#{}", cleaned.replace(' ', "-"))
        }
    };
    HealthCheck {
        source: source.to_string(),
        kind,
        message,
        wiki_url: Some(format!("{WIKI_BASE}{fragment}")),
    }
}

/// Provider kinds for provider events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderType {
    Indexer,
    DownloadClient,
    Notification,
    ImportList,
    Metadata,
}

impl ProviderType {
    /// From a resource name on the event bus.
    pub fn from_resource(name: &str) -> Option<Self> {
        Some(match name {
            "indexer" => Self::Indexer,
            "downloadclient" => Self::DownloadClient,
            "notification" => Self::Notification,
            "importlist" => Self::ImportList,
            "metadata" => Self::Metadata,
            _ => return None,
        })
    }
}

/// An event health checks can be tied to (the event types upstream's
/// `[CheckOn]` attributes name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HealthEvent {
    ProviderAdded(ProviderType),
    ProviderUpdated(ProviderType),
    ProviderDeleted(ProviderType),
    ProviderStatusChanged(ProviderType),
    /// `ModelEvent<RootFolder>`.
    RootFolderChanged,
    /// `ModelEvent<RemotePathMapping>`.
    RemotePathMappingChanged,
    /// `SeriesUpdatedEvent`; `deleted` = the series now has status
    /// `deleted` (removed from TheTVDB).
    SeriesUpdated {
        deleted: bool,
    },
    /// `SeriesDeletedEvent`; `deleted` = any of them had status `deleted`.
    SeriesDeleted {
        deleted: bool,
    },
    SeriesMoved,
    SeriesRefreshComplete,
    EpisodeImported,
    EpisodeImportFailed,
    /// `ConfigSavedEvent` (the `Config` table).
    ConfigSaved,
    /// `ConfigFileSavedEvent` (`config.xml`).
    ConfigFileSaved,
}

/// The event type without its payload, as named in a [`CheckOn`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    ProviderAdded(ProviderType),
    ProviderUpdated(ProviderType),
    ProviderDeleted(ProviderType),
    ProviderStatusChanged(ProviderType),
    RootFolderChanged,
    RemotePathMappingChanged,
    SeriesUpdated,
    SeriesDeleted,
    SeriesMoved,
    SeriesRefreshComplete,
    EpisodeImported,
    EpisodeImportFailed,
    ConfigSaved,
    ConfigFileSaved,
}

impl HealthEvent {
    pub fn kind(&self) -> EventKind {
        match *self {
            Self::ProviderAdded(p) => EventKind::ProviderAdded(p),
            Self::ProviderUpdated(p) => EventKind::ProviderUpdated(p),
            Self::ProviderDeleted(p) => EventKind::ProviderDeleted(p),
            Self::ProviderStatusChanged(p) => EventKind::ProviderStatusChanged(p),
            Self::RootFolderChanged => EventKind::RootFolderChanged,
            Self::RemotePathMappingChanged => EventKind::RemotePathMappingChanged,
            Self::SeriesUpdated { .. } => EventKind::SeriesUpdated,
            Self::SeriesDeleted { .. } => EventKind::SeriesDeleted,
            Self::SeriesMoved => EventKind::SeriesMoved,
            Self::SeriesRefreshComplete => EventKind::SeriesRefreshComplete,
            Self::EpisodeImported => EventKind::EpisodeImported,
            Self::EpisodeImportFailed => EventKind::EpisodeImportFailed,
            Self::ConfigSaved => EventKind::ConfigSaved,
            Self::ConfigFileSaved => EventKind::ConfigFileSaved,
        }
    }

    /// The events a resource change on the bus stands for.
    pub fn from_resource_event(event: &ResourceEvent) -> Vec<HealthEvent> {
        if let Some(p) = ProviderType::from_resource(&event.name) {
            return vec![match event.action {
                ResourceAction::Created => Self::ProviderAdded(p),
                ResourceAction::Deleted => Self::ProviderDeleted(p),
                ResourceAction::Updated | ResourceAction::Sync => Self::ProviderUpdated(p),
            }];
        }
        let status_deleted = || {
            event
                .resource
                .as_ref()
                .and_then(|r| r.get("status"))
                .and_then(|s| s.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("deleted"))
        };
        match event.name.as_str() {
            "rootfolder" => vec![Self::RootFolderChanged],
            "remotepathmapping" => vec![Self::RemotePathMappingChanged],
            "config" => vec![Self::ConfigSaved],
            "series" => match event.action {
                ResourceAction::Deleted => vec![Self::SeriesDeleted {
                    deleted: status_deleted(),
                }],
                ResourceAction::Updated => vec![Self::SeriesUpdated {
                    deleted: status_deleted(),
                }],
                _ => Vec::new(),
            },
            "episodefile" if event.action == ResourceAction::Created => {
                vec![Self::EpisodeImported]
            }
            _ => Vec::new(),
        }
    }
}

/// Upstream `CheckOnCondition`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CheckOnCondition {
    #[default]
    Always,
    FailedOnly,
    SuccessfulOnly,
}

/// Upstream `[CheckOn(typeof(event), condition)]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckOn {
    pub event: EventKind,
    pub condition: CheckOnCondition,
}

impl CheckOn {
    pub const fn always(event: EventKind) -> Self {
        Self {
            event,
            condition: CheckOnCondition::Always,
        }
    }

    pub const fn when(event: EventKind, condition: CheckOnCondition) -> Self {
        Self { event, condition }
    }
}

/// A download client as the checks see it: its definition id, name and
/// implementation, and the live client.
#[derive(Clone)]
pub struct HealthDownloadClient {
    pub id: i32,
    pub name: String,
    pub implementation: String,
    pub client: Arc<dyn sonarr_download::DownloadClient>,
}

/// Where the download client checks get their clients (upstream
/// `IProvideDownloadClient.GetDownloadClients(filterBlockedClients)`).
#[async_trait]
pub trait DownloadClientSource: Send + Sync {
    async fn download_clients(
        &self,
        ctx: &AppContext,
        filter_blocked: bool,
    ) -> Vec<HealthDownloadClient>;
}

/// The configured download clients (`DownloadClientService`).
pub struct ConfiguredDownloadClients;

#[async_trait]
impl DownloadClientSource for ConfiguredDownloadClients {
    async fn download_clients(
        &self,
        ctx: &AppContext,
        filter_blocked: bool,
    ) -> Vec<HealthDownloadClient> {
        let svc = crate::services::providers::DownloadClientService::new(ctx);
        match svc.download_handling_enabled(filter_blocked).await {
            Ok(clients) => clients
                .into_iter()
                .map(|c| HealthDownloadClient {
                    id: c.definition.id,
                    name: c.definition.name,
                    implementation: c.definition.implementation,
                    client: c.client,
                })
                .collect(),
            Err(e) => {
                tracing::warn!("Unable to load download clients for health checks: {e}");
                Vec::new()
            }
        }
    }
}

/// What checks use besides the context: the file system, `config.xml`
/// and host facts, and the download clients. Replaceable for tests.
#[derive(Clone)]
pub struct HealthEnv {
    pub disk: Arc<dyn DiskProvider>,
    pub host: Arc<dyn HostSettingsSource>,
    pub download_clients: Arc<dyn DownloadClientSource>,
}

impl Default for HealthEnv {
    fn default() -> Self {
        Self {
            disk: Arc::new(LocalDiskProvider::new()),
            host: Arc::new(NoHostSettings),
            download_clients: Arc::new(ConfiguredDownloadClients),
        }
    }
}

/// What a check is given.
pub struct CheckContext<'a> {
    pub ctx: &'a AppContext,
    pub env: &'a HealthEnv,
}

impl CheckContext<'_> {
    /// Runs blocking disk work off the runtime.
    pub async fn disk<T, F>(&self, f: F) -> Option<T>
    where
        T: Send + 'static,
        F: FnOnce(&dyn DiskProvider) -> T + Send + 'static,
    {
        let disk = self.env.disk.clone();
        tokio::task::spawn_blocking(move || f(disk.as_ref()))
            .await
            .ok()
    }
}

/// One health check (upstream `IProvideHealthCheck` + its `[CheckOn]`
/// attributes and `ICheckOnCondition` filters).
#[async_trait]
pub trait HealthCheckProvider: Send + Sync {
    /// Upstream class name, the result's `source`.
    fn source(&self) -> &'static str;

    fn check_on_startup(&self) -> bool {
        true
    }

    fn check_on_schedule(&self) -> bool {
        true
    }

    /// The events that re-run this check.
    fn check_on(&self) -> &'static [CheckOn] {
        &[]
    }

    /// Upstream `ICheckOnCondition<TEvent>.ShouldCheckOnEvent`.
    fn should_check_on_event(&self, event: &HealthEvent) -> bool {
        let _ = event;
        true
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck;
}

/// A change of a check's state, as upstream's `HealthCheckFailedEvent` /
/// `HealthCheckRestoredEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthTransition {
    Failed {
        check: HealthCheck,
        in_startup_grace_period: bool,
    },
    Restored {
        previous: HealthCheck,
        in_startup_grace_period: bool,
    },
}

#[derive(Default)]
struct State {
    /// Failing results by check index (upstream's results cache keyed by
    /// source type).
    results: HashMap<usize, HealthCheck>,
    has_run_after_grace: bool,
    running_after_grace: bool,
}

/// The health check runner and result cache (upstream
/// `HealthCheckService`).
pub struct HealthCheckService {
    checks: Vec<Arc<dyn HealthCheckProvider>>,
    env: RwLock<HealthEnv>,
    state: Mutex<State>,
    pending: Mutex<BTreeSet<usize>>,
    flush_scheduled: AtomicBool,
    debounce: Mutex<Option<tokio::task::JoinHandle<()>>>,
    run_lock: tokio::sync::Mutex<()>,
    started_at: Mutex<Option<DateTime<Utc>>>,
    notify: AtomicBool,
}

impl HealthCheckService {
    /// A service over `checks` (tests); see [`HealthCheckService::for_context`].
    pub fn new(env: HealthEnv, checks: Vec<Arc<dyn HealthCheckProvider>>) -> Self {
        Self {
            checks,
            env: RwLock::new(env),
            state: Mutex::new(State::default()),
            pending: Mutex::new(BTreeSet::new()),
            flush_scheduled: AtomicBool::new(false),
            debounce: Mutex::new(None),
            run_lock: tokio::sync::Mutex::new(()),
            started_at: Mutex::new(None),
            notify: AtomicBool::new(true),
        }
    }

    /// The application's service, with every built-in check.
    pub fn for_context(ctx: &AppContext) -> Arc<Self> {
        ctx.extensions()
            .get_or_init(|| Self::new(HealthEnv::default(), checks::all()))
    }

    /// Replaces what the checks read (host settings, disk, clients).
    pub fn set_env(&self, env: HealthEnv) {
        match self.env.write() {
            Ok(mut g) => *g = env,
            Err(p) => *p.into_inner() = env,
        }
    }

    /// Sends no notifications for transitions (tests of the checks alone).
    pub fn without_notifications(self) -> Self {
        self.notify.store(false, Ordering::SeqCst);
        self
    }

    /// Sets the start time the grace period counts from (default: the
    /// application start time recorded by the providers area).
    pub fn set_started_at(&self, at: DateTime<Utc>) {
        *lock(&self.started_at) = Some(at);
    }

    fn env(&self) -> HealthEnv {
        match self.env.read() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    fn grace_end(&self, ctx: &AppContext) -> DateTime<Utc> {
        let start = lock(&self.started_at)
            .unwrap_or_else(|| crate::services::providers::status::runtime_start(ctx));
        start + STARTUP_GRACE_PERIOD
    }

    /// The source names of the registered checks.
    pub fn sources(&self) -> Vec<&'static str> {
        self.checks.iter().map(|c| c.source()).collect()
    }

    /// Upstream `Results()`: the failing checks, in registration order.
    pub fn results(&self) -> Vec<HealthCheck> {
        let state = lock(&self.state);
        let mut indexed: Vec<(&usize, &HealthCheck)> = state.results.iter().collect();
        indexed.sort_by_key(|(i, _)| **i);
        indexed.into_iter().map(|(_, c)| c.clone()).collect()
    }

    fn indexes(&self, filter: impl Fn(&dyn HealthCheckProvider) -> bool) -> Vec<usize> {
        self.checks
            .iter()
            .enumerate()
            .filter(|(_, c)| filter(c.as_ref()))
            .map(|(i, _)| i)
            .collect()
    }

    /// Upstream `HandleAsync(ApplicationStartedEvent)`.
    pub async fn run_startup(&self, ctx: &AppContext) -> Vec<HealthTransition> {
        let checks = self.indexes(|c| c.check_on_startup());
        self.process(ctx, checks).await
    }

    /// Upstream `Execute(CheckHealthCommand)`.
    pub async fn run_command(&self, ctx: &AppContext, manual: bool) -> Vec<HealthTransition> {
        let checks = self.indexes(|c| manual || c.check_on_schedule());
        self.process(ctx, checks).await
    }

    /// Runs the checks with these sources (unknown names are ignored).
    pub async fn run_sources(&self, ctx: &AppContext, sources: &[&str]) -> Vec<HealthTransition> {
        let checks = self.indexes(|c| sources.contains(&c.source()));
        self.process(ctx, checks).await
    }

    /// The checks an event selects (upstream `EventDrivenHealthCheck
    /// .ShouldExecute`).
    pub fn checks_for_event(&self, event: &HealthEvent) -> Vec<&'static str> {
        self.indexes_for_event(event)
            .into_iter()
            .map(|i| self.checks[i].source())
            .collect()
    }

    fn indexes_for_event(&self, event: &HealthEvent) -> Vec<usize> {
        let kind = event.kind();
        let failing: BTreeSet<usize> = lock(&self.state).results.keys().copied().collect();
        let mut out = Vec::new();
        for (i, check) in self.checks.iter().enumerate() {
            let previously_failed = failing.contains(&i);
            let selected = check.check_on().iter().any(|on| {
                on.event == kind
                    && match on.condition {
                        CheckOnCondition::Always => true,
                        CheckOnCondition::FailedOnly => previously_failed,
                        CheckOnCondition::SuccessfulOnly => !previously_failed,
                    }
            });
            if selected && check.should_check_on_event(event) {
                out.push(i);
            }
        }
        out
    }

    /// Upstream `HandleAsync(IEvent)`: re-runs the startup checks once
    /// after the grace period, then queues the checks tied to `event` and
    /// runs them after the debounce delay.
    pub async fn handle_event(self: &Arc<Self>, ctx: &AppContext, event: HealthEvent) {
        self.after_grace_period(ctx).await;
        let checks = self.indexes_for_event(&event);
        if checks.is_empty() {
            return;
        }
        lock(&self.pending).extend(checks);
        if self.flush_scheduled.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        let ctx = ctx.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(DEBOUNCE).await;
            this.flush_scheduled.store(false, Ordering::SeqCst);
            this.flush_pending(&ctx).await;
        });
        *lock(&self.debounce) = Some(task);
    }

    /// Cancels a debounced run that has not finished (shutdown) and waits
    /// for it to stop.
    pub async fn cancel_pending(&self) {
        let task = lock(&self.debounce).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.flush_scheduled.store(false, Ordering::SeqCst);
    }

    /// Runs the queued event-driven checks now (the debounce timer's job).
    pub async fn flush_pending(&self, ctx: &AppContext) -> Vec<HealthTransition> {
        let checks: Vec<usize> = std::mem::take(&mut *lock(&self.pending))
            .into_iter()
            .collect();
        if checks.is_empty() {
            return Vec::new();
        }
        self.process(ctx, checks).await
    }

    /// The post-grace-period run: the startup checks again, then a
    /// notification for every check still failing (they were held back
    /// during the grace period).
    pub async fn after_grace_period(&self, ctx: &AppContext) {
        {
            let mut state = lock(&self.state);
            if state.has_run_after_grace
                || state.running_after_grace
                || Utc::now() <= self.grace_end(ctx)
            {
                return;
            }
            state.running_after_grace = true;
        }
        let checks = self.indexes(|c| c.check_on_startup());
        self.process(ctx, checks).await;
        let still_failing = {
            let mut state = lock(&self.state);
            state.has_run_after_grace = true;
            state.running_after_grace = false;
            let mut v: Vec<(usize, HealthCheck)> =
                state.results.iter().map(|(i, c)| (*i, c.clone())).collect();
            v.sort_by_key(|(i, _)| *i);
            v
        };
        if self.notify.load(Ordering::SeqCst) {
            let dispatcher = NotificationDispatcher::new(ctx);
            for (_, check) in still_failing {
                dispatcher.on_health_issue(&check).await;
            }
        }
    }

    /// Upstream `ProcessHealthChecks`.
    async fn process(&self, ctx: &AppContext, checks: Vec<usize>) -> Vec<HealthTransition> {
        let _running = self.run_lock.lock().await;
        let env = self.env();
        let cx = CheckContext { ctx, env: &env };
        let mut outcomes = Vec::new();
        for i in checks {
            let check = &self.checks[i];
            tracing::trace!("Check health -> {}", check.source());
            match tokio::time::timeout(CHECK_TIMEOUT, check.check(&cx)).await {
                Ok(result) => outcomes.push((i, result)),
                Err(_) => tracing::warn!(
                    "Health check {} did not finish within {} s; keeping its previous result",
                    check.source(),
                    CHECK_TIMEOUT.as_secs()
                ),
            }
            tracing::trace!("Check health <- {}", check.source());
        }

        let mut transitions = Vec::new();
        {
            let mut state = lock(&self.state);
            let in_grace = !state.has_run_after_grace;
            for (i, result) in outcomes {
                if result.kind == HealthCheckResult::Ok {
                    if let Some(previous) = state.results.remove(&i) {
                        transitions.push(HealthTransition::Restored {
                            previous,
                            in_startup_grace_period: in_grace,
                        });
                    }
                } else {
                    if !state.results.contains_key(&i) {
                        transitions.push(HealthTransition::Failed {
                            check: result.clone(),
                            in_startup_grace_period: in_grace,
                        });
                    }
                    state.results.insert(i, result);
                }
            }
        }

        if self.notify.load(Ordering::SeqCst) {
            let dispatcher = NotificationDispatcher::new(ctx);
            for t in &transitions {
                match t {
                    HealthTransition::Failed {
                        check,
                        in_startup_grace_period: false,
                    } => dispatcher.on_health_issue(check).await,
                    HealthTransition::Restored {
                        previous,
                        in_startup_grace_period: false,
                    } => dispatcher.on_health_restored(previous).await,
                    _ => {}
                }
            }
            // `HealthCheckCompleteEvent` → `NotificationService.ProcessQueue`.
            dispatcher.process_queue().await;
        }
        // `HealthCheckCompleteEvent` → the `health` sync broadcast.
        ctx.events().publish(ResourceEvent {
            name: "health".into(),
            action: ResourceAction::Sync,
            resource: None,
        });
        transitions
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// Translates resource changes on the event bus into [`HealthEvent`]s for
/// the application's service, and runs the post-grace-period check when
/// the grace period ends. Runs until the task is aborted.
pub fn spawn_event_listener(ctx: &AppContext) -> tokio::task::JoinHandle<()> {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let service = HealthCheckService::for_context(&ctx);
        let mut events = ctx.events().subscribe();
        let grace_end = service.grace_end(&ctx);
        let wait =
            (grace_end - Utc::now()).to_std().unwrap_or(Duration::ZERO) + Duration::from_secs(1);
        let grace = tokio::time::sleep(wait);
        tokio::pin!(grace);
        let mut grace_done = false;
        loop {
            tokio::select! {
                () = &mut grace, if !grace_done => {
                    grace_done = true;
                    service.after_grace_period(&ctx).await;
                }
                received = events.recv() => match received {
                    Ok(event) => {
                        for e in HealthEvent::from_resource_event(&event) {
                            service.handle_event(&ctx, e).await;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
            }
        }
    })
}
