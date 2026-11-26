//! Path helpers ported from upstream
//! `NzbDrone.Common/Extensions/PathExtensions.cs`.
//!
//! Paths are strings (they are stored as text in the database and come
//! from remote applications). On Linux, upstream runs these helpers with
//! .NET's Unix path rules; Windows-style paths seen from a Linux host
//! (drive letter or leading backslash) are normalised with Windows rules
//! instead, which is what upstream does when it runs on Windows and is the
//! only meaningful interpretation of such a path.

use unicode_normalization::UnicodeNormalization;

use super::error::{DiskError, DiskResult};
use super::os_path::OsPath;

/// `PathValidationType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathValidation {
    /// Valid on the OS this binary runs on.
    CurrentOs,
    /// Valid on Windows or on a Unix-like OS.
    AnyOs,
}

/// Whether paths on the current OS compare case-insensitively (upstream
/// `DiskProviderBase.PathStringComparison`).
pub const fn paths_case_insensitive() -> bool {
    cfg!(windows)
}

/// The directory separator of the current OS.
pub const DIRECTORY_SEPARATOR: char = std::path::MAIN_SEPARATOR;

/// Upstream `CleanFilePath`: trims trailing spaces, normalises the path to
/// a full path and strips trailing separators.
pub fn clean_file_path(path: &str) -> DiskResult<String> {
    let path = path.trim_end_matches(' ');

    if path.trim().is_empty() {
        return Err(DiskError::InvalidPath(
            "Path can not be null or empty".to_string(),
        ));
    }

    if !is_path_valid(path, PathValidation::AnyOs) {
        return Err(DiskError::InvalidPath(path.to_string()));
    }

    let path = path.trim();

    if is_windows_style(path) {
        let full = windows_full_path(path);

        // UNC
        if !full.contains('/') && full.starts_with(r"\\") {
            return Ok(full.trim_end_matches(['/', '\\']).to_string());
        }

        return Ok(full.trim_end_matches('/').trim_matches('\\').to_string());
    }

    let full = unix_full_path(path);
    Ok(full.trim_end_matches('/').trim_matches('\\').to_string())
}

/// Upstream `PathEquals` with the current OS's case sensitivity.
pub fn path_equals(first: &str, second: &str) -> bool {
    path_equals_with(first, second, paths_case_insensitive())
}

/// Upstream `PathEquals` with an explicit case sensitivity. Paths are
/// compared after Unicode NFC normalisation, first as given and then
/// cleaned with [`clean_file_path`]; paths that cannot be cleaned are not
/// equal (upstream throws).
pub fn path_equals_with(first: &str, second: &str, ignore_case: bool) -> bool {
    let first: String = first.nfc().collect();
    let second: String = second.nfc().collect();

    if str_eq(&first, &second, ignore_case) {
        return true;
    }

    match (clean_file_path(&first), clean_file_path(&second)) {
        (Ok(a), Ok(b)) => str_eq(&a, &b, ignore_case),
        _ => false,
    }
}

/// Upstream `PathNotEquals`.
pub fn path_not_equals(first: &str, second: &str) -> bool {
    !path_equals(first, second)
}

