//! Provider failure tracking (upstream `ThingiProvider/Status/
//! ProviderStatusServiceBase.cs`, `EscalationBackOff.cs` and the per-type
//! status services).

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use sonarr_db::repositories::providers::{
    DownloadClientStatusRow, ImportListStatusRow, IndexerStatusRow, NotificationStatusRow,
    ProviderStatusTable, Repository,
};
use tokio::sync::Mutex;

use super::ProviderResult;
use crate::app::AppContext;

/// Upstream `EscalationBackOff.Periods`, in seconds.
pub const ESCALATION_BACKOFF_PERIODS: [i64; 10] = [
    0,
    60,
    5 * 60,
    15 * 60,
    30 * 60,
    60 * 60,
    3 * 60 * 60,
    6 * 60 * 60,
    12 * 60 * 60,
    24 * 60 * 60,
];

/// When the application started (upstream `IRuntimeInfo.StartTime`), for
/// the start-up grace period. Set by `on_startup`; first use otherwise.
#[derive(Debug, Clone, Copy)]
pub struct RuntimeStart(pub DateTime<Utc>);

/// The application start time recorded in `ctx`.
pub fn runtime_start(ctx: &AppContext) -> DateTime<Utc> {
    ctx.extensions().get_or_init(|| RuntimeStart(Utc::now())).0
}

/// The columns every status table shares (upstream `ProviderStatusBase`).
pub trait StatusRow: ProviderStatusTable + Clone + Default + Send + Sync + 'static {
    fn provider_id(&self) -> i32;
    fn set_provider_id(&mut self, id: i32);
    fn initial_failure(&self) -> Option<DateTime<Utc>>;
    fn set_initial_failure(&mut self, v: Option<DateTime<Utc>>);
    fn most_recent_failure(&self) -> Option<DateTime<Utc>>;
    fn set_most_recent_failure(&mut self, v: Option<DateTime<Utc>>);
    fn escalation_level(&self) -> i32;
    fn set_escalation_level(&mut self, v: i32);
    fn disabled_till(&self) -> Option<DateTime<Utc>>;
    fn set_disabled_till(&mut self, v: Option<DateTime<Utc>>);

    /// Upstream `IsDisabled`.
    fn is_disabled(&self, now: DateTime<Utc>) -> bool {
        self.disabled_till().is_some_and(|t| t > now)
    }
}

macro_rules! status_row {
    ($row:ty) => {
        impl StatusRow for $row {
            fn provider_id(&self) -> i32 {
                self.provider_id
            }
            fn set_provider_id(&mut self, id: i32) {
                self.provider_id = id;
            }
            fn initial_failure(&self) -> Option<DateTime<Utc>> {
                self.initial_failure
            }
            fn set_initial_failure(&mut self, v: Option<DateTime<Utc>>) {
                self.initial_failure = v;
            }
            fn most_recent_failure(&self) -> Option<DateTime<Utc>> {
                self.most_recent_failure
            }
            fn set_most_recent_failure(&mut self, v: Option<DateTime<Utc>>) {
                self.most_recent_failure = v;
            }
            fn escalation_level(&self) -> i32 {
                self.escalation_level
            }
            fn set_escalation_level(&mut self, v: i32) {
                self.escalation_level = v;
            }
            fn disabled_till(&self) -> Option<DateTime<Utc>> {
                self.disabled_till
            }
            fn set_disabled_till(&mut self, v: Option<DateTime<Utc>>) {
                self.disabled_till = v;
            }
        }
    };
}

status_row!(IndexerStatusRow);
status_row!(DownloadClientStatusRow);
status_row!(NotificationStatusRow);
status_row!(ImportListStatusRow);

/// Back-off configuration of one status service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub maximum_escalation_level: i32,
    pub minimum_time_since_initial_failure: TimeDelta,
    pub minimum_time_since_startup: TimeDelta,
}

impl BackoffPolicy {
    /// Indexers and import lists: up to 24 hours, no initial grace.
    pub const DEFAULT: BackoffPolicy = BackoffPolicy {
        maximum_escalation_level: 9,
        minimum_time_since_initial_failure: TimeDelta::zero(),
        minimum_time_since_startup: TimeDelta::minutes(15),
    };

    /// Download clients and notifications: up to 1 hour, 5 minutes grace
    /// after the first failure.
    pub const SHORT: BackoffPolicy = BackoffPolicy {
        maximum_escalation_level: 5,
        minimum_time_since_initial_failure: TimeDelta::minutes(5),
        minimum_time_since_startup: TimeDelta::minutes(15),
    };

