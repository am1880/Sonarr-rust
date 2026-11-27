//! Single-instance policy and PID file (upstream `SingleInstancePolicy`,
//! `PidFileProvider` and `Startup.EnsureSingleInstance`).
//!
//! Upstream looks for other processes named `Sonarr` and, off Windows,
//! writes `<data>/sonarr.pid`. Here the check is scoped to the data folder,
//! which is what actually must not be shared (two processes on one
//! `sonarr.db`): `sonarr.pid` is held with an exclusive advisory lock
//! (`flock`) for the life of the process, so a second process on the same
//! folder sees the lock. The kernel drops the lock when a process dies, so a
//! stale PID file left by a crash or `SIGKILL` never blocks a start.
//!
//! - default: a second instance logs upstream's "Another instance of Sonarr
//!   is already running." and exits (upstream's `TerminateApplicationException`,
//!   exit code 0);
//! - `-terminateexisting`: the other instance is stopped (SIGTERM, then
//!   SIGKILL after 15 s) and this one starts;
//! - `-nosingleinstancecheck`: no check; the PID file is still written.
//!
//! The PID file is removed when the process exits normally.

use std::fs::File;
use std::path::{Path, PathBuf};

/// Upstream's file name.
pub const PID_FILE: &str = "sonarr.pid";

/// Why this process must not start.
#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    /// Another instance holds the data folder.
    #[error("Another instance is already running")]
    AlreadyRunning { pid: Option<i32> },

    /// Upstream: `SonarrStartupException("Unable to write PID file {0}")`.
    #[error("Sonarr failed to start: Unable to write PID file {path}: {source}")]
    PidFile {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Sonarr failed to start: the other instance (PID {pid}) could not be terminated")]
    TerminateFailed { pid: i32 },
}

/// Holds the lock and removes the PID file on drop.
#[derive(Debug, Default)]
pub struct InstanceGuard {
    held: Option<(File, PathBuf)>,
}

impl InstanceGuard {
    /// Whether this process holds the data-folder lock.
    #[cfg(test)]
    pub fn is_locked(&self) -> bool {
        self.held.is_some()
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some((file, path)) = self.held.take() {
            // Remove while still holding the lock, so a new instance never
            // sees our PID in a file it has locked.
            let _ = std::fs::remove_file(&path);
            drop(file);
        }
    }
}

/// How to treat another instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub no_single_instance_check: bool,
    pub terminate_existing: bool,
}

#[cfg(unix)]
mod imp {
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    use rustix::fs::{flock, FlockOperation};
    use rustix::process::{kill_process, Pid, Signal};

    use super::*;

    const TERMINATE_TIMEOUT: Duration = Duration::from_secs(15);
    const KILL_TIMEOUT: Duration = Duration::from_secs(5);

    /// `Ok(false)` when another open file holds the lock. File systems
    /// without `flock` support (some network mounts) report an error.
    fn try_lock(file: &File) -> std::io::Result<bool> {
        match flock(file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(true),
            Err(rustix::io::Errno::WOULDBLOCK) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn read_pid(file: &mut File) -> Option<i32> {
        let mut text = String::new();
        file.seek(SeekFrom::Start(0)).ok()?;
        file.read_to_string(&mut text).ok()?;
        text.trim().parse().ok().filter(|p: &i32| *p > 0)
    }

    fn open(path: &Path) -> std::io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o644)
            .open(path)
    }

