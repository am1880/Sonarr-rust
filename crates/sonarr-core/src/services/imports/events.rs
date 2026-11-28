//! What upstream's event handlers do after an import or a file deletion:
//!
//! - `EpisodeFileAddedEvent` → `EpisodeService` links the episodes.
//! - `EpisodeImportedEvent` → `HistoryService` ("downloadFolderImported")
//!   and `DownloadHistoryService` ("fileImported").
//! - `EpisodeFileDeletedEvent` → `HistoryService` ("episodeFileDeleted"),
//!   `MediaFileDeletionService` (delete empty folders).
//! - The UI's SignalR messages (`episodefile`, `episode`, `series`).
//! - `SeriesScannedEvent` / `SeriesScanSkippedEvent` for other areas
//!   ([`on_series_scanned`]).
//!
//! UI messages need the API's resource shapes, which live in `sonarr-api`:
//! the API installs a [`NotificationRenderer`] at start-up; without one,
//! messages carry only `{"id": ...}`.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use sonarr_download::DownloadClientItem;

use super::env::ImportEnv;
use crate::app::{AppContext, ResourceAction, ResourceEvent};
use crate::decision::ports::EpisodeHistoryEventType;
use crate::disk::path_ext::{
    combine, get_file_name_without_extension, get_parent_path, is_parent_path,
};
use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};
use crate::models::{EpisodeFile, LocalEpisode, Series};
use crate::services::activity::download_history::{
    DownloadHistory, DownloadHistoryEventType, DownloadHistoryService,
};
use crate::services::activity::history::{
    indexer_flags_string, EpisodeFileEvent, EpisodeImported, HistoryService,
};
use crate::services::activity::tracked::protocol_from_client;
use crate::services::episodes::{DeleteMediaFileReason, EpisodeFileService};
use crate::services::maintenance::health::HealthEvent;
use crate::services::maintenance::notifications::{
    client_ref, dispatch_in_background, raise_health_event, DownloadInput, EpisodeFileDeleteInput,
    NotificationDispatcher,
};

/// A change the UI should hear about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportNotification {
    /// `episodefile` updated (`EpisodeFileAddedEvent`).
    EpisodeFileUpdated {
        series_id: SeriesId,
        file_id: EpisodeFileId,
    },
    /// `episodefile` deleted.
    EpisodeFileDeleted { file_id: EpisodeFileId },
    /// `episode` updated, one message per episode.
    EpisodesUpdated { episode_ids: Vec<EpisodeId> },
    /// `series` updated.
    SeriesUpdated { series_id: SeriesId },
}

/// Turns notifications into SignalR resource events (installed by the API).
#[async_trait]
pub trait NotificationRenderer: Send + Sync {
    async fn render(
        &self,
        ctx: &AppContext,
        notification: &ImportNotification,
    ) -> Vec<ResourceEvent>;
}

static RENDERER: OnceLock<Arc<dyn NotificationRenderer>> = OnceLock::new();

/// Installs the renderer (first call wins).
pub fn install_renderer(renderer: Arc<dyn NotificationRenderer>) {
    let _ = RENDERER.set(renderer);
}

fn id_event(name: &str, action: ResourceAction, id: i32) -> ResourceEvent {
    ResourceEvent {
        name: name.to_string(),
        action,
        resource: Some(serde_json::json!({ "id": id })),
    }
}

/// The id-only messages used without a renderer.
pub fn fallback_events(notification: &ImportNotification) -> Vec<ResourceEvent> {
    match notification {
        ImportNotification::EpisodeFileUpdated { file_id, .. } => {
            vec![id_event(
                "episodefile",
                ResourceAction::Updated,
                file_id.get(),
            )]
        }
        ImportNotification::EpisodeFileDeleted { file_id } => {
            vec![id_event(
                "episodefile",
                ResourceAction::Deleted,
                file_id.get(),
            )]
        }
        ImportNotification::EpisodesUpdated { episode_ids } => episode_ids
            .iter()
            .map(|id| id_event("episode", ResourceAction::Updated, id.get()))
            .collect(),
        ImportNotification::SeriesUpdated { series_id } => {
            vec![id_event("series", ResourceAction::Updated, series_id.get())]
        }
    }
}

