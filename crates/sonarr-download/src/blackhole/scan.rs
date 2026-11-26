//! Watch-folder scanning (`ScanWatchFolder`, `WatchFolderItem`).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;

use crate::sabnzbd::shared::clean_file_name;
use crate::{DownloadClientError, DownloadItemStatus};

/// How long scan results are kept between scans.
const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
/// After this long without changes an item is no longer re-hashed.
const RECHECK_WINDOW: Duration = Duration::from_secs(60 * 60);

/// An item found in a watch folder (`WatchFolderItem`).
#[derive(Debug, Clone, PartialEq)]
pub struct WatchFolderItem {
    /// `<name>_<.NET ticks of creation (folders) / last write (files)>`.
    pub download_id: String,
    pub title: String,
    pub total_size: i64,
    pub remaining_time: Option<Duration>,
    pub output_path: String,
    pub status: DownloadItemStatus,
    /// When the item's content last changed (`None`: unknown / long ago).
    pub last_changed: Option<Instant>,
    pub hash: String,
}

type FolderCache = HashMap<String, (Instant, Vec<WatchFolderItem>)>;

/// Scans a watch folder for completed downloads, treating items whose
/// content changed within the wait period (or whose files are locked) as
/// still downloading (`ScanWatchFolder`).
///
/// Results are cached per folder between scans, so one scanner should be
/// shared by every client: [`ScanWatchFolder::shared`] returns the
/// process-wide instance.
#[derive(Debug, Default)]
pub struct ScanWatchFolder {
    cache: Mutex<FolderCache>,
}

static SHARED: LazyLock<Arc<ScanWatchFolder>> =
    LazyLock::new(|| Arc::new(ScanWatchFolder::default()));

impl ScanWatchFolder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The process-wide scanner (upstream registers it as a singleton).
    pub fn shared() -> Arc<ScanWatchFolder> {
        SHARED.clone()
    }

    /// Upstream `GetItems`.
    pub async fn get_items(
        &self,
        watch_folder: &str,
        wait_period: Duration,
    ) -> Result<Vec<WatchFolderItem>, DownloadClientError> {
        let last_items: HashMap<String, WatchFolderItem> = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.get(watch_folder).cloned())
            .filter(|(at, _)| at.elapsed() < CACHE_TTL)
            .map(|(_, items)| {
                items
                    .into_iter()
                    .map(|i| (i.download_id.clone(), i))
                    .collect()
            })
            .unwrap_or_default();

        let folder = watch_folder.to_string();
        let scanned = tokio::task::spawn_blocking(move || scan(&folder, &last_items, wait_period))
            .await
            .map_err(|e| DownloadClientError::Other(format!("watch folder scan failed: {e}")))??;

        // Keep the last item per id, in first-seen order.
        let mut items: Vec<WatchFolderItem> = Vec::with_capacity(scanned.len());
        let mut index: HashMap<String, usize> = HashMap::new();
        for item in scanned {
            match index.get(&item.download_id) {
                Some(&i) => items[i] = item,
                None => {
                    index.insert(item.download_id.clone(), items.len());
                    items.push(item);
                }
            }
        }

        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|_, (at, _)| at.elapsed() < CACHE_TTL);
            cache.insert(watch_folder.to_string(), (Instant::now(), items.clone()));
        }

        Ok(items)
    }
}

/// .NET `DateTime.Ticks` (100ns units since 0001-01-01) for a UTC time.
pub(crate) fn dotnet_ticks(time: SystemTime) -> i64 {
    const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => UNIX_EPOCH_TICKS + (d.as_nanos() / 100) as i64,
        Err(e) => UNIX_EPOCH_TICKS - (e.duration().as_nanos() / 100) as i64,
    }
}

fn regex(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

static EXCLUDED_EXTRAS_SUBFOLDER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(
        r"(?i)(?:\\|/|^)(?:extras|extrafanart|behind the scenes|deleted scenes|featurettes|interviews|other|scenes|samples|shorts|trailers|theme[-_. ]music|backdrops)(?:\\|/)",
    )
});
static EXCLUDED_SUBFOLDERS: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)(?:\\|/|^)(?:@eadir|\.@__thumb|plex versions|\.[^\\/]+)(?:\\|/)"));
static EXCLUDED_EXTRA_FILES: LazyLock<Option<Regex>> = LazyLock::new(|| {
    regex(
        r"(?i)(-(trailer|other|behindthescenes|deleted|featurette|interview|scene|short)\.[^.]+$)",
    )
});
static EXCLUDED_FILES: LazyLock<Option<Regex>> =
    LazyLock::new(|| regex(r"(?i)^\.(_|unmanic|DS_Store$)|^Thumbs\.db$"));

