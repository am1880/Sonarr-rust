//! Tracked downloads (upstream `Download/TrackedDownloads/*`): items of the
//! enabled download clients matched to series and episodes, kept in a
//! process-wide cache, and the monitoring refresh that rebuilds the queue.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use sonarr_db::repositories::profiles::ConfigRepository;
use sonarr_download::{DownloadClient, DownloadClientItem, DownloadItemStatus};

use super::blocklist::parse_indexer_flags;
use super::download_clients::enabled_clients;
use super::download_history::{DownloadHistoryEventType, DownloadHistoryService};
use super::error::ActivityResult;
use super::failed;
use super::history::HistoryService;
use super::lookup::parsing_service;
use super::queue;
use crate::app::AppContext;
use crate::decision::ports::{EpisodeHistoryEventType, TrackedDownloadState};
use crate::ids::{EpisodeId, IndexerId, SeriesId};
use crate::models::{DownloadProtocol, RemoteEpisode};
use crate::parsing::{NoIndexers, RemoteEpisodeAggregator};

int_enum! {
    /// `TrackedDownloadStatus`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum TrackedDownloadStatus {
        #[default]
        Ok = 0,
        Warning = 1,
        Error = 2,
    }
}

/// `TrackedDownloadStatusMessage`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrackedDownloadStatusMessage {
    pub title: String,
    pub messages: Vec<String>,
}

impl TrackedDownloadStatusMessage {
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            messages: vec![message.into()],
        }
    }
}

/// A download client item Sonarr tracks (`TrackedDownload`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackedDownload {
    /// Download client definition id.
    pub download_client: i32,
    pub download_item: DownloadClientItem,
    pub import_item: Option<DownloadClientItem>,
    pub state: TrackedDownloadState,
    pub status: TrackedDownloadStatus,
    pub remote_episode: Option<RemoteEpisode>,
    pub status_messages: Vec<TrackedDownloadStatusMessage>,
    pub protocol: DownloadProtocol,
    pub indexer: Option<String>,
    pub added: Option<DateTime<Utc>>,
    pub is_trackable: bool,
    pub has_notified_manual_interaction_required: bool,
    /// Upstream `DownloadItem.Removed`: removed from the client by Sonarr.
    pub removed: bool,
}

impl TrackedDownload {
    /// `Warn(message)`.
    pub fn warn(&mut self, message: impl Into<String>) {
        let msg = TrackedDownloadStatusMessage::new(self.download_item.title.clone(), message);
        self.warn_with(vec![msg]);
    }

    /// `Warn(statusMessages)`.
    pub fn warn_with(&mut self, messages: Vec<TrackedDownloadStatusMessage>) {
        self.status = TrackedDownloadStatus::Warning;
        self.status_messages = messages;
    }

    /// `Fail()`.
    pub fn fail(&mut self) {
        self.status = TrackedDownloadStatus::Error;
        self.state = TrackedDownloadState::FailedPending;
        self.download_item.can_be_removed = true;
    }
}

/// `sonarr_download` protocol → domain.
pub fn protocol_from_client(p: sonarr_download::DownloadProtocol) -> DownloadProtocol {
    match p {
        sonarr_download::DownloadProtocol::Usenet => DownloadProtocol::Usenet,
        sonarr_download::DownloadProtocol::Torrent => DownloadProtocol::Torrent,
        sonarr_download::DownloadProtocol::Unknown => DownloadProtocol::Unknown,
    }
}

/// The process-wide tracked download cache (upstream `ICached<TrackedDownload>`),
/// keyed by download id.
#[derive(Debug, Default)]
pub struct TrackedDownloadStore {
    cache: Mutex<HashMap<String, TrackedDownload>>,
}

impl TrackedDownloadStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, TrackedDownload>> {
        match self.cache.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// `Find(downloadId)`.
    pub fn find(&self, download_id: &str) -> Option<TrackedDownload> {
        self.lock().get(download_id).cloned()
    }

    /// Stores (replaces) a tracked download.
    pub fn set(&self, tracked: TrackedDownload) {
        self.lock()
            .insert(tracked.download_item.download_id.clone(), tracked);
    }

    /// `StopTracking`.
    pub fn remove(&self, download_id: &str) -> Option<TrackedDownload> {
        self.lock().remove(download_id)
    }

