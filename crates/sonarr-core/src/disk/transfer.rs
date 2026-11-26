//! Port of upstream `NzbDrone.Common/Disk/DiskTransferService.cs` and
//! `TransferMode.cs`: moving, copying and hardlinking files and folders
//! with verification and rollback.

use std::io::Read;
use std::ops::{BitAnd, BitAndAssign, BitOr};
use std::sync::Arc;
use std::time::Duration;

use super::error::{DiskError, DiskResult};
use super::path_ext::{
    combine, get_actual_casing, get_clean_path, get_parent_path, is_parent_path, is_path_valid,
    path_equals_with, PathValidation,
};
use super::provider::{DiskProvider, FileSystemEntry};

/// Upstream `[Flags] TransferMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TransferMode(u8);

impl TransferMode {
    pub const NONE: Self = Self(0);
    pub const MOVE: Self = Self(1);
    pub const COPY: Self = Self(2);
    pub const HARD_LINK: Self = Self(4);
    pub const HARD_LINK_OR_COPY: Self = Self(2 | 4);

    /// The raw flag value (as upstream stores it).
    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 7)
    }

    /// Upstream `HasFlag`.
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
    }
}

impl BitOr for TransferMode {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitAnd for TransferMode {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for TransferMode {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

impl std::fmt::Display for TransferMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match *self {
            Self::NONE => "None",
            Self::MOVE => "Move",
            Self::COPY => "Copy",
            Self::HARD_LINK => "HardLink",
            Self::HARD_LINK_OR_COPY => "HardLinkOrCopy",
            _ => return write!(f, "{}", self.0),
        };
        f.write_str(name)
    }
}

/// Upstream `IDiskTransferService`.
pub trait FileTransfer: Send + Sync {
    /// Upstream `TransferFolder`.
    fn transfer_folder(
        &self,
        source: &str,
        target: &str,
        mode: TransferMode,
    ) -> DiskResult<TransferMode>;
    /// Upstream `TransferFile`.
    fn transfer_file(
        &self,
        source: &str,
        target: &str,
        mode: TransferMode,
        overwrite: bool,
    ) -> DiskResult<TransferMode>;
    /// Upstream `MirrorFolder`: makes `target` an exact copy of `source`,
    /// returning the number of files copied.
    fn mirror_folder(&self, source: &str, target: &str) -> DiskResult<usize>;
}

/// Folder moves refuse to delete a source that still holds this much data.
const MAX_LEFTOVER_BYTES: u64 = 100 * 1024 * 1024;

/// Upstream `DiskTransferService`.
#[derive(Clone)]
pub struct DiskTransferService {
    disk: Arc<dyn DiskProvider>,
    io_wait: Duration,
}

impl DiskTransferService {
    /// Uses upstream's 3 second pause before re-checking sizes and before
    /// rollbacks (gives remote NAS devices time to catch up).
    pub fn new(disk: Arc<dyn DiskProvider>) -> Self {
        Self {
            disk,
            io_wait: Duration::from_secs(3),
        }
    }

    /// Overrides the I/O settle pause (tests use zero).
    pub fn with_io_wait(mut self, wait: Duration) -> Self {
        self.io_wait = wait;
        self
    }

    /// The disk provider this service works on.
    pub fn disk(&self) -> &Arc<dyn DiskProvider> {
        &self.disk
    }

    /// [`FileTransfer::transfer_file`] on the blocking thread pool.
    pub async fn transfer_file_async(
        self: &Arc<Self>,
        source: String,
        target: String,
        mode: TransferMode,
        overwrite: bool,
    ) -> DiskResult<TransferMode> {
        let this = Arc::clone(self);
        super::blocking(move || this.transfer_file(&source, &target, mode, overwrite)).await
    }

    /// [`FileTransfer::transfer_folder`] on the blocking thread pool.
    pub async fn transfer_folder_async(
        self: &Arc<Self>,
        source: String,
        target: String,
        mode: TransferMode,
    ) -> DiskResult<TransferMode> {
        let this = Arc::clone(self);
        super::blocking(move || this.transfer_folder(&source, &target, mode)).await
    }

    /// [`FileTransfer::mirror_folder`] on the blocking thread pool.
    pub async fn mirror_folder_async(
        self: &Arc<Self>,
        source: String,
        target: String,
    ) -> DiskResult<usize> {
        let this = Arc::clone(self);
        super::blocking(move || this.mirror_folder(&source, &target)).await
    }

