//! Services for the `extras` feature area: the files that travel with an
//! episode file (upstream `NzbDrone.Core/Extras/**`).
//!
//! | Upstream | Here |
//! |---|---|
//! | `ExtraService` | this module ([`import_episode`], [`move_files_after_rename`], ...) |
//! | `ExistingExtraFileService`, `ImportExistingExtraFilesBase` | [`existing`] |
//! | `Files/ExtraFileManager`, `Files/ExtraFileService` | [`files`] |
//! | `Subtitles/**` | [`subtitles`] |
//! | `Others/**` | [`others`] |
//! | `Metadata/**` (Kodi/XBMC, Plex, Roksbox, WDTV) | [`metadata`] |
//!
//! How the triggers arrive (upstream event → here):
//!
//! - `SeriesScannedEvent` → [`imports::events::on_series_scanned`] hook
//!   (registered by [`start`]).
//! - `SeriesRenamedEvent` → completion broadcast of the `RenameFiles` /
//!   `RenameSeries` commands (listener started by [`start`]).
//! - `DownloadsProcessedEvent` → completion broadcast of
//!   `ProcessMonitoredDownloads`.
//! - `ImportApprovedEpisodes` calling `ExtraService.ImportEpisode` →
//!   [`import_episode`] (called by the imports area).
//! - `EpisodeFileDeletedEvent` → [`on_episode_file_deleted`].
//! - `MediaCoversUpdatedEvent` → [`on_media_covers_updated`].
//! - `EpisodeFolderCreatedEvent` → [`on_episode_folder_created`].
//! - `SeriesDeletedEvent` → the rows go with the series
//!   (`sonarr_db::repositories::media::delete_series_cascade`).
//!
//! Every entry point logs failures and never returns them: extras must not
//! break an import, a scan or a rename.
//!
//! [`imports::events::on_series_scanned`]: crate::services::imports::events::on_series_scanned

pub mod existing;
pub mod files;
pub mod metadata;
pub mod others;
pub mod subtitles;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;

use crate::app::{AppContext, ResourceEvent};
use crate::disk::path_ext::{get_extension, get_parent_path};
use crate::disk::{
    DiskError, DiskProvider, DiskResult, DiskTransferService, RecycleBinProvider,
    RecycleBinSettings,
};
use crate::ids::SeriesId;
use crate::media_files::{EpisodeFolderCreated, PermissionSettings};
use crate::models::{Episode, EpisodeFile, LocalEpisode, Series};
use crate::services::commands::HandlerRegistry;
use crate::services::episodes::{DeleteMediaFileReason, EpisodeFileService, EpisodeService};
use crate::services::imports::events::{on_series_scanned, SeriesScanned};
use crate::services::series::SeriesService;
use crate::services::settings::{Config, ConfigService};

pub use files::{ExtraFileId, MetadataFile, MetadataType, OtherExtraFile, SubtitleFile};

/// Why an extras operation failed (always logged by the entry points).
#[derive(Debug, thiserror::Error)]
pub enum ExtrasError {
    #[error("database error: {0}")]
    Db(#[from] sonarr_db::DbError),
    #[error("disk error: {0}")]
    Disk(#[from] DiskError),
    #[error("{0}")]
    Other(String),
}

impl ExtrasError {
    pub(crate) fn other(e: impl std::fmt::Display) -> Self {
        Self::Other(e.to_string())
    }
}

/// Result of extras operations.
pub type ExtrasResult<T> = Result<T, ExtrasError>;

/// Settings and providers one extras operation works with.
#[derive(Clone)]
pub struct ExtrasEnv {
    pub ctx: AppContext,
    pub config: Config,
    pub disk: Arc<dyn DiskProvider>,
    pub transfer: Arc<DiskTransferService>,
}

impl std::fmt::Debug for ExtrasEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtrasEnv").finish_non_exhaustive()
    }
}

