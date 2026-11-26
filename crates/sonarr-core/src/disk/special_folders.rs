//! Upstream `NzbDrone.Common/Disk/SpecialFolders.cs` and
//! `SystemFolders.cs`: folders that are never offered in folder browsing
//! or treated as series / download folders.

const SPECIAL_FOLDERS: &[&str] = &[
    // Windows
    "boot",
    "bootmgr",
    "cache",
    "msocache",
    "recovery",
    "$recycle.bin",
    "recycler",
    "system volume information",
    "temporary internet files",
    "windows",
    // OS X
    ".fseventd",
    ".spotlight",
    ".trashes",
    ".vol",
    "cachedmessages",
    "caches",
    "trash",
    // QNAP
    ".@__thumb",
    // Synology
    "@eadir",
    "#recycle",
];

/// Upstream `SpecialFolders.IsSpecialFolder`: whether a folder *name* is one
/// of the well-known OS / NAS system folders (case-insensitive).
pub fn is_special_folder(folder: Option<&str>) -> bool {
    let Some(folder) = folder else {
        return false;
    };
    let lower = folder.to_lowercase();
    SPECIAL_FOLDERS.contains(&lower.as_str())
}

/// Upstream `SystemFolders.GetSystemFolders` on Linux / macOS.
pub fn system_folders() -> Vec<&'static str> {
    if cfg!(target_os = "macos") {
        vec!["/System"]
    } else {
        vec![
            "/bin",
            "/boot",
            "/lib",
            "/sbin",
            "/proc",
            "/usr/bin",
            "/usr/sbin",
            "/usr/local/bin",
            "/usr/local/sbin",
        ]
    }
}