fn is_match(re: &LazyLock<Option<Regex>>, text: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(text))
}

/// Upstream `SpecialFolders.IsSpecialFolder`.
pub(crate) fn is_special_folder(name: &str) -> bool {
    const SPECIAL: [&str; 20] = [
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
    SPECIAL.contains(&name.to_lowercase().as_str())
}

/// Upstream `MediaFileExtensions.Extensions`.
pub(crate) fn is_video_file(path: &Path) -> bool {
    const EXTENSIONS: [&str; 46] = [
        "webm", "m4v", "3gp", "nsv", "ty", "strm", "rm", "rmvb", "m3u", "ifo", "mov", "qt", "divx",
        "xvid", "bivx", "nrg", "pva", "wmv", "asf", "asx", "ogm", "ogv", "m2v", "avi", "bin",
        "dat", "dvr-ms", "mpg", "mpeg", "mp4", "avc", "vp3", "svq3", "nuv", "viv", "dv", "fli",
        "flv", "wpl", "img", "iso", "vob", "mkv", "ts", "wtv", "m2ts",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Upstream `DiskScanService.FilterPaths` (with extras filtering).
fn filter_paths(base: &Path, paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter(|path| {
            let relative = path
                .strip_prefix(base)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_else(|_| path.to_string_lossy().into_owned());
            let relative = relative.trim_matches(['\\', '/']);
            let name = file_name(path);
            !is_match(&EXCLUDED_SUBFOLDERS, relative)
                && !is_match(&EXCLUDED_FILES, &name)
                && !is_match(&EXCLUDED_EXTRAS_SUBFOLDER, relative)
                && !is_match(&EXCLUDED_EXTRA_FILES, &name)
        })
        .collect()
}

fn list_dir(path: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let p = entry.path();
        match fs::metadata(&p) {
            Ok(m) if m.is_dir() => dirs.push(p),
            Ok(m) if m.is_file() => files.push(p),
            _ => {}
        }
    }
    dirs.sort();
    files.sort();
    Ok((dirs, files))
}

fn files_recursive(path: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let (dirs, files) = list_dir(path)?;
    out.extend(files);
    for dir in dirs {
        files_recursive(&dir, out)?;
    }
    Ok(())
}

fn file_size(path: &Path) -> i64 {
    fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0)
}

fn last_write_ticks(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(dotnet_ticks)
}

/// Upstream `DiskProviderBase.IsFileLocked`: the file cannot be opened, or
/// another process holds an exclusive lock on it.
pub(crate) fn is_file_locked(path: &Path) -> bool {
    match fs::File::open(path) {
        Ok(file) => matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)),
        Err(_) => true,
    }
}

fn hash_file(path: &Path, hasher: &mut DefaultHasher) {
    path.hash(hasher);
    last_write_ticks(path).hash(hasher);
    file_size(path).hash(hasher);
}

