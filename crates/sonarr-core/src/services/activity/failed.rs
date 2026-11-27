//! Failed and ignored downloads (upstream `Download/FailedDownloadService.cs`,
//! `IgnoredDownloadService.cs`) and the `DownloadFailedEvent` /
//! `DownloadIgnoredEvent` handlers (history, blocklist, download history,
//! removal from the client).
//!
//! Re-downloading after a failure (`RedownloadFailedDownloadService`) queues
//! the episode / season search command; the search itself belongs to the
//! releases area.

use sonarr_download::DownloadItemStatus;

use super::blocklist::BlocklistService;
use super::download_clients::client_by_id;
use super::download_history::DownloadHistoryService;
use super::error::{ActivityError, ActivityResult};
use super::history::{
    DownloadFailed, DownloadIgnored, EpisodeHistory, FailedTrackedInfo, HistoryService,
};
use super::tracked::TrackedDownload;
use crate::app::AppContext;
use crate::decision::ports::{EpisodeHistoryEventType, TrackedDownloadState};
use crate::ids::EpisodeId;

const DEFAULT_MESSAGE: &str = "Manually marked as failed";

async fn grabbed_history(
    ctx: &AppContext,
    download_id: &str,
) -> ActivityResult<Vec<EpisodeHistory>> {
    let mut items = HistoryService::new(ctx)
        .find(download_id, EpisodeHistoryEventType::Grabbed)
        .await?;
    items.sort_by_key(|h| std::cmp::Reverse(h.date));
    Ok(items)
}

fn episode_ids(items: &[EpisodeHistory]) -> Vec<EpisodeId> {
    let mut ids = Vec::new();
    for h in items {
        if !ids.contains(&h.episode_id) {
            ids.push(h.episode_id);
        }
    }
    ids
}

fn tracked_info(t: &TrackedDownload) -> FailedTrackedInfo {
    let remote = t.remote_episode.as_ref();
    FailedTrackedInfo {
        download_client_id: t.download_client,
        download_client_type: t.download_item.client_info.type_name.clone(),
        download_client_name: t.download_item.client_info.name.clone(),
        protocol: t.protocol,
        download_id: t.download_item.download_id.clone(),
        total_size: t.download_item.total_size,
        release_group: remote.and_then(|r| r.parsed_episode_info.release_group.clone()),
        indexer: remote
            .map(|r| r.release.indexer.clone())
            .filter(|i| !i.is_empty()),
        release_type: remote.map(|r| format!("{:?}", r.parsed_episode_info.release_type())),
    }
}

fn failed_event(
    history: &EpisodeHistory,
    episode_ids: Vec<EpisodeId>,
    message: &str,
    source: Option<&str>,
    tracked: Option<&TrackedDownload>,
    skip_redownload: bool,
) -> DownloadFailed {
    DownloadFailed {
        series_id: history.series_id,
        episode_ids,
        quality: history.quality,
        source_title: history.source_title.clone(),
        download_client: history.data_value("downloadClient").map(str::to_string),
        download_id: history.download_id.clone(),
        message: message.to_string(),
        source: source.map(str::to_string),
        data: history.data.clone(),
        languages: history.languages.clone(),
        skip_redownload,
        tracked: tracked.map(tracked_info),
    }
}

/// Publishes a `DownloadFailedEvent`: history, blocklist and download
/// history entries, removal from the client when the client removes failed
/// downloads and the item can be removed, then the re-download search
/// (`RedownloadFailedDownloadService`, handled last). Returns whether the
/// item was removed from the client.
pub async fn publish_download_failed(
    ctx: &AppContext,
    event: &DownloadFailed,
    tracked: Option<&TrackedDownload>,
) -> ActivityResult<bool> {
    HistoryService::new(ctx).record_failed(event).await?;
    BlocklistService::new(ctx).record_failed(event).await?;
    DownloadHistoryService::new(ctx)
        .record_failed(event)
        .await?;

    // DownloadEventHub.Handle(DownloadFailedEvent)
    let mut removed = false;
    if let Some(t) = tracked.filter(|t| t.download_item.can_be_removed && !t.removed) {
        if let Some(client) = client_by_id(ctx, t.download_client).await? {
            if client.definition().remove_failed_downloads {
                // The client deletes the data at the item's output path,
                // which must be the local path.
                let local =
                    crate::services::imports::completed::local_item(ctx, &t.download_item).await;
                match client.remove_item(&local, true).await {
                    Ok(()) => removed = true,
                    Err(e) => {
                        tracing::warn!(title = %t.download_item.title, error = %e, "couldn't remove item from client")
                    }
                }
            }
        }
    }

    redownload(ctx, event).await;
    Ok(removed)
}