    fn resolve_real_parent_path(&self, path: &str) -> String {
        let Some(parent) = get_parent_path(path) else {
            return path.to_string();
        };
        if !self.disk.folder_exists(&parent) {
            return path.to_string();
        }

        let Some(clean_path) = get_clean_path(path) else {
            return path.to_string();
        };
        let Some(parent_path) = get_parent_path(&clean_path) else {
            return clean_path;
        };
        let real_parent_path = get_actual_casing(&parent_path);
        let partial_child_path = clean_path.get(parent_path.len()..).unwrap_or_default();

        format!("{real_parent_path}{partial_child_path}")
    }

    fn wait_for_io(&self) {
        if !self.io_wait.is_zero() {
            std::thread::sleep(self.io_wait);
        }
    }

    fn clear_target_path(&self, target: &str, overwrite: bool) -> DiskResult<()> {
        if self.disk.file_exists(target) {
            if overwrite {
                self.disk.delete_file(target)?;
            } else {
                return Err(DiskError::DestinationAlreadyExists(target.to_string()));
            }
        }
        Ok(())
    }

    fn rollback_partial_move(&self, source: &str, target: &str) {
        tracing::debug!("Rolling back incomplete file move [{source}] to [{target}].");
        self.wait_for_io();

        if self.disk.file_exists(source) {
            if let Err(e) = self.disk.delete_file(target) {
                tracing::error!("Failed to properly rollback the file move [{source}] to [{target}], incomplete file may be left in target path: {e}");
            }
        } else {
            tracing::error!("Failed to properly rollback the file move [{source}] to [{target}], incomplete file may be left in target path.");
        }
    }

    fn rollback_move(&self, source: &str, target: &str) {
        tracing::debug!("Rolling back file move [{source}] to [{target}].");
        self.wait_for_io();

        if let Err(e) = self.disk.move_file(target, source, false) {
            tracing::error!("Failed to properly rollback the file move [{source}] to [{target}], file may be left in target path: {e}");
        }
    }

    fn rollback_copy(&self, source: &str, target: &str) {
        tracing::debug!("Rolling back file copy [{source}] to [{target}].");
        self.wait_for_io();

        if self.disk.file_exists(target) {
            if let Err(e) = self.disk.delete_file(target) {
                tracing::error!("Failed to properly rollback the file copy [{source}] to [{target}], file may be left in target path: {e}");
            }
        }
    }

    fn try_copy_file_verified(
        &self,
        source: &str,
        target: &str,
        original_size: u64,
    ) -> DiskResult<()> {
        let result = self
            .disk
            .copy_file(source, target, false)
            .and_then(|()| self.verify_file(target, original_size, "copy"));

        if result.is_err() {
            self.rollback_copy(source, target);
        }
        result
    }

    fn try_move_file_verified(
        &self,
        source: &str,
        target: &str,
        original_size: u64,
    ) -> DiskResult<()> {
        let result = self
            .disk
            .move_file(source, target, false)
            .and_then(|()| self.verify_file(target, original_size, "move"));

        if let Err(e) = &result {
            if !matches!(e, DiskError::FileAlreadyExists(_)) {
                self.rollback_partial_move(source, target);
            }
        }
        result
    }

    fn verify_file(
        &self,
        target: &str,
        original_size: u64,
        action: &'static str,
    ) -> DiskResult<()> {
        let target_size = self.disk.get_file_size(target)?;
        if target_size == original_size {
            return Ok(());
        }

        tracing::debug!("File {action} incomplete, waiting in case filesystem is not synchronized. [{target}] was {target_size} bytes long instead of the expected {original_size}.");
        self.wait_for_io();

        let target_size = self.disk.get_file_size(target)?;
        if target_size == original_size {
            return Ok(());
        }

        Err(DiskError::TransferIncomplete {
            action,
            path: target.to_string(),
            actual: target_size,
            expected: original_size,
        })
    }

