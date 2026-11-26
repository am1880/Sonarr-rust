//! Size-based rolling log files, as upstream's NLog file targets do them
//! (`ArchiveAboveSize = LogSizeLimit MB`, `MaxArchiveFiles = LogRotate`,
//! `ArchiveNumbering = Rolling`): when `sonarr.txt` would grow past the
//! limit it becomes `sonarr.0.txt`, the previous `sonarr.0.txt` becomes
//! `sonarr.1.txt`, and so on; the oldest archive beyond the limit is deleted.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// One rolling log file. Not thread-safe: owned by the log writer thread.
#[derive(Debug)]
pub struct RollingFile {
    path: PathBuf,
    max_bytes: u64,
    max_archives: usize,
    file: Option<File>,
    size: u64,
}

impl RollingFile {
    pub fn new(path: impl Into<PathBuf>, max_bytes: u64, max_archives: usize) -> Self {
        Self {
            path: path.into(),
            max_bytes: max_bytes.max(1),
            max_archives,
            file: None,
            size: 0,
        }
    }

    /// Path of archive `index` (`sonarr.txt` → `sonarr.<index>.txt`).
    pub fn archive_path(&self, index: usize) -> PathBuf {
        archive_path(&self.path, index)
    }

    /// Appends `data`, rotating first when it would exceed the size limit.
    pub fn write(&mut self, data: &[u8]) -> io::Result<()> {
        // Upstream keeps the file closed between writes, so deleting the log
        // files (UI "Clear logs") starts a fresh file; reopen when it is gone.
        if self.file.is_none() || !self.path.exists() {
            self.open()?;
        }
        if self.size > 0 && self.size + data.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        let file = match self.file.as_mut() {
            Some(f) => f,
            None => return Ok(()),
        };
        file.write_all(data)?;
        self.size += data.len() as u64;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }

    fn open(&mut self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.file = Some(file);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        if self.max_archives == 0 {
            remove_if_exists(&self.path)?;
        } else {
            remove_if_exists(&self.archive_path(self.max_archives - 1))?;
            for index in (0..self.max_archives - 1).rev() {
                let from = self.archive_path(index);
                if from.exists() {
                    fs::rename(&from, self.archive_path(index + 1))?;
                }
            }
            fs::rename(&self.path, self.archive_path(0))?;
        }
        self.open()
    }
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `dir/sonarr.debug.txt` → `dir/sonarr.debug.<index>.txt`.
pub fn archive_path(path: &Path, index: usize) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = match path.extension() {
        Some(ext) => format!("{stem}.{index}.{}", ext.to_string_lossy()),
        None => format!("{stem}.{index}"),
    };
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_names_match_nlog_rolling() {
        assert_eq!(
            archive_path(Path::new("/c/logs/sonarr.txt"), 0),
            PathBuf::from("/c/logs/sonarr.0.txt")
        );
        assert_eq!(
            archive_path(Path::new("/c/logs/sonarr.debug.txt"), 3),
            PathBuf::from("/c/logs/sonarr.debug.3.txt")
        );
    }

    #[test]
    fn rotates_and_limits_archives() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("sonarr.txt");
        let mut file = RollingFile::new(&path, 10, 2);
        for line in ["aaaaaaaa\n", "bbbbbbbb\n", "cccccccc\n", "dddddddd\n"] {
            file.write(line.as_bytes()).unwrap();
        }
        file.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "dddddddd\n");
        assert_eq!(
            fs::read_to_string(file.archive_path(0)).unwrap(),
            "cccccccc\n"
        );
        assert_eq!(
            fs::read_to_string(file.archive_path(1)).unwrap(),
            "bbbbbbbb\n"
        );
        assert!(!file.archive_path(2).exists());
    }

    #[test]
    fn appends_to_existing_file_and_counts_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sonarr.txt");
        fs::write(&path, "123456789\n").unwrap();
        let mut file = RollingFile::new(&path, 15, 1);
        file.write(b"abcdefgh\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "abcdefgh\n");
        assert_eq!(
            fs::read_to_string(file.archive_path(0)).unwrap(),
            "123456789\n"
        );
    }

    #[test]
    fn zero_archives_truncates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sonarr.txt");
        let mut file = RollingFile::new(&path, 5, 0);
        file.write(b"1234\n").unwrap();
        file.write(b"5678\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "5678\n");
        assert!(!file.archive_path(0).exists());
    }
}
