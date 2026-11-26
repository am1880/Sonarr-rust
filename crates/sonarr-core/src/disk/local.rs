//! The real [`DiskProvider`]: upstream `DiskProviderBase` plus the Linux
//! specifics of `NzbDrone.Mono/Disk/DiskProvider.cs` and
//! `SymbolicLinkResolver.cs`.
//!
//! All methods block; call them from async code via [`super::blocking`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};

use super::error::{DiskError, DiskResult};
use super::mount::{
    distinct_by_root, find_mount, is_special_mount, parse_proc_filesystems, parse_proc_mounts,
    statvfs_space, DriveType, Mount, MountOptions,
};
use super::path_ext::{combine, get_directory_name, is_path_valid, path_equals, PathValidation};
use super::provider::{DiskProvider, FileSystemEntry};

const WRITE_TEST_FILE: &str = "sonarr_write_test.txt";
const PROC_MOUNTS: &str = "/proc/mounts";
const PROC_FILESYSTEMS: &str = "/proc/filesystems";

type MountSource = Arc<dyn Fn() -> Vec<Mount> + Send + Sync>;

/// The local filesystem.
#[derive(Clone)]
pub struct LocalDiskProvider {
    mount_source: Option<MountSource>,
    resolve_symlinks: bool,
    io_wait: Duration,
}

impl std::fmt::Debug for LocalDiskProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalDiskProvider")
            .field("custom_mount_source", &self.mount_source.is_some())
            .field("resolve_symlinks", &self.resolve_symlinks)
            .field("io_wait", &self.io_wait)
            .finish()
    }
}

impl Default for LocalDiskProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalDiskProvider {
    /// Mounts from `/proc/mounts`, symlinks resolved before mount lookup,
    /// and upstream's 3 second wait between folder-deletion retries.
    pub fn new() -> Self {
        Self {
            mount_source: None,
            resolve_symlinks: true,
            io_wait: Duration::from_secs(3),
        }
    }

    /// Replaces the mount table (upstream injects `IProcMountProvider`).
    pub fn with_mount_source(
        mut self,
        source: impl Fn() -> Vec<Mount> + Send + Sync + 'static,
    ) -> Self {
        self.mount_source = Some(Arc::new(source));
        self
    }

    /// Looks mounts up by the path as given instead of its real path.
    pub fn without_symlink_resolution(mut self) -> Self {
        self.resolve_symlinks = false;
        self
    }

    /// The pause between attempts when deleting a folder whose files do
    /// not disappear immediately (network filesystems).
    pub fn with_io_wait(mut self, wait: Duration) -> Self {
        self.io_wait = wait;
        self
    }

    /// All mounts including special ones (upstream `GetAllMounts`).
    pub fn get_all_mounts(&self) -> Vec<Mount> {
        if let Some(source) = &self.mount_source {
            return distinct_by_root(source());
        }

        let mounts = match fs::read_to_string(PROC_MOUNTS) {
            Ok(contents) => parse_proc_mounts(&contents, proc_filesystems()),
            Err(e) => {
                static LOGGED: OnceLock<()> = OnceLock::new();
                if LOGGED.set(()).is_ok() {
                    tracing::debug!("Failed to retrieve mounts from {PROC_MOUNTS}: {e}");
                }
                Vec::new()
            }
        };

        let mounts = distinct_by_root(mounts);
        if mounts.is_empty() && cfg!(unix) {
            // No /proc (macOS, BSD): treat the root as the only mount.
            return vec![Mount {
                name: "/".to_string(),
                root_directory: "/".to_string(),
                drive_format: String::new(),
                drive_type: DriveType::Fixed,
                mount_options: MountOptions::default(),
                volume_label: None,
            }];
        }
        mounts
    }

    /// Upstream `GetFixedDrives`.
    pub fn get_fixed_drives(&self) -> Vec<String> {
        self.get_mounts()
            .into_iter()
            .filter(|m| m.drive_type == DriveType::Fixed)
            .map(|m| m.root_directory)
            .collect()
    }

