//! Notification selection (upstream `NotificationFactory.On*Enabled`).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use sonarr_notify::{Notification, NotificationEvent};

use super::kinds::{implementation_info, NotificationKind};
use super::status::ProviderStatusService;
use super::{instances, tags_match, NotificationDefinition, ProviderResult, ProviderService};

/// A configured connection with its live instance.
#[derive(Clone)]
pub struct LiveNotification {
    pub definition: NotificationDefinition,
    pub notification: Arc<dyn Notification>,
}

impl std::fmt::Debug for LiveNotification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveNotification")
            .field("id", &self.definition.id)
            .field("name", &self.definition.name)
            .finish_non_exhaustive()
    }
}

impl ProviderService<NotificationKind> {
    /// The live instance of `definition` (cached per id and settings).
    pub async fn instance(
        &self,
        definition: &NotificationDefinition,
    ) -> ProviderResult<Arc<dyn Notification>> {
        instances::notification_instance(self.env(), definition).await
    }

    /// Upstream `On<Event>Enabled(filterBlocked)`: enabled connections whose
    /// implementation supports `event` and whose settings are valid,
    /// optionally without blocked ones and limited to `tags` (series tags;
    /// connections without tags always match).
    pub async fn enabled_for(
        &self,
        event: NotificationEvent,
        filter_blocked: bool,
        tags: Option<&BTreeSet<i32>>,
    ) -> ProviderResult<Vec<LiveNotification>> {
        let blocked: HashSet<i32> = if filter_blocked {
            ProviderStatusService::notifications(self.ctx())
                .blocked_providers()
                .await?
                .into_iter()
                .map(|s| s.provider_id)
                .collect()
        } else {
            HashSet::new()
        };
        let mut out = Vec::new();
        for d in self.all().await? {
            if !d.extra.is_enabled_for(event) || blocked.contains(&d.id) {
                continue;
            }
            if tags.is_some_and(|t| !tags_match(&d.tags, t)) {
                continue;
            }
            let supported =
                implementation_info::<NotificationKind>(&d.implementation).is_some_and(|i| {
                    let s = i.notification;
                    match event {
                        NotificationEvent::Grab => s.on_grab,
                        NotificationEvent::Download => s.on_download,
                        NotificationEvent::Upgrade => s.on_upgrade,
                        NotificationEvent::ImportComplete => s.on_import_complete,
                        NotificationEvent::Rename => s.on_rename,
                        NotificationEvent::SeriesAdd => s.on_series_add,
                        NotificationEvent::SeriesDelete => s.on_series_delete,
                        NotificationEvent::EpisodeFileDelete => s.on_episode_file_delete,
                        NotificationEvent::EpisodeFileDeleteForUpgrade => {
                            s.on_episode_file_delete_for_upgrade
                        }
                        NotificationEvent::HealthIssue => s.on_health_issue,
                        NotificationEvent::HealthRestored => s.on_health_restored,
                        NotificationEvent::ApplicationUpdate => s.on_application_update,
                        NotificationEvent::ManualInteractionRequired => {
                            s.on_manual_interaction_required
                        }
                    }
                });
            if !supported {
                continue;
            }
            let Ok(notification) = self.instance(&d).await else {
                tracing::warn!(notification = %d.name, "skipping connection with unusable settings");
                continue;
            };
            if notification.validate_settings().is_err() {
                continue;
            }
            out.push(LiveNotification {
                definition: d,
                notification,
            });
        }
        Ok(out)
    }

    /// Stores settings a provider changed itself (Trakt token renewal;
    /// upstream `NotificationRepository.UpdateSettings`).
    pub async fn store_updated_settings(&self, live: &LiveNotification) -> ProviderResult<()> {
        let Some(settings) = live.notification.updated_settings() else {
            return Ok(());
        };
        let mut definition = live.definition.clone();
        definition.settings = settings;
        let row = <NotificationKind as super::ProviderKind>::to_row(&definition);
        sonarr_db::repositories::providers::NotificationRepository::new(
            self.ctx().main_db().pool(),
        )
        .update_settings(&row)
        .await?;
        // Keep the live instance: its in-memory settings already match.
        let cache = instances::notification_cache(self.ctx());
        cache.insert(
            definition.id,
            instances::config_hash(&definition),
            live.notification.clone(),
        );
        Ok(())
    }
}