impl ExtrasEnv {
    /// Loads the configuration; uses the application's disk provider (the
    /// one imports use, so tests can replace both at once).
    pub async fn load(ctx: &AppContext) -> ExtrasResult<Self> {
        let config = ConfigService::new(ctx)
            .load()
            .await
            .map_err(ExtrasError::other)?;
        let disk = crate::services::imports::env::disk_provider(ctx);
        let transfer = Arc::new(DiskTransferService::new(disk.clone()));
        Ok(Self {
            ctx: ctx.clone(),
            config,
            disk,
            transfer,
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

    /// `DiskProvider.FileExists` off the runtime; `false` on errors.
    pub async fn file_exists(&self, path: &str) -> bool {
        let path = path.to_string();
        self.disk(move |d| Ok(d.file_exists(&path)))
            .await
            .unwrap_or(false)
    }

    /// `DiskProvider.FolderExists` off the runtime; `false` on errors.
    pub async fn folder_exists(&self, path: &str) -> bool {
        let path = path.to_string();
        self.disk(move |d| Ok(d.folder_exists(&path)))
            .await
            .unwrap_or(false)
    }

    /// The configured permissions (`MediaFileAttributeService`).
    pub fn permissions(&self) -> PermissionSettings {
        PermissionSettings {
            set_permissions_linux: self.config.set_permissions_linux,
            chmod_folder: self.config.chmod_folder.clone(),
            chown_group: Some(self.config.chown_group.clone()).filter(|g| !g.trim().is_empty()),
        }
    }

    /// `MediaFileAttributeService.SetFilePermissions` off the runtime.
    pub async fn set_file_permissions(&self, path: &str) {
        let settings = self.permissions();
        let path = path.to_string();
        let _ = self
            .disk(move |d| {
                crate::media_files::attributes::set_file_permissions(d, &settings, &path);
                Ok(())
            })
            .await;
    }

    /// The configured recycle bin.
    pub fn recycle_bin_settings(&self) -> RecycleBinSettings {
        RecycleBinSettings {
            path: Some(self.config.recycle_bin.clone()).filter(|p| !p.trim().is_empty()),
            cleanup_days: u32::try_from(self.config.recycle_bin_cleanup_days).unwrap_or(0),
        }
    }

    /// `RecycleBinProvider.DeleteFile(path, subfolder)` off the runtime.
    pub async fn recycle_file(&self, path: &str, subfolder: &str) -> DiskResult<Option<String>> {
        let settings = self.recycle_bin_settings();
        let bin = RecycleBinProvider::new(self.disk.clone(), self.transfer.clone());
        let path = path.to_string();
        let subfolder = subfolder.to_string();
        crate::disk::blocking(move || bin.delete_file(&settings, &path, &subfolder)).await
    }

    /// Recycles a file the way `ExtraFileService` / `MetadataService` do:
    /// into the bin's `<series folder>/<sub folders>` (the path relative to
    /// the series' parent folder).
    pub async fn recycle_series_file(&self, series: &Series, path: &str) -> DiskResult<()> {
        let subfolder = match (get_parent_path(&series.path), get_parent_path(path)) {
            (Some(root), Some(folder)) => {
                crate::disk::path_ext::get_relative_path(&root, &folder).unwrap_or_default()
            }
            _ => String::new(),
        };
        self.recycle_file(path, &subfolder).await.map(|_| ())
    }
}

/// An episode file with the episodes linked to it (upstream
/// `EpisodeFile.Episodes`).
#[derive(Debug, Clone, PartialEq)]
pub struct FileWithEpisodes {
    pub file: EpisodeFile,
    pub episodes: Vec<Episode>,
}

/// Upstream `ExtraService.GetEpisodeFiles(seriesId)`.
pub async fn episode_files_of(
    ctx: &AppContext,
    series_id: SeriesId,
) -> ExtrasResult<Vec<FileWithEpisodes>> {
    let files = EpisodeFileService::new(ctx)
        .by_series(series_id)
        .await
        .map_err(ExtrasError::other)?;
    let episodes = EpisodeService::new(ctx)
        .by_series(series_id)
        .await
        .map_err(ExtrasError::other)?;
    Ok(files
        .into_iter()
        .map(|file| {
            let mut in_file: Vec<Episode> = episodes
                .iter()
                .filter(|e| e.episode_file_id == file.id)
                .cloned()
                .collect();
            in_file.sort_by_key(|e| (e.season_number, e.episode_number));
            FileWithEpisodes {
                file,
                episodes: in_file,
            }
        })
        .collect())
}

/// Registers this area's command handlers (extras has none).
pub fn register_handlers(_registry: &mut HandlerRegistry) {}

/// Marker for the running command listener.
struct CommandListener;

/// Series with imported files since the last `ProcessMonitoredDownloads`
/// (upstream `_seriesWithImportedFiles`).
#[derive(Default)]
struct PendingSeries(Mutex<BTreeMap<i32, Series>>);

fn pending(ctx: &AppContext) -> Arc<PendingSeries> {
    ctx.extensions().get_or_init(PendingSeries::default)
}

/// Start-up work: subscribes to series scans and to the command
/// completions extras react to.
pub async fn start(ctx: &AppContext) {
    on_series_scanned(ctx, |ctx, event: SeriesScanned| async move {
        if event.skipped.is_some() {
            return;
        }
        series_scanned(&ctx, &event.series, &event.possible_extra_files).await;
    });

    ctx.extensions().get_or_init(|| {
        let mut rx = ctx.events().subscribe();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if let Some(done) = finished_command(&event) {
                            let ctx = ctx.clone();
                            tokio::spawn(async move { after_command(&ctx, done).await });
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("Extras missed {n} events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        CommandListener
    });
}

/// A finished command extras reacts to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FinishedCommand {
    /// `RenameFiles` / `RenameSeries` (upstream `SeriesRenamedEvent`).
    Renamed(Vec<SeriesId>),
    /// `ProcessMonitoredDownloads` (upstream `DownloadsProcessedEvent`).
    DownloadsProcessed,
}

fn finished_command(event: &ResourceEvent) -> Option<FinishedCommand> {
    if event.name != "command" {
        return None;
    }
    let resource = event.resource.as_ref()?;
    if resource.get("status")?.as_str()? != "completed" {
        return None;
    }
    let body = resource.get("body");
    let id = |v: &serde_json::Value| {
        v.as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .map(SeriesId::new)
    };
    match resource.get("name")?.as_str()? {
        "RenameFiles" => {
            let series = body.and_then(|b| b.get("seriesId")).and_then(id)?;
            Some(FinishedCommand::Renamed(vec![series]))
        }
        "RenameSeries" => {
            let ids = body
                .and_then(|b| b.get("seriesIds"))
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(id).collect())
                .unwrap_or_default();
            Some(FinishedCommand::Renamed(ids))
        }
        "ProcessMonitoredDownloads" => Some(FinishedCommand::DownloadsProcessed),
        _ => None,
    }
}

async fn after_command(ctx: &AppContext, done: FinishedCommand) {
    match done {
        FinishedCommand::Renamed(ids) => {
            for id in ids {
                series_renamed(ctx, id).await;
            }
        }
        FinishedCommand::DownloadsProcessed => downloads_processed(ctx).await,
    }
}

async fn load_env(ctx: &AppContext) -> Option<ExtrasEnv> {
    match ExtrasEnv::load(ctx).await {
        Ok(env) => Some(env),
        Err(e) => {
            tracing::error!("Unable to load settings for extra files: {e}");
            None
        }
    }
}

/// Upstream `ExtraService.ImportEpisode` and the extras part of
/// `ImportApprovedEpisodes` for a new download: script-imported files
/// claim their existing extras first; otherwise extras next to the
/// source are imported, then metadata for the new file is written.
pub async fn import_episode(
    ctx: &AppContext,
    local: &LocalEpisode,
    episode_file: &EpisodeFile,
    copy_only: bool,
) {
    let Some(series) = local.series.clone() else {
        return;
    };
    let Some(env) = load_env(ctx).await else {
        return;
    };

    if local.script_imported {
        let imported = existing::import_extra_files(
            &env,
            &series,
            &local.possible_extra_files,
            local.file_name_before_rename.as_deref(),
        )
        .await;
        tracing::debug!("Imported {} existing extra files", imported.len());
        if local.file_name_before_rename.as_deref() != Some(episode_file.relative_path.as_str()) {
            let with_episodes = FileWithEpisodes {
                file: episode_file.clone(),
                episodes: local.episodes.clone(),
            };
            move_files(&env, &series, &[with_episodes]).await;
        }
    }

    if !local.script_imported || local.should_import_extras {
        import_extra_files(&env, &series, local, episode_file, copy_only).await;
        create_after_episode_import(&env, &series, episode_file, &local.episodes).await;
    }
}

/// Upstream `ExtraService.ImportExtraFiles`.
async fn import_extra_files(
    env: &ExtrasEnv,
    series: &Series,
    local: &LocalEpisode,
    episode_file: &EpisodeFile,
    read_only: bool,
) {
    if !env.config.import_extra_files {
        return;
    }

    let recursive = local.folder_episode_info.is_some();
    let wanted = wanted_extensions(&env.config.extra_file_extensions);
    let Some(source_folder) = get_parent_path(&local.path) else {
        return;
    };
    let folder = source_folder.clone();
    let files = match env.disk(move |d| d.get_files(&folder, recursive)).await {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("Unable to list extra files in {source_folder}: {e}");
            return;
        }
    };

    // Managers in upstream's order: metadata (claims nothing), subtitles,
    // others.
    let mut subtitle_files = Vec::new();
    let mut other_files = Vec::new();
    for file in files {
        let extension = get_extension(&file).to_string();
        if !wanted.contains(&extension) {
            continue;
        }
        if subtitles::is_subtitle_extension(&extension) {
            subtitle_files.push(file);
        } else {
            other_files.push(file);
        }
    }

    subtitles::import_files(env, series, local, episode_file, &subtitle_files, read_only).await;
    others::import_files(env, series, local, episode_file, &other_files, read_only).await;
}

/// The configured `ExtraFileExtensions` as `.ext` (upstream trims spaces
/// and dots, and compares case-sensitively).
pub fn wanted_extensions(setting: &str) -> Vec<String> {
    setting
        .split(',')
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{}", e.trim_matches(|c| c == ' ' || c == '.')))
        .collect()
}

/// Upstream `ExtraService.CreateAfterEpisodeImport`.
async fn create_after_episode_import(
    env: &ExtrasEnv,
    series: &Series,
    episode_file: &EpisodeFile,
    episodes: &[Episode],
) {
    {
        let p = pending(&env.ctx);
        let mut guard = match p.0.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        guard
            .entry(series.id.get())
            .or_insert_with(|| series.clone());
    }
    let file = FileWithEpisodes {
        file: episode_file.clone(),
        episodes: episodes.to_vec(),
    };
    if let Err(e) = metadata::create_after_episode_import(env, series, &file).await {
        tracing::warn!(
            "Unable to write metadata for {}: {e}",
            episode_file.relative_path
        );
    }
}

/// Upstream `ExtraService.Handle(DownloadsProcessedEvent)`: series
/// metadata for every series that had files imported.
pub async fn downloads_processed(ctx: &AppContext) {
    let all: Vec<Series> = {
        let p = pending(ctx);
        let mut guard = match p.0.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        std::mem::take(&mut *guard).into_values().collect()
    };
    if all.is_empty() {
        return;
    }
    let Some(env) = load_env(ctx).await else {
        return;
    };
    for series in all {
        // Re-read: the series may have been edited or deleted meanwhile.
        let series = match SeriesService::new(ctx).find(series.id).await {
            Ok(Some(s)) => s,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!("Unable to load series {}: {e}", series.id);
                continue;
            }
        };
        if let Err(e) = metadata::create_after_episodes_imported(&env, &series).await {
            tracing::warn!("Unable to write metadata for {series}: {e}");
        }
    }
}

/// `ExistingExtraFileService` + `ExtraService.Handle(SeriesScannedEvent)`.
pub async fn series_scanned(ctx: &AppContext, series: &Series, possible_extra_files: &[String]) {
    let Some(env) = load_env(ctx).await else {
        return;
    };
    let imported = existing::import_extra_files(&env, series, possible_extra_files, None).await;
    tracing::info!(
        "Found {} possible extra files, imported {} files.",
        possible_extra_files.len(),
        imported.len()
    );

    let files = match episode_files_of(ctx, series.id).await {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("Unable to load episode files of {series}: {e}");
            return;
        }
    };
    if let Err(e) = metadata::create_after_series_scan(&env, series, &files).await {
        tracing::warn!("Unable to write metadata for {series}: {e}");
    }
}

