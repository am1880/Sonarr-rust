//! Shared test helpers: an emulated in-memory [`DiskProvider`] (standing in
//! for upstream's Moq `IDiskProvider` setups) and path helpers.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use sonarr_core::disk::{DiskError, DiskProvider, DiskResult, FileSystemEntry, Mount};

/// Upstream test helper `AsOsAgnostic`: `C:\a\b` -> `/C/a/b` on Unix.
pub fn os_agnostic(path: &str) -> String {
    let mut path = path.to_string();
    if path.len() > 2 && path.as_bytes()[1] == b':' {
        path = format!("/{}", path.replace(':', ""));
    }
    path.replace('\\', "/")
}

pub type Hook = Box<dyn FnMut(&mut FakeState) -> DiskResult<()> + Send>;

/// State of the emulated disk.
#[derive(Default)]
pub struct FakeState {
    pub files: HashMap<String, u64>,
    pub folders: HashSet<String>,
    /// Mounts matched by prefix (like upstream's `StartsWith` setups).
    pub mounts: Vec<Mount>,
    pub hardlink_succeeds: bool,
    pub calls: Vec<String>,
    pub last_write: HashMap<String, DateTime<Utc>>,
    /// Fixed results for `get_directories(path)`.
    pub directories: HashMap<String, Vec<String>>,
    /// Fixed results for `get_files(path, recursive)`.
    pub file_listings: HashMap<(String, bool), Vec<String>>,
}

impl FakeState {
    /// Upstream `WithExistingFile(path, exists, size)`.
    pub fn with_file(&mut self, path: &str, exists: bool, size: u64) {
        if exists {
            if let Some(parent) = parent_of(path) {
                self.with_folder(&parent, true);
            }
            self.files.insert(path.to_string(), size);
        } else {
            self.files.remove(path);
        }
    }

    /// Upstream `WithExistingFolder(path, exists)`.
    pub fn with_folder(&mut self, path: &str, exists: bool) {
        if exists {
            if let Some(parent) = parent_of(path) {
                self.with_folder(&parent, true);
            }
            self.folders.insert(path.to_string());
        } else {
            self.folders.remove(path);
        }
    }
}

fn parent_of(path: &str) -> Option<String> {
    let idx = path.rfind('/')?;
    if idx == 0 {
        if path.len() > 1 {
            return Some("/".to_string());
        }
        return None;
    }
    Some(path[..idx].to_string())
}

/// The emulated disk (upstream `WithEmulatedDiskProvider`).
#[derive(Default)]
pub struct FakeDisk {
    state: Mutex<FakeState>,
    hooks: Mutex<HashMap<String, Hook>>,
}

impl FakeDisk {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// Replaces the default behaviour of one exact call, e.g.
    /// `"move_file(/a, /b, false)"`.
    pub fn on(
        &self,
        call: &str,
        hook: impl FnMut(&mut FakeState) -> DiskResult<()> + Send + 'static,
    ) {
        let mut hooks = match self.hooks.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        hooks.insert(call.to_string(), Box::new(hook));
    }

    /// How many times `call` was made.
    pub fn count(&self, call: &str) -> usize {
        self.state().calls.iter().filter(|c| *c == call).count()
    }

    /// How many calls start with `prefix`.
    pub fn count_prefix(&self, prefix: &str) -> usize {
        self.state()
            .calls
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    }

    fn record(&self, call: String) -> Option<DiskResult<()>> {
        self.state().calls.push(call.clone());
        let mut hooks = match self.hooks.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let hook = hooks.get_mut(&call)?;
        let mut state = self.state();
        Some(hook(&mut state))
    }
}

pub fn io_error(message: &str) -> DiskError {
    DiskError::io(
        message.to_string(),
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, message.to_string()),
    )
}

impl DiskProvider for FakeDisk {
    fn folder_exists(&self, path: &str) -> bool {
        self.state().calls.push(format!("folder_exists({path})"));
        self.state().folders.contains(path)
    }

    fn file_exists(&self, path: &str) -> bool {
        self.state().calls.push(format!("file_exists({path})"));
        self.state().files.contains_key(path)
    }

    fn folder_writable(&self, _path: &str) -> bool {
        true
    }

    fn folder_empty(&self, path: &str) -> DiskResult<bool> {
        let state = self.state();
        Ok(!state
            .files
            .keys()
            .any(|f| f.starts_with(&format!("{path}/"))))
    }

    fn get_directories(&self, path: &str) -> DiskResult<Vec<String>> {
        self.state().calls.push(format!("get_directories({path})"));
        Ok(self
            .state()
            .directories
            .get(path)
            .cloned()
            .unwrap_or_default())
    }

    fn get_files(&self, path: &str, recursive: bool) -> DiskResult<Vec<String>> {
        self.state()
            .calls
            .push(format!("get_files({path}, {recursive})"));
        Ok(self
            .state()
            .file_listings
            .get(&(path.to_string(), recursive))
            .cloned()
            .unwrap_or_default())
    }

    fn get_directory_infos(&self, _path: &str) -> DiskResult<Vec<FileSystemEntry>> {
        Ok(Vec::new())
    }

    fn get_file_infos(&self, _path: &str) -> DiskResult<Vec<FileSystemEntry>> {
        Ok(Vec::new())
    }

    fn get_folder_size(&self, _path: &str) -> DiskResult<u64> {
        Ok(0)
    }

    fn get_file_size(&self, path: &str) -> DiskResult<u64> {
        self.state().calls.push(format!("get_file_size({path})"));
        self.state()
            .files
            .get(path)
            .copied()
            .ok_or_else(|| DiskError::NotFound(format!("File doesn't exist: {path}")))
    }

