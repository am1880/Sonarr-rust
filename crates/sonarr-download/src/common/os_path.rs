//! A port of upstream `NzbDrone.Common.Disk.OsPath`: a path as a download
//! client reports it, which may be a Windows or a Unix path regardless of
//! the OS Sonarr runs on.

use std::fmt;

/// Which platform a path belongs to (upstream `OsPathKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OsPathKind {
    #[default]
    Unknown,
    Windows,
    Unix,
}

/// An OS-agnostic path (upstream `OsPath`).
///
/// Equality follows upstream: exact, or case-insensitive when either side
/// is a Windows path.
#[derive(Debug, Clone, Default)]
pub struct OsPath {
    path: String,
    kind: OsPathKind,
}

impl OsPath {
    /// Detects the kind and normalises the separators.
    pub fn new(path: &str) -> Self {
        let kind = detect_kind(path);
        Self::with_kind(path, kind)
    }

    /// `new OsPath(string)` for a possibly-null string.
    pub fn from_option(path: Option<&str>) -> Self {
        path.map(Self::new).unwrap_or_default()
    }

    /// `new OsPath(path, kind)`.
    pub fn with_kind(path: &str, kind: OsPathKind) -> Self {
        Self {
            path: fix_slashes(path, kind),
            kind,
        }
    }

    /// Upstream `OsPath.Null`: the empty path.
    pub fn null() -> Self {
        Self::default()
    }

    pub fn kind(&self) -> OsPathKind {
        self.kind
    }

    pub fn is_windows_path(&self) -> bool {
        self.kind == OsPathKind::Windows
    }

    pub fn is_unix_path(&self) -> bool {
        self.kind == OsPathKind::Unix
    }

    /// Null or whitespace.
    pub fn is_empty(&self) -> bool {
        self.path.trim().is_empty()
    }

    pub fn full_path(&self) -> &str {
        &self.path
    }

    pub fn into_string(self) -> String {
        self.path
    }

    pub fn is_rooted(&self) -> bool {
        match self.kind {
            OsPathKind::Windows => self.path.starts_with(r"\\") || has_drive_letter(&self.path),
            OsPathKind::Unix => self.path.starts_with('/'),
            OsPathKind::Unknown => false,
        }
    }

    /// Upstream `PathWithoutTrailingSlash`.
    pub fn path_without_trailing_slash(&self) -> String {
        trim_trailing_slash(&self.path, self.kind)
    }

    /// Byte index of the separator before the last component (upstream
    /// `GetFileNameIndex`), `None` for `-1`.
    fn file_name_index(&self) -> Option<usize> {
        let mut chars = self.path.char_indices();
        let (last_start, _) = chars.next_back()?;
        if self.path.chars().count() < 2 {
            return None;
        }
        // LastIndexOfAny(['/', '\\'], length - 2): ignore the last character.
        let mut index = self.path.as_bytes()[..last_start]
            .iter()
            .rposition(|&b| b == b'/' || b == b'\\')?;
        if self.path.starts_with(r"\\") && index < 2 {
            return None;
        }
        if self.path.starts_with('/') && index == 0 {
            index += 1;
        }
        Some(index)
    }

    fn root_length(&self) -> usize {
        if !self.is_rooted() {
            return 0;
        }
        match self.kind {
            OsPathKind::Unix => 1,
            OsPathKind::Windows => {
                if has_drive_letter(&self.path) {
                    return 3.min(self.path.len());
                }
                if let Some(len) = unc_root_length(&self.path) {
                    return len;
                }
                if self.path.starts_with(r"\\?\") {
                    return 7.min(self.path.len());
                }
                0
            }
            OsPathKind::Unknown => 0,
        }
    }

    /// The parent directory, with a trailing separator, or the empty path
    /// (upstream `Directory`).
    pub fn directory(&self) -> OsPath {
        let Some(index) = self.file_name_index() else {
            return OsPath::null();
        };
        let root_length = self.root_length();
        if root_length == self.path.len() {
            return OsPath::null();
        }
        if root_length > index + 1 {
            return OsPath::new(&self.path[..root_length]);
        }
        OsPath::with_kind(&self.path[..index], self.kind).as_directory()
    }

    /// The last path component without separators (upstream `FileName`).
    pub fn file_name(&self) -> Option<String> {
        let name = match self.file_name_index() {
            None => self.path.trim_matches(['\\', '/']),
            Some(index) => self.path[index..].trim_matches(['\\', '/']),
        };
        if name.is_empty() && self.file_name_index().is_none() {
            None
        } else {
            Some(name.to_string())
        }
    }

