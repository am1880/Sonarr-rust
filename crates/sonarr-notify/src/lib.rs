//! Notifications / connections (webhook, Discord, Plex, ...), ported from
//! upstream `NzbDrone.Core/Notifications`.
//!
//! This crate is a leaf: [`messages`] defines self-contained payload types
//! carrying what upstream's notification messages and webhook payloads need;
//! `sonarr-core` builds them from domain types.
//!
//! Shared definitions live in the crate root files (`messages.rs`,
//! `error.rs`), in [`common`] and in [`registry`] (building a provider from
//! its stored `Notifications` row, schema data for the API). Each provider
//! module exposes a type implementing [`Notification`]. See the crate
//! README for how `sonarr-core` drives it.

pub mod common;
mod error;
pub mod messages;
pub mod registry;

pub mod apprise;
pub mod custom_script;
pub mod discord;
pub mod email;
pub mod emby;
pub mod gotify;
pub mod join;
pub mod kodi;
pub mod mailgun;
pub mod notifiarr;
pub mod ntfy;
pub mod plex;
pub mod prowl;
pub mod pushbullet;
pub mod pushcut;
pub mod pushover;
pub mod sendgrid;
pub mod signal;
pub mod simplepush;
pub mod slack;
pub mod synology;
pub mod telegram;
pub mod trakt;
pub mod twitter;
pub mod webhook;

pub use common::ValidationFailure;
pub use error::NotifyError;
pub use messages::*;
pub use registry::{
    create_notification, default_settings, implementation, implementations, settings_schema,
    AppContext, FieldSchema, FieldType, ImplementationInfo, NotificationDefinition, PrivacyLevel,
    ProviderMessage, SelectOption,
};

use async_trait::async_trait;

/// Notification events (upstream `INotification.SupportsOn*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationEvent {
    Grab,
    Download,
    Upgrade,
    ImportComplete,
    Rename,
    SeriesAdd,
    SeriesDelete,
    EpisodeFileDelete,
    EpisodeFileDeleteForUpgrade,
    HealthIssue,
    HealthRestored,
    ApplicationUpdate,
    ManualInteractionRequired,
}

/// A notification / connection (upstream `INotification`).
///
/// Every event handler defaults to a no-op; implementations override the
/// events they support and report them from [`Notification::supports`].
/// Whether a configured connection is *enabled* for an event is decided by
/// `sonarr-core` from the stored definition, not here.
#[async_trait]
pub trait Notification: Send + Sync {
    /// Implementation name, as upstream's provider name (e.g. `"Discord"`).
    fn name(&self) -> &str;

    /// Info link for the service (upstream `Link`).
    fn link(&self) -> &str;

    /// The stored definition, for notifications built by
    /// [`create_notification`] (`None` for one constructed directly).
    fn definition(&self) -> Option<&NotificationDefinition> {
        None
    }

    /// Whether this implementation handles `event` (upstream
    /// `SupportsOn*`). Default: every event.
    fn supports(&self, event: NotificationEvent) -> bool {
        let _ = event;
        true
    }

    /// Validates the settings (upstream `Settings.Validate()`, run before
    /// saving and before a test). Field failures come back as
    /// [`NotifyError::Validation`].
    fn validate_settings(&self) -> Result<(), NotifyError> {
        Ok(())
    }

    /// Upstream `Settings.Validate().IsValid`: no errors (warnings, such as
    /// Twitter's "use direct messages", do not count).
    fn settings_are_valid(&self) -> bool {
        match self.validate_settings() {
            Ok(()) => true,
            Err(e) => e.into_validation_failures().iter().all(|f| f.is_warning),
        }
    }

    /// The settings field (upstream `PropertyName`) a failed
    /// [`Notification::test`] is reported against by
    /// [`Notification::test_failures`], as upstream's `Test()` does (e.g.
    /// `"Host"` for Kodi, `"Url"` for webhooks). Default: none.
    fn test_failure_field(&self, error: &NotifyError) -> &'static str {
        let _ = error;
        ""
    }

    /// Settings the provider changed itself and that the caller should
    /// store back into `Notifications.Settings` (upstream
    /// `NotificationRepository.UpdateSettings`; Trakt after renewing its
    /// tokens). Returns each change once.
    fn updated_settings(&self) -> Option<serde_json::Value> {
        None
    }

    /// Runs deferred work queued by the event handlers (upstream
    /// `ProcessQueue`): Plex, Emby / Jellyfin and Kodi queue library
    /// updates per series and perform them here, so that several imports
    /// in one batch cause one refresh. `sonarr-core` calls it for every
    /// enabled connection after downloads are processed, after renames,
    /// after file deletes and after health checks (upstream
    /// `NotificationService.ProcessQueue`); errors are logged there.
    async fn process_queue(&self) -> Result<(), NotifyError> {
        Ok(())
    }

    /// Upstream `RequestAction(action, query)` (OAuth sign-in steps,
    /// device lists): the response body, or `None` for an action the
    /// provider does not know (upstream answers `{}`).
    async fn request_action(
        &self,
        action: &str,
        query: &std::collections::HashMap<String, String>,
    ) -> Result<Option<serde_json::Value>, NotifyError> {
        let _ = (action, query);
        Ok(None)
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    /// Import of a single file, including upgrades
    /// ([`DownloadMessage::is_upgrade`]).
    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        let _ = check;
        Ok(())
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        let _ = previous_check;
        Ok(())
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        let _ = message;
        Ok(())
    }

    /// Sends a test notification / checks the configuration (upstream
    /// `Test`). Field-level problems are returned as
    /// [`NotifyError::Validation`]; see [`Notification::test_failures`].
    async fn test(&self) -> Result<(), NotifyError>;

    /// [`Notification::test`] as upstream's `ValidationResult`: an empty
    /// list when the test passed, otherwise the failures (field name +
    /// message; errors without a field get an empty field name).
    async fn test_failures(&self) -> Vec<ValidationFailure> {
        match self.test().await {
            Ok(()) => Vec::new(),
            Err(NotifyError::Validation(failures)) => failures,
            Err(e) => {
                let field = self.test_failure_field(&e);
                e.into_validation_failures()
                    .into_iter()
                    .map(|f| ValidationFailure {
                        property_name: field.to_string(),
                        ..f
                    })
                    .collect()
            }
        }
    }
}
