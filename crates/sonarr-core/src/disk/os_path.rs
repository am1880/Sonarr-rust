//! Port of upstream `NzbDrone.Common/Disk/OsPath.cs`: a path string tagged
//! with the platform it belongs to, so that paths reported by remote
//! download clients (often Windows paths seen from a Linux host, or the
//! reverse) can be compared, combined and made relative correctly.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;

use regex::Regex;

use super::error::{DiskError, DiskResult};

/// `OsPathKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OsPathKind {
    #[default]
    Unknown,
    Windows,
    Unix,
}

static UNC_PATH_REGEX: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^(?P<unc>\\\\(?:\?\\UNC\\)?[^\\]+\\[^\\]+)(?:\\|$)").ok());

/// A platform-tagged path (`OsPath`).
///
/// Equality follows upstream: Windows paths compare case-insensitively,
/// Unix paths case-sensitively, and a trailing slash is significant (see
/// [`OsPath::equals`] to ignore it). Combine paths with [`OsPath::join`]
/// (upstream `+`) and make them relative with [`OsPath::relative_to`]
/// (upstream `-`); both return errors where upstream throws.
#[derive(Debug, Clone, Default)]
pub struct OsPath {
    path: String,
    kind: OsPathKind,
}

impl OsPath {
    /// Detects the kind from the path text and normalises its slashes.
    pub fn new(path: &str) -> Self {
        let kind = detect_path_kind(path);
        Self {
            path: fix_slashes(path, kind),
            kind,
        }
    }

    /// Builds a path of an explicit kind, normalising slashes for it.
    pub fn with_kind(path: &str, kind: OsPathKind) -> Self {
        Self {
            path: fix_slashes(path, kind),
            kind,
        }
    }

    /// Upstream `new OsPath(null)` / `OsPath.Null`: the empty path.
    pub fn null() -> Self {
        Self::default()
    }