    /// `GetTrackedDownloads`.
    pub fn all(&self) -> Vec<TrackedDownload> {
        self.lock().values().cloned().collect()
    }

    /// `UpdateTrackable`: everything not in `trackable` becomes untrackable.
    pub fn update_trackable(&self, trackable: &[TrackedDownload]) {
        let ids: std::collections::HashSet<&str> = trackable
            .iter()
            .map(|t| t.download_item.download_id.as_str())
            .collect();
        for t in self.lock().values_mut() {
            if !ids.contains(t.download_item.download_id.as_str()) {
                t.is_trackable = false;
            }
        }
    }
}

/// The tracked download store of this process.
pub fn store(ctx: &AppContext) -> Arc<TrackedDownloadStore> {
    ctx.extensions().get_or_init(TrackedDownloadStore::default)
}

fn state_from_history(event_type: DownloadHistoryEventType) -> TrackedDownloadState {
    match event_type {
        DownloadHistoryEventType::DownloadImported => TrackedDownloadState::Imported,
        DownloadHistoryEventType::DownloadFailed => TrackedDownloadState::Failed,
        DownloadHistoryEventType::DownloadIgnored => TrackedDownloadState::Ignored,
        _ => TrackedDownloadState::Downloading,
    }
}

/// `TrackDownload(downloadClient, downloadItem)`.
pub async fn track_download(
    ctx: &AppContext,
    download_client_id: i32,
    protocol: DownloadProtocol,
    item: DownloadClientItem,
) -> TrackedDownload {
    let store = store(ctx);
    let existing = store.find(&item.download_id);
    if let Some(mut existing) = existing.clone() {
        if existing.state != TrackedDownloadState::Downloading {
            existing.download_item = item;
            existing.removed = false;
            existing.is_trackable = true;
            store.set(existing.clone());
            return existing;
        }
    }

    let mut tracked = TrackedDownload {
        download_client: download_client_id,
        download_item: item,
        protocol,
        is_trackable: true,
        has_notified_manual_interaction_required: existing
            .as_ref()
            .is_some_and(|e| e.has_notified_manual_interaction_required),
        ..Default::default()
    };

    if let Err(e) = match_download(ctx, &mut tracked).await {
        tracing::debug!(title = %tracked.download_item.title, error = %e, "failed to find episode for download");
        tracked.warn("Unable to parse episodes from title");
    }

    store.set(tracked.clone());
    tracked
}

async fn match_download(ctx: &AppContext, tracked: &mut TrackedDownload) -> ActivityResult<()> {
    let download_id = tracked.download_item.download_id.clone();
    let mut history = HistoryService::new(ctx)
        .find_by_download_id(&download_id)
        .await?;
    history.sort_by_key(|h| std::cmp::Reverse(h.date));

    let parsing = parsing_service(ctx).await?;
    let mut parsed = sonarr_parser::title::parse_title(&tracked.download_item.title);
    if let Some(p) = &parsed {
        tracked.remote_episode = Some(parsing.map(p, 0, 0, None, None).await?);
    }

    let download_history = DownloadHistoryService::new(ctx)
        .latest_download_history_item(&download_id)
        .await?;
    if let Some(dh) = &download_history {
        tracked.state = state_from_history(dh.event_type);
    }

    if let Some(first) = history.first() {
        let grabbed = history
            .iter()
            .find(|h| h.event_type == EpisodeHistoryEventType::Grabbed);
        tracked.indexer = grabbed.and_then(|g| g.data_value("indexer").map(str::to_string));
        tracked.added = grabbed.map(|g| g.date);

        let unmatched = parsed.is_none()
            || tracked
                .remote_episode
                .as_ref()
                .is_none_or(|r| r.series.is_none() || r.episodes.is_empty());
        if unmatched {
            parsed = match sonarr_parser::title::parse_title(&first.source_title) {
                Some(p) => Some(p),
                None => {
                    parsing
                        .parse_special_episode_title(
                            parsed.as_ref(),
                            &first.source_title,
                            0,
                            0,
                            None,
                            None,
                        )
                        .await?
                }
            };
            if let Some(p) = &parsed {
                let mut ids: Vec<EpisodeId> = Vec::new();
                for h in history
                    .iter()
                    .filter(|h| h.event_type == EpisodeHistoryEventType::Grabbed)
                {
                    if !ids.contains(&h.episode_id) {
                        ids.push(h.episode_id);
                    }
                }
                tracked.remote_episode =
                    Some(parsing.map_to_episodes(p, first.series_id, &ids).await?);
            }
        }

        if let Some(remote) = tracked.remote_episode.as_mut() {
            remote.release.indexer = tracked.indexer.clone().unwrap_or_default();
            remote.release.title = remote.parsed_episode_info.release_title.clone();
            if let Some(flags) = grabbed.and_then(|g| g.data_value("indexerFlags")) {
                remote.release.indexer_flags = parse_indexer_flags(flags);
            }
            if let Some(dh) = &download_history {
                remote.release.indexer_id = IndexerId::new(dh.indexer_id);
            }
        }
    }

    if let Some(remote) = tracked.remote_episode.as_mut() {
        RemoteEpisodeAggregator::new(Arc::new(NoIndexers))
            .augment(remote)
            .await;
        if remote.series.is_none() && remote.ambiguous_series.len() > 1 {
            let titles: Vec<String> = remote
                .ambiguous_series
                .iter()
                .map(|s| s.to_string())
                .collect();
            let message = format!(
                "Unable to import automatically, found multiple series: {}",
                titles.join(", ")
            );
            tracked.warn(message);
        }
    }
    Ok(())
}