    fn period(&self, level: i32) -> TimeDelta {
        let level = level.clamp(0, self.maximum_escalation_level);
        let idx = usize::try_from(level).unwrap_or(0);
        TimeDelta::seconds(
            ESCALATION_BACKOFF_PERIODS
                .get(idx)
                .copied()
                .unwrap_or(ESCALATION_BACKOFF_PERIODS[9]),
        )
    }
}

/// Upstream serialises status updates with a lock; one per status table.
#[derive(Default)]
struct StatusLock<R>(Mutex<()>, std::marker::PhantomData<fn() -> R>);

/// Upstream `ProviderStatusServiceBase<TProvider, TModel>` over one status
/// table.
pub struct ProviderStatusService<R: StatusRow> {
    repo: Repository<R>,
    policy: BackoffPolicy,
    start: DateTime<Utc>,
    lock: Arc<StatusLock<R>>,
}

impl<R: StatusRow> ProviderStatusService<R> {
    pub fn new(ctx: &AppContext, policy: BackoffPolicy) -> Self {
        Self {
            repo: Repository::new(ctx.main_db().pool()),
            policy,
            start: runtime_start(ctx),
            lock: ctx.extensions().get_or_init(StatusLock::<R>::default),
        }
    }

    /// Overrides the application start time (tests).
    pub fn with_start_time(mut self, start: DateTime<Utc>) -> Self {
        self.start = start;
        self
    }

    pub fn repository(&self) -> &Repository<R> {
        &self.repo
    }

    /// Every status row.
    pub async fn all(&self) -> ProviderResult<Vec<R>> {
        Ok(self.repo.all().await?)
    }

    /// Upstream `GetBlockedProviders`.
    pub async fn blocked_providers(&self) -> ProviderResult<Vec<R>> {
        let now = Utc::now();
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .filter(|s| s.is_disabled(now))
            .collect())
    }

    /// Upstream `GetProviderStatus`: the stored status or a fresh one.
    pub async fn status(&self, provider_id: i32) -> ProviderResult<R> {
        Ok(match self.repo.find_by_provider_id(provider_id).await? {
            Some(s) => s,
            None => {
                let mut s = R::default();
                s.set_provider_id(provider_id);
                s
            }
        })
    }

    /// Upstream `RecordSuccess`: one escalation level down, re-enabled.
    pub async fn record_success(&self, provider_id: i32) -> ProviderResult<()> {
        if provider_id <= 0 {
            return Ok(());
        }
        let _guard = self.lock.0.lock().await;
        let mut status = self.status(provider_id).await?;
        if status.escalation_level() == 0 {
            return Ok(());
        }
        status.set_escalation_level(status.escalation_level() - 1);
        status.set_disabled_till(None);
        self.repo.upsert(&mut status).await?;
        Ok(())
    }

    /// Upstream `RecordFailure(providerId, minimumBackOff)`.
    pub async fn record_failure(
        &self,
        provider_id: i32,
        minimum_backoff: Option<Duration>,
    ) -> ProviderResult<()> {
        self.record_failure_at(provider_id, minimum_backoff, true, Utc::now())
            .await
    }

    /// Upstream `RecordConnectionFailure`: a failure that does not escalate.
    pub async fn record_connection_failure(&self, provider_id: i32) -> ProviderResult<()> {
        self.record_failure_at(provider_id, None, false, Utc::now())
            .await
    }

    /// [`record_failure`](Self::record_failure) at a given time (tests).
    pub async fn record_failure_at(
        &self,
        provider_id: i32,
        minimum_backoff: Option<Duration>,
        mut escalate: bool,
        now: DateTime<Utc>,
    ) -> ProviderResult<()> {
        if provider_id <= 0 {
            return Ok(());
        }
        let minimum_backoff = minimum_backoff
            .and_then(|d| TimeDelta::from_std(d).ok())
            .filter(|d| !d.is_zero());
        let _guard = self.lock.0.lock().await;
        let mut status = self.status(provider_id).await?;
        status.set_most_recent_failure(Some(now));
        if status.escalation_level() == 0 {
            status.set_initial_failure(Some(now));
            status.set_escalation_level(1);
            escalate = false;
        }
        let in_startup_grace = self.start + self.policy.minimum_time_since_startup > now;
        let initial = status.initial_failure().unwrap_or(now);
        let in_grace = initial + self.policy.minimum_time_since_initial_failure > now;
        let max = self.policy.maximum_escalation_level;

        if escalate && !in_grace && !in_startup_grace {
            status.set_escalation_level((status.escalation_level() + 1).min(max));
        }
        if let Some(minimum) = minimum_backoff {
            while status.escalation_level() < max
                && self.policy.period(status.escalation_level()) < minimum
            {
                status.set_escalation_level(status.escalation_level() + 1);
            }
        }
        if !in_grace || minimum_backoff.is_some() {
            status.set_disabled_till(Some(now + self.policy.period(status.escalation_level())));
        }
        if in_startup_grace && minimum_backoff.is_none() {
            if let Some(till) = status.disabled_till() {
                let maximum = now + TimeDelta::seconds(ESCALATION_BACKOFF_PERIODS[2]);
                if maximum < till {
                    status.set_disabled_till(Some(maximum));
                }
            }
        }
        self.repo.upsert(&mut status).await?;
        Ok(())
    }

    /// Upstream `HandleAsync(ProviderDeletedEvent)`.
    pub async fn delete_for_provider(&self, provider_id: i32) -> ProviderResult<()> {
        Ok(self.repo.delete_by_provider_id(provider_id).await?)
    }
}

