//! Completed download handling: upstream `Download/CompletedDownloadService.cs`,
//! `DownloadProcessingService.cs` (`ProcessMonitoredDownloadsCommand`), the
//! completed / can-be-removed half of `DownloadEventHub.cs`,
//! `RejectedImportService.cs`, `TrackedDownloadAlreadyImported.cs`, and
//! `DownloadedEpisodesCommandService.cs` (`DownloadedEpisodesScanCommand`).
//!
//! Download clients report output paths as the client sees them; they are
//! mapped to local paths with the remote path mappings for the client's
//! host before anything reads them (upstream does this inside each client).

use sonarr_download::{DownloadClientItem, DownloadItemStatus};

use super::aggregation::grabbed_release_info;
use super::downloaded::process_path;
use super::env::ImportEnv;
use super::error::{ImportError, ImportResultT};
use super::types::{ImportRejectionReason, ImportResult, ImportResultType};
use crate::app::AppContext;
use crate::decision::ports::{EpisodeHistoryEventType, TrackedDownloadState};
use crate::disk::os_path::OsPath;
use crate::disk::path_ext::get_file_name;
use crate::disk::remote_path_mapping::remap_remote_to_local;
use crate::models::{EpisodeFile, GrabbedReleaseInfo};
use crate::services::activity::download_clients::client_by_id;
use crate::services::activity::download_history::{
    DownloadHistory, DownloadHistoryEventType, DownloadHistoryService,
};
use crate::services::activity::history::{EpisodeHistory, HistoryService};
use crate::services::activity::lookup::parsing_service;
use crate::services::activity::tracked::{self, TrackedDownload, TrackedDownloadStatusMessage};
use crate::services::activity::{failed, ActivityError};
use crate::services::commands::types::DownloadedEpisodesScan;
use crate::services::commands::{CommandError, CommandModel, CommandQueueManager, CommandResult};
use crate::services::episodes::{EpisodeFileService, EpisodeService};
use crate::services::maintenance::notifications::{
    client_ref, dispatch_in_background, tracked_download_input, ImportCompleteInput,
    ManualInteractionInput, NotificationDispatcher,
};
use crate::services::series::SeriesService;
use crate::services::settings::{ConfigService, RemotePathMappingService};

/// The item with its output path mapped to a local path (remote path
/// mappings for the client's host).
pub async fn local_item(ctx: &AppContext, item: &DownloadClientItem) -> DownloadClientItem {
    let mut local = item.clone();
    let Some(output) = item.output_path.as_deref().filter(|p| !p.trim().is_empty()) else {
        return local;
    };
    local.output_path = Some(remap_client_path(ctx, item.client_info.id, output).await);
    local
}

/// `RemapRemoteToLocal(Settings.Host, path)` for download client
/// `client_id`: `path` as seen by the client, mapped to a local path by the
/// remote path mappings for the client's host (unchanged when none match).
pub async fn remap_client_path(ctx: &AppContext, client_id: i32, path: &str) -> String {
    let row =
        sonarr_db::repositories::providers::DownloadClientRepository::new(ctx.main_db().pool())
            .find(client_id)
            .await
            .ok()
            .flatten();
    let host = row.as_ref().and_then(|r| {
        r.settings
            .get("host")
            .and_then(|h| h.as_str())
            .map(str::to_string)
    });
    let Some(host) = host.filter(|h| !h.trim().is_empty()) else {
        return path.to_string();
    };
    let mappings = match RemotePathMappingService::new(ctx).all().await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("Unable to load remote path mappings: {e}");
            return path.to_string();
        }
    };
    match remap_remote_to_local(&mappings, &host, &OsPath::new(path)) {
        Ok(mapped) => mapped.full_path().to_string(),
        Err(e) => {
            tracing::warn!("Unable to remap {path}: {e}");
            path.to_string()
        }
    }
}

/// `ProvideImportItemService.ProvideImportItem` + path mapping.
async fn set_import_item(ctx: &AppContext, tracked: &mut TrackedDownload) {
    let base = match client_by_id(ctx, tracked.download_client).await {
        Ok(Some(client)) => {
            match client
                .get_import_item(&tracked.download_item, tracked.import_item.as_ref())
                .await
            {
                Ok(item) => item,
                Err(e) => {
                    tracing::debug!("Unable to get import item: {e}");
                    tracked.download_item.clone()
                }
            }
        }
        _ => tracked.download_item.clone(),
    };
    tracked.import_item = Some(local_item(ctx, &base).await);
}

