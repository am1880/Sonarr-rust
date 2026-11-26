//! A minimal port of upstream `NzbDrone.Common.Disk.OsPath`: paths as the
//! download client reports them (Windows or Unix), independent of the OS
//! Sonarr runs on.
//!
//! Shared by the qBittorrent and Transmission modules.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OsPathKind {
    Unknown,
    Windows,
    Unix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OsPath {
    path: String,
    kind: OsPathKind,
}

impl OsPath {
    pub(crate) fn new(path: &str) -> Self {
        let kind = detect_kind(path);
        Self::with_kind(path, kind)
    }

    pub(crate) fn with_kind(path: &str, kind: OsPathKind) -> Self {
        Self {
            path: fix_slashes(path, kind),
            kind,
        }
    }

    pub(crate) fn full_path(&self) -> &str {
        &self.path
    }

    pub(crate) fn into_string(self) -> String {
        self.path
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.path.trim().is_empty()
    }

    pub(crate) fn is_rooted(&self) -> bool {
        match self.kind {
            OsPathKind::Windows => self.path.starts_with(r"\\") || has_drive_letter(&self.path),
            OsPathKind::Unix => self.path.starts_with('/'),
            OsPathKind::Unknown => false,
        }
    }

    fn file_name_index(&self) -> Option<usize> {
        let bytes = self.path.as_bytes();
        if bytes.len() < 2 {
            return None;
        }
        // LastIndexOfAny(['/', '\\'], length - 2)
        let mut index = bytes[..bytes.len() - 1]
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

    /// Last path component without separators (upstream `FileName`).
    pub(crate) fn file_name(&self) -> Option<String> {
        let name = match self.file_name_index() {
            None => self.path.trim_matches(['\\', '/']),
            Some(index) => self.path[index..].trim_matches(['\\', '/']),
        };
        if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        }
    }

    fn fragments(&self) -> Vec<&str> {
        self.path
            .split(['\\', '/'])
            .filter(|f| !f.is_empty())
            .collect()
    }

    /// Whether `other` is this path or below it (upstream `Contains`).
    pub(crate) fn contains(&self, other: &OsPath) -> bool {
        if !self.is_rooted() || !other.is_rooted() {
            return false;
        }
        let left = self.fragments();
        let right = other.fragments();
        if right.len() < left.len() {
            return false;
        }
        let ignore_case = self.kind == OsPathKind::Windows || other.kind == OsPathKind::Windows;
        left.iter().zip(right.iter()).all(|(l, r)| {
            if ignore_case {
                l.to_lowercase() == r.to_lowercase()
            } else {
                l == r
            }
        })
    }

    /// Upstream `OsPath + OsPath`. Mixing Windows and Unix paths keeps the
    /// left-hand kind instead of throwing.
    pub(crate) fn join(&self, right: &OsPath) -> OsPath {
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

    pub(crate) fn join_str(&self, right: &str) -> OsPath {
        self.join(&OsPath::new(right))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_fixes_windows_paths() {
        let p = OsPath::new("C:/Downloads/Finished");
        assert_eq!(p.full_path(), r"C:\Downloads\Finished");
        assert!(p.is_rooted());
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
        assert_eq!(
            OsPath::new("somepath").join_str("name").full_path(),
            "somepath/name"
        );
        assert_eq!(OsPath::new("/a").join_str("/b").full_path(), "/b");
    }

    #[test]
    fn file_name_and_contains() {
        assert_eq!(
            OsPath::new("C:/Downloads/Show").file_name().as_deref(),
            Some("Show")
        );
        assert_eq!(OsPath::new("/").file_name(), None);
        assert!(OsPath::new("C:/Downloads").contains(&OsPath::new(r"c:\downloads\sub")));
        assert!(!OsPath::new("/a/b").contains(&OsPath::new("/a")));
        assert!(!OsPath::new("/a").contains(&OsPath::new("somepath")));
    }
}