    /// Like [`OsPath::new`], treating `None` as the empty path.
    pub fn from_option(path: Option<&str>) -> Self {
        path.map(Self::new).unwrap_or_default()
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

    /// Empty or whitespace only.
    pub fn is_empty(&self) -> bool {
        self.path.trim().is_empty()
    }

    pub fn is_rooted(&self) -> bool {
        match self.kind {
            OsPathKind::Windows => {
                self.path.starts_with(r"\\") || has_windows_drive_letter(&self.path)
            }
            OsPathKind::Unix => self.path.starts_with('/'),
            OsPathKind::Unknown => false,
        }
    }

    /// The full (slash-normalised) path text.
    pub fn full_path(&self) -> &str {
        &self.path
    }

    /// The path without trailing separators (roots keep theirs).
    pub fn path_without_trailing_slash(&self) -> String {
        trim_trailing_slash(&self.path, self.kind)
    }

    /// Parent directory, with a trailing separator; [`OsPath::null`] when
    /// there is none.
    pub fn directory(&self) -> OsPath {
        let Some(index) = self.file_name_index() else {
            return Self::null();
        };

        let root_length = self.root_length();

        if root_length == self.path.len() {
            return Self::null();
        }

        if root_length > index + 1 {
            return Self::new(self.prefix(root_length));
        }

        Self::with_kind(self.prefix(index), self.kind).as_directory()
    }

    /// Last component (`FileName`), `None` for a bare root.
    pub fn file_name(&self) -> Option<String> {
        match self.file_name_index() {
            None => {
                let trimmed = self.path.trim_matches(['\\', '/']);
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            Some(index) => Some(self.suffix(index).trim_matches(['\\', '/']).to_string()),
        }
    }

    /// Like `DirectoryInfo.Name`: the last component, or the root itself.
    pub fn name(&self) -> String {
        let Some(index) = self.file_name_index() else {
            return self.path_without_trailing_slash();
        };

        let root_length = self.root_length();

        if root_length > index + 1 {
            return self.prefix(root_length).to_string();
        }

        trim_trailing_slash(
            self.suffix(index).trim_start_matches(['/', '\\']),
            self.kind,
        )
    }

    /// Whether the path is valid for the current OS
    /// ([`super::path_ext::is_path_valid`]).
    pub fn is_valid(&self) -> bool {
        super::path_ext::is_path_valid(&self.path, super::path_ext::PathValidation::CurrentOs)
    }

    /// The same path with exactly one trailing separator.
    pub fn as_directory(&self) -> OsPath {
        if self.is_empty() {
            return self.clone();
        }

        match self.kind {
            OsPathKind::Windows => Self::with_kind(
                &format!("{}\\", self.path.trim_end_matches('\\')),
                self.kind,
            ),
            OsPathKind::Unix => {
                Self::with_kind(&format!("{}/", self.path.trim_end_matches('/')), self.kind)
            }
            OsPathKind::Unknown => self.clone(),
        }
    }

    /// Whether `other` is this path or lies beneath it (fragment-wise).
    pub fn contains(&self, other: &OsPath) -> bool {
        if !self.is_rooted() || !other.is_rooted() {
            return false;
        }

        let left = self.fragments();
        let right = other.fragments();

        if right.len() < left.len() {
            return false;
        }

        let ignore_case = self.kind == OsPathKind::Windows || other.kind == OsPathKind::Windows;

        left.iter()
            .zip(right.iter())
            .all(|(l, r)| fragment_eq(l, r, ignore_case))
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

        if self.kind == OsPathKind::Windows || other.kind == OsPathKind::Windows {
            return left.to_lowercase() == right.to_lowercase();
        }

        left == right
    }

    /// Upstream `operator +`: appends `right`, unless `right` is rooted (then
    /// `right` wins) or empty (then `self`). Fails when the two paths belong
    /// to different platforms.
    pub fn join(&self, right: &OsPath) -> DiskResult<OsPath> {
        if self.kind != right.kind && right.kind != OsPathKind::Unknown {
            return Err(DiskError::Other(format!(
                "Cannot combine OsPaths of different platforms ('{self}' + '{right}')"
            )));
        }

        if right.is_empty() {
            return Ok(self.clone());
        }

        if right.is_rooted() {
            return Ok(right.clone());
        }

        if self.kind == OsPathKind::Windows || right.kind == OsPathKind::Windows {
            return Ok(Self::with_kind(
                &format!(
                    "{}\\{}",
                    self.path.trim_end_matches('\\'),
                    right.path.trim_start_matches('\\')
                ),
                OsPathKind::Windows,
            ));
        }

        if self.kind == OsPathKind::Unix || right.kind == OsPathKind::Unix {
            return Ok(Self::with_kind(
                &format!("{}/{}", self.path.trim_end_matches('/'), right.path),
                OsPathKind::Unix,
            ));
        }

        Ok(Self::with_kind(
            &format!("{}/{}", self.path, right.path),
            OsPathKind::Unknown,
        ))
    }

    /// [`OsPath::join`] with a string (upstream `OsPath + string`).
    pub fn join_str(&self, right: &str) -> DiskResult<OsPath> {
        self.join(&OsPath::new(right))
    }

    /// Upstream `operator -` (`self - base`): this path relative to `base`,
    /// as a path of [`OsPathKind::Unknown`] kind. Both must be rooted.
    pub fn relative_to(&self, base: &OsPath) -> DiskResult<OsPath> {
        if !self.is_rooted() || !base.is_rooted() {
            return Err(DiskError::Other(
                "Cannot determine relative path for unrooted paths.".to_string(),
            ));
        }

        let left = self.fragments();
        let right = base.fragments();
        let ignore_case = self.kind == OsPathKind::Windows || base.kind == OsPathKind::Windows;

        let common = left
            .iter()
            .zip(right.iter())
            .take_while(|(l, r)| fragment_eq(l, r, ignore_case))
            .count();

        if common == 0 {
            return Ok(base.clone());
        }

        let mut fragments: Vec<&str> = Vec::new();
        fragments.extend(std::iter::repeat_n("..", right.len() - common));
        fragments.extend(left[common..].iter().copied());

        if self.path.ends_with('\\') || self.path.ends_with('/') {
            fragments.push("");
        }

        let separator = if ignore_case { "\\" } else { "/" };
        Ok(Self::with_kind(
            &fragments.join(separator),
            OsPathKind::Unknown,
        ))
    }

    fn prefix(&self, end: usize) -> &str {
        self.path.get(..end).unwrap_or(&self.path)
    }

    fn suffix(&self, start: usize) -> &str {
        self.path.get(start..).unwrap_or_default()
    }

    fn fragments(&self) -> Vec<&str> {
        self.path
            .split(['\\', '/'])
            .filter(|f| !f.is_empty())
            .collect()
    }

    fn file_name_index(&self) -> Option<usize> {
        let bytes = self.path.as_bytes();
        if bytes.len() < 2 {
            return None;
        }

        let mut index = bytes[..=bytes.len() - 2]
            .iter()
            .rposition(|b| *b == b'/' || *b == b'\\')?;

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
                if has_windows_drive_letter(&self.path) {
                    // Upstream returns 3 even for a bare "C:".
                    return 3;
                }

                if let Some(unc) = UNC_PATH_REGEX
                    .as_ref()
                    .and_then(|re| re.captures(&self.path))
                    .and_then(|c| c.name("unc"))
                {
                    return unc.end();
                }

                if self.path.starts_with(r"\\?\") {
                    return 7;
                }

                0
            }
            OsPathKind::Unknown => 0,
        }
    }
}

