//! A port of the parts of upstream `NzbDrone.Common.Disk.OsPath` the Usenet
//! clients need: paths reported by a download client may be Windows or Unix
//! paths regardless of the OS Sonarr runs on.

/// Which OS a path belongs to (`OsPathKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OsPathKind {
    Unknown,
    Windows,
    Unix,
}

/// An OS-agnostic path (`OsPath`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OsPath {
    path: String,
    kind: OsPathKind,
}

impl OsPath {
    pub(crate) fn new(path: Option<&str>) -> Self {
        match path {
            None => Self {
                path: String::new(),
                kind: OsPathKind::Unknown,
            },
            Some(p) => {
                let kind = detect_kind(p);
                Self {
                    path: fix_slashes(p, kind),
                    kind,
                }
            }
        }
    }

    pub(crate) fn of(path: &str) -> Self {
        Self::new(Some(path))
    }

    fn with_kind(path: &str, kind: OsPathKind) -> Self {
        Self {
            path: fix_slashes(path, kind),
            kind,
        }
    }

    pub(crate) fn null() -> Self {
        Self::new(None)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.path.trim().is_empty()
    }

    pub(crate) fn full_path(&self) -> &str {
        &self.path
    }

    pub(crate) fn into_string(self) -> String {
        self.path
    }

    pub(crate) fn is_rooted(&self) -> bool {
        match self.kind {
            OsPathKind::Windows => self.path.starts_with("\\\\") || has_drive_letter(&self.path),
            OsPathKind::Unix => self.path.starts_with('/'),
            OsPathKind::Unknown => false,
        }
    }

    fn file_name_index(&self) -> Option<usize> {
        let chars: Vec<char> = self.path.chars().collect();
        if chars.len() < 2 {
            return None;
        }
        // LastIndexOfAny(['/', '\\'], len - 2): search positions 0..=len-2.
        let search_end = chars.len() - 2;
        let mut index = (0..=search_end)
            .rev()
            .find(|&i| chars[i] == '/' || chars[i] == '\\')?;
        if self.path.starts_with("\\\\") && index < 2 {
            return None;
        }
        if self.path.starts_with('/') && index == 0 {
            index += 1;
        }
        // Convert char index to byte index.
        Some(chars[..index].iter().map(|c| c.len_utf8()).sum())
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
                if self.path.starts_with("\\\\?\\") {
                    return 7.min(self.path.len());
                }
                0
            }
            OsPathKind::Unknown => 0,
        }
    }

    /// The parent directory (with a trailing separator), or an empty path.
    pub(crate) fn directory(&self) -> OsPath {
        let Some(index) = self.file_name_index() else {
            return OsPath::null();
        };
        let root_length = self.root_length();
        if root_length == self.path.len() {
            return OsPath::null();
        }
        if root_length > index + 1 {
            return OsPath::of(&self.path[..root_length]);
        }
        OsPath::with_kind(&self.path[..index], self.kind).as_directory()
    }

    /// The last path component, without separators.
    pub(crate) fn file_name(&self) -> Option<String> {
        let trim = |s: &str| s.trim_matches(|c| c == '\\' || c == '/').to_string();
        match self.file_name_index() {
            None => {
                let p = trim(&self.path);
                if p.is_empty() {
                    None
                } else {
                    Some(p)
                }
            }
            Some(index) => Some(trim(&self.path[index..])),
        }
    }

    pub(crate) fn as_directory(&self) -> OsPath {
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

    /// `left + right` (upstream `operator +`). Returns `None` when the two
    /// paths belong to different platforms.
    pub(crate) fn join(&self, right: &OsPath) -> Option<OsPath> {
        if self.kind != right.kind && right.kind != OsPathKind::Unknown {
            return None;
        }
        if right.is_empty() {
            return Some(self.clone());
        }
        if right.is_rooted() {
            return Some(right.clone());
        }
        if self.kind == OsPathKind::Windows || right.kind == OsPathKind::Windows {
            return Some(OsPath::with_kind(
                &format!(
                    "{}\\{}",
                    self.path.trim_end_matches('\\'),
                    right.path.trim_start_matches('\\')
                ),
                OsPathKind::Windows,
            ));
        }
        if self.kind == OsPathKind::Unix || right.kind == OsPathKind::Unix {
            return Some(OsPath::with_kind(
                &format!("{}/{}", self.path.trim_end_matches('/'), right.path),
                OsPathKind::Unix,
            ));
        }
        Some(OsPath::with_kind(
            &format!("{}/{}", self.path, right.path),
            OsPathKind::Unknown,
        ))
    }
}

fn detect_kind(path: &str) -> OsPathKind {
    if path.starts_with('/') {
        return OsPathKind::Unix;
    }
    if has_drive_letter(path) || path.contains('\\') {
        return OsPathKind::Windows;
    }
    if path.contains('/') {
        return OsPathKind::Unix;
    }
    OsPathKind::Unknown
}

fn has_drive_letter(path: &str) -> bool {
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
            let mut p = path.replace('\\', "/");
            while p.contains("//") {
                p = p.replace("//", "/");
            }
            p
        }
        OsPathKind::Unknown => path.to_string(),
    }
}

/// Length of a `\\server\share` or `\\?\UNC\server\share` root.
fn unc_root_length(path: &str) -> Option<usize> {
    let rest = path.strip_prefix("\\\\")?;
    let (prefix_len, rest) = match rest.get(..6) {
        Some(p) if p.eq_ignore_ascii_case("?\\UNC\\") => (8, &rest[6..]),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_and_file_name() {
        let p = OsPath::of("C:\\sorted\\title\\file.mkv");
        assert_eq!(p.directory().full_path(), "C:\\sorted\\title\\");
        assert_eq!(p.file_name().as_deref(), Some("file.mkv"));
        assert_eq!(p.directory().directory().directory().full_path(), "C:\\");
        assert!(p.directory().directory().directory().directory().is_empty());

        let u = OsPath::of("/remote/mount/vv/x");
        assert_eq!(u.directory().full_path(), "/remote/mount/vv/");
        assert_eq!(u.directory().file_name().as_deref(), Some("vv"));
        assert_eq!(OsPath::of("/remote").directory().full_path(), "/");
        assert!(OsPath::of("/").directory().is_empty());
        assert!(OsPath::of("C:\\").directory().is_empty());
    }

    #[test]
    fn join() {
        let a = OsPath::of("Y:\\nzbget\\root");
        let b = OsPath::of("completed\\downloads");
        assert_eq!(
            a.join(&b).map(OsPath::into_string).as_deref(),
            Some("Y:\\nzbget\\root\\completed\\downloads")
        );
        let c = OsPath::of("/nzbget/root");
        let d = OsPath::of("completed");
        assert_eq!(
            c.join(&d).map(OsPath::into_string).as_deref(),
            Some("/nzbget/root/completed")
        );
        assert!(c.join(&b).is_none());
        assert_eq!(
            OsPath::of("\\\\server\\share\\x").directory().full_path(),
            "\\\\server\\share\\"
        );
    }
}