    /// Upstream `GetVolumeLabel`.
    pub fn get_volume_label(&self, path: &str) -> Option<String> {
        self.get_mounts()
            .into_iter()
            .find(|m| path_equals(&m.root_directory, path))
            .and_then(|m| m.volume_label)
    }

    /// Upstream `EnsureFolder`.
    pub fn ensure_folder(&self, path: &str) -> DiskResult<()> {
        if !self.folder_exists(path) {
            self.create_folder(path)?;
        }
        Ok(())
    }

    /// Upstream `FolderGetCreationTime` (birth time where the filesystem
    /// records it, else the change time).
    pub fn folder_get_creation_time(&self, path: &str) -> DiskResult<DateTime<Utc>> {
        check_folder_exists(path, self)?;
        let meta = fs::metadata(path).map_err(|e| DiskError::io(format!("stat {path}"), e))?;
        let time = meta
            .created()
            .or_else(|_| meta.modified())
            .map_err(|e| DiskError::io(format!("stat {path}"), e))?;
        Ok(system_time_to_utc(time))
    }

    /// Upstream `CloneFile`: a plain copy (upstream does not reflink here;
    /// see [`DiskProvider::try_create_ref_link`]).
    pub fn clone_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()> {
        self.copy_file(source, destination, overwrite)
    }

    /// Upstream `SaveStream`.
    pub fn save_stream(&self, stream: &mut dyn Read, path: &str) -> DiskResult<()> {
        let mut file =
            File::create(path).map_err(|e| DiskError::io(format!("create {path}"), e))?;
        io::copy(stream, &mut file).map_err(|e| DiskError::io(format!("write {path}"), e))?;
        Ok(())
    }

    /// Upstream `IsValidFolderPermissionMask`.
    pub fn is_valid_folder_permission_mask(&self, mask: &str) -> bool {
        super::permissions::is_valid_folder_permission_mask(mask)
    }
}

fn proc_filesystems() -> &'static HashMap<String, bool> {
    static FILESYSTEMS: OnceLock<HashMap<String, bool>> = OnceLock::new();
    FILESYSTEMS.get_or_init(|| match fs::read_to_string(PROC_FILESYSTEMS) {
        Ok(contents) => parse_proc_filesystems(&contents),
        Err(e) => {
            tracing::debug!(
                "Failed to get filesystem types from {PROC_FILESYSTEMS}, using default set: {e}"
            );
            parse_proc_filesystems("")
        }
    })
}

/// Upstream `SymbolicLinkResolver.GetCompleteRealPath`: `path` with every
/// symlink in it resolved. Components that do not exist are kept as
/// given; on failure the path is returned unchanged.
pub fn get_complete_real_path(path: &str) -> String {
    let p = Path::new(path);

    for ancestor in p.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        let Ok(real) = fs::canonicalize(ancestor) else {
            continue;
        };
        let Ok(rest) = p.strip_prefix(ancestor) else {
            break;
        };
        let full = if rest.as_os_str().is_empty() {
            real
        } else {
            real.join(rest)
        };
        return match full.into_os_string().into_string() {
            Ok(s) => s,
            Err(_) => path.to_string(),
        };
    }

    path.to_string()
}

fn ensure_valid(path: &str) -> DiskResult<()> {
    if is_path_valid(path, PathValidation::CurrentOs) {
        Ok(())
    } else {
        Err(DiskError::InvalidPath(path.to_string()))
    }
}

fn check_folder_exists(path: &str, disk: &LocalDiskProvider) -> DiskResult<()> {
    ensure_valid(path)?;
    if !disk.folder_exists(path) {
        return Err(DiskError::NotFound(format!(
            "Directory doesn't exist. {path}"
        )));
    }
    Ok(())
}

fn check_file_exists(path: &str, disk: &LocalDiskProvider) -> DiskResult<()> {
    ensure_valid(path)?;
    if !disk.file_exists(path) {
        return Err(DiskError::NotFound(format!("File doesn't exist: {path}")));
    }
    Ok(())
}

