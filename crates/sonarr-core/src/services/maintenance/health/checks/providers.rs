//! `NotificationStatusCheck`, `ImportListStatusCheck`, `MetadataCheck`.

use async_trait::async_trait;

use super::super::{
    failed, ok, CheckContext, CheckOn, EventKind, HealthCheck, HealthCheckProvider,
    HealthCheckResult, ProviderType,
};
use super::blocked_names;
use crate::services::maintenance::strings::localized;
use crate::services::providers::status::StatusRow;
use crate::services::providers::{
    ImportListService, MetadataService, NotificationService, ProviderStatusService,
};

/// `NotificationStatusCheck`: connections disabled after failures.
pub struct NotificationStatusCheck;

#[async_trait]
impl HealthCheckProvider for NotificationStatusCheck {
    fn source(&self) -> &'static str {
        "NotificationStatusCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const N: ProviderType = ProviderType::Notification;
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(N)),
            CheckOn::always(EventKind::ProviderDeleted(N)),
            CheckOn::always(EventKind::ProviderStatusChanged(N)),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let svc = NotificationService::new(cx.ctx);
        let mut enabled = Vec::new();
        for d in svc.all().await.unwrap_or_default() {
            if !NotificationService::is_enabled(&d) {
                continue;
            }
            let valid = match svc.instance(&d).await {
                Ok(n) => n.validate_settings().is_ok(),
                Err(_) => false,
            };
            if valid {
                enabled.push((d.id, d.name));
            }
        }
        let blocked = ProviderStatusService::notifications(cx.ctx)
            .blocked_providers()
            .await
            .unwrap_or_default();
        let names = blocked_names(&enabled, &blocked, |s| s.provider_id(), |_| true);
        if names.is_empty() {
            return ok(self.source());
        }
        if names.len() == enabled.len() {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("NotificationStatusAllClientHealthCheckMessage", &[]),
                Some("#notifications-are-unavailable-due-to-failures"),
            );
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized(
                "NotificationStatusSingleClientHealthCheckMessage",
                &[("notificationNames", names.join(", "))],
            ),
            Some("#notifications-are-unavailable-due-to-failures"),
        )
    }
}

/// `ImportListStatusCheck`: import lists disabled after failures.
pub struct ImportListStatusCheck;

#[async_trait]
impl HealthCheckProvider for ImportListStatusCheck {
    fn source(&self) -> &'static str {
        "ImportListStatusCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const IL: ProviderType = ProviderType::ImportList;
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(IL)),
            CheckOn::always(EventKind::ProviderDeleted(IL)),
            CheckOn::always(EventKind::ProviderStatusChanged(IL)),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let enabled: Vec<(i32, String)> = ImportListService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(ImportListService::is_enabled)
            .map(|d| (d.id, d.name))
            .collect();
        let blocked = ProviderStatusService::import_lists(cx.ctx)
            .blocked_providers()
            .await
            .unwrap_or_default();
        let names = blocked_names(&enabled, &blocked, |s| s.provider_id(), |_| true);
        if names.is_empty() {
            return ok(self.source());
        }
        if names.len() == enabled.len() {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("ImportListStatusAllUnavailableHealthCheckMessage", &[]),
                Some("#import-lists-are-unavailable-due-to-failures"),
            );
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized(
                "ImportListStatusUnavailableHealthCheckMessage",
                &[("importListNames", names.join(", "))],
            ),
            Some("#import-lists-are-unavailable-due-to-failures"),
        )
    }
}

/// `MetadataCheck`: the deprecated Kometa metadata consumer is enabled.
pub struct MetadataCheck;

#[async_trait]
impl HealthCheckProvider for MetadataCheck {
    fn source(&self) -> &'static str {
        "MetadataCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[CheckOn::always(EventKind::ProviderUpdated(
            ProviderType::Metadata,
        ))];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let kometa = MetadataService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default()
            .iter()
            .any(|d| MetadataService::is_enabled(d) && d.implementation == "KometaMetadata");
        if !kometa {
            return ok(self.source());
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized("MetadataKometaDeprecated", &[]),
            None,
        )
    }
}