impl ProviderStatusService<IndexerStatusRow> {
    /// Indexer statuses (upstream `IndexerStatusService`).
    pub fn indexers(ctx: &AppContext) -> Self {
        Self::new(ctx, BackoffPolicy::DEFAULT)
    }

    /// Upstream `GetLastRssSyncReleaseInfo`: the stored `ReleaseInfo` JSON.
    pub async fn last_rss_sync_release_info(
        &self,
        indexer_id: i32,
    ) -> ProviderResult<Option<sonarr_indexers::ReleaseInfo>> {
        let status = self.status(indexer_id).await?;
        Ok(status
            .last_rss_sync_release_info
            .and_then(|v| serde_json::from_value(v).ok()))
    }

    /// Upstream `UpdateRssSyncStatus`.
    pub async fn update_rss_sync_status(
        &self,
        indexer_id: i32,
        release: Option<&sonarr_indexers::ReleaseInfo>,
    ) -> ProviderResult<()> {
        if indexer_id <= 0 {
            return Ok(());
        }
        let _guard = self.lock.0.lock().await;
        let mut status = self.status(indexer_id).await?;
        status.last_rss_sync_release_info = match release {
            Some(r) => Some(serde_json::to_value(r).map_err(|e| {
                super::ProviderError::Invalid(format!("unable to serialise release: {e}"))
            })?),
            None => None,
        };
        self.repo.upsert(&mut status).await?;
        Ok(())
    }
}

impl ProviderStatusService<DownloadClientStatusRow> {
    pub fn download_clients(ctx: &AppContext) -> Self {
        Self::new(ctx, BackoffPolicy::SHORT)
    }
}

impl ProviderStatusService<NotificationStatusRow> {
    pub fn notifications(ctx: &AppContext) -> Self {
        Self::new(ctx, BackoffPolicy::SHORT)
    }
}

impl ProviderStatusService<ImportListStatusRow> {
    pub fn import_lists(ctx: &AppContext) -> Self {
        Self::new(ctx, BackoffPolicy::DEFAULT)
    }

    /// Upstream `ImportListStatusService.UpdateListSyncStatus`.
    pub async fn update_list_sync_status(
        &self,
        import_list_id: i32,
        removed_items: bool,
    ) -> ProviderResult<()> {
        self.update_list_sync_status_at(import_list_id, removed_items, Utc::now())
            .await
    }

    /// [`update_list_sync_status`](Self::update_list_sync_status) at a
    /// given time (tests).
    pub async fn update_list_sync_status_at(
        &self,
        import_list_id: i32,
        removed_items: bool,
        now: DateTime<Utc>,
    ) -> ProviderResult<()> {
        if import_list_id <= 0 {
            return Ok(());
        }
        let _guard = self.lock.0.lock().await;
        let mut status = self.status(import_list_id).await?;
        status.last_info_sync = Some(now);
        status.has_removed_item_since_last_clean |= removed_items;
        self.repo.upsert(&mut status).await?;
        Ok(())
    }

    /// Upstream `ImportListStatusService.MarkListsAsCleaned`.
    pub async fn mark_lists_as_cleaned(&self) -> ProviderResult<()> {
        let _guard = self.lock.0.lock().await;
        let rows: Vec<ImportListStatusRow> = self
            .repo
            .all()
            .await?
            .into_iter()
            .map(|mut s| {
                s.has_removed_item_since_last_clean = false;
                s
            })
            .collect();
        self.repo.update_many(&rows).await?;
        Ok(())
    }
}

/// Indexer status service.
pub type IndexerStatusService = ProviderStatusService<IndexerStatusRow>;
/// Download client status service.
pub type DownloadClientStatusService = ProviderStatusService<DownloadClientStatusRow>;
/// Notification status service.
pub type NotificationStatusService = ProviderStatusService<NotificationStatusRow>;
/// Import list status service.
pub type ImportListStatusService = ProviderStatusService<ImportListStatusRow>;