fn path_string(path: PathBuf) -> Option<String> {
    match path.into_os_string().into_string() {
        Ok(s) => Some(s),
        Err(raw) => {
            tracing::warn!(
                "Skipping path that is not valid UTF-8: {}",
                raw.to_string_lossy()
            );
            None
        }
    }
}

/// Converts a filesystem time to UTC.
pub fn system_time_to_utc(time: SystemTime) -> DateTime<Utc> {
    DateTime::<Utc>::from(time)
}

/// Converts UTC to a filesystem time.
pub fn utc_to_system_time(time: DateTime<Utc>) -> SystemTime {
    let secs = time.timestamp();
    let nanos = time.timestamp_subsec_nanos();
    if secs >= 0 {
        UNIX_EPOCH + Duration::new(secs.unsigned_abs(), nanos)
    } else {
        (UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs()))
            + Duration::from_nanos(u64::from(nanos))
    }
}

fn is_symlink(path: &str) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Clears the read-only state (no owner write bit) of a file.
fn remove_read_only(path: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            if meta.is_file() && meta.permissions().mode() & 0o200 == 0 {
                let mode = meta.permissions().mode() | 0o200;
                if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
                    tracing::debug!("Unable to clear read-only on {path}: {e}");
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(path, perms);
            }
        }
    }
}

/// Copies a regular file, preserving its modification time (as .NET's
/// `File.Copy` does on Unix).
fn copy_regular_file(source: &str, destination: &str) -> DiskResult<()> {
    fs::copy(source, destination)
        .map_err(|e| DiskError::io(format!("copy '{source}' to '{destination}'"), e))?;

    if let Ok(modified) = fs::metadata(source).and_then(|m| m.modified()) {
        if let Err(e) = File::options()
            .write(true)
            .open(destination)
            .and_then(|f| f.set_modified(modified))
        {
            tracing::debug!("Unable to change last modified date for {destination}, skipping: {e}");
        }
    }
    Ok(())
}

/// Recreates the symlink at `source` as `destination`, keeping a relative
/// target when both are in the same folder.
#[cfg(unix)]
fn recreate_symlink(source: &str, destination: &str) -> DiskResult<()> {
    let contents =
        fs::read_link(source).map_err(|e| DiskError::io(format!("readlink {source}"), e))?;
    let same_dir = get_directory_name(source) == get_directory_name(destination);

    let target = if same_dir {
        contents
    } else {
        let contents = contents.to_string_lossy().into_owned();
        let dir = get_directory_name(source).unwrap_or_default();
        PathBuf::from(combine(&dir, &contents))
    };

    std::os::unix::fs::symlink(&target, destination)
        .map_err(|e| DiskError::io(format!("symlink '{destination}'"), e))
}

#[cfg(not(unix))]
fn recreate_symlink(source: &str, destination: &str) -> DiskResult<()> {
    copy_regular_file(source, destination)
}

