//! A minimal port of upstream `NzbDrone.Common.Disk.OsPath`, enough for the
//! media-server path mapping (`MapFrom` / `MapTo`) used by Plex and
//! Emby / Jellyfin library updates. Paths are treated as strings for the
//! *remote* platform, so no file-system access happens here.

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

fn detect_kind(path: &str) -> OsPathKind {
    if path.starts_with('/') {
        return OsPathKind::Unix;
    }
    let bytes = path.as_bytes();
    if path.starts_with("\\\\")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return OsPathKind::Windows;
    }
    if path.contains('\\') {
        return OsPathKind::Windows;
    }
    if path.contains('/') {
        return OsPathKind::Unix;
    }
    OsPathKind::Unknown
}

impl OsPath {
    pub(crate) fn new(path: &str) -> Self {
        let kind = detect_kind(path);
        let path = match kind {
            OsPathKind::Windows => path.replace('/', "\\"),
            OsPathKind::Unix => path.replace('\\', "/"),
            OsPathKind::Unknown => path.to_string(),
        };
        Self { path, kind }
    }

    fn with_kind(path: String, kind: OsPathKind) -> Self {
        Self { path, kind }
    }

    pub(crate) fn full_path(&self) -> &str {
        &self.path
    }

    fn is_empty(&self) -> bool {
        self.path.is_empty()
    }

    fn is_rooted(&self) -> bool {
        match self.kind {
            OsPathKind::Unix => self.path.starts_with('/'),
            OsPathKind::Windows => {
                let b = self.path.as_bytes();
                self.path.starts_with("\\\\")
                    || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
            }
            OsPathKind::Unknown => false,
        }
    }

    fn fragments(&self) -> Vec<&str> {
        self.path
            .split(['/', '\\'])
            .filter(|f| !f.is_empty())
            .collect()
    }

    fn case_insensitive(&self, other: &OsPath) -> bool {
        self.kind == OsPathKind::Windows || other.kind == OsPathKind::Windows
    }

    /// Upstream `left + right`.
    pub(crate) fn join(&self, right: &OsPath) -> OsPath {
        if right.is_empty() {
            return self.clone();
        }
        if right.is_rooted() {
            return right.clone();
        }
        if self.kind == OsPathKind::Windows || right.kind == OsPathKind::Windows {
            let joined = format!(
                "{}\\{}",
                self.path.trim_end_matches('\\'),
                right.path.trim_start_matches('\\')
            );
            return OsPath::with_kind(joined.replace('/', "\\"), OsPathKind::Windows);
        }
        if self.kind == OsPathKind::Unix || right.kind == OsPathKind::Unix {
            let joined = format!("{}/{}", self.path.trim_end_matches('/'), right.path);
            return OsPath::with_kind(joined, OsPathKind::Unix);
        }
        OsPath::with_kind(format!("{}/{}", self.path, right.path), OsPathKind::Unknown)
    }

    /// Upstream `left - right`: the path of `self` relative to `right`.
    /// Returns `None` for unrooted paths (upstream throws).
    pub(crate) fn relative_to(&self, right: &OsPath) -> Option<OsPath> {
        if !self.is_rooted() || !right.is_rooted() {
            return None;
        }
        let left_fragments = self.fragments();
        let right_fragments = right.fragments();
        let ci = self.case_insensitive(right);

        let mut i = 0;
        while i < left_fragments.len() && i < right_fragments.len() {
            let equal = if ci {
                left_fragments[i].to_lowercase() == right_fragments[i].to_lowercase()
            } else {
                left_fragments[i] == right_fragments[i]
            };
            if !equal {
                break;
            }
            i += 1;
        }

        if i == 0 {
            return Some(right.clone());
        }

        let mut new_fragments: Vec<&str> = vec![".."; right_fragments.len() - i];
        new_fragments.extend_from_slice(&left_fragments[i..]);
        if self.path.ends_with('\\') || self.path.ends_with('/') {
            new_fragments.push("");
        }

        if ci {
            Some(OsPath::with_kind(
                new_fragments.join("\\"),
                OsPathKind::Unknown,
            ))
        } else {
            Some(OsPath::with_kind(
                new_fragments.join("/"),
                OsPathKind::Unknown,
            ))
        }
    }