    /// Whether `file` is still the file at `path` (an exiting instance
    /// removes the PID file before it releases the lock).
    fn is_current(file: &File, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        match (file.metadata(), std::fs::metadata(path)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }

    /// Opens `path` and tries to lock it: `(file, true)` when this process
    /// now holds the lock on the file at `path`, `(file, false)` when
    /// another holds it.
    fn open_and_lock(path: &Path) -> std::io::Result<(File, bool)> {
        let mut attempts = 0;
        loop {
            let file = open(path)?;
            if !try_lock(&file)? {
                return Ok((file, false));
            }
            attempts += 1;
            if is_current(&file, path) || attempts >= 10 {
                return Ok((file, true));
            }
        }
    }

    /// Waits until the holder of `file`'s lock is gone.
    fn wait_for_release(file: &File, timeout: Duration) -> std::io::Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            if try_lock(file)? {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Stops the instance with `pid` (holding `file`'s lock).
    fn terminate(file: &File, pid: Option<i32>, path: &Path) -> Result<(), InstanceError> {
        let target = pid
            .filter(|p| *p != std::process::id() as i32)
            .and_then(Pid::from_raw);
        let Some(target) = target else {
            return Err(InstanceError::AlreadyRunning { pid });
        };
        let raw = target.as_raw_nonzero().get();
        tracing::info!(target: "sonarr::SingleInstancePolicy", "Terminating the other instance of Sonarr (PID {raw})");
        let io = |source: std::io::Error| InstanceError::PidFile {
            path: path.display().to_string(),
            source,
        };
        let _ = kill_process(target, Signal::TERM);
        if wait_for_release(file, TERMINATE_TIMEOUT).map_err(io)? {
            return Ok(());
        }
        let _ = kill_process(target, Signal::KILL);
        if wait_for_release(file, KILL_TIMEOUT).map_err(io)? {
            return Ok(());
        }
        Err(InstanceError::TerminateFailed { pid: raw })
    }

    pub fn acquire(app_data: &Path, policy: Policy) -> Result<InstanceGuard, InstanceError> {
        let path = app_data.join(PID_FILE);
        let pid_error = |source: std::io::Error| InstanceError::PidFile {
            path: path.display().to_string(),
            source,
        };

        // Upstream fails the start when the PID file cannot be written.
        let probe = open(&path).map_err(pid_error)?;
        let (mut file, mut locked) = match open_and_lock(&path) {
            Ok(opened) => opened,
            Err(e) => {
                // Do not refuse to start on a file system that cannot lock
                // (some network mounts), as upstream carries on when its
                // process check fails.
                tracing::warn!(
                    target: "sonarr::SingleInstancePolicy",
                    "Failed to check for multiple instances of Sonarr: cannot lock {}: {e}",
                    path.display()
                );
                return write_pid(probe, &path, true);
            }
        };
        drop(probe);
        if !locked && !policy.no_single_instance_check {
            let other = read_pid(&mut file);
            tracing::info!(target: "sonarr::SingleInstancePolicy", "1 instance(s) of Sonarr are running");
            if !policy.terminate_existing {
                tracing::warn!(target: "sonarr::SingleInstancePolicy", "Another instance of Sonarr is already running.");
                return Err(InstanceError::AlreadyRunning { pid: other });
            }
            terminate(&file, other, &path)?;
            drop(file);
            (file, locked) = open_and_lock(&path).map_err(pid_error)?;
            if !locked {
                // A third instance got there first.
                return Err(InstanceError::AlreadyRunning {
                    pid: read_pid(&mut file),
                });
            }
        } else if !locked {
            tracing::debug!(target: "sonarr::SingleInstancePolicy", "Another instance of Sonarr is already running.");
        }

        // Without the lock (-nosingleinstancecheck next to a running
        // instance) the file is not ours to remove.
        write_pid(file, &path, locked)
    }

    fn write_pid(mut file: File, path: &Path, owned: bool) -> Result<InstanceGuard, InstanceError> {
        let pid_error = |source: std::io::Error| InstanceError::PidFile {
            path: path.display().to_string(),
            source,
        };
        file.set_len(0).map_err(pid_error)?;
        file.seek(SeekFrom::Start(0)).map_err(pid_error)?;
        file.write_all(std::process::id().to_string().as_bytes())
            .map_err(pid_error)?;
        file.flush().map_err(pid_error)?;
        Ok(InstanceGuard {
            held: owned.then(|| (file, path.to_path_buf())),
        })
    }
}

#[cfg(unix)]
pub use imp::acquire;

/// Upstream writes no PID file on Windows and checks processes by name;
/// neither applies to this build there.
#[cfg(not(unix))]
pub fn acquire(_app_data: &Path, _policy: Policy) -> Result<InstanceGuard, InstanceError> {
    Ok(InstanceGuard::default())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const CHECK: Policy = Policy {
        no_single_instance_check: false,
        terminate_existing: false,
    };

    #[test]
    fn writes_the_pid_and_removes_it_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let guard = acquire(dir.path(), CHECK).unwrap();
        assert!(guard.is_locked());
        let text = std::fs::read_to_string(dir.path().join(PID_FILE)).unwrap();
        assert_eq!(text, std::process::id().to_string());
        drop(guard);
        assert!(!dir.path().join(PID_FILE).exists());
    }

    #[test]
    fn a_second_holder_is_refused_unless_the_check_is_off() {
        let dir = tempfile::tempdir().unwrap();
        // flock locks belong to the open file description, so a second
        // open in the same process conflicts like another process would.
        let first = acquire(dir.path(), CHECK).unwrap();
        match acquire(dir.path(), CHECK) {
            Err(InstanceError::AlreadyRunning { pid }) => {
                assert_eq!(pid, Some(std::process::id() as i32))
            }
            other => panic!("expected AlreadyRunning, got {other:?}"),
        }
        let unchecked = acquire(
            dir.path(),
            Policy {
                no_single_instance_check: true,
                terminate_existing: false,
            },
        )
        .unwrap();
        assert!(!unchecked.is_locked());
        drop(unchecked);
        // The unlocked guard leaves the file to its owner.
        assert!(dir.path().join(PID_FILE).exists());
        drop(first);
        assert!(acquire(dir.path(), CHECK).unwrap().is_locked());
    }

    #[test]
    fn a_stale_pid_file_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PID_FILE), "999999").unwrap();
        assert!(acquire(dir.path(), CHECK).unwrap().is_locked());
    }

    #[test]
    fn unwritable_folder_is_a_startup_error() {
        let err = acquire(Path::new("/nonexistent/sonarr-data"), CHECK).unwrap_err();
        assert!(err
            .to_string()
            .starts_with("Sonarr failed to start: Unable to write PID file"));
    }
}
