//! The pure parts of upstream
//! `NzbDrone.Core/RemotePathMappings/RemotePathMappingService.cs`: mapping
//! a path reported by a download client to the local filesystem and back,
//! and validating a new mapping. Loading / storing mappings is the
//! database layer's job; the functions here take the list.

use crate::ids::RemotePathMappingId;

use super::error::{DiskError, DiskResult};
use super::os_path::OsPath;

/// A remote path mapping (table `RemotePathMappings`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemotePathMapping {
    pub id: RemotePathMappingId,
    pub host: String,
    pub remote_path: String,
    pub local_path: String,
}

/// Why a mapping was rejected (upstream throws `ArgumentException`,
/// `DirectoryNotFoundException` or `InvalidOperationException`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemotePathMappingError {
    #[error("Invalid Host")]
    InvalidHost,
    #[error("Remote Path must not start with a space")]
    RemotePathStartsWithSpace,
    #[error("Invalid RemotePath. RemotePath cannot be empty.")]
    EmptyRemotePath,
    #[error("Invalid LocalPath. LocalPath cannot be empty and must not be the root.")]
    InvalidLocalPath,
    #[error("Can't add mount point directory that doesn't exist.")]
    LocalPathNotFound,
    #[error("RemotePath already configured.")]
    AlreadyConfigured,
}

/// Upstream `Add` / `Update` normalisation: both paths as directories
/// (one trailing separator, platform slashes fixed).
pub fn normalize_mapping(mapping: &RemotePathMapping) -> RemotePathMapping {
    RemotePathMapping {
        local_path: OsPath::new(&mapping.local_path)
            .as_directory()
            .full_path()
            .to_string(),
        remote_path: OsPath::new(&mapping.remote_path)
            .as_directory()
            .full_path()
            .to_string(),
        ..mapping.clone()
    }
}

/// Upstream `ValidateMapping`. `existing` must not contain `mapping`
/// itself (for an update, pass the other mappings); `folder_exists` checks
/// the local path.
pub fn validate_mapping(
    existing: &[RemotePathMapping],
    mapping: &RemotePathMapping,
    folder_exists: impl Fn(&str) -> bool,
) -> Result<(), RemotePathMappingError> {
    if mapping.host.trim().is_empty() {
        return Err(RemotePathMappingError::InvalidHost);
    }

    if mapping.remote_path.starts_with(' ') {
        return Err(RemotePathMappingError::RemotePathStartsWithSpace);
    }

    let remote_path = OsPath::new(&mapping.remote_path);
    let local_path = OsPath::new(&mapping.local_path);

    if remote_path.is_empty() {
        return Err(RemotePathMappingError::EmptyRemotePath);
    }

    if local_path.is_empty() || !local_path.is_rooted() {
        return Err(RemotePathMappingError::InvalidLocalPath);
    }

    if !folder_exists(local_path.full_path()) {
        return Err(RemotePathMappingError::LocalPathNotFound);
    }

    if existing
        .iter()
        .any(|r| r.host == mapping.host && r.remote_path == mapping.remote_path)
    {
        return Err(RemotePathMappingError::AlreadyConfigured);
    }

    Ok(())
}

/// Upstream `RemapRemoteToLocal`: the local path for a path a download
/// client on `host` reported; unchanged when no mapping applies.
pub fn remap_remote_to_local(
    mappings: &[RemotePathMapping],
    host: &str,
    remote_path: &OsPath,
) -> DiskResult<OsPath> {
    remap(mappings, host, remote_path, Direction::RemoteToLocal)
}

/// Upstream `RemapLocalToRemote`: the path a download client on `host`
/// knows a local path by; unchanged when no mapping applies.
pub fn remap_local_to_remote(
    mappings: &[RemotePathMapping],
    host: &str,
    local_path: &OsPath,
) -> DiskResult<OsPath> {
    remap(mappings, host, local_path, Direction::LocalToRemote)
}

#[derive(Clone, Copy)]
enum Direction {
    RemoteToLocal,
    LocalToRemote,
}

fn remap(
    mappings: &[RemotePathMapping],
    host: &str,
    path: &OsPath,
    direction: Direction,
) -> DiskResult<OsPath> {
    if path.is_empty() || mappings.is_empty() {
        return Ok(path.clone());
    }

    tracing::trace!("Evaluating remote path mappings for match to host [{host}] and path [{path}]");

    for mapping in mappings {
        let (from, to) = match direction {
            Direction::RemoteToLocal => (&mapping.remote_path, &mapping.local_path),
            Direction::LocalToRemote => (&mapping.local_path, &mapping.remote_path),
        };

        tracing::trace!(
            "Checking configured remote path mapping: {} - {}",
            mapping.host,
            mapping.remote_path
        );

        let from = OsPath::new(from);
        if host.to_lowercase() == mapping.host.to_lowercase() && from.contains(path) {
            let relative = path.relative_to(&from)?;
            let mapped = OsPath::new(to).join(&relative).map_err(|e| {
                DiskError::Other(format!("Unable to remap [{path}] for host [{host}]: {e}"))
            })?;
            tracing::debug!("Remapped path [{path}] to [{mapped}] for host [{host}]");
            return Ok(mapped);
        }
    }

    Ok(path.clone())
}