    fn create_folder(&self, path: &str) -> DiskResult<()> {
        if let Some(r) = self.record(format!("create_folder({path})")) {
            return r;
        }
        self.state().with_folder(path, true);
        Ok(())
    }

    fn delete_file(&self, path: &str) -> DiskResult<()> {
        if let Some(r) = self.record(format!("delete_file({path})")) {
            return r;
        }
        self.state().with_file(path, false, 0);
        Ok(())
    }

    fn delete_folder(&self, path: &str, recursive: bool) -> DiskResult<()> {
        if let Some(r) = self.record(format!("delete_folder({path}, {recursive})")) {
            return r;
        }
        self.state().with_folder(path, false);
        Ok(())
    }

    fn empty_folder(&self, path: &str) -> DiskResult<()> {
        self.record(format!("empty_folder({path})"))
            .unwrap_or(Ok(()))
    }

    fn remove_empty_subfolders(&self, path: &str) -> DiskResult<()> {
        self.record(format!("remove_empty_subfolders({path})"))
            .unwrap_or(Ok(()))
    }

    fn copy_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()> {
        if let Some(r) = self.record(format!("copy_file({source}, {destination}, {overwrite})")) {
            return r;
        }
        let mut state = self.state();
        let size = state.files.get(source).copied().unwrap_or(1000);
        state.with_file(destination, true, size);
        Ok(())
    }

    fn move_file(&self, source: &str, destination: &str, overwrite: bool) -> DiskResult<()> {
        if let Some(r) = self.record(format!("move_file({source}, {destination}, {overwrite})")) {
            return r;
        }
        let mut state = self.state();
        let size = state.files.get(source).copied().unwrap_or(1000);
        state.with_file(source, false, 0);
        state.with_file(destination, true, size);
        Ok(())
    }

    fn move_folder(&self, source: &str, destination: &str) -> DiskResult<()> {
        if let Some(r) = self.record(format!("move_folder({source}, {destination})")) {
            return r;
        }
        let mut state = self.state();
        state.with_folder(source, false);
        state.with_folder(destination, true);
        Ok(())
    }

    fn try_rename_file(&self, _source: &str, _destination: &str) -> bool {
        false
    }

    fn try_create_hard_link(&self, source: &str, destination: &str) -> bool {
        self.state()
            .calls
            .push(format!("try_create_hard_link({source}, {destination})"));
        let mut state = self.state();
        if state.hardlink_succeeds {
            state.with_file(destination, true, 1000);
            true
        } else {
            false
        }
    }

    fn try_create_ref_link(&self, _source: &str, _destination: &str) -> bool {
        false
    }

    fn read_all_text(&self, path: &str) -> DiskResult<String> {
        Err(DiskError::NotFound(path.to_string()))
    }

    fn write_all_text(&self, path: &str, _contents: &str) -> DiskResult<()> {
        self.state().with_file(path, true, 0);
        Ok(())
    }

    fn open_read_stream(&self, path: &str) -> DiskResult<Box<dyn Read + Send>> {
        Err(DiskError::NotFound(path.to_string()))
    }

    fn folder_get_last_write(&self, path: &str) -> DiskResult<DateTime<Utc>> {
        self.file_get_last_write(path)
    }

    fn file_get_last_write(&self, path: &str) -> DiskResult<DateTime<Utc>> {
        self.state()
            .calls
            .push(format!("file_get_last_write({path})"));
        let state = self.state();
        state
            .last_write
            .get(path)
            .or_else(|| state.last_write.get("*"))
            .copied()
            .ok_or_else(|| DiskError::NotFound(path.to_string()))
    }

    fn folder_set_last_write_time(&self, path: &str, time: DateTime<Utc>) -> DiskResult<()> {
        self.record(format!("folder_set_last_write_time({path})"))
            .unwrap_or(Ok(()))?;
        self.state().last_write.insert(path.to_string(), time);
        Ok(())
    }

    fn file_set_last_write_time(&self, path: &str, time: DateTime<Utc>) -> DiskResult<()> {
        self.record(format!("file_set_last_write_time({path})"))
            .unwrap_or(Ok(()))?;
        self.state().last_write.insert(path.to_string(), time);
        Ok(())
    }

    fn is_file_locked(&self, _path: &str) -> bool {
        false
    }

    fn get_parent_folder(&self, path: &str) -> Option<String> {
        parent_of(path)
    }

    fn get_mounts(&self) -> Vec<Mount> {
        self.state().mounts.clone()
    }

    fn get_mount(&self, path: &str) -> Option<Mount> {
        self.state()
            .mounts
            .iter()
            .filter(|m| path.starts_with(&m.root_directory))
            .max_by_key(|m| m.root_directory.len())
            .cloned()
    }

    fn get_available_space(&self, _path: &str) -> Option<u64> {
        None
    }

    fn get_total_size(&self, _path: &str) -> Option<u64> {
        None
    }

    fn set_permissions(&self, path: &str, mask: &str, _group: Option<&str>) -> DiskResult<()> {
        self.record(format!("set_permissions({path}, {mask})"))
            .unwrap_or(Ok(()))
    }

    fn set_file_permissions(&self, path: &str, mask: &str, _group: Option<&str>) -> DiskResult<()> {
        self.record(format!("set_file_permissions({path}, {mask})"))
            .unwrap_or(Ok(()))
    }

    fn copy_permissions(&self, source: &str, target: &str) {
        self.state()
            .calls
            .push(format!("copy_permissions({source}, {target})"));
    }
}