/// The path imports read: the import item's output path.
pub fn output_path(tracked: &TrackedDownload) -> Option<String> {
    tracked
        .import_item
        .as_ref()
        .and_then(|i| i.output_path.clone())
        .filter(|p| !p.trim().is_empty())
}

/// `ValidatePath`.
fn validate_path(tracked: &mut TrackedDownload) -> bool {
    let Some(path) = output_path(tracked) else {
        tracked.warn("Download doesn't contain intermediate path, Skipping.");
        return false;
    };
    if !OsPath::new(&path).is_unix_path() {
        tracked.warn(format!("[{path}] is not a valid local path. You may need a Remote Path Mapping. Check the download troubleshooting entry on the wiki for details."));
        return false;
    }
    true
}

async fn grabbed(ctx: &AppContext, download_id: &str) -> ImportResultT<Vec<EpisodeHistory>> {
    Ok(HistoryService::new(ctx)
        .find_by_download_id(download_id)
        .await?
        .into_iter()
        .filter(|h| h.event_type == EpisodeHistoryEventType::Grabbed)
        .collect())
}

/// `SetStateToImportBlocked`: blocks the import and, the first time for
/// this download, raises `ManualInteractionRequiredEvent` (notifications,
/// debounced download refresh).
async fn set_import_blocked(ctx: &AppContext, tracked: &mut TrackedDownload) {
    tracked.state = TrackedDownloadState::ImportBlocked;
    if tracked.has_notified_manual_interaction_required {
        return;
    }
    tracked.has_notified_manual_interaction_required = true;
    let release = match grabbed(ctx, &tracked.download_item.download_id).await {
        Ok(history) => grabbed_release_info(&history),
        Err(e) => {
            tracing::debug!("Unable to read the grab history: {e}");
            None
        }
    };
    let input = ManualInteractionInput {
        remote_episode: tracked.remote_episode.clone(),
        download: tracked_download_input(tracked),
        release,
    };
    let dispatcher = NotificationDispatcher::new(ctx);
    dispatch_in_background(ctx, async move {
        dispatcher.on_manual_interaction_required(&input).await;
    });
    // `DownloadMonitoringService.Handle(ManualInteractionRequiredEvent)`.
    tracked::queue_refresh_debounced(ctx);
}

/// `CompletedDownloadService.Check`.
pub async fn check(ctx: &AppContext, tracked: &mut TrackedDownload) -> ImportResultT<()> {
    if tracked.download_item.status != DownloadItemStatus::Completed {
        return Ok(());
    }
    set_import_item(ctx, tracked).await;

    // Only process tracked downloads that are still downloading or have been blocked for importing due to an issue with matching
    if !matches!(
        tracked.state,
        TrackedDownloadState::Downloading | TrackedDownloadState::ImportBlocked
    ) {
        return Ok(());
    }

    let grabbed = grabbed(ctx, &tracked.download_item.download_id).await?;
    let history_item = grabbed.iter().max_by_key(|h| h.date).cloned();
    if history_item.is_none()
        && tracked
            .download_item
            .category
            .as_deref()
            .is_none_or(|c| c.trim().is_empty())
    {
        tracked.warn("Download wasn't grabbed by Sonarr and not in a category, Skipping.");
        return Ok(());
    }

    if !validate_path(tracked) {
        return Ok(());
    }

    let parsing = parsing_service(ctx).await?;
    let mut series = parsing.get_series(&tracked.download_item.title).await?;
    if series.is_none() {
        if let Some(h) = &history_item {
            series = SeriesService::new(ctx).find(h.series_id).await?;
        }
        let Some(_) = series else {
            tracked.warn("Series title mismatch; automatic import is not possible. Check the download troubleshooting entry on the wiki for common causes.");
            set_import_blocked(ctx, tracked).await;
            return Ok(());
        };
        let data = |key: &str| {
            history_item
                .as_ref()
                .and_then(|h| h.data_value(key))
                .unwrap_or_default()
                .to_string()
        };
        let matched_by_id =
            data("seriesMatchType").eq_ignore_ascii_case("Id") || data("seriesMatchType") == "3";
        let interactive = data("releaseSource").eq_ignore_ascii_case("InteractiveSearch")
            || data("releaseSource") == "4";
        // Show a warning if the release was matched by ID and the source is not interactive search
        if matched_by_id && !interactive {
            tracked.warn("Found matching series via grab history, but release was matched to series by ID. Automatic import is not possible. See the FAQ for details.");
            set_import_blocked(ctx, tracked).await;
            return Ok(());
        }
    }

    tracked.state = TrackedDownloadState::ImportPending;
    Ok(())
}

