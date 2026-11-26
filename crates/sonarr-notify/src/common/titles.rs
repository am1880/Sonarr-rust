//! Title strings shared by the notifications (upstream
//! `NotificationBase` `*_TITLE` / `*_TITLE_BRANDED` constants).

pub const EPISODE_GRABBED: &str = "Episode Grabbed";
pub const EPISODE_DOWNLOADED: &str = "Episode Downloaded";
pub const IMPORT_COMPLETE: &str = "Import Complete";
pub const EPISODE_DELETED: &str = "Episode Deleted";
pub const SERIES_ADDED: &str = "Series Added";
pub const SERIES_DELETED: &str = "Series Deleted";
pub const HEALTH_ISSUE: &str = "Health Check Failure";
pub const HEALTH_RESTORED: &str = "Health Check Restored";
pub const APPLICATION_UPDATE: &str = "Application Updated";
pub const MANUAL_INTERACTION_REQUIRED: &str = "Manual Interaction";

pub const EPISODE_GRABBED_BRANDED: &str = "Sonarr - Episode Grabbed";
pub const EPISODE_DOWNLOADED_BRANDED: &str = "Sonarr - Episode Downloaded";
pub const IMPORT_COMPLETE_BRANDED: &str = "Sonarr - Import Complete";
pub const EPISODE_DELETED_BRANDED: &str = "Sonarr - Episode Deleted";
pub const SERIES_ADDED_BRANDED: &str = "Sonarr - Series Added";
pub const SERIES_DELETED_BRANDED: &str = "Sonarr - Series Deleted";
pub const HEALTH_ISSUE_BRANDED: &str = "Sonarr - Health Check Failure";
pub const HEALTH_RESTORED_BRANDED: &str = "Sonarr - Health Check Restored";
pub const APPLICATION_UPDATE_BRANDED: &str = "Sonarr - Application Updated";
pub const MANUAL_INTERACTION_REQUIRED_BRANDED: &str = "Sonarr - Manual Interaction";

/// `"The following issue is now resolved: ..."` (upstream health restored
/// message).
pub fn health_restored_message(message: &str) -> String {
    format!("The following issue is now resolved: {message}")
}
