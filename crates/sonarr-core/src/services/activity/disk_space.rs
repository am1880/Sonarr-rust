//! Free space (upstream `DiskSpace/DiskSpaceService.cs`): the mounts of
//! the series' root folders first, then the other fixed disks (and the app
//! data folder's mount).

use std::sync::OnceLock;

use regex::Regex;
use sonarr_db::repositories::media::SeriesRepository;
use sonarr_db::repositories::profiles::{Repository, RootFolderRow};

use super::error::{ActivityError, ActivityResult};
use crate::app::AppContext;
use crate::disk::{DiskProvider, DriveType, LocalDiskProvider};

/// `DiskSpace`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSpace {
    pub path: String,
    pub label: Option<String>,
    pub free_space: i64,
    pub total_space: i64,
}

fn special_drive() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^/var/lib/(docker|rancher|kubelet)(/|$)|^/(boot|etc)(/|$)|/docker(/var)?/aufs(/|$)",
        )
        .ok()
    })
    .as_ref()
}

/// `RootFolderService.GetBestRootFolderPath`: the longest root folder that
/// contains `path`, else the path's parent.
fn best_root_folder(roots: &[String], path: &str) -> String {
    roots
        .iter()
        .filter(|r| {
            let r = r.trim_end_matches('/');
            path == r || path.starts_with(&format!("{r}/"))
        })
        .max_by_key(|r| r.len())
        .cloned()
        .unwrap_or_else(|| {
            std::path::Path::new(path)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string())
        })
}

/// `GetFreeSpace`.
pub async fn free_space(ctx: &AppContext) -> ActivityResult<Vec<DiskSpace>> {
    let series_paths: Vec<String> = SeriesRepository::new(ctx.main_db().pool())
        .all_series_paths()
        .await?
        .into_values()
        .collect();
    let roots: Vec<String> = Repository::<RootFolderRow>::new(ctx.main_db().pool())
        .all()
        .await?
        .into_iter()
        .map(|r| r.path)
        .collect();
    let app_data = ctx.app_data().to_string_lossy().into_owned();

    tokio::task::spawn_blocking(move || {
        let disk = LocalDiskProvider::new();
        let mounts = disk.get_mounts();
        let mount_root = |path: &str| -> String {
            crate::disk::mount::find_mount(&mounts, path)
                .map(|m| m.root_directory.clone())
                .unwrap_or_else(|| "/".to_string())
        };

        let mut important: Vec<String> = Vec::new();
        let mut candidates: Vec<String> = series_paths
            .iter()
            .filter(|p| p.starts_with('/'))
            .map(|p| best_root_folder(&roots, p))
            .collect();
        candidates.extend(roots.iter().cloned());
        candidates.push(app_data);
        for folder in candidates {
            if !disk.folder_exists(&folder) {
                continue;
            }
            let root = mount_root(&folder);
            if !important.contains(&root) {
                important.push(root);
            }
        }

        let mut optional: Vec<String> = Vec::new();
        for m in &mounts {
            if m.drive_type != DriveType::Fixed {
                continue;
            }
            if special_drive().is_some_and(|re| re.is_match(&m.root_directory)) {
                continue;
            }
            if !important.contains(&m.root_directory) && !optional.contains(&m.root_directory) {
                optional.push(m.root_directory.clone());
            }
        }

        important
            .into_iter()
            .chain(optional)
            .filter_map(|path| {
                let free = disk.get_available_space(&path)?;
                let total = disk.get_total_size(&path)?;
                let label = crate::disk::mount::find_mount(&mounts, &path)
                    .and_then(|m| m.volume_label.clone())
                    .filter(|l| !l.trim().is_empty());
                Some(DiskSpace {
                    path,
                    label,
                    free_space: i64::try_from(free).unwrap_or(i64::MAX),
                    total_space: i64::try_from(total).unwrap_or(i64::MAX),
                })
            })
            .collect()
    })
    .await
    .map_err(|e| ActivityError::Io(e.to_string()))
}
