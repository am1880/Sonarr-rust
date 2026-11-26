//! Upstream `RootFolders/RootFolderService.cs` and the path validators the
//! root folder API chains (`RootFolderValidator`, `PathExistsValidator`,
//! `SystemFolderValidator`, `FolderWritableValidator`, ...).

use std::collections::BTreeMap;
use std::time::Duration;

use sonarr_db::repositories::profiles::{RootFolderRepository, RootFolderRow};

use super::{naming, FieldFailure, SeriesError, SeriesResult};
use crate::app::AppContext;
use crate::disk::path_ext::{
    get_file_name, get_relative_path, is_parent_path, is_path_valid, path_equals, PathValidation,
};
use crate::disk::{DiskProvider, LocalDiskProvider};
use crate::ids::SeriesId;
use crate::tv::ports::SeriesStore;

use super::stores::DbSeriesStore;

/// Folder names never listed as unmapped (upstream `SpecialFolders`).
const SPECIAL_FOLDERS: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "recycler",
    "lost+found",
    ".appledb",
    ".appledesktop",
    ".appledouble",
    "@eadir",
    ".grab",
];

/// Upstream `UnmappedFolder`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnmappedFolder {
    pub name: String,
    pub path: String,
    pub relative_path: String,
}

/// Upstream `RootFolder` (only `Path` is stored).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RootFolder {
    pub id: i32,
    pub path: String,
    pub accessible: bool,
    pub is_empty: bool,
    pub free_space: Option<i64>,
    pub total_space: Option<i64>,
    pub unmapped_folders: Vec<UnmappedFolder>,
}

impl RootFolder {
    fn from_row(row: RootFolderRow) -> Self {
        Self {
            id: row.id,
            path: row.path,
            ..Default::default()
        }
    }
}

/// Disk details of a root folder (`GetDetails`).
#[derive(Debug, Clone, Default)]
struct Details {
    accessible: bool,
    is_empty: bool,
    free_space: Option<i64>,
    total_space: Option<i64>,
    unmapped: Vec<UnmappedFolder>,
}

fn to_i64(v: Option<u64>) -> Option<i64> {
    v.and_then(|n| i64::try_from(n).ok())
}

/// Upstream `GetUnmappedFolders` (blocking).
fn unmapped_folders(
    disk: &LocalDiskProvider,
    path: &str,
    series_paths: &[String],
    sub_folder_depth: usize,
) -> Vec<UnmappedFolder> {
    if !disk.folder_exists(path) {
        return Vec::new();
    }
    let mut candidates = disk.get_directories(path).unwrap_or_default();
    for _ in 0..sub_folder_depth {
        candidates = candidates
            .iter()
            .flat_map(|c| disk.get_directories(c).unwrap_or_default())
            .collect();
    }

    let mut results: Vec<UnmappedFolder> = candidates
        .into_iter()
        .filter(|c| !series_paths.iter().any(|s| path_equals(s, c)))
        .map(|c| UnmappedFolder {
            name: get_file_name(&c).to_string(),
            relative_path: get_relative_path(path, &c).unwrap_or_else(|_| c.clone()),
            path: c,
        })
        .filter(|u| !SPECIAL_FOLDERS.contains(&u.name.to_lowercase().as_str()))
        .collect();
    results.sort_by_key(|u| u.name.to_lowercase());
    results
}

fn details(path: &str, series_paths: &[String], depth: usize) -> Details {
    let disk = LocalDiskProvider::new();
    if !disk.folder_exists(path) {
        return Details::default();
    }
    Details {
        accessible: true,
        is_empty: disk.folder_empty(path).unwrap_or(false),
        free_space: to_i64(disk.get_available_space(path)),
        total_space: to_i64(disk.get_total_size(path)),
        unmapped: unmapped_folders(&disk, path, series_paths, depth),
    }
}

/// Upstream `SystemFolderValidator` for property `Path`.
pub fn system_folder_failure(path: &str) -> Option<FieldFailure> {
    for system in crate::disk::special_folders::system_folders() {
        let relationship = if path_equals(system, path) {
            "set to"
        } else if is_parent_path(system, path) {
            "child of"
        } else {
            continue;
        };
        return Some(
            FieldFailure::new(
                "Path",
                format!("Path '{path}' is {relationship} system folder {system}"),
            )
            .with_code("SystemFolderValidator")
            .with_value(path),
        );
    }
    None
}

/// Upstream `RootFolderService`.
pub struct RootFolderService {
    ctx: AppContext,
}

impl RootFolderService {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    fn repo(&self) -> RootFolderRepository {
        RootFolderRepository::new(self.ctx.main_db().pool())
    }

    /// `All()`: stored rows without disk details.
    pub async fn all(&self) -> SeriesResult<Vec<RootFolder>> {
        Ok(self
            .repo()
            .all()
            .await?
            .into_iter()
            .map(RootFolder::from_row)
            .collect())
    }

    async fn series_paths(&self) -> SeriesResult<Vec<String>> {
        Ok(DbSeriesStore::new(self.ctx.main_db().pool())
            .all_paths()
            .await?
            .into_iter()
            .map(|(_, p): (SeriesId, String)| p)
            .collect())
    }

    async fn sub_folder_depth(&self) -> SeriesResult<usize> {
        let config = naming::load_naming_config(self.ctx.main_db().pool()).await?;
        Ok(config.series_folder_format.matches('/').count())
    }

