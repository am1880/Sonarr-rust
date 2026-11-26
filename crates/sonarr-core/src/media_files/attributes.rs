//! Upstream `MediaFiles/MediaFileAttributeService.cs`: applies the
//! configured permissions to imported files and created folders.

use chrono::{DateTime, Utc};

use crate::disk::DiskProvider;

/// The permission settings from configuration (`SetPermissionsLinux`,
/// `ChmodFolder`, `ChownGroup`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionSettings {
    pub set_permissions_linux: bool,
    /// Octal folder mask, e.g. `"755"`; files get it without execute bits.
    pub chmod_folder: String,
    pub chown_group: Option<String>,
}

impl Default for PermissionSettings {
    /// Upstream defaults: disabled, `755`, no group.
    fn default() -> Self {
        Self {
            set_permissions_linux: false,
            chmod_folder: "755".to_string(),
            chown_group: None,
        }
    }
}

/// Upstream `SetFilePermissions`. Failures are logged, never returned (as
/// upstream: a NAS that refuses chmod must not fail an import).
pub fn set_file_permissions(disk: &dyn DiskProvider, settings: &PermissionSettings, path: &str) {
    if cfg!(windows) {
        // Upstream inherits folder ACLs on Windows; nothing to do here.
        return;
    }
    set_unix_permissions(disk, settings, path);
}

/// Upstream `SetFolderPermissions`.
pub fn set_folder_permissions(disk: &dyn DiskProvider, settings: &PermissionSettings, path: &str) {
    if !cfg!(windows) {
        set_unix_permissions(disk, settings, path);
    }
}

/// Upstream `SetFolderLastWriteTime`: only done on Windows (where Explorer
/// sorts by it); a no-op elsewhere.
pub fn set_folder_last_write_time(disk: &dyn DiskProvider, path: &str, time: DateTime<Utc>) {
    if cfg!(windows) {
        tracing::debug!("Setting last write time on series folder: {path}");
        if let Err(e) = disk.folder_set_last_write_time(path, time) {
            tracing::warn!("Unable to set last write time on {path}: {e}");
        }
    }
}

fn set_unix_permissions(disk: &dyn DiskProvider, settings: &PermissionSettings, path: &str) {
    if !settings.set_permissions_linux {
        return;
    }

    if let Err(e) = disk.set_permissions(
        path,
        &settings.chmod_folder,
        settings.chown_group.as_deref(),
    ) {
        tracing::warn!("Unable to apply permissions to: {path}: {e}");
    }
}
