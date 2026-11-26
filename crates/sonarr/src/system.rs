//! Runtime facts for `GET /api/v3/system/status` and the `/ping` database
//! check: upstream's `OsInfo` (+ `ReleaseFileVersionAdapter`),
//! `DeploymentInfoProvider`, `RuntimeInfo`, `AppFolderInfo` and
//! `IMainDatabase`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sonarr_api::resources::{DatabaseType, RuntimeMode, UpdateMechanism as ApiUpdateMechanism};
use sonarr_api::services::{ServiceError, SystemInfo, SystemInfoProvider};
use sonarr_api::ApiError;
use sonarr_db::Database;

use crate::config::UpdateMechanism;

/// Upstream `PingController` caches the `Config` read for 5 s.
const PING_CACHE: Duration = Duration::from_secs(5);

/// Upstream `OsInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsInfo {
    pub name: String,
    pub version: String,
    pub full_name: String,
    pub is_docker: bool,
    pub is_podman: bool,
    pub is_containerized: bool,
}

impl OsInfo {
    /// Reads `/etc/*release` and the container markers of this machine.
    pub fn detect() -> Self {
        let mut info = read_release_files(Path::new("/etc")).unwrap_or_else(|| {
            let name = default_os_name().to_string();
            OsVersion {
                name: name.clone(),
                version: String::new(),
                full_name: name,
            }
        });
        // Upstream keeps the raw value; strip the quotes os-release allows
        // (`VERSION_ID="12"`) so the UI shows `12`.
        for value in [&mut info.name, &mut info.version, &mut info.full_name] {
            *value = value.trim_matches('"').to_string();
        }
        let env = |name: &str| std::env::var(name).ok();
        let (is_docker, is_podman, is_containerized) = if cfg!(target_os = "linux") {
            container_markers(Path::new("/"), env)
        } else {
            (false, false, false)
        };
        Self {
            name: info.name,
            version: info.version,
            full_name: info.full_name,
            is_docker,
            is_podman,
            is_containerized,
        }
    }
}

fn default_os_name() -> &'static str {
    // Upstream's `Os` enum name when no release file is found.
    if cfg!(target_os = "macos") {
        "Osx"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "freebsd") {
        "Bsd"
    } else if cfg!(target_env = "musl") {
        "LinuxMusl"
    } else {
        "Linux"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OsVersion {
    name: String,
    version: String,
    full_name: String,
}

/// `ReleaseFileVersionAdapter.Read`: every `/etc/*release` file, keys `ID`,
/// `PRETTY_NAME` and `VERSION_ID`; `None` when none is found.
fn read_release_files(etc: &Path) -> Option<OsVersion> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(etc)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .map(|n| n.to_string_lossy().ends_with("release"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();

    let mut result = OsVersion {
        name: "Linux".to_string(),
        version: String::new(),
        full_name: String::new(),
    };
    let mut success = false;
    for file in files {
        let Ok(content) = std::fs::read_to_string(&file) else {
            continue;
        };
        for line in content.lines() {
            let mut parts = line.split('=');
            let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
                continue;
            };
            if value.trim().is_empty() {
                continue;
            }
            match key {
                "ID" => result.name = value.to_string(),
                "PRETTY_NAME" => result.full_name = value.to_string(),
                "VERSION_ID" => result.version = value.to_string(),
                _ => continue,
            }
            success = true;
        }
    }
    success.then_some(result)
}

/// Upstream's Docker / Podman detection (`OsInfo` constructor).
fn container_markers(root: &Path, env: impl Fn(&str) -> Option<String>) -> (bool, bool, bool) {
    let is_docker = root.join(".dockerenv").exists()
        || std::fs::read_to_string(root.join("proc/1/cgroup"))
            .map(|c| c.contains("/docker/"))
            .unwrap_or(false);
    let is_podman = root.join("run/.containerenv").exists() || env("container").is_some();
    let dotnet_flag = matches!(
        env("DOTNET_RUNNING_IN_CONTAINER").as_deref(),
        Some("true") | Some("1")
    );
    (is_docker, is_podman, is_docker || is_podman || dotnet_flag)
}

/// Upstream `DeploymentInfoProvider`: `package_info` next to the `bin`
/// folder (`/app/sonarr/package_info` for `/app/sonarr/bin/sonarr`) and
/// `release_info` inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentInfo {
    pub package_version: Option<String>,
    pub package_author: Option<String>,
    pub package_global_message: Option<String>,
    pub package_branch: Option<String>,
    pub package_update_mechanism: UpdateMechanism,
    pub package_update_mechanism_message: Option<String>,
    pub release_version: Option<String>,
    pub release_branch: Option<String>,
    pub default_branch: String,
}