    fn compare_files(&self, source: &str, target: &str) -> DiskResult<bool> {
        if !self.disk.file_exists(source) || !self.disk.file_exists(target) {
            return Ok(false);
        }

        if self.disk.get_file_size(source)? != self.disk.get_file_size(target)? {
            return Ok(false);
        }

        let mut source_stream = self.disk.open_read_stream(source)?;
        let mut target_stream = self.disk.open_read_stream(target)?;
        let mut source_buffer = vec![0u8; 64 * 1024];
        let mut target_buffer = vec![0u8; 64 * 1024];

        loop {
            let source_len = read_full(&mut *source_stream, &mut source_buffer)
                .map_err(|e| DiskError::io(format!("read {source}"), e))?;
            let target_len = read_full(&mut *target_stream, &mut target_buffer)
                .map_err(|e| DiskError::io(format!("read {target}"), e))?;

            if source_len != target_len {
                return Ok(false);
            }
            if source_len == 0 {
                return Ok(true);
            }
            if source_buffer[..source_len] != target_buffer[..target_len] {
                return Ok(false);
            }
        }
    }
}

/// Reads until the buffer is full or the stream ends.
fn read_full(stream: &mut dyn Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buffer.len() {
        match stream.read(&mut buffer[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

fn ensure_valid(path: &str) -> DiskResult<()> {
    if is_path_valid(path, PathValidation::CurrentOs) {
        Ok(())
    } else {
        Err(DiskError::InvalidPath(path.to_string()))
    }
}

fn should_ignore_folder(folder: &FileSystemEntry) -> bool {
    if folder.name.starts_with(".nfs") {
        tracing::trace!("Ignoring folder {}", folder.full_path);
        return true;
    }
    false
}

fn should_ignore_file(file: &FileSystemEntry) -> bool {
    if file.name.starts_with(".nfs") || file.name == "debug.log" || file.name.ends_with(".socket") {
        tracing::trace!("Ignoring file {}", file.full_path);
        return true;
    }
    false
}

impl FileTransfer for DiskTransferService {
    fn transfer_folder(
        &self,
        source: &str,
        target: &str,
        mode: TransferMode,
    ) -> DiskResult<TransferMode> {
        ensure_valid(source)?;
        ensure_valid(target)?;

        let source = self.resolve_real_parent_path(source);
        let target = self.resolve_real_parent_path(target);

        tracing::debug!("{mode} Directory [{source}] > [{target}]");

        if source == target {
            return Err(DiskError::SameSourceAndDestination(source));
        }

        if mode == TransferMode::MOVE
            && path_equals_with(&source, &target, true)
            && self.disk.folder_exists(&target)
        {
            // Move the folder out of the way to allow case-only renames.
            let temp_path = format!("{source}.backup~");
            tracing::trace!("Rename Intermediate Directory [{source}] > [{temp_path}]");
            self.disk.move_folder(&source, &temp_path)?;

            if !self.disk.folder_exists(&target) {
                tracing::trace!("Rename Intermediate Directory [{temp_path}] > [{target}]");
                tracing::debug!("Rename Directory [{source}] > [{target}]");
                self.disk.move_folder(&temp_path, &target)?;
                return Ok(mode);
            }

            // Two separate folders: revert and let the recursion handle it.
            tracing::trace!("Rename Intermediate Directory [{temp_path}] > [{source}]");
            self.disk.move_folder(&temp_path, &source)?;
        }

        if mode == TransferMode::MOVE && !self.disk.folder_exists(&target) {
            let source_mount = self.disk.get_mount(&source);
            let target_mount = self.disk.get_mount(&target);

            // Same mount: a simple rename.
            if let (Some(s), Some(t)) = (&source_mount, &target_mount) {
                if s.root_directory == t.root_directory {
                    tracing::debug!("Rename Directory [{source}] > [{target}]");
                    self.disk.move_folder(&source, &target)?;
                    return Ok(mode);
                }
            }
        }

        if !self.disk.folder_exists(&target) {
            self.disk.create_folder(&target)?;
            self.disk.copy_permissions(&source, &target);
        }

        let mut result = mode;

        for sub_dir in self.disk.get_directory_infos(&source)? {
            if should_ignore_folder(&sub_dir) {
                continue;
            }
            result &=
                self.transfer_folder(&sub_dir.full_path, &combine(&target, &sub_dir.name), mode)?;
        }

        for source_file in self.disk.get_file_infos(&source)? {
            if should_ignore_file(&source_file) {
                continue;
            }
            let dest_file = combine(&target, &source_file.name);
            result &= self.transfer_file(&source_file.full_path, &dest_file, mode, true)?;
        }

        if mode.contains(TransferMode::MOVE) {
            let total_size: u64 = self
                .disk
                .get_file_infos(&source)?
                .iter()
                .map(|f| f.length)
                .sum();

            if total_size > MAX_LEFTOVER_BYTES {
                return Err(DiskError::LargeFilesRemain(source));
            }

            self.disk.delete_folder(&source, true)?;
        }

        Ok(result)
    }

    fn transfer_file(
        &self,
        source: &str,
        target: &str,
        mode: TransferMode,
        overwrite: bool,
    ) -> DiskResult<TransferMode> {
        ensure_valid(source)?;
        ensure_valid(target)?;

        let source = self.resolve_real_parent_path(source);
        let target = self.resolve_real_parent_path(target);
        let (source, target) = (source.as_str(), target.as_str());

        tracing::debug!("{mode} [{source}] > [{target}]");

        let original_size = self.disk.get_file_size(source)?;

        if source == target {
            return Err(DiskError::SameSourceAndDestination(source.to_string()));
        }

        if path_equals_with(source, target, true) {
            if mode.contains(TransferMode::HARD_LINK) || mode.contains(TransferMode::COPY) {
                return Err(DiskError::SameSourceAndDestination(source.to_string()));
            }

            if mode.contains(TransferMode::MOVE) {
                let temp_path = format!("{source}.backup~");

                self.disk.move_file(source, &temp_path, true)?;

                let result = self
                    .clear_target_path(target, overwrite)
                    .and_then(|()| self.disk.move_file(&temp_path, target, false));

                return match result {
                    Ok(()) => Ok(TransferMode::MOVE),
                    Err(e) => {
                        self.rollback_move(source, &temp_path);
                        Err(e)
                    }
                };
            }

            return Ok(TransferMode::NONE);
        }

        if get_parent_path(source) == get_parent_path(target) && mode.contains(TransferMode::MOVE) {
            self.try_move_file_verified(source, target, original_size)?;
            return Ok(TransferMode::MOVE);
        }

        if is_parent_path(source, target) {
            return Err(DiskError::DestinationIsChildOfSource {
                source_path: source.to_string(),
                target_path: target.to_string(),
            });
        }

        self.clear_target_path(target, overwrite)?;

        if mode.contains(TransferMode::HARD_LINK) {
            if self.disk.try_create_hard_link(source, target) {
                return Ok(TransferMode::HARD_LINK);
            }

            if mode.contains(TransferMode::COPY) {
                tracing::warn!(
                    "Hardlinking from '{source}' to '{target}' failed, fallback to copy."
                );
            } else {
                return Err(DiskError::HardLinkFailed {
                    source_path: source.to_string(),
                    target_path: target.to_string(),
                });
            }
        }

        // Adjust the transfer mode depending on the filesystems.
        let source_mount = self.disk.get_mount(source);
        let target_mount = self.disk.get_mount(target);

        let is_same_mount = matches!(
            (&source_mount, &target_mount),
            (Some(s), Some(t)) if s.root_directory == t.root_directory
        );
        let is_cifs = target_mount
            .as_ref()
            .is_some_and(|m| m.drive_format == "cifs");

        if mode.contains(TransferMode::COPY) {
            self.try_copy_file_verified(source, target, original_size)?;
            return Ok(TransferMode::COPY);
        }

        if mode.contains(TransferMode::MOVE) {
            if is_cifs && !is_same_mount {
                tracing::trace!("On cifs mount. Starting verified copy [{source}] to [{target}].");
                self.try_copy_file_verified(source, target, original_size)?;
                tracing::trace!("Copy successful, deleting source [{source}].");
                self.disk.delete_file(source)?;
                return Ok(TransferMode::MOVE);
            }

            self.try_move_file_verified(source, target, original_size)?;
            return Ok(TransferMode::MOVE);
        }

        Ok(TransferMode::NONE)
    }

    fn mirror_folder(&self, source: &str, target: &str) -> DiskResult<usize> {
        ensure_valid(source)?;
        ensure_valid(target)?;

        let mut files_copied = 0;

        let source = self.resolve_real_parent_path(source);
        let target = self.resolve_real_parent_path(target);

        tracing::debug!("Mirror Folder [{source}] > [{target}]");

        if !self.disk.folder_exists(&target) {
            self.disk.create_folder(&target)?;
        }

        let source_folders = self.disk.get_directory_infos(&source)?;
        let target_folders = self.disk.get_directory_infos(&target)?;

        for sub_dir in target_folders
            .iter()
            .filter(|t| !source_folders.iter().any(|s| s.name == t.name))
        {
            if should_ignore_folder(sub_dir) {
                continue;
            }
            self.disk.delete_folder(&sub_dir.full_path, true)?;
        }

        for sub_dir in &source_folders {
            if should_ignore_folder(sub_dir) {
                continue;
            }
            files_copied +=
                self.mirror_folder(&sub_dir.full_path, &combine(&target, &sub_dir.name))?;
        }

        let source_files = self.disk.get_file_infos(&source)?;
        let target_files = self.disk.get_file_infos(&target)?;

        for target_file in target_files
            .iter()
            .filter(|t| !source_files.iter().any(|s| s.name == t.name))
        {
            if should_ignore_file(target_file) {
                continue;
            }
            self.disk.delete_file(&target_file.full_path)?;
        }

        for source_file in &source_files {
            if should_ignore_file(source_file) {
                continue;
            }

            let target_file = combine(&target, &source_file.name);

            if self.compare_files(&source_file.full_path, &target_file)? {
                continue;
            }

            self.transfer_file(
                &source_file.full_path,
                &target_file,
                TransferMode::COPY,
                true,
            )?;
            files_copied += 1;
        }

        Ok(files_copied)
    }
}