/// Upstream `ExtraService.Handle(SeriesRenamedEvent)`.
pub async fn series_renamed(ctx: &AppContext, series_id: SeriesId) {
    let series = match SeriesService::new(ctx).find(series_id).await {
        Ok(Some(s)) => s,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!("Unable to load series {series_id}: {e}");
            return;
        }
    };
    let Some(env) = load_env(ctx).await else {
        return;
    };
    let files = match episode_files_of(ctx, series_id).await {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("Unable to load episode files of {series}: {e}");
            return;
        }
    };
    move_files(&env, &series, &files).await;
}

/// Upstream `ExtraService.MoveFilesAfterRename(series, episodeFile)`.
pub async fn move_files_after_rename(ctx: &AppContext, series: &Series, file: &FileWithEpisodes) {
    let Some(env) = load_env(ctx).await else {
        return;
    };
    move_files(&env, series, std::slice::from_ref(file)).await;
}

async fn move_files(env: &ExtrasEnv, series: &Series, files: &[FileWithEpisodes]) {
    if let Err(e) = metadata::move_files_after_rename(env, series, files).await {
        tracing::warn!("Unable to move metadata files of {series}: {e}");
    }
    let plain: Vec<EpisodeFile> = files.iter().map(|f| f.file.clone()).collect();
    if let Err(e) = subtitles::move_files_after_rename(env, series, &plain).await {
        tracing::warn!("Unable to move subtitle files of {series}: {e}");
    }
    if let Err(e) = others::move_files_after_rename(env, series, &plain).await {
        tracing::warn!("Unable to move extra files of {series}: {e}");
    }
}