    /// `GetDetails`, with upstream's 5 second limit when `timeout` is set.
    async fn fill_details(
        &self,
        folder: &mut RootFolder,
        series_paths: &[String],
        depth: usize,
        timeout: bool,
    ) {
        if !is_path_valid(&folder.path, PathValidation::CurrentOs) {
            return;
        }
        let path = folder.path.clone();
        let paths = series_paths.to_vec();
        let task = tokio::task::spawn_blocking(move || details(&path, &paths, depth));
        let result = if timeout {
            match tokio::time::timeout(Duration::from_secs(5), task).await {
                Ok(r) => r.ok(),
                Err(_) => {
                    tracing::warn!("Timed out getting details for root folder {}", folder.path);
                    None
                }
            }
        } else {
            task.await.ok()
        };
        if let Some(d) = result {
            folder.accessible = d.accessible;
            folder.is_empty = d.is_empty;
            folder.free_space = d.free_space;
            folder.total_space = d.total_space;
            folder.unmapped_folders = d.unmapped;
        }
    }

    /// `AllWithUnmappedFolders()`.
    pub async fn all_with_unmapped_folders(&self) -> SeriesResult<Vec<RootFolder>> {
        let mut folders = self.all().await?;
        let series_paths = self.series_paths().await?;
        let depth = self.sub_folder_depth().await?;
        for folder in &mut folders {
            self.fill_details(folder, &series_paths, depth, true).await;
        }
        Ok(folders)
    }

    /// `Get(id, timeout)`.
    pub async fn get(&self, id: i32, timeout: bool) -> SeriesResult<RootFolder> {
        let row = self
            .repo()
            .find(id)
            .await?
            .ok_or(SeriesError::RootFolderNotFound(id))?;
        let mut folder = RootFolder::from_row(row);
        let series_paths = self.series_paths().await?;
        let depth = self.sub_folder_depth().await?;
        self.fill_details(&mut folder, &series_paths, depth, timeout)
            .await;
        Ok(folder)
    }

    /// The API validators for a new root folder path, first failure only
    /// (`CascadeMode.Stop`).
    pub async fn validate_new_path(&self, path: &str) -> SeriesResult<Option<FieldFailure>> {
        let fail = |message: String, code: &str| {
            Some(
                FieldFailure::new("Path", message)
                    .with_code(code)
                    .with_value(path),
            )
        };
        if !is_path_valid(path, PathValidation::CurrentOs) {
            return Ok(fail(format!("Invalid Path: '{path}'"), "PathValidator"));
        }
        let existing = self.all().await?;
        if existing.iter().any(|r| path_equals(&r.path, path)) {
            return Ok(fail(
                format!("Path '{path}' is already configured as a root folder"),
                "RootFolderValidator",
            ));
        }
        let app_data = self.ctx.app_data().to_string_lossy().to_string();
        if path_equals(&app_data, path) || is_parent_path(&app_data, path) {
            return Ok(fail(
                format!(
                    "Path '{path}' cannot be {} the start up folder",
                    if path_equals(&app_data, path) {
                        "set to"
                    } else {
                        "child of"
                    }
                ),
                "StartupFolderValidator",
            ));
        }
        let recycle_bin = self.recycle_bin().await?;
        if let Some(bin) = recycle_bin.filter(|b| !b.trim().is_empty()) {
            if path_equals(&bin, path) || is_parent_path(&bin, path) {
                return Ok(fail(
                    format!(
                        "Path '{path}' is {} configured recycle bin folder",
                        if path_equals(&bin, path) {
                            "set to"
                        } else {
                            "child of"
                        }
                    ),
                    "RecycleBinValidator",
                ));
            }
        }
        let p = path.to_string();
        let (exists, writable) = tokio::task::spawn_blocking(move || {
            let disk = LocalDiskProvider::new();
            let exists = disk.folder_exists(&p);
            (exists, exists && disk.folder_writable(&p))
        })
        .await
        .map_err(|e| SeriesError::Other(e.to_string()))?;
        if !exists {
            return Ok(fail(
                format!("Path '{path}' does not exist"),
                "PathExistsValidator",
            ));
        }
        if let Some(failure) = system_folder_failure(path) {
            return Ok(Some(failure));
        }
        if !writable {
            let user = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
            return Ok(fail(
                format!("Folder '{path}' is not writable by user '{user}'"),
                "FolderWritableValidator",
            ));
        }
        Ok(None)
    }

    async fn recycle_bin(&self) -> SeriesResult<Option<String>> {
        Ok(
            sonarr_db::repositories::profiles::ConfigRepository::new(self.ctx.main_db().pool())
                .get_value("recyclebin")
                .await?,
        )
    }

    /// `Add(rootFolder)` after validation; returns the folder with details.
    pub async fn add(&self, path: &str) -> SeriesResult<RootFolder> {
        if let Some(failure) = self.validate_new_path(path).await? {
            return Err(SeriesError::Validation(vec![failure]));
        }
        let row = self
            .repo()
            .insert(RootFolderRow {
                id: 0,
                path: path.to_string(),
            })
            .await?;
        let mut folder = RootFolder::from_row(row);
        let series_paths = self.series_paths().await?;
        let depth = self.sub_folder_depth().await?;
        self.fill_details(&mut folder, &series_paths, depth, true)
            .await;
        Ok(folder)
    }

    /// `Remove(id)`.
    pub async fn remove(&self, id: i32) -> SeriesResult<()> {
        self.repo().delete(id).await?;
        Ok(())
    }

    /// `GetBestRootFolderPath` for several paths at once.
    pub async fn best_root_folder_paths(
        &self,
        paths: &[String],
    ) -> SeriesResult<BTreeMap<String, Option<String>>> {
        let roots: Vec<String> = self.all().await?.into_iter().map(|r| r.path).collect();
        Ok(paths
            .iter()
            .map(|p| (p.clone(), super::stores::best_root_folder(&roots, p)))
            .collect())
    }
}