/// `RejectedImportService.Process`.
async fn process_rejected(
    ctx: &AppContext,
    tracked: &mut TrackedDownload,
    result: &ImportResult,
) -> bool {
    let grabbed_by_sonarr = tracked
        .remote_episode
        .as_ref()
        .is_some_and(|r| !r.release.title.is_empty());
    if result.result() != ImportResultType::Rejected || !grabbed_by_sonarr {
        return false;
    }
    let indexer_id = tracked
        .remote_episode
        .as_ref()
        .map(|r| r.release.indexer_id.get())
        .unwrap_or(0);
    let settings = sonarr_db::repositories::providers::IndexerRepository::new(ctx.main_db().pool())
        .find(indexer_id)
        .await
        .ok()
        .flatten()
        .map(|r| r.settings);
    let reason = result.decision.rejections.first().map(|r| r.reason);
    let title = tracked.download_item.title.clone();
    let Some(settings) = settings else {
        tracked.warn_with(vec![TrackedDownloadStatusMessage {
            title,
            messages: result.errors.clone(),
        }]);
        return true;
    };
    let fail_downloads: Vec<i64> = settings
        .get("failDownloads")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();
    // FailDownloads: Executables = 0, PotentiallyDangerous = 1.
    if reason == Some(ImportRejectionReason::DangerousFile) && fail_downloads.contains(&1) {
        tracing::trace!(
            "Download '{title}' contains potentially dangerous file, marking as failed"
        );
        tracked.fail();
    } else if reason == Some(ImportRejectionReason::ExecutableFile) && fail_downloads.contains(&0) {
        tracing::trace!("Download '{title}' contains executable file, marking as failed");
        tracked.fail();
    } else {
        tracked.warn_with(vec![TrackedDownloadStatusMessage {
            title,
            messages: result.errors.clone(),
        }]);
    }
    true
}

/// `CompletedDownloadService.Import`.
pub async fn import(env: &ImportEnv, tracked: &mut TrackedDownload) -> ImportResultT<()> {
    set_import_item(&env.ctx, tracked).await;
    if !validate_path(tracked) {
        return Ok(());
    }
    let Some(series) = tracked
        .remote_episode
        .as_ref()
        .and_then(|r| r.series.clone())
    else {
        tracked.warn("Unable to parse download, automatic import is not possible.");
        set_import_blocked(&env.ctx, tracked).await;
        return Ok(());
    };

    tracked.state = TrackedDownloadState::Importing;
    tracked::store(&env.ctx).set(tracked.clone());

    let output = output_path(tracked).unwrap_or_default();
    let import_item = tracked.import_item.clone();
    let results = process_path(
        env,
        &output,
        crate::services::commands::types::ImportMode::Auto,
        Some(&series),
        import_item.as_ref(),
    )
    .await;

    if verify_import(env, tracked, &results).await? {
        return Ok(());
    }

    tracked.state = TrackedDownloadState::ImportPending;

    if results.is_empty() {
        tracked.warn(format!(
            "No files found are eligible for import in {output}"
        ));
        return Ok(());
    }

    if results.len() == 1 && process_rejected(&env.ctx, tracked, &results[0]).await {
        return Ok(());
    }

    let mut messages = vec![TrackedDownloadStatusMessage {
        title: "One or more episodes expected in this release were not imported or missing from the release".into(),
        messages: Vec::new(),
    }];
    let mut failed: Vec<&ImportResult> = results
        .iter()
        .filter(|r| r.result() != ImportResultType::Imported && r.local_episode().is_some())
        .collect();
    failed.sort_by(|a, b| {
        let pa = a
            .local_episode()
            .map(|l| l.path.as_str())
            .unwrap_or_default();
        let pb = b
            .local_episode()
            .map(|l| l.path.as_str())
            .unwrap_or_default();
        pa.cmp(pb)
    });
    for r in failed {
        let path = r
            .local_episode()
            .map(|l| l.path.as_str())
            .unwrap_or_default();
        messages.push(TrackedDownloadStatusMessage {
            title: get_file_name(path).to_string(),
            messages: r.errors.clone(),
        });
    }
    tracked.warn_with(messages);
    set_import_blocked(&env.ctx, tracked).await;
    Ok(())
}