/// `RedownloadFailedDownloadService.Handle(DownloadFailedEvent)`: queues a
/// search for the failed episodes when configured.
pub async fn redownload(ctx: &AppContext, event: &DownloadFailed) {
    use crate::services::commands::types::{EpisodeSearch, SeasonSearch};
    use crate::services::commands::{
        CommandBody, CommandPriority, CommandQueueManager, CommandTrigger,
    };

    if event.skip_redownload {
        tracing::debug!("Skip redownloading requested by user");
        return;
    }
    let config = match crate::services::settings::ConfigService::new(ctx)
        .load()
        .await
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("Unable to load settings for re-download: {e}");
            return;
        }
    };
    if !config.auto_redownload_failed {
        tracing::debug!("Auto redownloading failed episodes is disabled");
        return;
    }
    let release_source = super::mapping::data_get(&event.data, "releaseSource").unwrap_or_default();
    let interactive =
        release_source.eq_ignore_ascii_case("InteractiveSearch") || release_source == "4";
    if interactive && !config.auto_redownload_failed_from_interactive_search {
        tracing::debug!("Auto redownloading failed episodes from interactive search is disabled");
        return;
    }
    let Some(first) = event.episode_ids.first() else {
        return;
    };

    let body = if event.episode_ids.len() == 1 {
        tracing::debug!("Failed download only contains one episode, searching again");
        CommandBody::from_typed(&EpisodeSearch {
            episode_ids: Some(event.episode_ids.clone()),
        })
    } else {
        let episodes = crate::services::episodes::EpisodeService::new(ctx);
        let season = match episodes.get(*first).await {
            Ok(e) => e.season_number,
            Err(e) => {
                tracing::warn!("Unable to load failed episode {first}: {e}");
                return;
            }
        };
        let in_season = episodes
            .by_season(event.series_id, season)
            .await
            .map(|e| e.len())
            .unwrap_or(0);
        if event.episode_ids.len() == in_season {
            tracing::debug!("Failed download was entire season, searching again");
            CommandBody::from_typed(&SeasonSearch {
                series_id: event.series_id,
                season_number: season,
            })
        } else {
            tracing::debug!(
                "Failed download contains multiple episodes, probably a double episode, searching again"
            );
            CommandBody::from_typed(&EpisodeSearch {
                episode_ids: Some(event.episode_ids.clone()),
            })
        }
    };
    match body {
        Ok(body) => {
            if let Err(e) = CommandQueueManager::for_context(ctx)
                .push(body, CommandPriority::Normal, CommandTrigger::Unspecified)
                .await
            {
                tracing::warn!("Unable to queue re-download search: {e}");
            }
        }
        Err(e) => tracing::warn!("Unable to queue re-download search: {e}"),
    }
}

/// `MarkAsFailed(historyId, message, source, skipRedownload)`.
pub async fn mark_as_failed_history(
    ctx: &AppContext,
    history_id: i32,
    message: Option<&str>,
    source: Option<&str>,
    skip_redownload: bool,
) -> ActivityResult<()> {
    let message = message.unwrap_or(DEFAULT_MESSAGE);
    let history = HistoryService::new(ctx).get(history_id).await?;
    let Some(download_id) = history.download_id.clone().filter(|d| !d.trim().is_empty()) else {
        if history.event_type == EpisodeHistoryEventType::Grabbed {
            let event = failed_event(
                &history,
                vec![history.episode_id],
                message,
                source,
                None,
                skip_redownload,
            );
            return publish_download_failed(ctx, &event, None).await.map(|_| ());
        }
        return Err(ActivityError::InvalidOperation(
            "Unable to mark download as failed, history item was not grabbed and has no download ID"
                .into(),
        ));
    };

    let mut grabbed = Vec::new();
    if history.event_type == EpisodeHistoryEventType::Grabbed {
        grabbed.push(history.clone());
    }
    for h in grabbed_history(ctx, &download_id).await? {
        if grabbed.iter().all(|g: &EpisodeHistory| g.id != h.id) {
            grabbed.push(h);
        }
    }
    let Some(first) = grabbed.first() else {
        return Err(ActivityError::InvalidOperation(
            "Unable to mark download as failed, no grabbed history available".into(),
        ));
    };
    // Upstream does not pass skipRedownload on this path.
    let event = failed_event(first, episode_ids(&grabbed), message, source, None, false);
    publish_download_failed(ctx, &event, None).await.map(|_| ())
}