/// Upstream `ExtraFileService.Handle(EpisodeFileDeletedEvent)` for
/// subtitles, other extras and metadata: the files go to the recycle bin
/// (unless the episode file is only being cleaned up from the database,
/// `NoLinkedEpisodes`) and the rows are deleted.
pub async fn on_episode_file_deleted(
    ctx: &AppContext,
    episode_file: &EpisodeFile,
    reason: DeleteMediaFileReason,
) {
    let Some(env) = load_env(ctx).await else {
        return;
    };
    let series = if reason == DeleteMediaFileReason::NoLinkedEpisodes {
        tracing::debug!(
            "Removing episode file from DB as part of cleanup routine, not deleting extra files from disk."
        );
        None
    } else {
        match SeriesService::new(ctx).find(episode_file.series_id).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("Unable to load series {}: {e}", episode_file.series_id);
                None
            }
        }
    };
    files::delete_for_episode_file::<SubtitleFile>(&env, series.as_ref(), episode_file).await;
    files::delete_for_episode_file::<OtherExtraFile>(&env, series.as_ref(), episode_file).await;
    files::delete_for_episode_file::<MetadataFile>(&env, series.as_ref(), episode_file).await;
}

/// Upstream `ExtraService.Handle(MediaCoversUpdatedEvent)` (call when
/// `ensure_covers` downloaded something): series images.
pub async fn on_media_covers_updated(ctx: &AppContext, series: &Series) {
    let Some(env) = load_env(ctx).await else {
        return;
    };
    if let Err(e) = metadata::create_after_media_cover_update(&env, series).await {
        tracing::warn!("Unable to write metadata images for {series}: {e}");
    }
}

