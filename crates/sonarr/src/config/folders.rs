//! The application data folder and the files in it, as upstream lays them
//! out (`AppFolderInfo` + `PathExtensions`).
//!
//! ```text
//! <data>/config.xml       settings
//! <data>/sonarr.db        main database
//! <data>/logs.db          log database
//! <data>/logs/            log files
//! <data>/Backups/         backups
//! <data>/MediaCover/      cached posters / fan art
//! <data>/asp/             ASP.NET data-protection keys (cookie signing)
//! ```

use std::path::{Path, PathBuf};

use super::env::Env;
use super::ConfigError;

/// Folder name used under the platform config folder when `-data` is not given.
pub const APP_NAME: &str = "Sonarr";

const APP_CONFIG_FILE: &str = "config.xml";
const DB: &str = "sonarr.db";
const DB_RESTORE: &str = "sonarr.restore";
const LOG_DB: &str = "logs.db";

/// Locations of everything under the app data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppFolders {
    app_data: PathBuf,
}

impl AppFolders {
    /// A layout rooted at `app_data`.
    pub fn new(app_data: impl Into<PathBuf>) -> Self {
        AppFolders {
            app_data: app_data.into(),
        }
    }

    /// Upstream's choice: `-data=` when given, otherwise
    /// `Environment.SpecialFolder.ApplicationData` + `Sonarr`, which on Linux and
    /// macOS is `$XDG_CONFIG_HOME/Sonarr`, falling back to `$HOME/.config/Sonarr`.
    /// A relative `-data` is resolved against the current directory.
    pub fn resolve(data_arg: Option<&Path>, env: &Env) -> Result<Self, ConfigError> {
        if let Some(data) = data_arg {
            let path = std::path::absolute(data).map_err(|source| ConfigError::Io {
                path: data.to_path_buf(),
                source,
            })?;
            return Ok(Self::new(path));
        }

        let base = env
            .get("XDG_CONFIG_HOME")
            .filter(|v| Path::new(v).is_absolute())
            .map(PathBuf::from)
            .or_else(|| {
                env.get("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| Path::new(home).join(".config"))
            })
            .ok_or(ConfigError::NoAppDataFolder)?;
        Ok(Self::new(base.join(APP_NAME)))
    }

    pub fn app_data(&self) -> &Path {
        &self.app_data
    }

    /// `config.xml`.
    pub fn config_file(&self) -> PathBuf {
        self.app_data.join(APP_CONFIG_FILE)
    }

    /// `sonarr.db`.
    pub fn database(&self) -> PathBuf {
        self.app_data.join(DB)
    }

    /// `sonarr.restore` (a database waiting to be restored on next start).
    pub fn database_restore(&self) -> PathBuf {
        self.app_data.join(DB_RESTORE)
    }

    /// `logs.db`.
    pub fn log_database(&self) -> PathBuf {
        self.app_data.join(LOG_DB)
    }

    /// `logs/`.
    pub fn log_folder(&self) -> PathBuf {
        self.app_data.join("logs")
    }

    /// `UpdateLogs/`.
    pub fn update_log_folder(&self) -> PathBuf {
        self.app_data.join("UpdateLogs")
    }

    /// `Backups/`; also where a copy is written before migrating an upstream database.
    pub fn backup_folder(&self) -> PathBuf {
        self.app_data.join("Backups")
    }

    /// `MediaCover/`.
    pub fn media_cover_folder(&self) -> PathBuf {
        self.app_data.join("MediaCover")
    }

    /// `asp/` (upstream's data-protection keys folder).
    pub fn data_protection_folder(&self) -> PathBuf {
        self.app_data.join("asp")
    }

    /// Creates the app data folder if it does not exist (upstream `AppFolderFactory.Register`).
    ///
    /// Blocking; call before the runtime starts or from `spawn_blocking`.
    pub fn create_app_data_folder(&self) -> Result<(), ConfigError> {
        std::fs::create_dir_all(&self.app_data).map_err(|source| ConfigError::Io {
            path: self.app_data.clone(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_upstream() {
        let f = AppFolders::new("/config");
        assert_eq!(f.config_file(), Path::new("/config/config.xml"));
        assert_eq!(f.database(), Path::new("/config/sonarr.db"));
        assert_eq!(f.log_database(), Path::new("/config/logs.db"));
        assert_eq!(f.log_folder(), Path::new("/config/logs"));
        assert_eq!(f.backup_folder(), Path::new("/config/Backups"));
        assert_eq!(f.media_cover_folder(), Path::new("/config/MediaCover"));
        assert_eq!(f.database_restore(), Path::new("/config/sonarr.restore"));
    }

    #[test]
    fn data_argument_wins() -> Result<(), ConfigError> {
        let env = Env::from_pairs([("HOME", "/home/u")]);
        let f = AppFolders::resolve(Some(Path::new("/config")), &env)?;
        assert_eq!(f.app_data(), Path::new("/config"));
        Ok(())
    }

    #[test]
    fn default_folder_uses_xdg_then_home() -> Result<(), ConfigError> {
        let env = Env::from_pairs([("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/xdg")]);
        assert_eq!(
            AppFolders::resolve(None, &env)?.app_data(),
            Path::new("/xdg/Sonarr")
        );
        let env = Env::from_pairs([("HOME", "/home/u"), ("XDG_CONFIG_HOME", "relative")]);
        assert_eq!(
            AppFolders::resolve(None, &env)?.app_data(),
            Path::new("/home/u/.config/Sonarr")
        );
        assert!(matches!(
            AppFolders::resolve(None, &Env::default()),
            Err(ConfigError::NoAppDataFolder)
        ));
        Ok(())
    }

    #[test]
    fn relative_data_is_made_absolute() -> Result<(), ConfigError> {
        let f = AppFolders::resolve(Some(Path::new("data")), &Env::default())?;
        assert!(f.app_data().is_absolute());
        assert!(f.app_data().ends_with("data"));
        Ok(())
    }
}