fn folder_hash(folder: &Path, files: &[PathBuf]) -> String {
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    // FolderGetLastWrite: newest file, or the folder itself when empty.
    let last_write = files
        .iter()
        .filter_map(|f| last_write_ticks(f))
        .max()
        .or_else(|| last_write_ticks(folder));
    last_write.hash(&mut hasher);
    let mut sorted: Vec<&PathBuf> = files.iter().collect();
    sorted.sort();
    for file in sorted {
        hash_file(file, &mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

fn single_file_hash(path: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    hash_file(path, &mut hasher);
    format!("{:016x}", hasher.finish())
}

fn pre_check_expiry(new: &mut WatchFolderItem, old: Option<&WatchFolderItem>) -> bool {
    let Some(old) = old else {
        return true;
    };
    if old
        .last_changed
        .is_some_and(|t| t.elapsed() < RECHECK_WINDOW)
    {
        return true;
    }
    new.total_size = old.total_size;
    new.hash = old.hash.clone();
    false
}

fn update_expiry(new: &mut WatchFolderItem, old: Option<&WatchFolderItem>, wait_period: Duration) {
    new.last_changed = match old {
        Some(old) if old.hash == new.hash => old.last_changed,
        _ => Some(Instant::now()),
    };
    let elapsed = new.last_changed.map(|t| t.elapsed());
    let remaining = match elapsed {
        Some(elapsed) => wait_period.checked_sub(elapsed),
        None => None,
    };
    if let Some(remaining) = remaining.filter(|r| !r.is_zero()) {
        new.remaining_time = Some(remaining);
        new.status = DownloadItemStatus::Downloading;
    }
}

fn scan(
    watch_folder: &str,
    last_items: &HashMap<String, WatchFolderItem>,
    wait_period: Duration,
) -> Result<Vec<WatchFolderItem>, DownloadClientError> {
    let base = Path::new(watch_folder);
    let (dirs, files) = list_dir(base)?;
    let mut items = Vec::new();

    for folder in filter_paths(base, dirs) {
        let folder_name = file_name(&folder);
        if is_special_folder(&folder_name) {
            continue;
        }
        let meta = fs::metadata(&folder)?;
        let created = meta
            .created()
            .or_else(|_| meta.modified())
            .map(dotnet_ticks)
            .unwrap_or(0);

        let mut item = WatchFolderItem {
            download_id: format!("{folder_name}_{created}"),
            title: clean_file_name(&folder_name),
            total_size: 0,
            remaining_time: Some(Duration::ZERO),
            output_path: folder.to_string_lossy().into_owned(),
            status: DownloadItemStatus::Completed,
            last_changed: None,
            hash: String::new(),
        };

        let old = last_items.get(&item.download_id);
        if pre_check_expiry(&mut item, old) {
            let mut folder_files = Vec::new();
            files_recursive(&folder, &mut folder_files)?;
            item.total_size = folder_files.iter().map(|f| file_size(f)).sum();
            item.hash = folder_hash(&folder, &folder_files);
            if folder_files.iter().any(|f| is_file_locked(f)) {
                item.status = DownloadItemStatus::Downloading;
                item.remaining_time = None;
            }
            update_expiry(&mut item, old, wait_period);
        }
        items.push(item);
    }

    let video_files: Vec<PathBuf> = files.into_iter().filter(|f| is_video_file(f)).collect();
    for video in filter_paths(base, video_files) {
        let name = file_name(&video);
        let mut item = WatchFolderItem {
            download_id: format!("{name}_{}", last_write_ticks(&video).unwrap_or(0)),
            title: clean_file_name(&name),
            total_size: 0,
            remaining_time: Some(Duration::ZERO),
            output_path: video.to_string_lossy().into_owned(),
            status: DownloadItemStatus::Completed,
            last_changed: None,
            hash: String::new(),
        };

        let old = last_items.get(&item.download_id);
        if pre_check_expiry(&mut item, old) {
            item.total_size = file_size(&video);
            item.hash = single_file_hash(&video);
            if is_file_locked(&video) {
                item.status = DownloadItemStatus::Downloading;
            }
            update_expiry(&mut item, old, wait_period);
        }
        items.push(item);
    }

    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_match_dotnet() {
        assert_eq!(dotnet_ticks(UNIX_EPOCH), 621_355_968_000_000_000);
        assert_eq!(
            dotnet_ticks(UNIX_EPOCH + Duration::from_secs(1)),
            621_355_968_010_000_000
        );
    }

    #[test]
    fn filters() {
        assert!(is_special_folder("@eaDir"));
        assert!(is_special_folder(".@__thumb"));
        assert!(!is_special_folder("Series.S01E01"));
        assert!(is_video_file(Path::new("a/b.MKV")));
        assert!(!is_video_file(Path::new("a/b.nfo")));
        let base = Path::new("/w");
        let kept = filter_paths(
            base,
            vec![
                PathBuf::from("/w/show.mkv"),
                PathBuf::from("/w/show-trailer.mkv"),
                PathBuf::from("/w/._show.mkv"),
                PathBuf::from("/w/.hidden/show.mkv"),
            ],
        );
        assert_eq!(kept, vec![PathBuf::from("/w/show.mkv")]);
    }
}
