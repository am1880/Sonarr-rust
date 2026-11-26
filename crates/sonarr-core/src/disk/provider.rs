//! The `DiskProvider` abstraction (upstream `IDiskProvider`).
//!
//! The trait is synchronous: its implementations do blocking filesystem
//! I/O. From async code call them through [`super::blocking`] (or
//! `tokio::task::spawn_blocking`), never directly on the runtime.

use std::io::Read;

use chrono::{DateTime, Utc};

use super::error::DiskResult;
use super::mount::Mount;

/// A directory entry (upstream `FileInfo` / `DirectoryInfo` as returned by
/// `GetFileInfos` / `GetDirectoryInfos`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSystemEntry {
    /// The entry's name (last path component).
    pub name: String,
    /// The entry's full path.
    pub full_path: String,
    /// Size in bytes (files only; `0` for directories).
    pub length: u64,
    /// Last write time.
    pub last_write_time: Option<DateTime<Utc>>,
}

/// Filesystem operations used by the disk services (upstream
/// `IDiskProvider`). [`super::LocalDiskProvider`] is the real
/// implementation; tests substitute fakes.
pub trait DiskProvider: Send + Sync {
    /// Upstream `FolderExists`.
    fn folder_exists(&self, path: &str) -> bool;
    /// Upstream `FileExists`: a file (or a link to one) exists.
    fn file_exists(&self, path: &str) -> bool;
    /// Upstream `FolderWritable`: a test file can be written and removed.
    fn folder_writable(&self, path: &str) -> bool;
    /// Upstream `FolderEmpty`.
    fn folder_empty(&self, path: &str) -> DiskResult<bool>;

    /// Upstream `GetDirectories`: immediate subfolders (full paths).
    fn get_directories(&self, path: &str) -> DiskResult<Vec<String>>;
    /// Upstream `GetFiles`: files (full paths), optionally recursive.
    fn get_files(&self, path: &str, recursive: bool) -> DiskResult<Vec<String>>;
    /// Upstream `GetDirectoryInfos`.
    fn get_directory_infos(&self, path: &str) -> DiskResult<Vec<FileSystemEntry>>;
    /// Upstream `GetFileInfos`.
    fn get_file_infos(&self, path: &str) -> DiskResult<Vec<FileSystemEntry>>;

    /// Upstream `GetFolderSize`: total size of all files beneath `path`.
    fn get_folder_size(&self, path: &str) -> DiskResult<u64>;
    /// Upstream `GetFileSize` (follows symlinks).
    fn get_file_size(&self, path: &str) -> DiskResult<u64>;

    /// Upstream `CreateFolder` (creates missing parents).
    fn create_folder(&self, path: &str) -> DiskResult<()>;
    /// Upstream `DeleteFile` (clears read-only first).
    fn delete_file(&self, path: &str) -> DiskResult<()>;
    /// Upstream `DeleteFolder`.
    fn delete_folder(&self, path: &str, recursive: bool) -> DiskResult<()>;
    /// Upstream `EmptyFolder`: deletes everything inside `path`.
    fn empty_folder(&self, path: &str) -> DiskResult<()>;
    /// Upstream `RemoveEmptySubfolders`: depth-first removal of empty folders.
    fn remove_empty_subfolders(&self, path: &str) -> DiskResult<()>;

    /// Upstream `CopyFile`.
    fn copy_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()>;
    /// Upstream `MoveFile`.
    fn move_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()>;
    /// Upstream `MoveFolder` (a rename).
    fn move_folder(&self, source: &str, destination: &str) -> DiskResult<()>;
    /// Upstream `TryRenameFile`: `rename(2)`, `false` on failure.
    fn try_rename_file(&self, source: &str, destination: &str) -> bool;
    /// Upstream `TryCreateHardLink`.
    fn try_create_hard_link(&self, source: &str, destination: &str) -> bool;
    /// Copy-on-write clone (`FICLONE`); `false` when unsupported.
    fn try_create_ref_link(&self, source: &str, destination: &str) -> bool;

    /// Upstream `ReadAllText`.
    fn read_all_text(&self, path: &str) -> DiskResult<String>;
    /// Upstream `WriteAllText` (truncates).
    fn write_all_text(&self, path: &str, contents: &str) -> DiskResult<()>;
    /// Upstream `OpenReadStream`.
    fn open_read_stream(&self, path: &str) -> DiskResult<Box<dyn Read + Send>>;

    /// Upstream `FolderGetLastWrite`: newest file mtime beneath the folder,
    /// or the folder's own mtime when it has no files.
    fn folder_get_last_write(&self, path: &str) -> DiskResult<DateTime<Utc>>;
    /// Upstream `FileGetLastWrite` (UTC).
    fn file_get_last_write(&self, path: &str) -> DiskResult<DateTime<Utc>>;
    /// Upstream `FolderSetLastWriteTime`.
    fn folder_set_last_write_time(&self, path: &str, time: DateTime<Utc>) -> DiskResult<()>;
    /// Upstream `FileSetLastWriteTime`.
    fn file_set_last_write_time(&self, path: &str, time: DateTime<Utc>) -> DiskResult<()>;

    /// Upstream `IsFileLocked`: another process holds a lock on the file.
    fn is_file_locked(&self, path: &str) -> bool;
    /// Upstream `GetParentFolder`.
    fn get_parent_folder(&self, path: &str) -> Option<String>;

    /// Upstream `GetMounts`: mounts, excluding special ones.
    fn get_mounts(&self) -> Vec<Mount>;
    /// Upstream `GetMount`: the mount holding `path`.
    fn get_mount(&self, path: &str) -> Option<Mount>;
    /// Upstream `GetAvailableSpace`.
    fn get_available_space(&self, path: &str) -> Option<u64>;
    /// Upstream `GetTotalSize`.
    fn get_total_size(&self, path: &str) -> Option<u64>;

    /// Upstream `SetPermissions`: folder mask (execute bits are dropped for
    /// files) and optional group.
    fn set_permissions(&self, path: &str, mask: &str, group: Option<&str>) -> DiskResult<()>;
    /// Upstream `SetFilePermissions`: the mask as given.
    fn set_file_permissions(&self, path: &str, mask: &str, group: Option<&str>) -> DiskResult<()>;
    /// Upstream `CopyPermissions` (best effort; failures are logged).
    fn copy_permissions(&self, source: &str, target: &str);
}