/// The UI messages of a notification (rendered by the installed renderer,
/// else id-only), without publishing them.
pub async fn render(ctx: &AppContext, notification: &ImportNotification) -> Vec<ResourceEvent> {
    match RENDERER.get() {
        Some(renderer) => renderer.render(ctx, notification).await,
        None => fallback_events(notification),
    }
}

/// Publishes a notification to the UI.
pub async fn notify(ctx: &AppContext, notification: ImportNotification) {
    for event in render(ctx, &notification).await {
        ctx.events().publish(event);
    }
}

// ---- Series scanned hooks --------------------------------------------------

/// Upstream `SeriesScanSkippedReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesScanSkippedReason {
    RootFolderDoesNotExist,
    RootFolderIsEmpty,
}

/// `SeriesScannedEvent` (`skipped: None`) or `SeriesScanSkippedEvent`.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesScanned {
    pub series: Series,
    pub possible_extra_files: Vec<String>,
    pub skipped: Option<SeriesScanSkippedReason>,
}

type BoxFuture = Pin<Box<dyn Future<Output = ()> + Send>>;
type ScanHook = Arc<dyn Fn(AppContext, SeriesScanned) -> BoxFuture + Send + Sync>;

#[derive(Default)]
struct ScanHooks {
    hooks: Mutex<Vec<ScanHook>>,
}

/// Registers a handler for `SeriesScannedEvent` / `SeriesScanSkippedEvent`
/// (e.g. the library area's `SeriesScannedHandler`: post-add monitoring
/// and searches).
pub fn on_series_scanned<F, Fut>(ctx: &AppContext, hook: F)
where
    F: Fn(AppContext, SeriesScanned) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ScanHook = Arc::new(move |ctx, event| Box::pin(hook(ctx, event)));
    let hooks = ctx.extensions().get_or_init(ScanHooks::default);
    let mut guard = match hooks.hooks.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    guard.push(hook);
}

/// Runs the registered scan handlers.
pub async fn publish_series_scanned(ctx: &AppContext, event: SeriesScanned) {
    let hooks: Vec<ScanHook> = match ctx.extensions().get::<ScanHooks>() {
        Some(h) => {
            let guard = match h.hooks.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.clone()
        }
        None => Vec::new(),
    };
    for hook in hooks {
        hook(ctx.clone(), event.clone()).await;
    }
}

// ---- File added / imported -------------------------------------------------

/// `MediaFileService.Add` + `EpisodeService.Handle(EpisodeFileAddedEvent)`:
/// inserts the row and links the episodes.
pub async fn add_episode_file(
    env: &ImportEnv,
    file: &EpisodeFile,
    episode_ids: &[EpisodeId],
) -> Result<EpisodeFile, super::error::ImportError> {
    let added = EpisodeFileService::new(&env.ctx).add(file).await?;
    let repo = sonarr_db::repositories::media::EpisodeRepository::new(env.ctx.main_db().pool());
    for id in episode_ids {
        repo.set_file_id(id.get(), added.id.get()).await?;
        tracing::debug!("Linking [{}] > [{}]", added.relative_path, id);
    }
    notify(
        &env.ctx,
        ImportNotification::EpisodeFileUpdated {
            series_id: added.series_id,
            file_id: added.id,
        },
    )
    .await;
    Ok(added)
}

