//! The `Notification` impl shared by the simple "title + message" push
//! services (SendGrid, Signal, Simplepush, Prowl): every event except
//! rename, upstream's plain `*_TITLE` constants, the event's message as
//! body and `"The following issue is now resolved: ..."` for restored
//! health checks.
//!
//! The provider type needs a `settings` field with a `validate()` method
//! and an `async fn send_notification(&self, title: &str, message: &str)
//! -> Result<(), NotifyError>`; `test` is passed in.

macro_rules! plain_title_notification {
    ($ty:ty, name: $name:expr, link: $link:expr, { $($test:tt)* }) => {
        #[async_trait::async_trait]
        impl $crate::Notification for $ty {
            fn name(&self) -> &str {
                $name
            }

            fn link(&self) -> &str {
                $link
            }

            fn supports(&self, event: $crate::NotificationEvent) -> bool {
                !matches!(event, $crate::NotificationEvent::Rename)
            }

            fn validate_settings(&self) -> Result<(), $crate::NotifyError> {
                self.settings.validate()
            }

            async fn on_grab(&self, m: &$crate::GrabMessage) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::EPISODE_GRABBED, &m.message)
                    .await
            }

            async fn on_download(
                &self,
                m: &$crate::DownloadMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::EPISODE_DOWNLOADED, &m.message)
                    .await
            }

            async fn on_import_complete(
                &self,
                m: &$crate::ImportCompleteMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::IMPORT_COMPLETE, &m.message)
                    .await
            }

            async fn on_episode_file_delete(
                &self,
                m: &$crate::EpisodeDeleteMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::EPISODE_DELETED, &m.message)
                    .await
            }

            async fn on_series_add(
                &self,
                m: &$crate::SeriesAddMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::SERIES_ADDED, &m.message)
                    .await
            }

            async fn on_series_delete(
                &self,
                m: &$crate::SeriesDeleteMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::SERIES_DELETED, &m.message)
                    .await
            }

            async fn on_health_issue(
                &self,
                check: &$crate::HealthCheck,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::HEALTH_ISSUE, &check.message)
                    .await
            }

            async fn on_health_restored(
                &self,
                previous_check: &$crate::HealthCheck,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification(
                    $crate::common::titles::HEALTH_RESTORED,
                    &$crate::common::health_restored_message(&previous_check.message),
                )
                .await
            }

            async fn on_application_update(
                &self,
                m: &$crate::ApplicationUpdateMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification($crate::common::titles::APPLICATION_UPDATE, &m.message)
                    .await
            }

            async fn on_manual_interaction_required(
                &self,
                m: &$crate::ManualInteractionRequiredMessage,
            ) -> Result<(), $crate::NotifyError> {
                self.send_notification(
                    $crate::common::titles::MANUAL_INTERACTION_REQUIRED,
                    &m.message,
                )
                .await
            }

            $($test)*
        }
    };
}

pub(crate) use plain_title_notification;

/// The test notification sent by the simple push services.
pub(crate) const TEST_TITLE: &str = "Test Notification";
pub(crate) const TEST_BODY: &str = "This is a test message from Sonarr";

/// Upstream `NotificationsValidationUnableToSendTestMessage`.
pub(crate) fn unable_to_send_test_message(message: &str) -> String {
    format!("Unable to send test message: {message}")
}