/// `MarkAsFailed(trackedDownload, message, source, skipRedownload)`.
pub async fn mark_as_failed_tracked(
    ctx: &AppContext,
    tracked: &TrackedDownload,
    message: Option<&str>,
    source: Option<&str>,
    skip_redownload: bool,
) -> ActivityResult<()> {
    let history = grabbed_history(ctx, &tracked.download_item.download_id).await?;
    let Some(first) = history.first() else {
        return Err(ActivityError::InvalidOperation(
            "Unable to mark download as failed, no grabbed history available".into(),
        ));
    };
    let event = failed_event(
        first,
        episode_ids(&history),
        message.unwrap_or(DEFAULT_MESSAGE),
        source,
        Some(tracked),
        skip_redownload,
    );
    publish_download_failed(ctx, &event, Some(tracked))
        .await
        .map(|_| ())
}

/// `FailedDownloadService.Check`.
pub async fn check(ctx: &AppContext, tracked: &mut TrackedDownload) -> ActivityResult<()> {
    if !matches!(
        tracked.state,
        TrackedDownloadState::Downloading | TrackedDownloadState::ImportBlocked
    ) {
        return Ok(());
    }
    let item = &tracked.download_item;
    if item.is_encrypted || item.status == DownloadItemStatus::Failed {
        let grabbed = grabbed_history(ctx, &item.download_id).await?;
        if grabbed.is_empty() {
            let message = if item.is_encrypted {
                "Download is encrypted and wasn't grabbed by Sonarr, skipping automatic download handling"
            } else {
                "Download has failed wasn't grabbed by Sonarr, skipping automatic download handling"
            };
            tracked.warn(message);
            return Ok(());
        }
        tracked.state = TrackedDownloadState::FailedPending;
    }
    Ok(())
}

/// `FailedDownloadService.ProcessFailed`.
pub async fn process_failed(ctx: &AppContext, tracked: &mut TrackedDownload) -> ActivityResult<()> {
    if tracked.state != TrackedDownloadState::FailedPending {
        return Ok(());
    }
    let grabbed = grabbed_history(ctx, &tracked.download_item.download_id).await?;
    let Some(first) = grabbed.first() else {
        return Ok(());
    };
    let item = &tracked.download_item;
    let failure = if item.is_encrypted {
        "Encrypted download detected".to_string()
    } else if item.status == DownloadItemStatus::Failed
        && item
            .message
            .as_deref()
            .is_some_and(|m| !m.trim().is_empty())
    {
        item.message.clone().unwrap_or_default()
    } else {
        "Failed download detected".to_string()
    };
    tracked.state = TrackedDownloadState::Failed;
    let event = failed_event(
        first,
        episode_ids(&grabbed),
        &failure,
        Some("Sonarr Failed Download Handling"),
        Some(tracked),
        false,
    );
    if publish_download_failed(ctx, &event, Some(tracked)).await? {
        tracked.removed = true;
    }
    Ok(())
}

/// `IgnoredDownloadService.IgnoreDownload`: `false` when the download's
/// series is unknown.
pub async fn ignore_download(ctx: &AppContext, tracked: &TrackedDownload) -> ActivityResult<bool> {
    let Some(remote) = tracked.remote_episode.as_ref() else {
        tracing::warn!("Unable to ignore download for unknown series");
        return Ok(false);
    };
    let Some(series) = remote.series.as_ref() else {
        tracing::warn!("Unable to ignore download for unknown series");
        return Ok(false);
    };
    let info = &tracked.download_item.client_info;
    let event = DownloadIgnored {
        series_id: series.id,
        episode_ids: remote.episodes.iter().map(|e| e.id).collect(),
        languages: remote.languages.clone(),
        quality: remote.parsed_episode_info.quality,
        source_title: tracked.download_item.title.clone(),
        download_client_id: info.id,
        download_client_type: info.type_name.clone(),
        download_client_name: info.name.clone(),
        protocol: super::tracked::protocol_from_client(info.protocol),
        download_id: tracked.download_item.download_id.clone(),
        message: "Manually ignored".into(),
        release_group: remote.parsed_episode_info.release_group.clone(),
        size: Some(tracked.download_item.total_size),
        indexer: Some(remote.release.indexer.clone()).filter(|i| !i.is_empty()),
        release_type: Some(format!("{:?}", remote.parsed_episode_info.release_type())),
    };
    HistoryService::new(ctx).record_ignored(&event).await?;
    DownloadHistoryService::new(ctx)
        .record_ignored(&event)
        .await?;
    Ok(true)
}