fn fragment_eq(left: &str, right: &str, ignore_case: bool) -> bool {
    if ignore_case {
        left.to_lowercase() == right.to_lowercase()
    } else {
        left == right
    }
}

fn detect_path_kind(path: &str) -> OsPathKind {
    if path.starts_with('/') {
        return OsPathKind::Unix;
    }

    if has_windows_drive_letter(path) || path.contains('\\') {
        return OsPathKind::Windows;
    }

    if path.contains('/') {
        return OsPathKind::Unix;
    }

    OsPathKind::Unknown
}

fn has_windows_drive_letter(path: &str) -> bool {
    let mut chars = path.chars();
    let (Some(first), Some(second)) = (chars.next(), chars.next()) else {
        return false;
    };

    if !first.is_alphabetic() || second != ':' {
        return false;
    }

    match chars.next() {
        None | Some('\\') | Some('/') => true,
        Some(_) => false,
    }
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
    match kind {
        OsPathKind::Windows if !path.ends_with(":\\") => {
            let mut path = path;
            while !path.ends_with(":\\") && path.ends_with('\\') {
                path = &path[..path.len() - 1];
            }
            path.to_string()
        }
        OsPathKind::Unix if path != "/" => {
            let mut path = path;
            while path != "/" && path.ends_with('/') {
                path = &path[..path.len() - 1];
            }
            path.to_string()
        }
        _ => path.to_string(),
    }
}

impl fmt::Display for OsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.path)
    }
}

impl PartialEq for OsPath {
    fn eq(&self, other: &Self) -> bool {
        self.equals(other, false)
    }
}

impl Eq for OsPath {}

impl PartialEq<str> for OsPath {
    fn eq(&self, other: &str) -> bool {
        self.equals(&OsPath::new(other), false)
    }
}

impl PartialEq<&str> for OsPath {
    fn eq(&self, other: &&str) -> bool {
        self.equals(&OsPath::new(other), false)
    }
}

impl Hash for OsPath {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.to_lowercase().hash(state);
    }
}

impl From<&str> for OsPath {
    fn from(path: &str) -> Self {
        Self::new(path)
    }
}

impl From<String> for OsPath {
    fn from(path: String) -> Self {
        Self::new(&path)
    }
}