fn str_eq(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// Upstream `GetPathExtension`: text from the last `.` (including it), or
/// empty when there is none or it is the last character.
pub fn get_path_extension(path: &str) -> &str {
    match path.rfind('.') {
        Some(idx) if idx != path.len() - 1 => &path[idx..],
        _ => "",
    }
}

/// .NET `Path.GetExtension` on Unix: the extension of the last component
/// (including the dot), empty when it has none or ends with a dot.
pub fn get_extension(path: &str) -> &str {
    let file_name = get_file_name(path);
    match file_name.rfind('.') {
        Some(idx) if idx != file_name.len() - 1 => &file_name[idx..],
        _ => "",
    }
}

/// .NET `Path.GetFileName`: the text after the last directory separator
/// (both separators on Windows-style paths, `/` otherwise).
pub fn get_file_name(path: &str) -> &str {
    let idx = if is_windows_style(path) || cfg!(windows) {
        path.rfind(['/', '\\'])
    } else {
        path.rfind('/')
    };
    match idx {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

/// .NET `Path.GetFileNameWithoutExtension`.
pub fn get_file_name_without_extension(path: &str) -> &str {
    let name = get_file_name(path);
    match name.rfind('.') {
        Some(idx) => &name[..idx],
        None => name,
    }
}

/// .NET `Path.GetDirectoryName` (separator-agnostic for Windows-style
/// paths): everything before the last separator, `None` for a root or a
/// bare file name.
pub fn get_directory_name(path: &str) -> Option<String> {
    let windows = is_windows_style(path) || cfg!(windows);
    let idx = if windows {
        path.rfind(['/', '\\'])
    } else {
        path.rfind('/')
    }?;

    let dir = &path[..idx];
    if dir.is_empty() {
        // "/file" -> "/", "/" -> None
        return if path.len() > 1 {
            Some(path[..1].to_string())
        } else {
            None
        };
    }

    if windows && dir.len() == 2 && dir.ends_with(':') {
        return if path.len() > 3 {
            Some(format!("{dir}\\"))
        } else {
            None
        };
    }

    // Collapse a run of separators before the file name.
    let trimmed = if windows {
        dir.trim_end_matches(['/', '\\'])
    } else {
        dir.trim_end_matches('/')
    };
    if trimmed.is_empty() {
        return Some(path[..1].to_string());
    }
    Some(trimmed.to_string())
}

/// .NET `Path.Combine(a, b)` on the current OS: `b` when rooted, otherwise
/// `a` and `b` joined with one separator.
pub fn combine(first: &str, second: &str) -> String {
    if first.is_empty() || is_rooted(second) {
        return second.to_string();
    }
    if second.is_empty() {
        return first.to_string();
    }
    if first.ends_with('/') || first.ends_with('\\') {
        return format!("{first}{second}");
    }
    format!("{first}{DIRECTORY_SEPARATOR}{second}")
}

/// [`combine`] over several parts.
pub fn combine_all<I, S>(parts: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    parts
        .into_iter()
        .fold(String::new(), |acc, part| combine(&acc, part.as_ref()))
}

fn is_rooted(path: &str) -> bool {
    if cfg!(windows) {
        path.starts_with('\\') || path.starts_with('/') || path.get(1..2) == Some(":")
    } else {
        path.starts_with('/')
    }
}

/// Upstream `GetRelativePath`: `child` relative to `parent`.
pub fn get_relative_path(parent: &str, child: &str) -> DiskResult<String> {
    if !is_parent_path(parent, child) {
        return Err(DiskError::NotParent {
            parent: parent.to_string(),
            child: child.to_string(),
        });
    }

    let rest = child.get(parent.len()..).unwrap_or_default();
    Ok(rest.trim_matches(['\\', '/']).to_string())
}

/// Upstream `GetParentPath`: the parent directory without trailing slash.
pub fn get_parent_path(child: &str) -> Option<String> {
    let dir = OsPath::new(child).directory();
    if dir == OsPath::null() {
        None
    } else {
        Some(dir.path_without_trailing_slash())
    }
}

/// Upstream `GetParentName`: the name of the parent directory.
pub fn get_parent_name(child: &str) -> Option<String> {
    let dir = OsPath::new(child).directory();
    if dir == OsPath::null() {
        None
    } else {
        Some(dir.name())
    }
}

/// Upstream `GetDirectoryName` (string extension, not `Path.GetDirectoryName`):
/// the last component, like `DirectoryInfo.Name`.
pub fn get_directory_name_component(path: &str) -> Option<String> {
    let path = OsPath::new(path);
    if path == OsPath::null() {
        None
    } else {
        Some(path.name())
    }
}

/// Upstream `GetCleanPath`: slashes normalised, trailing slash removed.
pub fn get_clean_path(path: &str) -> Option<String> {
    let path = OsPath::new(path);
    if path == OsPath::null() {
        None
    } else {
        Some(path.path_without_trailing_slash())
    }
}

/// Upstream `IsParentPath`: whether `parent` is an ancestor of `child`.
pub fn is_parent_path(parent: &str, child: &str) -> bool {
    let parent = OsPath::new(parent);
    let mut child = OsPath::new(child);

    loop {
        let dir = child.directory();
        if dir == OsPath::null() {
            return false;
        }
        if dir.equals(&parent, true) {
            return true;
        }
        child = dir;
    }
}

/// Upstream `IsPathValid`.
pub fn is_path_valid(path: &str, validation: PathValidation) -> bool {
    if path.trim().is_empty() || contains_invalid_path_chars(path) {
        return false;
    }

    if contains_path_traversal(path) {
        return false;
    }

    if cfg!(windows) {
        if path.trim() != path {
            return false;
        }
        let mut current = OsPath::new(path);
        while !current.is_empty() {
            let name = current.name();
            if name.trim() != name {
                return false;
            }
            current = current.directory();
        }
    }

    match validation {
        PathValidation::AnyOs => {
            is_path_valid_for_windows(path) || is_path_valid_for_non_windows(path)
        }
        PathValidation::CurrentOs if cfg!(windows) => is_path_valid_for_windows(path),
        PathValidation::CurrentOs => is_path_valid_for_non_windows(path),
    }
}

/// Upstream `ContainsPathTraversal`: a `.` or `..` path segment.
pub fn contains_path_traversal(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }

    if cfg!(windows) {
        // `\.(?=[\\/]|$)`: any component ending in a dot.
        let bytes = path.as_bytes();
        return bytes.iter().enumerate().any(|(i, b)| {
            *b == b'.' && matches!(bytes.get(i + 1), None | Some(b'\\') | Some(b'/'))
        });
    }

    path.split('/')
        .any(|segment| segment == "." || segment == "..")
}

/// Upstream `ContainsInvalidPathChars` (`Path.GetInvalidPathChars()`).
pub fn contains_invalid_path_chars(text: &str) -> bool {
    if cfg!(windows) {
        text.chars()
            .any(|c| c == '|' || c == '"' || c == '<' || c == '>' || (c as u32) < 32)
    } else {
        text.contains('\0')
    }
}

/// Upstream `GetActualCasing`. Linux filesystems are case-sensitive, so the
/// path is returned unchanged (as upstream does on non-Windows).
pub fn get_actual_casing(path: &str) -> String {
    path.to_string()
}

/// Upstream `GetAncestorFolders`: the root followed by each component.
pub fn get_ancestor_folders(path: &str) -> Vec<String> {
    let mut folders = Vec::new();
    let mut current = OsPath::new(path);

    while current != OsPath::null() && !current.is_empty() {
        folders.insert(0, current.name());
        current = current.directory();
    }

    folders
}

/// Upstream `GetAncestorPath`: the nearest ancestor whose name is
/// `ancestor_name`.
pub fn get_ancestor_path(path: &str, ancestor_name: &str) -> Option<String> {
    let mut parent = get_directory_name(path);

    while let Some(current) = parent {
        parent = get_directory_name(&current);

        if get_file_name(&current) == ancestor_name {
            return Some(current);
        }

        if parent.as_deref() == Some(current.as_str()) {
            break;
        }
    }

    None
}

/// Upstream `GetLongestCommonPath`: the longest common folder prefix.
pub fn get_longest_common_path(paths: &[String]) -> Option<String> {
    let first = paths.first()?;
    let first_bytes = first.as_bytes();
    let mut length = first_bytes.len();

    for path in &paths[1..] {
        let bytes = path.as_bytes();
        length = length.min(bytes.len());
        if let Some(i) = (0..length).find(|&i| bytes[i] != first_bytes[i]) {
            length = i;
        }
    }

    let prefix = first.get(..length)?;
    let last_separator = prefix.rfind(['/', '\\'])?;
    Some(prefix[..last_separator].to_string())
}

/// Upstream `CleanPath`: trims whitespace around every component.
pub fn clean_path(path: &str) -> String {
    path.split(DIRECTORY_SEPARATOR)
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(&DIRECTORY_SEPARATOR.to_string())
}

fn is_path_valid_for_windows(path: &str) -> bool {
    if path.starts_with('\\') {
        return true;
    }
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(c), Some(':'), Some('\\')) if c.is_ascii_alphabetic()
    )
}