    /// Like `DirectoryInfo.Name` (upstream `Name`).
    pub fn name(&self) -> String {
        let Some(index) = self.file_name_index() else {
            return self.path_without_trailing_slash();
        };
        let root_length = self.root_length();
        if root_length > index + 1 {
            return self.path[..root_length].to_string();
        }
        trim_trailing_slash(
            self.path[index..].trim_start_matches(['/', '\\']),
            self.kind,
        )
    }

    /// The path with exactly one trailing separator (upstream `AsDirectory`).
    pub fn as_directory(&self) -> OsPath {
        if self.is_empty() {
            return self.clone();
        }
        match self.kind {
            OsPathKind::Windows => OsPath::with_kind(
                &format!("{}\\", self.path.trim_end_matches('\\')),
                self.kind,
            ),
            OsPathKind::Unix => {
                OsPath::with_kind(&format!("{}/", self.path.trim_end_matches('/')), self.kind)
            }
            OsPathKind::Unknown => self.clone(),
        }
    }

    fn fragments(&self) -> Vec<&str> {
        self.path
            .split(['\\', '/'])
            .filter(|f| !f.is_empty())
            .collect()
    }

    fn ignore_case(&self, other: &OsPath) -> bool {
        self.kind == OsPathKind::Windows || other.kind == OsPathKind::Windows
    }

    /// Whether `other` is this path or below it (upstream `Contains`).
    pub fn contains(&self, other: &OsPath) -> bool {
        if !self.is_rooted() || !other.is_rooted() {
            return false;
        }
        let left = self.fragments();
        let right = other.fragments();
        if right.len() < left.len() {
            return false;
        }
        let ignore_case = self.ignore_case(other);
        left.iter()
            .zip(right.iter())
            .all(|(l, r)| str_equals(l, r, ignore_case))
    }

    /// Upstream `Equals(other, ignoreTrailingSlash)`.
    pub fn equals(&self, other: &OsPath, ignore_trailing_slash: bool) -> bool {
        if self.path == other.path {
            return true;
        }
        let (left, right) = if ignore_trailing_slash {
            (
                self.path_without_trailing_slash(),
                other.path_without_trailing_slash(),
            )
        } else {
            (self.path.clone(), other.path.clone())
        };
        str_equals(&left, &right, self.ignore_case(other))
    }

    /// Upstream `OsPath + OsPath`, which throws when the paths belong to
    /// different platforms: `None` in that case.
    pub fn checked_join(&self, right: &OsPath) -> Option<OsPath> {
        if self.kind != right.kind && right.kind != OsPathKind::Unknown {
            return None;
        }
        Some(self.join(right))
    }

    /// Upstream `OsPath + OsPath`, lenient: mixing Windows and Unix paths
    /// joins with the Windows separator instead of failing.
    pub fn join(&self, right: &OsPath) -> OsPath {
        if right.is_empty() {
            return self.clone();
        }
        if right.is_rooted() {
            return right.clone();
        }
        if self.kind == OsPathKind::Windows || right.kind == OsPathKind::Windows {
            return OsPath::with_kind(
                &format!(
                    "{}\\{}",
                    self.path.trim_end_matches('\\'),
                    right.path.trim_start_matches('\\')
                ),
                OsPathKind::Windows,
            );
        }
        if self.kind == OsPathKind::Unix || right.kind == OsPathKind::Unix {
            return OsPath::with_kind(
                &format!("{}/{}", self.path.trim_end_matches('/'), right.path),
                OsPathKind::Unix,
            );
        }
        OsPath::with_kind(
            &format!("{}/{}", self.path, right.path),
            OsPathKind::Unknown,
        )
    }

    /// Upstream `OsPath + string`.
    pub fn join_str(&self, right: &str) -> OsPath {
        self.join(&OsPath::new(right))
    }