impl DeploymentInfo {
    pub fn read(startup_folder: &Path) -> Self {
        let mut info = DeploymentInfo {
            package_version: None,
            package_author: None,
            package_global_message: None,
            package_branch: None,
            package_update_mechanism: UpdateMechanism::BuiltIn,
            package_update_mechanism_message: None,
            release_version: None,
            release_branch: None,
            default_branch: "main".to_string(),
        };

        let in_bin = startup_folder
            .file_name()
            .map(|n| n == "bin")
            .unwrap_or(false);
        let package_info = startup_folder.parent().map(|p| p.join("package_info"));
        if let (true, Some(path)) = (in_bin, package_info) {
            if let Ok(data) = std::fs::read_to_string(path) {
                info.package_version = read_value(&data, "PackageVersion");
                info.package_author = read_value(&data, "PackageAuthor");
                info.package_global_message = read_value(&data, "PackageGlobalMessage");
                info.package_update_mechanism = read_value(&data, "UpdateMethod")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(UpdateMechanism::BuiltIn);
                info.package_update_mechanism_message = read_value(&data, "UpdateMethodMessage");
                info.package_branch = read_value(&data, "Branch");
                info.release_version = read_value(&data, "ReleaseVersion");
                if let Some(branch) = non_blank(&info.package_branch) {
                    info.default_branch = branch;
                }
            }
        }

        if let Ok(data) = std::fs::read_to_string(startup_folder.join("release_info")) {
            if let Some(v) = read_value(&data, "ReleaseVersion") {
                info.release_version = Some(v);
            }
            info.release_branch = read_value(&data, "Branch");
            if let Some(branch) = non_blank(&info.release_branch) {
                info.default_branch = branch;
            }
        }
        info
    }
}

fn non_blank(value: &Option<String>) -> Option<String> {
    value.as_ref().filter(|v| !v.trim().is_empty()).cloned()
}

/// `^key=(.*)$` (multiline), trimmed.
fn read_value(data: &str, key: &str) -> Option<String> {
    data.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map(|v| v.trim().to_string())
}

pub fn api_update_mechanism(m: UpdateMechanism) -> ApiUpdateMechanism {
    match m {
        UpdateMechanism::BuiltIn => ApiUpdateMechanism::BuiltIn,
        UpdateMechanism::Script => ApiUpdateMechanism::Script,
        UpdateMechanism::External => ApiUpdateMechanism::External,
        UpdateMechanism::Apt => ApiUpdateMechanism::Apt,
        UpdateMechanism::Docker => ApiUpdateMechanism::Docker,
    }
}

/// Facts that do not change while the process runs.
#[derive(Debug, Clone)]
pub struct HostInfo {
    pub startup_folder: PathBuf,
    pub app_data: PathBuf,
    pub os: OsInfo,
    pub deployment: DeploymentInfo,
    pub start_time: DateTime<Utc>,
    pub is_admin: bool,
}

impl HostInfo {
    pub fn detect(app_data: &Path, start_time: DateTime<Utc>) -> Self {
        Self {
            startup_folder: startup_folder(),
            app_data: app_data.to_path_buf(),
            os: OsInfo::detect(),
            deployment: DeploymentInfo::read(&startup_folder()),
            start_time,
            is_admin: rustix::process::geteuid().is_root(),
        }
    }
}

/// `AppFolderInfo.StartUpFolder`: the folder holding the executable.
pub fn startup_folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::canonicalize(&p).ok().or(Some(p)))
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Compile-time rustc version (from `build.rs`), e.g. `1.97.0`.
pub fn runtime_version() -> &'static str {
    env!("SONARR_RUSTC_VERSION")
}

/// The real [`SystemInfoProvider`].
pub struct RuntimeSystemInfo {
    host: HostInfo,
    main_db: Database,
    database_version: Option<String>,
    migration_version: i32,
    last_ping: Mutex<Option<Instant>>,
}

impl RuntimeSystemInfo {
    /// Reads the SQLite and schema versions once.
    pub async fn new(host: HostInfo, main_db: Database) -> anyhow::Result<Self> {
        let database_version: String = sqlx::query_scalar("select sqlite_version()")
            .fetch_one(main_db.pool())
            .await?;
        let migration_version = i32::try_from(main_db.upstream_version().await?).unwrap_or(0);
        Ok(Self {
            host,
            main_db,
            database_version: Some(database_version),
            migration_version,
            last_ping: Mutex::new(None),
        })
    }

    fn cached_ping(&self) -> bool {
        match self.last_ping.lock() {
            Ok(guard) => guard.map(|t| t.elapsed() < PING_CACHE).unwrap_or(false),
            Err(_) => false,
        }
    }
}

#[async_trait]
impl SystemInfoProvider for RuntimeSystemInfo {
    async fn system_info(&self) -> Result<SystemInfo, ServiceError> {
        let host = &self.host;
        let d = &host.deployment;
        Ok(SystemInfo {
            app_name: "Sonarr".to_string(),
            startup_path: host.startup_folder.display().to_string(),
            app_data: host.app_data.display().to_string(),
            os_name: host.os.name.clone(),
            os_version: host.os.version.clone(),
            is_admin: host.is_admin,
            // .NET's Environment.UserInteractive is always true off Windows.
            is_user_interactive: true,
            is_linux: cfg!(any(target_os = "linux", target_os = "freebsd")),
            is_osx: cfg!(target_os = "macos"),
            is_windows: cfg!(target_os = "windows"),
            is_docker: host.os.is_docker,
            is_containerized: host.os.is_containerized,
            mode: RuntimeMode::Console,
            runtime_name: "rust".to_string(),
            runtime_version: runtime_version().to_string(),
            start_time: host.start_time,
            database_type: DatabaseType::SQLite,
            database_version: self.database_version.clone(),
            migration_version: self.migration_version,
            package_version: d.package_version.clone(),
            package_author: d.package_author.clone(),
            package_update_mechanism: api_update_mechanism(d.package_update_mechanism),
            package_update_mechanism_message: d.package_update_mechanism_message.clone(),
        })
    }