/// Upstream `HistoryService.FindDownloadId(EpisodeImportedEvent)`.
async fn find_download_id(
    env: &ImportEnv,
    local: &LocalEpisode,
    file: &EpisodeFile,
) -> Option<String> {
    tracing::debug!("Trying to find downloadId for {} from history", local.path);
    let series = local.series.as_ref()?;
    let episode_ids: Vec<EpisodeId> = local.episodes.iter().map(|e| e.id).collect();
    let quality = crate::services::episodes::mapping::quality_to_db(&file.quality);
    let rows = sonarr_db::repositories::media::HistoryRepository::new(env.ctx.main_db().pool())
        .find_download_history(series.id.get(), &quality)
        .await
        .ok()?;
    let history: Vec<_> = rows
        .iter()
        .map(crate::services::activity::history::history_from_row)
        .filter(|h| episode_ids.contains(&h.episode_id))
        .collect();

    let processed: Vec<&str> = history
        .iter()
        .filter(|h| h.event_type != EpisodeHistoryEventType::Grabbed)
        .filter_map(|h| h.download_id.as_deref())
        .collect();
    let still_downloading: Vec<_> = history
        .iter()
        .filter(|h| {
            h.event_type == EpisodeHistoryEventType::Grabbed
                && !h
                    .download_id
                    .as_deref()
                    .is_some_and(|d| processed.contains(&d))
        })
        .collect();

    let mut download_id: Option<String> = None;
    if !still_downloading.is_empty() {
        for episode in &local.episodes {
            let matching: Vec<_> = still_downloading
                .iter()
                .filter(|h| h.episode_id == episode.id)
                .collect();
            if matching.len() != 1 {
                return None;
            }
            let new_id = matching[0].download_id.clone();
            match (&download_id, new_id) {
                (None, new) => download_id = new,
                (Some(current), Some(new)) if *current == new => {}
                _ => return None,
            }
        }
    }
    download_id
}

/// What `EpisodeImportedEvent` carries.
#[derive(Debug, Clone)]
pub struct EpisodeImportedEvent<'a> {
    pub local: &'a LocalEpisode,
    pub imported: &'a EpisodeFile,
    pub new_download: bool,
    pub item: Option<&'a DownloadClientItem>,
}

/// The `EpisodeImportedEvent` handlers.
pub async fn episode_imported(env: &ImportEnv, event: EpisodeImportedEvent<'_>) {
    let local = event.local;
    let file = event.imported;
    let Some(series) = local.series.as_ref() else {
        return;
    };

    if event.new_download {
        let mut download_id = event
            .item
            .map(|i| i.download_id.clone())
            .filter(|d| !d.trim().is_empty());
        if download_id.is_none() {
            download_id = find_download_id(env, local, file).await;
        }
        let imported_path = combine(&series.path, &file.relative_path);

        let history = EpisodeImported {
            series_id: file.series_id,
            episode_ids: local.episodes.iter().map(|e| e.id).collect(),
            quality: local.quality,
            languages: local.languages.clone(),
            source_title: file
                .scene_name
                .clone()
                .unwrap_or_else(|| get_file_name_without_extension(&local.path).to_string()),
            download_id: download_id.clone(),
            episode_file_id: file.id.get(),
            dropped_path: local.path.clone(),
            imported_path: imported_path.clone(),
            download_client: event.item.map(|i| i.client_info.type_name.clone()),
            download_client_name: event.item.map(|i| i.client_info.name.clone()),
            release_group: local.release_group.clone(),
            custom_format_score: local.custom_format_score,
            size: local.size,
            indexer_flags: file.indexer_flags.bits(),
            release_type: release_type_name(file.release_type).to_string(),
        };
        if let Err(e) = HistoryService::new(&env.ctx)
            .record_imported(&history)
            .await
        {
            tracing::error!("Unable to record import history for {}: {e}", local.path);
        }

        // DownloadHistoryService.Handle(EpisodeImportedEvent): needs the
        // download client (upstream dereferences it).
        if let (Some(download_id), Some(item)) = (download_id, event.item) {
            let data = crate::services::activity::mapping::data_from_pairs([
                ("DownloadClient", Some(item.client_info.type_name.clone())),
                ("DownloadClientName", Some(item.client_info.name.clone())),
                ("SourcePath", Some(local.path.clone())),
                ("DestinationPath", Some(imported_path)),
            ]);
            let entry = DownloadHistory {
                event_type: DownloadHistoryEventType::FileImported,
                series_id: file.series_id,
                download_id,
                source_title: local.path.clone(),
                date: chrono::Utc::now(),
                protocol: protocol_from_client(item.client_info.protocol),
                download_client_id: item.client_info.id,
                data,
                ..Default::default()
            };
            if let Err(e) = DownloadHistoryService::new(&env.ctx).insert(&entry).await {
                tracing::error!("Unable to record download history for {}: {e}", local.path);
            }
        }
    }

    notify(
        &env.ctx,
        ImportNotification::EpisodesUpdated {
            episode_ids: local.episodes.iter().map(|e| e.id).collect(),
        },
    )
    .await;
    notify(
        &env.ctx,
        ImportNotification::SeriesUpdated {
            series_id: file.series_id,
        },
    )
    .await;

    // `DownloadMonitoringService.Handle(EpisodeImportedEvent)`, the
    // `[CheckOn(EpisodeImportedEvent)]` health checks and
    // `NotificationService.Handle(EpisodeImportedEvent)`.
    crate::services::activity::tracked::queue_refresh_debounced(&env.ctx);
    raise_health_event(&env.ctx, HealthEvent::EpisodeImported);
    if event.new_download {
        let input = DownloadInput {
            episode_info: local.clone(),
            imported_file: file.clone(),
            old_files: local.old_files.clone(),
            new_download: true,
            download_client: event.item.map(|i| client_ref(&i.client_info)),
            download_id: event
                .item
                .map(|i| i.download_id.clone())
                .filter(|d| !d.trim().is_empty()),
        };
        let dispatcher = NotificationDispatcher::new(&env.ctx);
        dispatch_in_background(
            &env.ctx,
            async move { dispatcher.on_download(&input).await },
        );
    }
}