fn is_path_valid_for_non_windows(path: &str) -> bool {
    path.starts_with('/')
}

fn is_windows_style(path: &str) -> bool {
    if path.starts_with('\\') {
        return true;
    }
    let mut chars = path.chars();
    matches!((chars.next(), chars.next()), (Some(c), Some(':')) if c.is_ascii_alphabetic())
}

/// `Path.GetFullPath` on Unix: absolute (relative to the working
/// directory), `.` and `..` resolved, repeated `/` collapsed. Backslashes
/// are ordinary characters on Unix.
fn unix_full_path(path: &str) -> String {
    let absolute = if path.starts_with('/') {
        path.to_string()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => format!("{}/{}", cwd.to_string_lossy(), path),
            Err(_) => format!("/{path}"),
        }
    };

    let mut parts: Vec<&str> = Vec::new();
    for segment in absolute.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    let mut full = format!("/{}", parts.join("/"));
    if absolute.ends_with('/') && full != "/" {
        full.push('/');
    }
    full
}

/// `Path.GetFullPath` on Windows for a drive or UNC path.
fn windows_full_path(path: &str) -> String {
    let path = path.replace('/', "\\");

    let (root, rest) = if let Some(rest) = path.strip_prefix(r"\\") {
        // \\server\share\...
        let rest = rest.trim_start_matches('\\');
        let mut segments = rest.splitn(3, '\\').filter(|s| !s.is_empty());
        let server = segments.next().unwrap_or_default();
        let remaining: String = rest
            .get(server.len()..)
            .unwrap_or_default()
            .trim_start_matches('\\')
            .to_string();
        let share_end = remaining.find('\\').unwrap_or(remaining.len());
        let share = &remaining[..share_end];
        let after = remaining.get(share_end..).unwrap_or_default().to_string();
        (format!(r"\\{server}\{share}"), after)
    } else if path.len() >= 2 && path.get(1..2) == Some(":") {
        (format!("{}\\", &path[..2]), path[2..].to_string())
    } else {
        (String::new(), path)
    };

    let mut parts: Vec<&str> = Vec::new();
    for segment in rest.split('\\') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    let trailing = rest.ends_with('\\') && !parts.is_empty();
    let mut full = root;
    if !parts.is_empty() {
        if !full.ends_with('\\') {
            full.push('\\');
        }
        full.push_str(&parts.join("\\"));
    }
    if trailing {
        full.push('\\');
    }
    full
}
