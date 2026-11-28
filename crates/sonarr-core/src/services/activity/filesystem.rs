//! File-system browsing (upstream `NzbDrone.Common/Disk/FileSystemLookupService.cs`
//! and the `type` / `mediafiles` actions of `FileSystemController`).
//! Runs on the blocking pool.

use std::path::Path;

use chrono::{DateTime, Utc};

use super::error::{ActivityError, ActivityResult};
use crate::disk::{DiskProvider, LocalDiskProvider};

/// `FileSystemEntityType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSystemEntityType {
    Parent,
    Drive,
    Folder,
    File,
}

impl FileSystemEntityType {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Parent => "parent",
            Self::Drive => "drive",
            Self::Folder => "folder",
            Self::File => "file",
        }
    }
}

/// `FileSystemModel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSystemModel {
    pub kind: FileSystemEntityType,
    pub name: String,
    pub path: String,
    pub extension: Option<String>,
    pub size: i64,
    pub last_modified: Option<DateTime<Utc>>,
}

/// `FileSystemResult`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileSystemResult {
    pub parent: Option<String>,
    pub directories: Vec<FileSystemModel>,
    pub files: Vec<FileSystemModel>,
}

/// Folders upstream hides (Windows, macOS, QNAP, Synology system folders).
const HIDDEN: &[&str] = &[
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
    ".fseventd",
    ".spotlight",
    ".trashes",
    ".vol",
    "cachedmessages",
    "caches",
    "trash",
    ".@__thumb",
    "@eadir",
    "#recycle",
];

fn with_slash(mut p: String) -> String {
    if !p.ends_with('/') {
        p.push('/');
    }
    p
}

/// `GetParent`: `new DirectoryInfo(path).Parent` with a trailing slash;
/// `None` for `/`.
fn parent_of(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match Path::new(trimmed).parent() {
        Some(p) => Some(with_slash(p.to_string_lossy().into_owned())),
        None => Some(String::new()),
    }
}

fn lookup_blocking(query: &str, include_files: bool, allow_no_slash: bool) -> FileSystemResult {
    let disk = LocalDiskProvider::new();
    let query = if query.trim().is_empty() { "/" } else { query };
    if allow_no_slash && query.starts_with('/') && disk.folder_exists(query) {
        return result_for(&disk, query, include_files);
    }
    match query.rfind('/') {
        Some(i) => result_for(&disk, &query[..=i], include_files),
        None => FileSystemResult::default(),
    }
}

fn result_for(disk: &LocalDiskProvider, path: &str, include_files: bool) -> FileSystemResult {
    let parent = parent_of(path);
    let mut directories = match disk.get_directory_infos(path) {
        Ok(d) => d,
        Err(_) => {
            return FileSystemResult {
                parent,
                ..Default::default()
            }
        }
    };
    directories.sort_by(|a, b| a.name.cmp(&b.name));
    let directories = directories
        .into_iter()
        .filter(|d| !HIDDEN.contains(&d.name.to_lowercase().as_str()))
        .map(|d| FileSystemModel {
            kind: FileSystemEntityType::Folder,
            name: d.name,
            path: with_slash(d.full_path),
            extension: None,
            size: 0,
            last_modified: d.last_write_time,
        })
        .collect();
    let mut files = Vec::new();
    if include_files {
        if let Ok(mut infos) = disk.get_file_infos(path) {
            infos.sort_by(|a, b| a.name.cmp(&b.name));
            files = infos
                .into_iter()
                .map(|f| FileSystemModel {
                    kind: FileSystemEntityType::File,
                    extension: Some(dotnet_extension(&f.name).to_owned()),
                    name: f.name,
                    path: f.full_path,
                    size: i64::try_from(f.length).unwrap_or(i64::MAX),
                    last_modified: f.last_write_time,
                })
                .collect();
        }
    }
    FileSystemResult {
        parent,
        directories,
        files,
    }
}

/// `LookupContents(query, includeFiles, allowFoldersWithoutTrailingSlashes)`.
pub async fn lookup_contents(
    query: &str,
    include_files: bool,
    allow_folders_without_trailing_slashes: bool,
) -> ActivityResult<FileSystemResult> {
    let query = query.to_string();
    tokio::task::spawn_blocking(move || {
        lookup_blocking(
            &query,
            include_files,
            allow_folders_without_trailing_slashes,
        )
    })
    .await
    .map_err(|e| ActivityError::Io(e.to_string()))
}

/// `GET /filesystem/type`: `"file"` when a file exists there, else
/// `"folder"` (even when nothing exists).
pub async fn entity_type(path: &str) -> &'static str {
    match tokio::fs::metadata(path).await {
        Ok(m) if m.is_file() => "file",
        _ => "folder",
    }
}

/// A video file under a folder (`GET /filesystem/mediafiles`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFile {
    pub path: String,
    pub relative_path: String,
    pub name: String,
}

/// `DiskScanService.GetVideoFiles(path)` (recursive), with paths relative
/// to `folder`; empty when the folder does not exist.
pub async fn media_files(folder: &str) -> ActivityResult<Vec<MediaFile>> {
    let folder = folder.to_string();
    tokio::task::spawn_blocking(move || {
        let disk = LocalDiskProvider::new();
        if !disk.folder_exists(&folder) {
            return Vec::new();
        }
        let files = disk.get_files(&folder, true).unwrap_or_default();
        let base = folder.trim_end_matches('/');
        files
            .into_iter()
            .filter(|f| crate::media_files::extensions::is_video_file(f))
            .map(|f| MediaFile {
                relative_path: f
                    .strip_prefix(base)
                    .map(|r| r.trim_start_matches('/').to_string())
                    .unwrap_or_else(|| f.clone()),
                name: Path::new(&f)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: f,
            })
            .collect()
    })
    .await
    .map_err(|e| ActivityError::Io(e.to_string()))
}

/// .NET `Path.GetExtension` of a file name: from the last dot, `""`
/// when there is none or it ends the name (`.bashrc` keeps its dot).
fn dotnet_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => &name[i..],
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real Sonarr 4.0.20 writes `"extension": ""` for a file without one.
    #[test]
    fn extensions_like_dotnet() {
        assert_eq!(dotnet_extension("a.mkv"), ".mkv");
        assert_eq!(dotnet_extension("a.b.srt"), ".srt");
        assert_eq!(dotnet_extension("Makefile"), "");
        assert_eq!(dotnet_extension("trailing."), "");
        assert_eq!(dotnet_extension(".bashrc"), ".bashrc");
    }

    #[test]
    fn parents() {
        assert_eq!(parent_of("/"), None);
        assert_eq!(parent_of("/tmp/"), Some("/".into()));
        assert_eq!(parent_of("/tmp/a/"), Some("/tmp/".into()));
    }
}
