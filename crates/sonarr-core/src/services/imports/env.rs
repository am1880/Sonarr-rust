//! What an import needs, loaded once per operation: settings, naming,
//! custom formats and quality profiles, root folders, the parsing service,
//! and the disk / media-info providers.
//!
//! The disk provider and the media-info reader can be replaced per
//! application ([`set_disk_provider`], [`set_media_info_provider`]); tests
//! inject fakes, production uses the local file system and `ffprobe`.

use std::sync::{Arc, RwLock};

use async_trait::async_trait;

use super::error::{ImportError, ImportResultT};
use crate::app::AppContext;
use crate::custom_formats::{custom_format_score, parse_custom_formats, CustomFormatInput};
use crate::disk::path_ext::{get_file_name, get_parent_path, is_parent_path};
use crate::disk::{
    DiskError, DiskProvider, DiskResult, DiskTransferService, LocalDiskProvider,
    RecycleBinProvider, RecycleBinSettings,
};
use crate::media_files::{PermissionSettings, VideoFileInfoReader};
use crate::models::{
    CustomFormat, EpisodeFile, LocalEpisode, MediaInfo, NamingConfig, QualityDefinition,
    QualityProfile, Series,
};
use crate::naming::FileNameBuilder;
use crate::parsing::ParsingService;
use crate::services::activity::lookup::parsing_service;
use crate::services::episodes::EpisodeFileCalculator;
use crate::services::settings::{Config, ConfigService, QualityDefinitionService};

/// Reads media info for a file (upstream `IVideoFileInfoReader`). `None`
/// when it cannot be read (ffprobe missing or failing), as upstream.
#[async_trait]
pub trait MediaInfoProvider: Send + Sync {
    async fn media_info(&self, path: &str) -> Option<MediaInfo>;
}

/// The ffprobe-backed reader.
#[derive(Debug, Default)]
pub struct FfprobeMediaInfo {
    reader: VideoFileInfoReader,
}

#[async_trait]
impl MediaInfoProvider for FfprobeMediaInfo {
    async fn media_info(&self, path: &str) -> Option<MediaInfo> {
        match self.reader.get_media_info(path).await {
            Ok(info) => info,
            Err(e) => {
                tracing::debug!("Unable to get media info for {path}: {e}");
                None
            }
        }
    }
}

/// A provider that never returns media info (as upstream without ffprobe).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoMediaInfo;

#[async_trait]
impl MediaInfoProvider for NoMediaInfo {
    async fn media_info(&self, _path: &str) -> Option<MediaInfo> {
        None
    }
}

#[derive(Default)]
struct Providers {
    disk: RwLock<Option<Arc<dyn DiskProvider>>>,
    media_info: RwLock<Option<Arc<dyn MediaInfoProvider>>>,
}

fn providers(ctx: &AppContext) -> Arc<Providers> {
    ctx.extensions().get_or_init(Providers::default)
}

/// Replaces the disk provider imports use in this application.
pub fn set_disk_provider(ctx: &AppContext, disk: Arc<dyn DiskProvider>) {
    let p = providers(ctx);
    let mut guard = match p.disk.write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    *guard = Some(disk);
}

/// Replaces the media-info reader imports use in this application.
pub fn set_media_info_provider(ctx: &AppContext, provider: Arc<dyn MediaInfoProvider>) {
    let p = providers(ctx);
    let mut guard = match p.media_info.write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    *guard = Some(provider);
}

/// The disk provider of this application.
pub fn disk_provider(ctx: &AppContext) -> Arc<dyn DiskProvider> {
    let p = providers(ctx);
    let guard = match p.disk.read() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    guard
        .clone()
        .unwrap_or_else(|| Arc::new(LocalDiskProvider::new()))
}

/// The media-info reader of this application.
pub fn media_info_provider(ctx: &AppContext) -> Arc<dyn MediaInfoProvider> {
    let p = providers(ctx);
    {
        let guard = match p.media_info.read() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if let Some(existing) = guard.clone() {
            return existing;
        }
    }
    let created: Arc<dyn MediaInfoProvider> = Arc::new(FfprobeMediaInfo::default());
    set_media_info_provider(ctx, created.clone());
    created
}

/// Everything loaded for one import operation.
#[derive(Clone)]
pub struct ImportEnv {
    pub ctx: AppContext,
    pub config: Config,
    pub disk: Arc<dyn DiskProvider>,
    pub media_info: Arc<dyn MediaInfoProvider>,
    pub parsing: Arc<ParsingService>,
    pub calculator: EpisodeFileCalculator,
    pub naming: NamingConfig,
    pub quality_definitions: Vec<QualityDefinition>,
    pub root_folders: Vec<String>,
}

impl std::fmt::Debug for ImportEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportEnv").finish_non_exhaustive()
    }
}