/// Upstream `ExtraService.Handle(EpisodeFolderCreatedEvent)`.
pub async fn on_episode_folder_created(
    ctx: &AppContext,
    series: &Series,
    created: &EpisodeFolderCreated,
) {
    let Some(env) = load_env(ctx).await else {
        return;
    };
    if let Err(e) = metadata::create_after_episode_folder(
        &env,
        series,
        created.series_folder.as_deref(),
        created.season_folder.as_deref(),
    )
    .await
    {
        tracing::warn!("Unable to write metadata for {series}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ResourceAction;

    #[test]
    fn wanted_extensions_trim_dots_and_spaces() {
        assert_eq!(
            wanted_extensions("srt, .nfo,,sub "),
            vec![".srt", ".nfo", ".sub"]
        );
    }

    #[test]
    fn finished_rename_commands_are_recognised() {
        let event = |name: &str, status: &str, body: serde_json::Value| ResourceEvent {
            name: "command".into(),
            action: ResourceAction::Updated,
            resource: Some(serde_json::json!({ "name": name, "status": status, "body": body })),
        };
        assert_eq!(
            finished_command(&event(
                "RenameFiles",
                "completed",
                serde_json::json!({"seriesId": 3})
            )),
            Some(FinishedCommand::Renamed(vec![SeriesId::new(3)]))
        );
        assert_eq!(
            finished_command(&event(
                "RenameSeries",
                "completed",
                serde_json::json!({"seriesIds": [1, 2]})
            )),
            Some(FinishedCommand::Renamed(vec![
                SeriesId::new(1),
                SeriesId::new(2)
            ]))
        );
        assert_eq!(
            finished_command(&event(
                "RenameFiles",
                "started",
                serde_json::json!({"seriesId": 3})
            )),
            None
        );
        assert_eq!(
            finished_command(&event(
                "ProcessMonitoredDownloads",
                "completed",
                serde_json::json!({})
            )),
            Some(FinishedCommand::DownloadsProcessed)
        );
    }
}