    async fn ping(&self) -> Result<(), ServiceError> {
        if self.cached_ping() {
            return Ok(());
        }
        let result: Result<Vec<String>, _> = sqlx::query_scalar(r#"SELECT "Key" FROM "Config""#)
            .fetch_all(self.main_db.pool())
            .await;
        match result {
            Ok(_) => {
                if let Ok(mut guard) = self.last_ping.lock() {
                    *guard = Some(Instant::now());
                }
                Ok(())
            }
            Err(e) => {
                tracing::warn!("Ping database check failed: {e}");
                Err(ApiError::Internal(e.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_os_release() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("os-release"),
            "NAME=\"Alpine Linux\"\nID=alpine\nVERSION_ID=3.22.0\nPRETTY_NAME=\"Alpine Linux v3.22\"\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("hostname"), "ID=ignored\n").unwrap();
        let v = read_release_files(dir.path()).unwrap();
        assert_eq!(v.name, "alpine");
        assert_eq!(v.version, "3.22.0");
        assert_eq!(v.full_name, "\"Alpine Linux v3.22\"");

        let empty = tempfile::tempdir().unwrap();
        assert_eq!(read_release_files(empty.path()), None);
    }

    #[test]
    fn detects_containers_like_upstream() {
        let root = tempfile::tempdir().unwrap();
        let none = |_: &str| None;
        assert_eq!(container_markers(root.path(), none), (false, false, false));

        std::fs::create_dir_all(root.path().join("proc/1")).unwrap();
        std::fs::write(
            root.path().join("proc/1/cgroup"),
            "12:pids:/docker/0123abcd\n",
        )
        .unwrap();
        assert_eq!(container_markers(root.path(), none), (true, false, true));

        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join(".dockerenv"), "").unwrap();
        assert!(container_markers(other.path(), none).0);

        let podman = tempfile::tempdir().unwrap();
        let env = |n: &str| (n == "container").then(|| "podman".to_string());
        assert_eq!(container_markers(podman.path(), env), (false, true, true));

        let dotnet = |n: &str| (n == "DOTNET_RUNNING_IN_CONTAINER").then(|| "true".to_string());
        assert_eq!(
            container_markers(podman.path(), dotnet),
            (false, false, true)
        );
    }

    #[test]
    fn reads_package_info_next_to_bin() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(
            dir.path().join("package_info"),
            "PackageVersion=1.2.3\nPackageAuthor=[me](https://x)\nUpdateMethod=Docker\nBranch=develop\nPackageGlobalMessage=Warn:Hello\n",
        )
        .unwrap();
        let info = DeploymentInfo::read(&bin);
        assert_eq!(info.package_version.as_deref(), Some("1.2.3"));
        assert_eq!(info.package_author.as_deref(), Some("[me](https://x)"));
        assert_eq!(info.package_update_mechanism, UpdateMechanism::Docker);
        assert_eq!(info.package_global_message.as_deref(), Some("Warn:Hello"));
        assert_eq!(info.default_branch, "develop");

        // Only read when the executable lives in a folder called `bin`.
        let not_bin = DeploymentInfo::read(dir.path());
        assert_eq!(not_bin.package_version, None);
        assert_eq!(not_bin.package_update_mechanism, UpdateMechanism::BuiltIn);
        assert_eq!(not_bin.default_branch, "main");
    }

    #[test]
    fn release_info_overrides_branch() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("release_info"),
            "ReleaseVersion=4.0.0.1\nBranch=nightly\n",
        )
        .unwrap();
        let info = DeploymentInfo::read(dir.path());
        assert_eq!(info.release_version.as_deref(), Some("4.0.0.1"));
        assert_eq!(info.default_branch, "nightly");
    }

    #[tokio::test]
    async fn system_info_from_real_database() {
        let db = Database::open_in_memory(sonarr_db::DbKind::Main)
            .await
            .unwrap();
        let host = HostInfo::detect(Path::new("/config"), Utc::now());
        let provider = RuntimeSystemInfo::new(host, db).await.unwrap();
        let info = provider.system_info().await.unwrap();
        assert_eq!(info.app_data, "/config");
        assert_eq!(
            info.migration_version as i64,
            sonarr_db::UPSTREAM_SCHEMA_VERSION
        );
        assert!(info.database_version.unwrap().starts_with('3'));
        assert!(!info.runtime_version.is_empty());
        provider.ping().await.unwrap();
        // Cached.
        provider.ping().await.unwrap();
    }
}