    /// Upstream `PathEquals`: compares fragments, ignoring trailing
    /// separators; case-insensitive for Windows paths.
    pub(crate) fn path_equals(&self, other: &OsPath) -> bool {
        let a = self.fragments();
        let b = other.fragments();
        if a.len() != b.len() || self.is_rooted() != other.is_rooted() {
            return false;
        }
        let ci = self.case_insensitive(other);
        a.iter().zip(b.iter()).all(|(x, y)| {
            if ci {
                x.to_lowercase() == y.to_lowercase()
            } else {
                x == y
            }
        })
    }
}

/// Applies the `MapFrom` → `MapTo` mapping to `path` the way upstream does
/// (`new OsPath(MapTo) + (path - new OsPath(MapFrom))`). Without a `MapTo`
/// the path is returned unchanged.
pub(crate) fn map_path(path: &str, map_from: &str, map_to: &str) -> String {
    let original = OsPath::new(path);
    if map_to.trim().is_empty() {
        return original.full_path().to_string();
    }
    let relative = original
        .relative_to(&OsPath::new(map_from))
        .unwrap_or_else(|| original.clone());
    OsPath::new(map_to).join(&relative).full_path().to_string()
}

/// The parent directory of `path` (used as the series' root folder when the
/// root folder is not known).
pub(crate) fn parent_dir(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rfind(['/', '\\']) {
        Some(0) => trimmed[..1].to_string(),
        Some(idx) => {
            let parent = &trimmed[..idx];
            // Keep `C:\` rooted.
            if parent.len() == 2 && parent.ends_with(':') {
                trimmed[..=idx].to_string()
            } else {
                parent.to_string()
            }
        }
        None => String::new(),
    }
}

/// Upstream `string.GetRelativePath(child)`: `child` relative to `parent`.
pub(crate) fn relative_path(parent: &str, child: &str) -> String {
    let parent_path = OsPath::new(parent);
    let child_path = OsPath::new(child);
    let p = parent_path.fragments();
    let c = child_path.fragments();
    let ci = parent_path.case_insensitive(&child_path);
    let is_prefix = p.len() <= c.len()
        && p.iter().zip(c.iter()).all(|(a, b)| {
            if ci {
                a.to_lowercase() == b.to_lowercase()
            } else {
                a == b
            }
        });
    if is_prefix {
        let sep = if child_path.kind == OsPathKind::Windows {
            "\\"
        } else {
            "/"
        };
        c[p.len()..].join(sep)
    } else {
        child.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_unix_paths() {
        assert_eq!(map_path("/tv/Show", "/tv", "/data/tv"), "/data/tv/Show");
        assert_eq!(map_path("/tv", "/tv", "/data/tv"), "/data/tv");
        assert_eq!(map_path("/tv/Show", "", ""), "/tv/Show");
    }

    #[test]
    fn maps_unix_to_windows() {
        assert_eq!(
            map_path("/tv/Show", "/tv", "C:\\Media\\TV"),
            "C:\\Media\\TV\\Show"
        );
    }

    #[test]
    fn parent_and_relative() {
        assert_eq!(parent_dir("/tv/Show"), "/tv");
        assert_eq!(parent_dir("/tv/Show/"), "/tv");
        assert_eq!(parent_dir("C:\\Test\\TV\\Series"), "C:\\Test\\TV");
        assert_eq!(parent_dir("C:\\Series"), "C:\\");
        assert_eq!(relative_path("/tv", "/tv/Show"), "Show");
        assert_eq!(relative_path("C:\\Test\\TV", "C:\\Test\\TV\\Show"), "Show");
    }

    #[test]
    fn path_equality() {
        assert!(OsPath::new("/tv/").path_equals(&OsPath::new("/tv")));
        assert!(!OsPath::new("/TV").path_equals(&OsPath::new("/tv")));
        assert!(OsPath::new("C:\\TV").path_equals(&OsPath::new("c:\\tv\\")));
    }
}