/// Upstream `EpisodeImportFailedEvent` (root folder missing, recycle bin
/// failure): only the health checks listen.
pub fn episode_import_failed(ctx: &AppContext) {
    raise_health_event(ctx, HealthEvent::EpisodeImportFailed);
}

/// `NotificationService.Handle(EpisodeFileDeletedEvent)` for a file whose
/// record was deleted. `episodes` are the episodes the file was linked to,
/// read before the delete (none: nothing is sent, as upstream). Call it
/// after the delete; the message is sent in the background.
pub fn notify_episode_file_deleted(
    ctx: &AppContext,
    series: &Series,
    episodes: Vec<crate::models::Episode>,
    file: &EpisodeFile,
    reason: DeleteMediaFileReason,
) {
    if episodes.is_empty() {
        tracing::trace!("Skipping notification for deleted file without an episode (episode metadata was removed)");
        return;
    }
    let input = EpisodeFileDeleteInput {
        series: series.clone(),
        episodes,
        episode_file: file.clone(),
        reason,
    };
    let dispatcher = NotificationDispatcher::new(ctx);
    dispatch_in_background(ctx, async move {
        dispatcher.on_episode_file_delete(&input).await;
    });
}

/// Upstream `DeleteCompletedEvent` → `NotificationService.ProcessQueue`.
pub fn delete_completed(ctx: &AppContext) {
    let dispatcher = NotificationDispatcher::new(ctx);
    dispatch_in_background(ctx, async move { dispatcher.process_queue().await });
}

/// Upstream `ReleaseType.ToString()`.
pub fn release_type_name(t: crate::models::ReleaseType) -> &'static str {
    use crate::models::ReleaseType as T;
    match t {
        T::Unknown => "Unknown",
        T::SingleEpisode => "SingleEpisode",
        T::MultiEpisode => "MultiEpisode",
        T::SeasonPack => "SeasonPack",
        T::MultiSeasonPack => "MultiSeasonPack",
    }
}

/// Upstream `DeleteMediaFileReason.ToString()`.
pub fn reason_name(reason: DeleteMediaFileReason) -> &'static str {
    match reason {
        DeleteMediaFileReason::MissingFromDisk => "MissingFromDisk",
        DeleteMediaFileReason::Manual => "Manual",
        DeleteMediaFileReason::Upgrade => "Upgrade",
        DeleteMediaFileReason::NoLinkedEpisodes => "NoLinkedEpisodes",
        DeleteMediaFileReason::ManualOverride => "ManualOverride",
    }
}

