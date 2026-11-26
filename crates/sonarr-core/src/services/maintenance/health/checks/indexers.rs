//! `IndexerRssCheck`, `IndexerSearchCheck`, `IndexerStatusCheck`,
//! `IndexerLongTermStatusCheck`, `IndexerDownloadClientCheck`,
//! `IndexerJackettAllCheck`.

use async_trait::async_trait;
use chrono::{TimeDelta, Utc};

use super::super::{
    failed, ok, CheckContext, CheckOn, EventKind, HealthCheck, HealthCheckProvider,
    HealthCheckResult, ProviderType,
};
use super::blocked_names;
use crate::app::AppContext;
use crate::services::maintenance::strings::localized;
use crate::services::providers::status::StatusRow;
use crate::services::providers::{
    DownloadClientService, IndexerDefinition, IndexerService, ProviderStatusService,
};

const IDX: ProviderType = ProviderType::Indexer;
const DC: ProviderType = ProviderType::DownloadClient;

const ADDED_UPDATED_DELETED_STATUS: &[CheckOn] = &[
    CheckOn::always(EventKind::ProviderAdded(IDX)),
    CheckOn::always(EventKind::ProviderUpdated(IDX)),
    CheckOn::always(EventKind::ProviderDeleted(IDX)),
    CheckOn::always(EventKind::ProviderStatusChanged(IDX)),
];

const UPDATED_DELETED_STATUS: &[CheckOn] = &[
    CheckOn::always(EventKind::ProviderUpdated(IDX)),
    CheckOn::always(EventKind::ProviderDeleted(IDX)),
    CheckOn::always(EventKind::ProviderStatusChanged(IDX)),
];

fn log_error(source: &str, e: impl std::fmt::Display) {
    tracing::warn!("{source}: unable to read indexers: {e}");
}

/// Upstream `IndexerFactory.GetAvailableProviders()`: enabled indexers
/// with valid settings.
pub(crate) async fn available_indexers(ctx: &AppContext) -> Vec<IndexerDefinition> {
    let svc = IndexerService::new(ctx);
    let all = match svc.all().await {
        Ok(all) => all,
        Err(e) => {
            log_error("IndexerFactory", e);
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for d in all {
        if !IndexerService::is_enabled(&d) {
            continue;
        }
        if let Ok(indexer) = svc.instance(&d).await {
            if indexer.validate().is_valid() {
                out.push(d);
            }
        }
    }
    out
}

/// `IndexerRssCheck`.
pub struct IndexerRssCheck;

#[async_trait]
impl HealthCheckProvider for IndexerRssCheck {
    fn source(&self) -> &'static str {
        "IndexerRssCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        ADDED_UPDATED_DELETED_STATUS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let svc = IndexerService::new(cx.ctx);
        let enabled = svc.rss_enabled(false).await.unwrap_or_default();
        if enabled.is_empty() {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("IndexerRssNoIndexersEnabledHealthCheckMessage", &[]),
                Some("#no-indexers-available-with-rss-sync-enabled-sonarr-will-not-grab-new-releases-automatically"),
            );
        }
        let active = svc.rss_enabled(true).await.unwrap_or_default();
        if active.is_empty() {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized("IndexerRssNoIndexersAvailableHealthCheckMessage", &[]),
                Some("#indexers-are-unavailable-due-to-failures"),
            );
        }
        ok(self.source())
    }
}

/// `IndexerSearchCheck`.
pub struct IndexerSearchCheck;

#[async_trait]
impl HealthCheckProvider for IndexerSearchCheck {
    fn source(&self) -> &'static str {
        "IndexerSearchCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        ADDED_UPDATED_DELETED_STATUS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let svc = IndexerService::new(cx.ctx);
        if svc
            .automatic_search_enabled(false)
            .await
            .unwrap_or_default()
            .is_empty()
        {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized("IndexerSearchNoAutomaticHealthCheckMessage", &[]),
                Some("#no-indexers-available-with-automatic-search-enabled-sonarr-will-not-provide-any-automatic-search-results"),
            );
        }
        if svc
            .interactive_search_enabled(false)
            .await
            .unwrap_or_default()
            .is_empty()
        {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized("IndexerSearchNoInteractiveHealthCheckMessage", &[]),
                Some("#no-indexers-available-with-interactive-search-enabled"),
            );
        }
        if svc
            .automatic_search_enabled(true)
            .await
            .unwrap_or_default()
            .is_empty()
        {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized("IndexerSearchNoAvailableIndexersHealthCheckMessage", &[]),
                Some("#indexers-are-unavailable-due-to-failures"),
            );
        }
        ok(self.source())
    }
}