/// `TrackedDownloadAlreadyImported.IsImported` (`history` newest first).
pub fn already_imported_in_history(tracked: &TrackedDownload, history: &[EpisodeHistory]) -> bool {
    if history.is_empty() {
        return false;
    }
    let Some(remote) = &tracked.remote_episode else {
        return false;
    };
    remote.episodes.iter().all(|e| {
        history
            .iter()
            .find(|h| h.episode_id == e.id)
            .is_some_and(|h| h.event_type == EpisodeHistoryEventType::DownloadFolderImported)
    })
}

/// `CompletedDownloadService.VerifyImport`: marks the download imported
/// when every expected episode was imported (now or before).
pub async fn verify_import(
    env: &ImportEnv,
    tracked: &mut TrackedDownload,
    results: &[ImportResult],
) -> ImportResultT<bool> {
    let expected = tracked
        .remote_episode
        .as_ref()
        .map_or(0, |r| r.episodes.len())
        .max(1);
    let imported: Vec<&ImportResult> = results
        .iter()
        .filter(|r| r.result() == ImportResultType::Imported)
        .collect();
    let imported_episodes: usize = imported
        .iter()
        .filter_map(|r| r.local_episode())
        .map(|l| l.episodes.len())
        .sum();

    let mut history = HistoryService::new(&env.ctx)
        .find_by_download_id(&tracked.download_item.download_id)
        .await?;
    history.sort_by_key(|h| std::cmp::Reverse(h.date));
    let grabbed: Vec<EpisodeHistory> = history
        .iter()
        .filter(|h| h.event_type == EpisodeHistoryEventType::Grabbed)
        .cloned()
        .collect();
    let release = grabbed_release_info(&grabbed);
    let series_id = tracked
        .remote_episode
        .as_ref()
        .and_then(|r| r.series.as_ref())
        .map(|s| s.id);

    if imported_episodes >= expected {
        tracing::debug!(
            "All episodes were imported for {}",
            tracked.download_item.title
        );
        tracked.state = TrackedDownloadState::Imported;
        let files: Vec<EpisodeFile> = imported
            .iter()
            .filter_map(|r| r.episode_file.clone())
            .collect();
        download_completed(env, tracked, series_id, &files, release.as_ref()).await;
        return Ok(true);
    }

    if already_imported_in_history(tracked, &history) {
        if imported.is_empty() {
            tracing::debug!("No Episodes were just imported, but all episodes were previously imported, possible issue with download history.");
        } else {
            tracing::debug!(
                "All episodes were imported in history for {}",
                tracked.download_item.title
            );
        }
        let ids: Vec<_> = tracked
            .remote_episode
            .as_ref()
            .map(|r| r.episodes.iter().map(|e| e.id).collect())
            .unwrap_or_default();
        let episodes = EpisodeService::new(&env.ctx).get_many(&ids).await?;
        let mut file_ids = Vec::new();
        for e in episodes.iter().filter(|e| e.episode_file_id.get() > 0) {
            if !file_ids.contains(&e.episode_file_id) {
                file_ids.push(e.episode_file_id);
            }
        }
        let files = EpisodeFileService::new(&env.ctx)
            .get_many(&file_ids)
            .await?;
        tracked.state = TrackedDownloadState::Imported;
        download_completed(env, tracked, series_id, &files, release.as_ref()).await;
        return Ok(true);
    }

    tracing::debug!(
        "Not all episodes have been imported for the release '{}'",
        tracked.download_item.title
    );
    Ok(false)
}