impl LocalDiskProvider {
    fn copy_file_internal(
        &self,
        source: &str,
        destination: &str,
        overwrite: bool,
    ) -> DiskResult<()> {
        if is_symlink(source) {
            if self.file_exists(destination) && overwrite {
                self.delete_file(destination)?;
            }
            return recreate_symlink(source, destination);
        }

        if !self.file_exists(destination) || overwrite {
            return copy_regular_file(source, destination);
        }

        Err(DiskError::io(
            format!("copy '{source}' to '{destination}'"),
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "The destination file already exists",
            ),
        ))
    }

    fn move_file_internal(&self, source: &str, destination: &str) -> DiskResult<()> {
        if is_symlink(source) {
            recreate_symlink(source, destination)?;
            if let Err(e) = fs::remove_file(source) {
                // Removing the symlink failed: roll back the new link.
                let _ = fs::remove_file(destination);
                return Err(DiskError::io(format!("delete symlink {source}"), e));
            }
            return Ok(());
        }

        // rename(2) first when the destination is free.
        if fs::symlink_metadata(source).is_ok() && fs::symlink_metadata(destination).is_err() {
            match fs::rename(source, destination) {
                Ok(()) => {
                    tracing::trace!("Moved '{source}' -> '{destination}' using rename");
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                Err(e) => {
                    tracing::trace!("rename '{source}' -> '{destination}' failed: {e}");
                }
            }
        }

        if self.file_exists(destination) {
            return Err(DiskError::FileAlreadyExists(destination.to_string()));
        }

        match fs::rename(source, destination) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                // File.Move across filesystems: copy, then delete the source.
                if let Err(err) = copy_regular_file(source, destination) {
                    let _ = fs::remove_file(destination);
                    return Err(err);
                }
                fs::remove_file(source)
                    .map_err(|e| DiskError::io(format!("delete {source} after copy"), e))
            }
            Err(e) => Err(DiskError::io(
                format!("move '{source}' to '{destination}'"),
                e,
            )),
        }
    }

    fn collect_files(&self, path: &str, recursive: bool) -> DiskResult<Vec<String>> {
        ensure_valid(path)?;
        let mut files = Vec::new();
        let mut queue: VecDeque<PathBuf> = VecDeque::new();
        let mut visited: HashSet<(u64, u64)> = HashSet::new();
        queue.push_back(PathBuf::from(path));
        let mut top_level = true;

        while let Some(dir) = queue.pop_front() {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) if top_level => {
                    return Err(DiskError::io(format!("list {}", dir.display()), e));
                }
                // IgnoreInaccessible
                Err(_) => continue,
            };
            top_level = false;

            for entry in entries.flatten() {
                let entry_path = entry.path();
                let is_dir = fs::metadata(&entry_path)
                    .map(|m| m.is_dir())
                    .unwrap_or(false);
                if is_dir {
                    if recursive {
                        if let Some(key) = dir_identity(&entry_path) {
                            if !visited.insert(key) {
                                continue;
                            }
                        }
                        queue.push_back(entry_path);
                    }
                } else if let Some(s) = path_string(entry_path) {
                    files.push(s);
                }
            }
        }

        Ok(files)
    }

    fn list_entries(&self, path: &str, directories: bool) -> DiskResult<Vec<FileSystemEntry>> {
        ensure_valid(path)?;
        let entries = fs::read_dir(path).map_err(|e| DiskError::io(format!("list {path}"), e))?;
        let mut result = Vec::new();

        for entry in entries.flatten() {
            let entry_path = entry.path();
            let meta = fs::metadata(&entry_path).or_else(|_| fs::symlink_metadata(&entry_path));
            let Ok(meta) = meta else { continue };
            if meta.is_dir() != directories {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Some(full_path) = path_string(entry_path) else {
                continue;
            };
            result.push(FileSystemEntry {
                name,
                full_path,
                length: if directories { 0 } else { meta.len() },
                last_write_time: meta.modified().ok().map(system_time_to_utc),
            });
        }

        Ok(result)
    }

    fn set_mode(&self, path: &str, mode: u32, group: Option<&str>) -> DiskResult<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .map_err(|e| DiskError::Permissions(format!("Error setting permissions: {e}")))?;

            if let Some(gid) = super::permissions::resolve_group_id(group)? {
                std::os::unix::fs::chown(path, None, Some(gid))
                    .map_err(|e| DiskError::Permissions(format!("Error setting group: {e}")))?;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (path, mode, group);
        }
        Ok(())
    }

    fn current_mode(path: &str) -> DiskResult<(u32, bool)> {
        let meta = fs::metadata(path).map_err(|e| {
            DiskError::Permissions(format!("Error getting current permissions: {e}"))
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            Ok((meta.permissions().mode(), meta.is_file()))
        }
        #[cfg(not(unix))]
        {
            Ok((0, meta.is_file()))
        }
    }
}

#[cfg(unix)]
fn dir_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn dir_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

impl DiskProvider for LocalDiskProvider {
    fn folder_exists(&self, path: &str) -> bool {
        fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
    }

    fn file_exists(&self, path: &str) -> bool {
        match fs::metadata(path) {
            Ok(meta) => !meta.is_dir(),
            // A dangling symlink still exists as a file entry.
            Err(_) => is_symlink(path),
        }
    }