async fn indexer_status(
    cx: &CheckContext<'_>,
    source: &'static str,
    long_term: bool,
    all_key: &str,
    some_key: &str,
) -> HealthCheck {
    let enabled: Vec<(i32, String)> = available_indexers(cx.ctx)
        .await
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect();
    let blocked = match ProviderStatusService::indexers(cx.ctx)
        .blocked_providers()
        .await
    {
        Ok(b) => b,
        Err(e) => {
            log_error(source, e);
            return ok(source);
        }
    };
    let cutoff = Utc::now() - TimeDelta::hours(6);
    let names = blocked_names(
        &enabled,
        &blocked,
        |s| s.provider_id(),
        |s| {
            s.initial_failure().is_some_and(|t| {
                if long_term {
                    t < cutoff
                } else {
                    t > cutoff
                }
            })
        },
    );
    if names.is_empty() {
        return ok(source);
    }
    if names.len() == enabled.len() {
        return failed(
            source,
            HealthCheckResult::Error,
            localized(all_key, &[]),
            Some("#indexers-are-unavailable-due-to-failures"),
        );
    }
    failed(
        source,
        HealthCheckResult::Warning,
        localized(some_key, &[("indexerNames", names.join(", "))]),
        Some("#indexers-are-unavailable-due-to-failures"),
    )
}

/// `IndexerStatusCheck`: indexers disabled after failures that started in
/// the last 6 hours.
pub struct IndexerStatusCheck;

#[async_trait]
impl HealthCheckProvider for IndexerStatusCheck {
    fn source(&self) -> &'static str {
        "IndexerStatusCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        UPDATED_DELETED_STATUS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        indexer_status(
            cx,
            self.source(),
            false,
            "IndexerStatusAllUnavailableHealthCheckMessage",
            "IndexerStatusUnavailableHealthCheckMessage",
        )
        .await
    }
}

/// `IndexerLongTermStatusCheck`: failing for more than 6 hours.
pub struct IndexerLongTermStatusCheck;

#[async_trait]
impl HealthCheckProvider for IndexerLongTermStatusCheck {
    fn source(&self) -> &'static str {
        "IndexerLongTermStatusCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        UPDATED_DELETED_STATUS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        indexer_status(
            cx,
            self.source(),
            true,
            "IndexerLongTermStatusAllUnavailableHealthCheckMessage",
            "IndexerLongTermStatusUnavailableHealthCheckMessage",
        )
        .await
    }
}

/// `IndexerDownloadClientCheck`: indexers pinned to a download client that
/// is missing or disabled.
pub struct IndexerDownloadClientCheck;

#[async_trait]
impl HealthCheckProvider for IndexerDownloadClientCheck {
    fn source(&self) -> &'static str {
        "IndexerDownloadClientCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(IDX)),
            CheckOn::always(EventKind::ProviderDeleted(IDX)),
            CheckOn::always(EventKind::ProviderUpdated(DC)),
            CheckOn::always(EventKind::ProviderDeleted(DC)),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let clients = DownloadClientService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default();
        let enabled_ids: Vec<i32> = clients
            .iter()
            .filter(|c| c.extra.enable)
            .map(|c| c.id)
            .collect();
        let invalid: Vec<String> = IndexerService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|i| {
                IndexerService::is_enabled(i)
                    && i.extra.download_client_id > 0
                    && !enabled_ids.contains(&i.extra.download_client_id)
            })
            .map(|i| i.name)
            .collect();
        if invalid.is_empty() {
            return ok(self.source());
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized(
                "IndexerDownloadClientHealthCheckMessage",
                &[("indexerNames", invalid.join(", "))],
            ),
            Some("#invalid-indexer-download-client-setting"),
        )
    }
}

/// `IndexerJackettAllCheck`: Torznab indexers using Jackett's `all`
/// endpoint.
pub struct IndexerJackettAllCheck;

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

#[async_trait]
impl HealthCheckProvider for IndexerJackettAllCheck {
    fn source(&self) -> &'static str {
        "IndexerJackettAllCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        ADDED_UPDATED_DELETED_STATUS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let names: Vec<String> = IndexerService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|i| IndexerService::is_enabled(i) && i.config_contract == "TorznabSettings")
            .filter(|i| {
                let field = |name: &str| {
                    i.settings
                        .get(name)
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string()
                };
                let (base, api) = (field("baseUrl"), field("apiPath"));
                [base, api].iter().any(|v| {
                    contains_ci(v, "/torznab/all/api")
                        || contains_ci(v, "/api/v2.0/indexers/all/results/torznab")
                })
            })
            .map(|i| i.name)
            .collect();
        if names.is_empty() {
            return ok(self.source());
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized(
                "IndexerJackettAllHealthCheckMessage",
                &[("indexerNames", names.join(", "))],
            ),
            Some("#jackett-all-endpoint-used"),
        )
    }
}