impl ImportEnv {
    /// Loads the settings and lookups an import needs.
    pub async fn load(ctx: &AppContext) -> ImportResultT<Self> {
        let config = ConfigService::new(ctx).load().await?;
        let calculator = EpisodeFileCalculator::load(ctx).await?;
        let naming = crate::services::series::naming::load_naming_config(ctx.main_db().pool())
            .await
            .map_err(ImportError::other)?;
        let quality_definitions = QualityDefinitionService::new(ctx).all().await?;
        let root_folders =
            sonarr_db::repositories::profiles::RootFolderRepository::new(ctx.main_db().pool())
                .all()
                .await?
                .into_iter()
                .map(|r| r.path)
                .collect();
        let parsing = Arc::new(parsing_service(ctx).await?);
        Ok(Self {
            ctx: ctx.clone(),
            config,
            disk: disk_provider(ctx),
            media_info: media_info_provider(ctx),
            parsing,
            calculator,
            naming,
            quality_definitions,
            root_folders,
        })
    }

    /// Runs blocking disk work with this environment's provider.
    pub async fn disk<T, F>(&self, work: F) -> DiskResult<T>
    where
        F: FnOnce(&dyn DiskProvider) -> DiskResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let disk = self.disk.clone();
        crate::disk::blocking(move || work(disk.as_ref())).await
    }

    /// Runs blocking disk work with any result type; `None` when the
    /// blocking task itself failed.
    pub async fn with_disk<T, F>(&self, work: F) -> Option<T>
    where
        F: FnOnce(&dyn DiskProvider) -> T + Send + 'static,
        T: Send + 'static,
    {
        let disk = self.disk.clone();
        match tokio::task::spawn_blocking(move || work(disk.as_ref())).await {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::error!("Disk task failed: {e}");
                None
            }
        }
    }

    /// `DiskProvider.GetFileSize`, `0` when it cannot be read.
    pub async fn file_size(&self, path: &str) -> i64 {
        let path = path.to_string();
        self.disk(move |d| d.get_file_size(&path))
            .await
            .map(|s| i64::try_from(s).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }

    pub async fn folder_exists(&self, path: &str) -> bool {
        let path = path.to_string();
        self.disk(move |d| Ok(d.folder_exists(&path)))
            .await
            .unwrap_or(false)
    }

    pub async fn file_exists(&self, path: &str) -> bool {
        let path = path.to_string();
        self.disk(move |d| Ok(d.file_exists(&path)))
            .await
            .unwrap_or(false)
    }

    /// A transfer service over this environment's disk provider.
    pub fn transfer(&self) -> Arc<DiskTransferService> {
        Arc::new(DiskTransferService::new(self.disk.clone()))
    }

    /// A recycle bin over this environment's disk provider.
    pub fn recycle_bin(&self) -> RecycleBinProvider {
        RecycleBinProvider::new(self.disk.clone(), self.transfer())
    }

    /// The configured recycle bin.
    pub fn recycle_bin_settings(&self) -> RecycleBinSettings {
        RecycleBinSettings {
            path: Some(self.config.recycle_bin.clone()).filter(|p| !p.trim().is_empty()),
            cleanup_days: u32::try_from(self.config.recycle_bin_cleanup_days).unwrap_or(0),
        }
    }

    /// The configured permissions.
    pub fn permissions(&self) -> PermissionSettings {
        PermissionSettings {
            set_permissions_linux: self.config.set_permissions_linux,
            chmod_folder: self.config.chmod_folder.clone(),
            chown_group: Some(self.config.chown_group.clone()).filter(|g| !g.trim().is_empty()),
        }
    }

    /// A file name builder for the naming settings.
    pub fn file_name_builder(&self) -> FileNameBuilder<'_> {
        FileNameBuilder::new(&self.naming).with_quality_definitions(&self.quality_definitions)
    }

    /// Upstream `GetBestRootFolderPath`: the longest root folder containing
    /// `path`, else the parent of `path`.
    pub fn best_root_folder_path(&self, path: &str) -> String {
        self.root_folders
            .iter()
            .filter(|root| is_parent_path(root, path))
            .max_by_key(|r| r.len())
            .cloned()
            .or_else(|| get_parent_path(path))
            .unwrap_or_else(|| path.to_string())
    }

    /// The series' quality profile.
    pub fn profile(&self, series: &Series) -> Option<&QualityProfile> {
        self.calculator.profile(series.quality_profile_id)
    }

    /// `ParseCustomFormat(LocalEpisode)`.
    pub fn local_custom_formats(&self, local: &LocalEpisode) -> Vec<CustomFormat> {
        if local.series.is_none() {
            return Vec::new();
        }
        let input = CustomFormatInput::from_local_episode(local, get_file_name(&local.path));
        parse_custom_formats(&input, self.calculator.formats())
    }

    /// `ParseCustomFormat(EpisodeFile, Series)`.
    pub fn file_custom_formats(&self, file: &EpisodeFile, series: &Series) -> Vec<CustomFormat> {
        self.calculator.details(file, series).custom_formats
    }

    /// `QualityProfile.CalculateCustomFormatScore`.
    pub fn score(&self, series: &Series, formats: &[CustomFormat]) -> i32 {
        self.profile(series)
            .map(|p| custom_format_score(p, formats))
            .unwrap_or(0)
    }
}

/// A disk error as an import error.
impl From<DiskError> for ImportError {
    fn from(e: DiskError) -> Self {
        ImportError::Disk(e.to_string())
    }
}