    fn folder_writable(&self, path: &str) -> bool {
        if ensure_valid(path).is_err() {
            return false;
        }
        let test_path = combine(path, WRITE_TEST_FILE);
        let content = format!(
            "This file was created to verify if '{path}' is writable. It should've been automatically deleted. Feel free to delete it."
        );
        match fs::write(&test_path, content).and_then(|()| fs::remove_file(&test_path)) {
            Ok(()) => true,
            Err(e) => {
                tracing::trace!("Directory '{path}' isn't writable. {e}");
                false
            }
        }
    }

    fn folder_empty(&self, path: &str) -> DiskResult<bool> {
        ensure_valid(path)?;
        let mut entries =
            fs::read_dir(path).map_err(|e| DiskError::io(format!("list {path}"), e))?;
        Ok(entries.next().is_none())
    }

    fn get_directories(&self, path: &str) -> DiskResult<Vec<String>> {
        Ok(self
            .list_entries(path, true)?
            .into_iter()
            .map(|e| e.full_path)
            .collect())
    }

    fn get_files(&self, path: &str, recursive: bool) -> DiskResult<Vec<String>> {
        self.collect_files(path, recursive)
    }

    fn get_directory_infos(&self, path: &str) -> DiskResult<Vec<FileSystemEntry>> {
        self.list_entries(path, true)
    }

    fn get_file_infos(&self, path: &str) -> DiskResult<Vec<FileSystemEntry>> {
        self.list_entries(path, false)
    }

    fn get_folder_size(&self, path: &str) -> DiskResult<u64> {
        Ok(self
            .get_files(path, true)?
            .iter()
            .filter_map(|f| fs::metadata(f).ok())
            .map(|m| m.len())
            .sum())
    }

    fn get_file_size(&self, path: &str) -> DiskResult<u64> {
        check_file_exists(path, self)?;
        fs::metadata(path)
            .map(|m| m.len())
            .map_err(|e| DiskError::io(format!("stat {path}"), e))
    }

    fn create_folder(&self, path: &str) -> DiskResult<()> {
        ensure_valid(path)?;
        fs::create_dir_all(path).map_err(|e| DiskError::io(format!("create folder {path}"), e))
    }

