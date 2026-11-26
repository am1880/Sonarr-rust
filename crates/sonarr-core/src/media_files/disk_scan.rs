//! File discovery and filtering from upstream `MediaFiles/DiskScanService.cs`
//! (`GetVideoFiles`, `GetNonVideoFiles`, `FilterPaths`,
//! `FilteredSubFolderMatches`). The scan itself (root-folder checks, import
//! decisions, events) needs the database layer and lives elsewhere.

use std::sync::LazyLock;

use regex::Regex;

use crate::disk::path_ext::{get_file_name, get_relative_path};
use crate::disk::{DiskProvider, DiskResult};

use super::extensions::is_video_file;

fn regex(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static EXCLUDED_EXTRAS_SUB_FOLDER_REGEX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(
        r"(?i)(?:\\|/|^)(?:extras|extrafanart|behind the scenes|deleted scenes|featurettes|interviews|other|scenes|samples|shorts|trailers|theme[-_. ]music|backdrops)(?:\\|/)",
    )
});

static EXCLUDED_SUB_FOLDERS_REGEX: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)(?:\\|/|^)(?:@eadir|\.@__thumb|plex versions|\.[^\\/]+)(?:\\|/)"));

static EXCLUDED_EXTRA_FILES_REGEX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(
        r"(?i)(-(trailer|other|behindthescenes|deleted|featurette|interview|scene|short)\.[^.]+$)",
    )
});

static EXCLUDED_FILES_REGEX: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)^\.(_|unmanic|DS_Store$)|^Thumbs\.db$"));

fn is_match(re: &LazyLock<Option<Regex>>, text: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(text))
}

/// Upstream `GetVideoFiles`: files under `path` with a video extension.
pub fn get_video_files(
    disk: &dyn DiskProvider,
    path: &str,
    all_directories: bool,
) -> DiskResult<Vec<String>> {
    tracing::debug!("Scanning '{path}' for video files");
    let files = disk.get_files(path, all_directories)?;
    let total = files.len();
    let videos = select_video_files(files);
    tracing::trace!("{total} files were found in {path}");
    tracing::debug!("{} video files were found in {path}", videos.len());
    Ok(videos)
}

/// Upstream `GetNonVideoFiles`: files under `path` without a video
/// extension.
pub fn get_non_video_files(
    disk: &dyn DiskProvider,
    path: &str,
    all_directories: bool,
) -> DiskResult<Vec<String>> {
    tracing::debug!("Scanning '{path}' for non-video files");
    let files = disk.get_files(path, all_directories)?;
    let total = files.len();
    let others = select_non_video_files(files);
    tracing::trace!("{total} files were found in {path}");
    tracing::debug!("{} non-video files were found in {path}", others.len());
    Ok(others)
}

/// The video files among `files`.
pub fn select_video_files(files: impl IntoIterator<Item = String>) -> Vec<String> {
    files.into_iter().filter(|f| is_video_file(f)).collect()
}

/// The non-video files among `files`.
pub fn select_non_video_files(files: impl IntoIterator<Item = String>) -> Vec<String> {
    files.into_iter().filter(|f| !is_video_file(f)).collect()
}

fn relative_or_full(base_path: &str, path: &str) -> String {
    // Upstream throws for a path outside the base; match against the full
    // path instead of aborting the whole scan.
    get_relative_path(base_path, path).unwrap_or_else(|_| path.to_string())
}

/// Upstream `FilterPaths`: drops files in system / hidden subfolders
/// (`@eaDir`, `.@__thumb`, `Plex Versions`, any `.folder`), OS metadata
/// files (`._*`, `.DS_Store`, `Thumbs.db`, `.unmanic*`) and, with
/// `filter_extras`, files in extras folders or named like `*-trailer.ext`.
/// Folder rules apply to the path relative to `base_path` only, so a
/// series folder may itself be called e.g. `Extras` or `.hack`.
pub fn filter_paths<I, S>(base_path: &str, paths: I, filter_extras: bool) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    paths
        .into_iter()
        .map(Into::into)
        .filter(|path| {
            let relative = relative_or_full(base_path, path);
            let file_name = get_file_name(path);

            if is_match(&EXCLUDED_SUB_FOLDERS_REGEX, &relative)
                || is_match(&EXCLUDED_FILES_REGEX, file_name)
            {
                return false;
            }

            if filter_extras
                && (is_match(&EXCLUDED_EXTRAS_SUB_FOLDER_REGEX, &relative)
                    || is_match(&EXCLUDED_EXTRA_FILES_REGEX, file_name))
            {
                return false;
            }

            true
        })
        .collect()
}

/// Upstream `FilteredSubFolderMatches`: which exclusion patterns match a
/// subfolder (used to explain skipped files).
pub fn filtered_sub_folder_matches(subfolder: &str) -> Vec<String> {
    let mut matches = Vec::new();
    for re in [
        &EXCLUDED_SUB_FOLDERS_REGEX,
        &EXCLUDED_EXTRAS_SUB_FOLDER_REGEX,
        &EXCLUDED_EXTRA_FILES_REGEX,
    ] {
        if let Some(re) = re.as_ref() {
            matches.extend(re.find_iter(subfolder).map(|m| m.as_str().to_string()));
        }
    }
    matches
}