/// `StopTracking(downloadIds)`: removes them and refreshes the queue.
pub async fn stop_tracking(ctx: &AppContext, download_ids: &[String]) -> ActivityResult<()> {
    let store = store(ctx);
    for id in download_ids {
        store.remove(id);
    }
    publish_trackable(ctx).await
}

/// `TrackedDownloadsRemovedEvent` / `DownloadsProcessedEvent` handling:
/// republishes the trackable downloads to the queue.
pub async fn publish_trackable(ctx: &AppContext) -> ActivityResult<()> {
    let cdh = completed_download_handling_enabled(ctx).await;
    let trackable: Vec<TrackedDownload> = store(ctx)
        .all()
        .into_iter()
        .filter(|t| t.is_trackable && is_trackable(t, cdh))
        .collect();
    queue::on_tracked_downloads_refreshed(ctx, &trackable).await;
    Ok(())
}

/// `DownloadIsTrackable`.
fn is_trackable(t: &TrackedDownload, completed_download_handling: bool) -> bool {
    if matches!(
        t.state,
        TrackedDownloadState::Imported
            | TrackedDownloadState::Failed
            | TrackedDownloadState::Ignored
    ) {
        return false;
    }
    !(!completed_download_handling && t.download_item.status == DownloadItemStatus::Completed)
}

/// `ConfigService.EnableCompletedDownloadHandling` (default `true`).
async fn completed_download_handling_enabled(ctx: &AppContext) -> bool {
    match ConfigRepository::new(ctx.main_db().pool())
        .get_value("enablecompleteddownloadhandling")
        .await
    {
        Ok(Some(v)) => !v.eq_ignore_ascii_case("false"),
        _ => true,
    }
}

async fn process_client(
    ctx: &AppContext,
    client: &Arc<dyn DownloadClient>,
) -> Vec<TrackedDownload> {
    let id = client.definition().id;
    let items = match client.get_items().await {
        Ok(items) => items,
        Err(e) => {
            tracing::warn!(client = %client.definition().name, error = %e, "unable to retrieve queue and history items");
            return Vec::new();
        }
    };
    let protocol = protocol_from_client(client.protocol());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let mut tracked = track_download(ctx, id, protocol, item).await;
        if matches!(
            tracked.state,
            TrackedDownloadState::Downloading | TrackedDownloadState::ImportBlocked
        ) {
            let checked = match failed::check(ctx, &mut tracked).await {
                Ok(()) => crate::services::imports::completed::check(ctx, &mut tracked)
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match checked {
                Ok(()) => store(ctx).set(tracked.clone()),
                Err(e) => {
                    tracing::error!(title = %tracked.download_item.title, error = %e, "couldn't process tracked download")
                }
            }
        }
        out.push(tracked);
    }
    out
}

/// Upstream `DownloadMonitoringService`'s refresh debounce.
pub const REFRESH_DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(5);