    /// Upstream `left - right`: this path relative to `base`. `None` when
    /// either path is not rooted (upstream throws).
    pub fn relative_to(&self, base: &OsPath) -> Option<OsPath> {
        if !self.is_rooted() || !base.is_rooted() {
            return None;
        }
        let left = self.fragments();
        let right = base.fragments();
        let ignore_case = self.ignore_case(base);

        let mut i = 0;
        while i < left.len() && i < right.len() && str_equals(left[i], right[i], ignore_case) {
            i += 1;
        }
        if i == 0 {
            return Some(base.clone());
        }

        let mut parts: Vec<&str> = Vec::new();
        parts.extend(std::iter::repeat_n("..", right.len() - i));
        parts.extend(left[i..].iter().copied());
        if self.path.ends_with('\\') || self.path.ends_with('/') {
            parts.push("");
        }
        let sep = if ignore_case { "\\" } else { "/" };
        Some(OsPath::with_kind(&parts.join(sep), OsPathKind::Unknown))
    }
}

impl PartialEq for OsPath {
    fn eq(&self, other: &Self) -> bool {
        self.equals(other, false)
    }
}

impl Eq for OsPath {}

impl fmt::Display for OsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.path)
    }
}

fn str_equals(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

fn detect_kind(path: &str) -> OsPathKind {
    if path.starts_with('/') {
        OsPathKind::Unix
    } else if has_drive_letter(path) || path.contains('\\') {
        OsPathKind::Windows
    } else if path.contains('/') {
        OsPathKind::Unix
    } else {
        OsPathKind::Unknown
    }
}

fn has_drive_letter(path: &str) -> bool {
    let mut chars = path.chars();
    let (Some(first), Some(second)) = (chars.next(), chars.next()) else {
        return false;
    };
    if !first.is_alphabetic() || second != ':' {
        return false;
    }
    matches!(chars.next(), None | Some('\\') | Some('/'))
}

fn fix_slashes(path: &str, kind: OsPathKind) -> String {
    match kind {
        OsPathKind::Windows => path.replace('/', "\\"),
        OsPathKind::Unix => {
            let mut path = path.replace('\\', "/");
            while path.contains("//") {
                path = path.replace("//", "/");
            }
            path
        }
        OsPathKind::Unknown => path.to_string(),
    }
}

fn trim_trailing_slash(path: &str, kind: OsPathKind) -> String {
    let mut path = path;
    match kind {
        OsPathKind::Windows => {
            while !path.ends_with(":\\") && path.ends_with('\\') {
                path = &path[..path.len() - 1];
            }
        }
        OsPathKind::Unix => {
            while path != "/" && path.ends_with('/') {
                path = &path[..path.len() - 1];
            }
        }
        OsPathKind::Unknown => {}
    }
    path.to_string()
}

/// Length of a `\\server\share` or `\\?\UNC\server\share` root (upstream
/// `UncPathRegex`).
fn unc_root_length(path: &str) -> Option<usize> {
    let rest = path.strip_prefix(r"\\")?;
    let (prefix_len, rest) = match rest.get(..6) {
        Some(p) if p.eq_ignore_ascii_case(r"?\UNC\") => (8, &rest[6..]),
        _ => (2, rest),
    };
    let mut parts = rest.splitn(3, '\\');
    let server = parts.next()?;
    let share = parts.next()?;
    if server.is_empty() || share.is_empty() {
        return None;
    }
    Some(prefix_len + server.len() + 1 + share.len())
}

/// Upstream `List<string>.GetLongestCommonPath`: the longest common prefix
/// of the paths, cut back to the last separator.
pub fn longest_common_path(paths: &[String]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let first_chars: Vec<char> = first.chars().collect();
    let mut length = first_chars.len();
    for path in &paths[1..] {
        let chars: Vec<char> = path.chars().collect();
        length = length.min(chars.len());
        for idx in 0..length {
            if chars[idx] != first_chars[idx] {
                length = idx;
                break;
            }
        }
    }
    let prefix: String = first_chars[..length].iter().collect();
    match prefix.rfind(['/', '\\']) {
        Some(idx) => prefix[..idx].to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_kind_and_fixes_slashes() {
        let p = OsPath::new("C:/Downloads/Finished");
        assert_eq!(p.full_path(), r"C:\Downloads\Finished");
        assert_eq!(p.kind(), OsPathKind::Windows);
        assert!(p.is_rooted());
        assert_eq!(OsPath::new("/a//b\\c").full_path(), "/a/b/c");
        assert_eq!(OsPath::new("relative").kind(), OsPathKind::Unknown);
        assert_eq!(OsPath::new("rel/ative").kind(), OsPathKind::Unix);
        assert!(OsPath::from_option(None).is_empty());
    }

    #[test]
    fn directory_and_file_name() {
        let p = OsPath::new(r"C:\sorted\title\file.mkv");
        assert_eq!(p.directory().full_path(), r"C:\sorted\title\");
        assert_eq!(p.file_name().as_deref(), Some("file.mkv"));
        assert_eq!(p.directory().directory().directory().full_path(), r"C:\");
        assert!(p.directory().directory().directory().directory().is_empty());

        let u = OsPath::new("/remote/mount/vv/x");
        assert_eq!(u.directory().full_path(), "/remote/mount/vv/");
        assert_eq!(u.directory().file_name().as_deref(), Some("vv"));
        assert_eq!(OsPath::new("/remote").directory().full_path(), "/");
        assert!(OsPath::new("/").directory().is_empty());
        assert!(OsPath::new(r"C:\").directory().is_empty());
        assert_eq!(OsPath::new("/").file_name(), None);
        assert_eq!(
            OsPath::new(r"C:\a\name\").file_name().as_deref(),
            Some("name")
        );
        assert_eq!(
            OsPath::new(r"\\server\share\x").directory().full_path(),
            r"\\server\share\"
        );
        assert_eq!(OsPath::new("/a/b/").name(), "b");
        assert_eq!(OsPath::new(r"C:\").name(), r"C:\");
        assert_eq!(
            OsPath::new("/ünï/cödé").file_name().as_deref(),
            Some("cödé")
        );
    }

    #[test]
    fn joins_paths() {
        assert_eq!(
            OsPath::new("/C/Torrents").join_str("Folder").full_path(),
            "/C/Torrents/Folder"
        );
        assert_eq!(
            OsPath::new(r"C:\Downloads\").join_str("a").full_path(),
            r"C:\Downloads\a"
        );
        assert_eq!(OsPath::new("D:").join_str("name").full_path(), r"D:\name");
        assert_eq!(
            OsPath::new("somepath").join_str("name").full_path(),
            "somepath/name"
        );
        assert_eq!(OsPath::new("/a").join_str("/b").full_path(), "/b");
        assert_eq!(OsPath::new("/a").join_str("").full_path(), "/a");

        let win = OsPath::new(r"Y:\nzbget\root");
        let win_rel = OsPath::new(r"completed\downloads");
        assert_eq!(
            win.checked_join(&win_rel)
                .map(OsPath::into_string)
                .as_deref(),
            Some(r"Y:\nzbget\root\completed\downloads")
        );
        let unix = OsPath::new("/nzbget/root");
        assert!(unix.checked_join(&win_rel).is_none());
        assert_eq!(
            unix.checked_join(&OsPath::new("completed"))
                .map(OsPath::into_string)
                .as_deref(),
            Some("/nzbget/root/completed")
        );
    }

    #[test]
    fn contains_equals_and_relative() {
        assert!(OsPath::new("C:/Downloads").contains(&OsPath::new(r"c:\downloads\sub")));
        assert!(!OsPath::new("/a/b").contains(&OsPath::new("/a")));
        assert!(!OsPath::new("/a").contains(&OsPath::new("somepath")));
        assert!(OsPath::new("/shared/folder").contains(&OsPath::new("/shared/folder/sub")));

        assert_eq!(OsPath::new(r"C:\A"), OsPath::new(r"c:\a"));
        assert_ne!(OsPath::new("/A"), OsPath::new("/a"));
        assert!(OsPath::new("/a/").equals(&OsPath::new("/a"), true));

        let rel = |l: &str, r: &str| {
            OsPath::new(l)
                .relative_to(&OsPath::new(r))
                .map(OsPath::into_string)
        };
        assert_eq!(rel("/myFolder/sub", "/myFolder").as_deref(), Some("sub"));
        assert_eq!(rel("/myFolder", "/myFolder").as_deref(), Some(""));
        assert_eq!(rel("/a/b/", "/a").as_deref(), Some("b/"));
        assert_eq!(rel("/a/b", "/a/c").as_deref(), Some("../b"));
        assert_eq!(rel("/x", "/y").as_deref(), Some("/y"));
        assert_eq!(rel("x", "/y"), None);
    }

    #[test]
    fn longest_common_path_cuts_at_separator() {
        assert_eq!(
            longest_common_path(&[
                "/downloads/show/a.mkv".to_string(),
                "/downloads/show/b.nfo".to_string()
            ]),
            "/downloads/show"
        );
        assert_eq!(longest_common_path(&[]), "");
    }
}
