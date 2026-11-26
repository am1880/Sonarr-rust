//! Synology Indexer notification (runs `synoindex` on a Synology NAS),
//! ported from upstream `NzbDrone.Core/Notifications/Synology`
//! (implementation name `SynologyIndexer`).

use std::process::Stdio;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common::dotnet::path_combine;
use crate::{
    DownloadMessage, EpisodeDeleteMessage, ImportCompleteMessage, Notification, NotificationEvent,
    NotifyError, RenameMessage, SeriesAddMessage, SeriesDeleteMessage,
};

const SYNOINDEX_PATH: &str = "/usr/syno/bin/synoindex";

/// Settings of a Synology Indexer connection (upstream
/// `SynologyIndexerSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SynologyIndexerSettings {
    pub update_library: bool,
}

impl Default for SynologyIndexerSettings {
    fn default() -> Self {
        Self {
            update_library: true,
        }
    }
}

impl SynologyIndexerSettings {
    /// Upstream `SynologyIndexerSettingsValidator` (no rules).
    pub fn validate(&self) -> Result<(), NotifyError> {
        Ok(())
    }
}

/// Synology Indexer notification.
#[derive(Debug, Clone)]
pub struct SynologyIndexer {
    settings: SynologyIndexerSettings,
    program: String,
}

impl SynologyIndexer {
    pub fn new(settings: SynologyIndexerSettings) -> Self {
        Self {
            settings,
            program: SYNOINDEX_PATH.to_string(),
        }
    }

    /// Overrides the `synoindex` binary (default
    /// `/usr/syno/bin/synoindex`; tests).
    pub fn with_program(mut self, program: impl Into<String>) -> Self {
        self.program = program.into();
        self
    }

    pub fn settings(&self) -> &SynologyIndexerSettings {
        &self.settings
    }

    /// Upstream `SynologyIndexerProxy.ExecuteCommand`: output on stdout
    /// (unless `allow_stdout`) or stderr is an error. Arguments are passed
    /// directly, without a shell.
    async fn execute(&self, args: &[&str], allow_stdout: bool) -> Result<(), NotifyError> {
        let output = tokio::process::Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output()
            .await?;
        let lines = |bytes: &[u8]| -> Vec<String> {
            String::from_utf8_lossy(bytes)
                .lines()
                .map(str::to_string)
                .collect()
        };
        let stdout = lines(&output.stdout);
        let stderr = lines(&output.stderr);
        if !stdout.is_empty() && !allow_stdout {
            return Err(NotifyError::Other(format!(
                "synoindex returned an error: {}",
                stdout.join("\n")
            )));
        }
        if !stderr.is_empty() {
            return Err(NotifyError::Other(format!(
                "synoindex returned an error: {}",
                stderr.join("\n")
            )));
        }
        Ok(())
    }

    pub async fn add_file(&self, path: &str) -> Result<(), NotifyError> {
        self.execute(&["-a", path], false).await
    }

    pub async fn delete_file(&self, path: &str) -> Result<(), NotifyError> {
        self.execute(&["-d", path], false).await
    }

    pub async fn add_folder(&self, path: &str) -> Result<(), NotifyError> {
        self.execute(&["-A", path], false).await
    }

    pub async fn delete_folder(&self, path: &str) -> Result<(), NotifyError> {
        self.execute(&["-D", path], false).await
    }

    pub async fn update_folder(&self, path: &str) -> Result<(), NotifyError> {
        self.execute(&["-R", path], false).await
    }
}

#[async_trait]
impl Notification for SynologyIndexer {
    fn name(&self) -> &str {
        "Synology Indexer"
    }

    fn link(&self) -> &str {
        "https://www.synology.com"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        matches!(
            event,
            NotificationEvent::Download
                | NotificationEvent::Upgrade
                | NotificationEvent::ImportComplete
                | NotificationEvent::Rename
                | NotificationEvent::SeriesAdd
                | NotificationEvent::SeriesDelete
                | NotificationEvent::EpisodeFileDelete
                | NotificationEvent::EpisodeFileDeleteForUpgrade
        )
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        if !self.settings.update_library {
            return Ok(());
        }
        for old in &m.old_files {
            self.delete_file(&path_combine(&m.series.path, &old.relative_path))
                .await?;
        }
        self.add_file(&path_combine(&m.series.path, &m.episode_file.relative_path))
            .await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        if !self.settings.update_library {
            return Ok(());
        }
        self.update_folder(&m.series.path).await
    }

    async fn on_rename(&self, m: &RenameMessage) -> Result<(), NotifyError> {
        if !self.settings.update_library {
            return Ok(());
        }
        self.update_folder(&m.series.path).await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        if !self.settings.update_library {
            return Ok(());
        }
        self.delete_file(&path_combine(&m.series.path, &m.episode_file.relative_path))
            .await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        if !self.settings.update_library {
            return Ok(());
        }
        self.update_folder(&m.series.path).await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        if !m.deleted_files || !self.settings.update_library {
            return Ok(());
        }
        self.delete_folder(&m.series.path).await
    }

    /// Upstream `TestConnection`: Linux only, and `synoindex --help` must
    /// run.
    async fn test(&self) -> Result<(), NotifyError> {
        if !cfg!(target_os = "linux") {
            return Err(NotifyError::Other(
                "Must be a Synology".to_string(),
            ));
        }
        if let Err(e) = self.execute(&["--help"], true).await {
            tracing::warn!("synoindex not available: {e}");
            return Err(NotifyError::Other(
                "Not a Synology or synoindex not available".to_string(),
            ));
        }
        Ok(())
    }
}