/// The pending debounced refresh.
#[derive(Default)]
struct RefreshDebounce(Mutex<Option<tokio::task::JoinHandle<()>>>);

fn lock_debounce(
    d: &RefreshDebounce,
) -> std::sync::MutexGuard<'_, Option<tokio::task::JoinHandle<()>>> {
    match d.0.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// `DownloadMonitoringService._refreshDebounce.Execute()` (on
/// `EpisodeGrabbedEvent`, `EpisodeImportedEvent` and
/// `ManualInteractionRequiredEvent`): queues `RefreshMonitoredDownloads`
/// (high priority) [`REFRESH_DEBOUNCE`] after the last call.
pub fn queue_refresh_debounced(ctx: &AppContext) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let debounce = ctx.extensions().get_or_init(RefreshDebounce::default);
    let mut pending = lock_debounce(&debounce);
    if let Some(previous) = pending.take() {
        previous.abort();
    }
    let ctx = ctx.clone();
    *pending = Some(tokio::spawn(async move {
        tokio::time::sleep(REFRESH_DEBOUNCE).await;
        let body = match crate::services::commands::CommandBody::from_typed(
            &crate::services::commands::types::RefreshMonitoredDownloads {},
        ) {
            Ok(b) => b,
            Err(e) => {
                tracing::error!("Unable to queue a download refresh: {e}");
                return;
            }
        };
        if let Err(e) = crate::services::commands::CommandQueueManager::for_context(&ctx)
            .push(
                body,
                crate::services::commands::CommandPriority::High,
                crate::services::commands::CommandTrigger::Unspecified,
            )
            .await
        {
            tracing::error!("Unable to queue a download refresh: {e}");
        }
    }));
}

/// Whether a debounced refresh is waiting to be queued (tests).
pub fn refresh_debounce_pending(ctx: &AppContext) -> bool {
    ctx.extensions()
        .get::<RefreshDebounce>()
        .is_some_and(|d| lock_debounce(&d).as_ref().is_some_and(|h| !h.is_finished()))
}

/// `DownloadMonitoringService.Refresh` (`RefreshMonitoredDownloadsCommand`):
/// polls every enabled client, tracks its items (failed and completed
/// checks), rebuilds the queue and queues `ProcessMonitoredDownloads`.
pub async fn refresh_tracked_downloads(ctx: &AppContext) -> ActivityResult<()> {
    let clients = enabled_clients(ctx).await?;
    let cdh = completed_download_handling_enabled(ctx).await;
    let mut trackable = Vec::new();
    for client in &clients {
        trackable.extend(
            process_client(ctx, client)
                .await
                .into_iter()
                .filter(|t| is_trackable(t, cdh)),
        );
    }
    store(ctx).update_trackable(&trackable);
    queue::on_tracked_downloads_refreshed(ctx, &trackable).await;

    if let Ok(body) = crate::services::commands::CommandBody::new("ProcessMonitoredDownloads") {
        if let Err(e) = crate::services::commands::CommandQueueManager::for_context(ctx)
            .push(
                body,
                crate::services::commands::CommandPriority::High,
                crate::services::commands::CommandTrigger::Unspecified,
            )
            .await
        {
            tracing::warn!("Unable to queue ProcessMonitoredDownloads: {e}");
        }
    }
    Ok(())
}

/// `DownloadProcessingService.Execute(ProcessMonitoredDownloadsCommand)`:
/// imports completed downloads pending import, processes failed ones,
/// removes imported downloads from their clients when configured, then
/// republishes the queue.
pub async fn process_monitored_downloads(ctx: &AppContext) -> ActivityResult<()> {
    crate::services::imports::completed::process_monitored_downloads(ctx)
        .await
        .map_err(|e| super::ActivityError::Port(e.to_string()))
}

/// `DownloadIsTrackable` for a tracked download with the current setting.
pub async fn is_download_trackable(ctx: &AppContext, t: &TrackedDownload) -> bool {
    is_trackable(t, completed_download_handling_enabled(ctx).await)
}

/// Series of a tracked download, when matched.
pub fn series_id_of(t: &TrackedDownload) -> Option<SeriesId> {
    t.remote_episode
        .as_ref()
        .and_then(|r| r.series.as_ref())
        .map(|s| s.id)
}