/// The `DownloadCompletedEvent` handlers: download history
/// ("downloadImported"), the import-complete notification, then
/// `DownloadEventHub` (mark as imported in the client, remove it when the
/// client is set to remove completed downloads).
pub async fn download_completed(
    env: &ImportEnv,
    tracked: &mut TrackedDownload,
    series_id: Option<crate::ids::SeriesId>,
    files: &[EpisodeFile],
    release: Option<&GrabbedReleaseInfo>,
) {
    let item = &tracked.download_item;
    let entry = DownloadHistory {
        event_type: DownloadHistoryEventType::DownloadImported,
        series_id: series_id.unwrap_or_default(),
        download_id: item.download_id.clone(),
        source_title: item.title.clone(),
        date: chrono::Utc::now(),
        protocol: tracked.protocol,
        download_client_id: tracked.download_client,
        data: crate::services::activity::mapping::data_from_pairs([
            ("DownloadClient", Some(item.client_info.type_name.clone())),
            ("DownloadClientName", Some(item.client_info.name.clone())),
        ]),
        ..Default::default()
    };
    if let Err(e) = DownloadHistoryService::new(&env.ctx).insert(&entry).await {
        tracing::error!("Unable to record download history for {}: {e}", item.title);
    }

    let local = local_item(&env.ctx, &tracked.download_item).await;

    // `NotificationService.Handle(DownloadCompletedEvent)`.
    if let Some(remote) = tracked
        .remote_episode
        .as_ref()
        .filter(|r| r.series.is_some())
    {
        let input = ImportCompleteInput {
            series: remote.series.clone().unwrap_or_default(),
            episodes: remote.episodes.clone(),
            episode_files: files.to_vec(),
            parsed_episode_info: remote.parsed_episode_info.clone(),
            download_client: Some(client_ref(&item.client_info)),
            download_id: Some(item.download_id.clone()).filter(|d| !d.trim().is_empty()),
            release: release.cloned(),
            source_path: local.output_path.clone(),
            source_title: None,
        };
        let dispatcher = NotificationDispatcher::new(&env.ctx);
        dispatch_in_background(&env.ctx, async move {
            dispatcher.on_import_complete(&input).await;
        });
    }

    let client = match client_by_id(&env.ctx, tracked.download_client).await {
        Ok(Some(c)) => c,
        _ => return,
    };
    tracing::debug!(
        "[{}] Marking download as imported from {}",
        local.title,
        local.client_info.name
    );
    match client.mark_item_as_imported(&local).await {
        Ok(()) => {}
        Err(sonarr_download::DownloadClientError::NotSupported(m)) => tracing::debug!("{m}"),
        Err(e) => tracing::error!(
            "Couldn't mark item {} as imported from client {}: {e}",
            local.title,
            client.definition().name
        ),
    }

    if tracked.removed
        || !tracked.download_item.can_be_removed
        || tracked.download_item.status == DownloadItemStatus::Downloading
    {
        return;
    }
    if !client.definition().remove_completed_downloads {
        return;
    }
    remove_from_client(env, tracked).await;
}

/// `DownloadEventHub.RemoveFromDownloadClient`.
async fn remove_from_client(env: &ImportEnv, tracked: &mut TrackedDownload) {
    let Ok(Some(client)) = client_by_id(&env.ctx, tracked.download_client).await else {
        return;
    };
    let local = local_item(&env.ctx, &tracked.download_item).await;
    tracing::debug!(
        "[{}] Removing download from {} history",
        local.title,
        local.client_info.name
    );
    match client.remove_item(&local, true).await {
        Ok(()) => tracked.removed = true,
        Err(sonarr_download::DownloadClientError::NotSupported(_)) => tracing::warn!(
            "Removing item not supported by your download client ({}).",
            client.definition().name
        ),
        Err(e) => tracing::error!(
            "Couldn't remove item {} from client {}: {e}",
            local.title,
            client.definition().name
        ),
    }
}

