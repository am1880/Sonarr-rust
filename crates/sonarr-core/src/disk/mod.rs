//! Disk and filesystem services, ported from upstream `NzbDrone.Common/Disk`,
//! the Linux parts of `NzbDrone.Mono/Disk`, the path helpers of
//! `NzbDrone.Common/Extensions/PathExtensions.cs`, the pure parts of
//! `NzbDrone.Core/RemotePathMappings` and `NzbDrone.Core/MediaFiles/RecycleBinProvider.cs`.
//!
//! - [`DiskProvider`] is the filesystem abstraction (upstream `IDiskProvider`);
//!   [`LocalDiskProvider`] is the real implementation.
//! - [`DiskTransferService`] moves / copies / hardlinks files and folders
//!   with verification and rollback ([`TransferMode`]).
//! - [`OsPath`] and [`path_ext`] implement upstream's path semantics.
//! - [`RecycleBinProvider`], [`remote_path_mapping`], [`permissions`],
//!   [`mount`] cover the rest.
//!
//! The provider and services are synchronous (they do blocking I/O). From
//! async code, run them with [`blocking`] (a `spawn_blocking` wrapper) or
//! the `*_async` helpers on [`DiskTransferService`].
//!
//! Owner: the disk module.

pub mod error;
pub mod local;
pub mod mount;
pub mod os_path;
pub mod path_ext;
pub mod permissions;
pub mod provider;
pub mod recycle_bin;
pub mod remote_path_mapping;
pub mod special_folders;
pub mod transfer;

pub use error::{DiskError, DiskResult};
pub use local::{get_complete_real_path, LocalDiskProvider};
pub use mount::{DriveType, Mount, MountOptions, SpaceInfo};
pub use os_path::{OsPath, OsPathKind};
pub use path_ext::PathValidation;
pub use provider::{DiskProvider, FileSystemEntry};
pub use recycle_bin::{RecycleBinProvider, RecycleBinSettings};
pub use remote_path_mapping::{RemotePathMapping, RemotePathMappingError};
pub use special_folders::is_special_folder;
pub use transfer::{DiskTransferService, FileTransfer, TransferMode};

/// Runs blocking disk work on tokio's blocking thread pool.
pub async fn blocking<T, F>(work: F) -> DiskResult<T>
where
    F: FnOnce() -> DiskResult<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| DiskError::Other(format!("Disk task failed: {e}")))?
}
