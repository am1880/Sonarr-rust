//! Notifications / connections (webhook, Discord, Plex, ...), ported from
//! upstream `NzbDrone.Core/Notifications`.
//!
//! This crate is a leaf: [`messages`] defines self-contained payload types
//! carrying what upstream's notification messages and webhook payloads need;
//! `sonarr-core` builds them from domain types.
//!
//! Shared definitions live in the crate root files (`messages.rs`,
//! `error.rs`) and in [`common`]. Each provider module is owned by one
//! implementer and exposes a type implementing [`Notification`].

pub mod common;
mod error;
pub mod messages;

pub mod apprise;
pub mod custom_script;
pub mod discord;
pub mod email;
pub mod emby;
pub mod gotify;
pub mod kodi;
pub mod notifiarr;
pub mod ntfy;
pub mod plex;
pub mod pushbullet;
pub mod pushover;
pub mod slack;
pub mod telegram;
pub mod webhook;

pub use error::NotifyError;
pub use messages::*;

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

    /// Whether this implementation handles `event` (upstream
    /// `SupportsOn*`). Default: every event.
    fn supports(&self, event: NotificationEvent) -> bool {
        let _ = event;
        true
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
    /// `Test`).
    async fn test(&self) -> Result<(), NotifyError>;
}