// ---- File deleted ----------------------------------------------------------

/// `MediaFileService.Delete(file, reason)` and its event handlers: removes
/// the row, detaches the episodes, records history, removes empty folders
/// (when configured) and notifies the UI. Does not touch the file itself.
pub async fn delete_episode_file(
    env: &ImportEnv,
    series: &Series,
    file: &EpisodeFile,
    reason: DeleteMediaFileReason,
) -> Result<(), super::error::ImportError> {
    let files = EpisodeFileService::new(&env.ctx);
    // The file's episodes for the notification (upstream's lazy
    // `EpisodeFile.Episodes`), read before they are detached.
    let linked = match files.episodes_of(file.id).await {
        Ok(e) => e,
        Err(e) => {
            tracing::debug!("Unable to load the episodes of {}: {e}", file.relative_path);
            Vec::new()
        }
    };
    let detached = files.delete_record(file, reason).await?;
    let path = combine(&series.path, &file.relative_path);

    let history_event = EpisodeFileEvent {
        series_id: file.series_id,
        episode_ids: detached.clone(),
        quality: file.quality,
        languages: file.languages.clone(),
        source_title: path.clone(),
        release_group: file.release_group.clone(),
        size: file.size,
        indexer_flags: file.indexer_flags.bits(),
        release_type: release_type_name(file.release_type).to_string(),
    };
    if let Err(e) = HistoryService::new(&env.ctx)
        .record_file_deleted(&history_event, reason_name(reason))
        .await
    {
        tracing::error!("Unable to record file deleted history for {path}: {e}");
    }

    // MediaFileDeletionService.Handle(EpisodeFileDeletedEvent)
    if env.config.delete_empty_folders && reason != DeleteMediaFileReason::MissingFromDisk {
        let series_path = series.path.clone();
        let result = env
            .disk(move |disk| remove_empty_folders_after_delete(disk, &series_path, &path))
            .await;
        if let Err(e) = result {
            tracing::warn!("Unable to remove empty folders: {e}");
        }
    }

    notify(
        &env.ctx,
        ImportNotification::EpisodeFileDeleted { file_id: file.id },
    )
    .await;
    notify(
        &env.ctx,
        ImportNotification::EpisodesUpdated {
            episode_ids: detached,
        },
    )
    .await;
    if reason != DeleteMediaFileReason::Upgrade {
        notify(
            &env.ctx,
            ImportNotification::SeriesUpdated {
                series_id: file.series_id,
            },
        )
        .await;
    }
    notify_episode_file_deleted(&env.ctx, series, linked, file, reason);
    Ok(())
}

/// `IndexerFlags.ToString()` re-export for callers recording history.
pub fn flags_string(flags: crate::models::IndexerFlags) -> String {
    indexer_flags_string(flags)
}

/// The folder clean-up of `MediaFileDeletionService.Handle(EpisodeFileDeletedEvent)`
/// (when `DeleteEmptyFolders` is on and the file was not just missing):
/// empty folders between the deleted file and the series folder go, and the
/// series folder itself when nothing is left in it.
pub(crate) fn remove_empty_folders_after_delete(
    disk: &dyn crate::disk::DiskProvider,
    series_path: &str,
    file_path: &str,
) -> crate::disk::DiskResult<()> {
    let mut folder = get_parent_path(file_path);
    while let Some(f) = folder {
        if !is_parent_path(series_path, &f) {
            break;
        }
        if disk.folder_exists(&f) {
            disk.remove_empty_subfolders(&f)?;
        }
        folder = get_parent_path(&f);
    }
    disk.remove_empty_subfolders(series_path)?;
    if disk.folder_empty(series_path)? {
        disk.delete_folder(series_path, true)?;
    }
    Ok(())
}
