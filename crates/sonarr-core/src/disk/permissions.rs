//! Unix permission helpers ported from upstream `NzbDrone.Mono/Disk/DiskProvider.cs`
//! (`SetPermissions`, `IsValidFolderPermissionMask`, group lookup) plus the
//! container `UMASK` handling the common Sonarr images do in their
//! entrypoint.

use super::error::{DiskError, DiskResult};

/// `ACCESSPERMS` (`0777`).
pub const ACCESS_PERMS: u32 = 0o777;
/// All permission bits including setuid / setgid / sticky (`07777`).
pub const ALL_PERMS: u32 = 0o7777;
const S_IRWXU: u32 = 0o700;
const EXEC_BITS: u32 = 0o111;

/// Mono `NativeConvert.FromOctalPermissionString`: parses an octal mode
/// such as `"755"` or `"2775"`.
pub fn parse_octal_permissions(mask: &str) -> DiskResult<u32> {
    let mask = mask.trim();
    if mask.is_empty() {
        return Err(DiskError::Permissions(
            "Permission mask can not be empty".to_string(),
        ));
    }
    u32::from_str_radix(mask, 8)
        .map_err(|_| DiskError::Permissions(format!("Invalid octal permission mask: {mask}")))
}

/// Mono `NativeConvert.ToOctalPermissionString`: four octal digits.
pub fn to_octal_permission_string(mode: u32) -> String {
    format!("{:04o}", mode & ALL_PERMS)
}

/// Upstream `IsValidFolderPermissionMask`: only access bits, and at least
/// full owner permissions (`700`).
pub fn is_valid_folder_permission_mask(mask: &str) -> bool {
    match parse_octal_permissions(mask) {
        Ok(permissions) => permissions & !ACCESS_PERMS == 0 && permissions & S_IRWXU == S_IRWXU,
        Err(_) => false,
    }
}

/// The mode upstream `SetPermissions(path, mask, group)` applies.
///
/// `is_file` strips the execute bits (the configured mask is a *folder*
/// mask). Unless `mask` has four digits, the existing non-access bits
/// (setuid / setgid / sticky) of `current_mode` are preserved.
pub fn compute_permissions(mask: &str, is_file: bool, current_mode: u32) -> DiskResult<u32> {
    let mut permissions = parse_octal_permissions(mask)?;

    if is_file {
        permissions &= !EXEC_BITS;
    }

    if mask.trim().len() < 4 {
        permissions |= current_mode & ALL_PERMS & !ACCESS_PERMS;
    }

    Ok(permissions & ALL_PERMS)
}

/// Resolves a group name or numeric id (upstream `GetGroupId`); `None`
/// leaves the group unchanged.
pub fn resolve_group_id(group: Option<&str>) -> DiskResult<Option<u32>> {
    let Some(group) = group.map(str::trim).filter(|g| !g.is_empty()) else {
        return Ok(None);
    };

    if let Ok(id) = group.parse::<u32>() {
        return Ok(Some(id));
    }

    let contents = std::fs::read_to_string("/etc/group")
        .map_err(|e| DiskError::Permissions(format!("Unknown group: {group} ({e})")))?;

    lookup_group_in(&contents, group)
        .map(Some)
        .ok_or_else(|| DiskError::Permissions(format!("Unknown group: {group}")))
}

/// Looks a group name up in `/etc/group`-formatted text.
pub fn lookup_group_in(contents: &str, group: &str) -> Option<u32> {
    contents.lines().find_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let _password = fields.next()?;
        let gid = fields.next()?;
        (name == group).then(|| gid.trim().parse().ok()).flatten()
    })
}

/// Parses a `UMASK` value (`"022"`, `"0002"`); `None` when invalid.
pub fn parse_umask(value: &str) -> Option<u32> {
    let value = value.trim();
    if value.is_empty() || value.len() > 4 {
        return None;
    }
    u32::from_str_radix(value, 8)
        .ok()
        .filter(|mask| *mask <= ACCESS_PERMS)
}

/// Sets the process umask, returning the previous one.
#[cfg(unix)]
pub fn set_umask(mask: u32) -> u32 {
    let previous = rustix::process::umask(rustix::fs::Mode::from_raw_mode(
        (mask & ACCESS_PERMS) as rustix::fs::RawMode,
    ));
    previous.as_raw_mode() as u32
}

/// Applies the `UMASK` environment variable, as the linuxserver / hotio
/// images do before starting Sonarr. Returns the applied mask.
#[cfg(unix)]
pub fn apply_umask_from_env() -> Option<u32> {
    let value = std::env::var("UMASK").ok()?;
    match parse_umask(&value) {
        Some(mask) => {
            set_umask(mask);
            tracing::debug!("Applied UMASK {:03o}", mask);
            Some(mask)
        }
        None => {
            tracing::warn!("Ignoring invalid UMASK value '{value}'");
            None
        }
    }
}

/// No umask on this platform.
#[cfg(not(unix))]
pub fn apply_umask_from_env() -> Option<u32> {
    None
}
