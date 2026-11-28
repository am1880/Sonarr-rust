//! Pneumatic (Kodi add-on) client, ported from upstream
//! `NzbDrone.Core/Download/Clients/Pneumatic`: saves the `.nzb` to a
//! folder Kodi can reach and writes a `.strm` pointing the Pneumatic
//! add-on at it; finished downloads are the `.strm` files.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::blackhole::{dotnet_ticks, is_file_locked};
use crate::common::clean_file_name;
use crate::common::validation::test_folder;
use crate::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadItemStatus, DownloadProtocol, RemoteRelease, ValidationFailure,
};

/// Pneumatic settings (upstream `PneumaticSettings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PneumaticSettings {
    pub nzb_folder: String,
    pub strm_folder: String,
}

/// The Pneumatic client (upstream `Pneumatic`).
#[derive(Debug, Clone)]
pub struct Pneumatic {
    definition: DownloadClientDefinition,
    settings: PneumaticSettings,
    http: reqwest::Client,
}

impl Pneumatic {
    pub const NAME: &'static str = "Pneumatic";

    /// Creates a client from a stored definition (see
    /// [`create_download_client`](crate::create_download_client)); the
    /// definition's name prefixes the download ids.
    pub fn from_definition(
        definition: DownloadClientDefinition,
        settings: PneumaticSettings,
        http: reqwest::Client,
    ) -> Self {
        Self {
            definition,
            settings,
            http,
        }
    }

    pub fn settings(&self) -> &PneumaticSettings {
        &self.settings
    }

    /// Upstream `IsConfigured`.
    pub fn is_configured(&self) -> bool {
        !self.settings.nzb_folder.trim().is_empty()
    }

    /// `<definition name>_<file name>_<.NET ticks of the last write>`.
    fn download_client_id(&self, path: &Path) -> String {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ticks = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .map(dotnet_ticks)
            // .NET answers 1601-01-01 for a missing file.
            .unwrap_or(504_911_232_000_000_000);
        format!("{}_{name}_{ticks}", self.definition.name)
    }

    async fn fetch(&self, release: &RemoteRelease) -> Result<Vec<u8>, DownloadClientError> {
        if let Some(content) = &release.file_content {
            return Ok(content.clone());
        }
        let url = release
            .download_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .ok_or_else(|| {
                DownloadClientError::Rejected(format!(
                    "Release '{}' has no download url",
                    release.title
                ))
            })?;
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| DownloadClientError::ReleaseDownload(e.without_url().to_string()))?;
        if !response.status().is_success() {
            return Err(DownloadClientError::ReleaseDownload(format!(
                "Downloading nzb failed: HTTP {}",
                response.status().as_u16()
            )));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| DownloadClientError::ReleaseDownload(e.without_url().to_string()))?;
        Ok(bytes.to_vec())
    }

    /// Upstream `WriteStrmFile`.
    async fn write_strm_file(
        &self,
        title: &str,
        nzb_file: &Path,
    ) -> Result<PathBuf, DownloadClientError> {
        if self.settings.strm_folder.trim().is_empty() {
            return Err(DownloadClientError::Other(
                "Strm Folder needs to be set for Pneumatic Downloader".into(),
            ));
        }
        let contents = format!(
            "plugin://plugin.program.pneumatic/?mode=strm&type=add_file&nzb={}&nzbname={title}",
            nzb_file.display()
        );
        let filename = Path::new(&self.settings.strm_folder).join(format!("{title}.strm"));
        tokio::fs::write(&filename, contents).await?;
        Ok(filename)
    }
}

#[async_trait]
impl DownloadClient for Pneumatic {
    fn name(&self) -> &str {
        Self::NAME
    }

    fn protocol(&self) -> DownloadProtocol {
        DownloadProtocol::Usenet
    }

    fn definition(&self) -> &DownloadClientDefinition {
        &self.definition
    }

    async fn download(
        &self,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError> {
        if release.full_season {
            return Err(DownloadClientError::NotSupported(
                "Full season releases are not supported with Pneumatic.".into(),
            ));
        }
        let title = clean_file_name(&release.title);
        // Saved to the Pneumatic directory (it must be reachable by Kodi).
        let nzb_file = Path::new(&self.settings.nzb_folder).join(format!("{title}.nzb"));
        let content = self.fetch(release).await?;
        tokio::fs::write(&nzb_file, content).await?;
        tracing::debug!("NZB Download succeeded, saved to: {}", nzb_file.display());
        let strm_file = self.write_strm_file(&title, &nzb_file).await?;
        Ok(Some(self.download_client_id(&strm_file)))
    }

    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        let folder = PathBuf::from(&self.settings.strm_folder);
        let definition = self.definition.clone();
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut items = Vec::new();
            let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            files.sort();
            for file in files {
                // `Path.GetExtension(file) != ".strm"`: case-sensitive.
                if file.extension().and_then(|e| e.to_str()) != Some("strm") {
                    continue;
                }
                let file_name = file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let status = if is_file_locked(&file) {
                    DownloadItemStatus::Downloading
                } else {
                    DownloadItemStatus::Completed
                };
                items.push(DownloadClientItem {
                    client_info: definition.client_info(
                        DownloadProtocol::Usenet,
                        Self::NAME,
                        false,
                    ),
                    download_id: this.download_client_id(&file),
                    title: clean_file_name(&file_name),
                    can_be_removed: true,
                    can_move_files: true,
                    total_size: std::fs::metadata(&file)
                        .map(|m| m.len() as i64)
                        .unwrap_or(0),
                    output_path: Some(file.to_string_lossy().into_owned()),
                    status,
                    ..Default::default()
                });
            }
            Ok::<_, std::io::Error>(items)
        })
        .await
        .map_err(|e| DownloadClientError::Other(e.to_string()))?
        .map_err(DownloadClientError::from)
    }

    async fn remove_item(
        &self,
        _item: &DownloadClientItem,
        _delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        Err(DownloadClientError::NotSupported(
            "Pneumatic does not support removing items".into(),
        ))
    }

    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo {
            is_localhost: true,
            ..Default::default()
        })
    }

    async fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        failures.extend(test_folder(&self.settings.nzb_folder, "NzbFolder", true).await);
        failures.extend(test_folder(&self.settings.strm_folder, "StrmFolder", true).await);
        failures
    }
}