/// `DownloadProcessingService.Execute(ProcessMonitoredDownloadsCommand)`.
pub async fn process_monitored_downloads(ctx: &AppContext) -> ImportResultT<()> {
    let config = ConfigService::new(ctx).load().await?;
    let store = tracked::store(ctx);
    let trackable: Vec<TrackedDownload> =
        store.all().into_iter().filter(|t| t.is_trackable).collect();

    let needs_import = config.enable_completed_download_handling
        && trackable
            .iter()
            .any(|t| t.state == TrackedDownloadState::ImportPending);
    let env = if needs_import {
        Some(ImportEnv::load(ctx).await?)
    } else {
        None
    };

    for mut t in trackable {
        // Process completed items followed by failed, this allows failed imports to have
        // their state changed and be processed immediately instead of the next execution.
        if let Some(env) = env.as_ref().filter(|_| {
            config.enable_completed_download_handling
                && t.state == TrackedDownloadState::ImportPending
        }) {
            if let Err(e) = import(env, &mut t).await {
                tracing::debug!("Failed to process download: {}: {e}", t.download_item.title);
            }
        }
        if t.state == TrackedDownloadState::FailedPending {
            if let Err(e) = failed::process_failed(ctx, &mut t).await {
                tracing::debug!("Failed to process download: {}: {e}", t.download_item.title);
            }
        }
        store.set(t);
    }

    // Imported downloads are no longer trackable so process them after processing trackable downloads
    let removable: Vec<TrackedDownload> = store
        .all()
        .into_iter()
        .filter(|t| {
            !t.removed
                && t.download_item.can_be_removed
                && t.state == TrackedDownloadState::Imported
        })
        .collect();
    if !removable.is_empty() {
        let env = match env {
            Some(e) => e,
            None => ImportEnv::load(ctx).await?,
        };
        for mut t in removable {
            // DownloadEventHub.Handle(DownloadCanBeRemovedEvent)
            let remove = matches!(
                client_by_id(ctx, t.download_client).await,
                Ok(Some(c)) if c.definition().remove_completed_downloads
            );
            if remove {
                remove_from_client(&env, &mut t).await;
                store.set(t);
            }
        }
    }

    // `DownloadsProcessedEvent` → `ExtraService` (series metadata of the
    // series that got files, e.g. Plex's `.plexmatch`), then
    // `NotificationService.ProcessQueue`.
    crate::services::extras::downloads_processed(ctx).await;
    let dispatcher = NotificationDispatcher::new(ctx);
    dispatch_in_background(ctx, async move { dispatcher.process_queue().await });

    tracked::publish_trackable(ctx)
        .await
        .map_err(|e: ActivityError| ImportError::from(e))
}

/// `DownloadedEpisodesCommandService.Execute(DownloadedEpisodesScanCommand)`.
pub async fn downloaded_episodes_scan(
    env: &ImportEnv,
    command: &CommandModel,
) -> Result<(), CommandError> {
    let body: DownloadedEpisodesScan = command.body.typed()?;
    let Some(path) = body.path.clone().filter(|p| !p.trim().is_empty()) else {
        return Err(CommandError::Failed("A path must be provided".into()));
    };

    let results = if !env.folder_exists(&path).await && !env.file_exists(&path).await {
        tracing::warn!("Folder/File specified for import scan [{path}] doesn't exist.");
        Vec::new()
    } else {
        let mut handled = None;
        if let Some(download_id) = body
            .download_client_id
            .as_deref()
            .filter(|d| !d.trim().is_empty())
        {
            let store = tracked::store(&env.ctx);
            match store.find(download_id) {
                Some(mut t) => {
                    tracing::debug!("External directory scan request for known download {download_id}. [{path}]");
                    let series = t.remote_episode.as_ref().and_then(|r| r.series.clone());
                    let item = local_item(&env.ctx, &t.download_item).await;
                    let results =
                        process_path(env, &path, body.import_mode, series.as_ref(), Some(&item))
                            .await;
                    verify_import(env, &mut t, &results).await?;
                    store.set(t);
                    handled = Some(results);
                }
                None => tracing::warn!("External directory scan request for unknown download {download_id}, attempting normal import. [{path}]"),
            }
        }
        match handled {
            Some(r) => r,
            None => process_path(env, &path, body.import_mode, None, None).await,
        }
    };

    if results
        .iter()
        .all(|r| r.result() != ImportResultType::Imported)
    {
        // Allow the command to complete successfully, but report as unsuccessful
        // `ProgressDebug`: also the command's message.
        tracing::debug!("Failed to import");
        let queue = CommandQueueManager::for_context(&env.ctx);
        queue.set_message(command.id, "Failed to import");
        queue.set_result(command.id, CommandResult::Unsuccessful);
    }
    Ok(())
}