    fn delete_file(&self, path: &str) -> DiskResult<()> {
        ensure_valid(path)?;
        tracing::trace!("Deleting file: {path}");
        remove_read_only(path);
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            // File.Delete does not fail for a missing file.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(DiskError::io(format!("delete {path}"), e)),
        }
    }

    fn delete_folder(&self, path: &str, recursive: bool) -> DiskResult<()> {
        ensure_valid(path)?;

        if is_symlink(path) {
            // Only remove the link: never empty the folder it points to.
            return fs::remove_file(path).map_err(|e| DiskError::io(format!("delete {path}"), e));
        }

        let mut files = self.get_files(path, recursive)?;
        files.iter().for_each(|f| remove_read_only(f));

        let mut attempts = 0;
        while attempts < 3 && !files.is_empty() {
            self.empty_folder(path)?;

            if !self.get_files(path, recursive)?.is_empty() {
                // Removal isn't always instant (network filesystems).
                std::thread::sleep(self.io_wait);
            }

            attempts += 1;
            files = self.get_files(path, recursive)?;
        }

        let result = if recursive {
            fs::remove_dir_all(path)
        } else {
            fs::remove_dir(path)
        };
        result.map_err(|e| DiskError::io(format!("delete folder {path}"), e))
    }

    fn empty_folder(&self, path: &str) -> DiskResult<()> {
        ensure_valid(path)?;
        for file in self.get_files(path, false)? {
            self.delete_file(&file)?;
        }
        for directory in self.get_directories(path)? {
            self.delete_folder(&directory, true)?;
        }
        Ok(())
    }

    fn remove_empty_subfolders(&self, path: &str) -> DiskResult<()> {
        let entries = fs::read_dir(path).map_err(|e| DiskError::io(format!("list {path}"), e))?;
        for entry in entries.flatten() {
            let sub = entry.path();
            let is_real_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if !is_real_dir {
                continue;
            }
            let Some(sub) = path_string(sub) else {
                continue;
            };
            self.remove_empty_subfolders(&sub)?;

            let empty = fs::read_dir(&sub)
                .map(|mut e| e.next().is_none())
                .unwrap_or(false);
            if empty {
                if let Err(e) = fs::remove_dir(&sub) {
                    tracing::warn!("Failed to remove empty directory {sub}: {e}");
                }
            }
        }
        Ok(())
    }

    fn copy_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()> {
        ensure_valid(source)?;
        ensure_valid(destination)?;
        if path_equals(source, destination) {
            return Err(DiskError::SameSourceAndDestination(source.to_string()));
        }
        self.copy_file_internal(source, destination, overwrite)
    }

    fn move_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()> {
        ensure_valid(source)?;
        ensure_valid(destination)?;
        if path_equals(source, destination) {
            return Err(DiskError::SameSourceAndDestination(source.to_string()));
        }

        if self.file_exists(destination) && overwrite {
            self.delete_file(destination)?;
        }

        remove_read_only(source);
        self.move_file_internal(source, destination)
    }

    fn move_folder(&self, source: &str, destination: &str) -> DiskResult<()> {
        ensure_valid(source)?;
        ensure_valid(destination)?;
        fs::rename(source, destination)
            .map_err(|e| DiskError::io(format!("move folder '{source}' to '{destination}'"), e))
    }

    fn try_rename_file(&self, source: &str, destination: &str) -> bool {
        fs::rename(source, destination).is_ok()
    }

    fn try_create_hard_link(&self, source: &str, destination: &str) -> bool {
        if is_symlink(source) {
            return false;
        }
        match fs::hard_link(source, destination) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                tracing::trace!(
                    "Hardlink '{source}' to '{destination}' failed due to cross-device access."
                );
                false
            }
            Err(e) => {
                tracing::debug!("Hardlink '{source}' to '{destination}' failed: {e}");
                false
            }
        }
    }

    fn try_create_ref_link(&self, source: &str, destination: &str) -> bool {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            if is_symlink(source) {
                return false;
            }
            let Ok(src) = File::open(source) else {
                return false;
            };
            let Ok(dst) = File::options()
                .write(true)
                .create_new(true)
                .open(destination)
            else {
                return false;
            };
            match rustix::fs::ioctl_ficlone(&dst, &src) {
                Ok(()) => true,
                Err(e) => {
                    tracing::trace!("Reflink '{source}' to '{destination}' failed: {e}");
                    drop(dst);
                    let _ = fs::remove_file(destination);
                    false
                }
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            let _ = (source, destination);
            false
        }
    }

    fn read_all_text(&self, path: &str) -> DiskResult<String> {
        ensure_valid(path)?;
        fs::read_to_string(path).map_err(|e| DiskError::io(format!("read {path}"), e))
    }

    fn write_all_text(&self, path: &str, contents: &str) -> DiskResult<()> {
        ensure_valid(path)?;
        remove_read_only(path);
        fs::write(path, contents).map_err(|e| DiskError::io(format!("write {path}"), e))
    }

    fn open_read_stream(&self, path: &str) -> DiskResult<Box<dyn Read + Send>> {
        if !self.file_exists(path) {
            return Err(DiskError::NotFound(format!("Unable to find file: {path}")));
        }
        let file = File::open(path).map_err(|e| DiskError::io(format!("open {path}"), e))?;
        Ok(Box::new(file))
    }

    fn folder_get_last_write(&self, path: &str) -> DiskResult<DateTime<Utc>> {
        check_folder_exists(path, self)?;

        let newest = self
            .get_files(path, true)?
            .iter()
            .filter_map(|f| fs::metadata(f).and_then(|m| m.modified()).ok())
            .max();

        match newest {
            Some(time) => Ok(system_time_to_utc(time)),
            None => fs::metadata(path)
                .and_then(|m| m.modified())
                .map(system_time_to_utc)
                .map_err(|e| DiskError::io(format!("stat {path}"), e)),
        }
    }

    fn file_get_last_write(&self, path: &str) -> DiskResult<DateTime<Utc>> {
        check_file_exists(path, self)?;
        fs::metadata(path)
            .and_then(|m| m.modified())
            .map(system_time_to_utc)
            .map_err(|e| DiskError::io(format!("stat {path}"), e))
    }

    fn folder_set_last_write_time(&self, path: &str, time: DateTime<Utc>) -> DiskResult<()> {
        ensure_valid(path)?;
        File::open(path)
            .and_then(|f| f.set_modified(utc_to_system_time(time)))
            .map_err(|e| DiskError::io(format!("set last write time on {path}"), e))
    }

    fn file_set_last_write_time(&self, path: &str, time: DateTime<Utc>) -> DiskResult<()> {
        ensure_valid(path)?;
        File::options()
            .write(true)
            .open(path)
            .or_else(|_| File::open(path))
            .and_then(|f| f.set_modified(utc_to_system_time(time)))
            .map_err(|e| DiskError::io(format!("set last write time on {path}"), e))
    }

    fn is_file_locked(&self, path: &str) -> bool {
        let Ok(file) = File::open(path) else {
            return true;
        };
        match file.try_lock() {
            Ok(()) => false,
            Err(fs::TryLockError::WouldBlock) => true,
            Err(fs::TryLockError::Error(e)) => {
                tracing::trace!("Unable to check lock on {path}: {e}");
                false
            }
        }
    }

    fn get_parent_folder(&self, path: &str) -> Option<String> {
        let trimmed = path.trim_end_matches(super::path_ext::DIRECTORY_SEPARATOR);
        if trimmed.is_empty() {
            return None;
        }
        let parent = Path::new(trimmed).parent()?;
        if parent.as_os_str().is_empty() {
            return None;
        }
        parent.to_str().map(str::to_string)
    }

    fn get_mounts(&self) -> Vec<Mount> {
        self.get_all_mounts()
            .into_iter()
            .filter(|m| !is_special_mount(m))
            .collect()
    }

    fn get_mount(&self, path: &str) -> Option<Mount> {
        let path = if self.resolve_symlinks {
            get_complete_real_path(path)
        } else {
            path.to_string()
        };
        let mounts = self.get_all_mounts();
        find_mount(&mounts, &path).cloned()
    }

    fn get_available_space(&self, path: &str) -> Option<u64> {
        let Some(mount) = self.get_mount(path) else {
            tracing::debug!("Unable to get free space for '{path}', unable to find suitable drive");
            return None;
        };
        match statvfs_space(&mount.root_directory) {
            Ok(space) => Some(space.available_free_space),
            Err(e) => {
                tracing::debug!("Unable to get free space for '{path}': {e}");
                None
            }
        }
    }

    fn get_total_size(&self, path: &str) -> Option<u64> {
        let mount = self.get_mount(path)?;
        statvfs_space(&mount.root_directory)
            .ok()
            .map(|s| s.total_size)
    }

    fn set_permissions(&self, path: &str, mask: &str, group: Option<&str>) -> DiskResult<()> {
        tracing::debug!("Setting permissions: {mask} on {path}");
        let (current, is_file) = Self::current_mode(path)?;
        let mode = super::permissions::compute_permissions(mask, is_file, current)?;
        self.set_mode(path, mode, group)
    }

    fn set_file_permissions(&self, path: &str, mask: &str, group: Option<&str>) -> DiskResult<()> {
        tracing::debug!("Setting permissions: {mask} on {path}");
        let (current, _) = Self::current_mode(path)?;
        let mode = super::permissions::compute_permissions(mask, false, current)?;
        self.set_mode(path, mode, group)
    }

    fn copy_permissions(&self, source: &str, target: &str) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let result = (|| -> io::Result<()> {
                let src = fs::metadata(source)?.permissions().mode();
                let tgt = fs::metadata(target)?.permissions().mode();
                if src != tgt {
                    fs::set_permissions(target, fs::Permissions::from_mode(src & 0o7777))?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                tracing::debug!("Failed to copy permissions from {source} to {target}: {e}");
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (source, target);
        }
    }
}
