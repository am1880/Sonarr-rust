//! Upstream `Download/DownloadService.cs`: sends a release to a download
//! client and records the grab (episode history, download history, pending
//! clean-up, queue refresh).

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use sonarr_download::{DownloadClientError, ReleaseSeriesInfo, RemoteRelease};
use tracing::{error, trace};

use super::error::{ReleaseError, ReleaseResult};
use super::pending::PendingReleaseService;
use super::progress::Progress;
use crate::app::AppContext;
use crate::models::{DownloadProtocol, RemoteEpisode};
use crate::services::activity::download_history::DownloadHistoryService;
use crate::services::activity::history::{EpisodeGrabbed, HistoryService};
use crate::services::activity::queue::publish_queue_changed;
use crate::services::activity::tracked::queue_refresh_debounced;
use crate::services::imports::events::{render, ImportNotification};
use crate::services::maintenance::health::{HealthEvent, ProviderType};
use crate::services::maintenance::notifications::{
    dispatch_in_background, raise_health_event, DownloadClientRef, GrabInput,
    NotificationDispatcher,
};
use crate::services::providers::ports::indexer_seed_configuration;
use crate::services::providers::status::StatusRow;
use crate::services::providers::{
    DownloadClientService, IndexerService, LiveDownloadClient, ProviderStatusService,
};
use crate::services::settings::TagService;

/// Upstream `RateLimitService.WaitAndPulseAsync(host, 2s)`: grabs from one
/// host are spaced at least two seconds apart.
#[derive(Default)]
struct GrabRateLimit(Mutex<HashMap<String, Instant>>);

const GRAB_INTERVAL: Duration = Duration::from_secs(2);

async fn wait_and_pulse(ctx: &AppContext, host: &str) {
    let limiter = ctx.extensions().get_or_init(GrabRateLimit::default);
    let wait = {
        let mut map = match limiter.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        };
        let now = Instant::now();
        let next = map
            .get(host)
            .map(|last| *last + GRAB_INTERVAL)
            .filter(|next| *next > now)
            .unwrap_or(now);
        map.insert(host.to_string(), next);
        next - now
    };
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

fn protocol_name(p: DownloadProtocol) -> &'static str {
    match p {
        DownloadProtocol::Usenet => "Usenet",
        DownloadProtocol::Torrent => "Torrent",
        DownloadProtocol::Unknown => "Unknown",
    }
}

fn client_protocol(p: DownloadProtocol) -> sonarr_download::DownloadProtocol {
    match p {
        DownloadProtocol::Usenet => sonarr_download::DownloadProtocol::Usenet,
        DownloadProtocol::Torrent => sonarr_download::DownloadProtocol::Torrent,
        DownloadProtocol::Unknown => sonarr_download::DownloadProtocol::Unknown,
    }
}

fn setting_bool(settings: &Value, key: &str) -> bool {
    settings.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Upstream `DownloadService.DownloadReport(remoteEpisode, downloadClientId)`.
///
/// `filter_blocked_clients` is upstream's
/// `Release.PendingReleaseReason == DownloadClientUnavailable`: a release
/// that was pending because no client was available skips blocked clients.
pub async fn download_report(
    ctx: &AppContext,
    remote: &mut RemoteEpisode,
    download_client_id: Option<i32>,
    filter_blocked_clients: bool,
    progress: &Progress,
) -> ReleaseResult<()> {
    let clients = DownloadClientService::new(ctx);
    let protocol = remote.release.download_protocol;
    let tags: BTreeSet<i32> = remote
        .series
        .as_ref()
        .map(|s| s.tags.iter().map(|t| t.get()).collect())
        .unwrap_or_default();

    let client = match download_client_id {
        Some(id) => clients
            .available()
            .await?
            .into_iter()
            .find(|c| c.definition.id == id)
            .ok_or_else(|| ReleaseError::NotFound(format!("Download client {id} not found")))?,
        None => match clients
            .get_download_client(
                protocol,
                remote.release.indexer_id.get(),
                filter_blocked_clients,
                &tags,
            )
            .await?
        {
            Ok(Some(c)) => c,
            Ok(None) => {
                return Err(ReleaseError::DownloadClientUnavailable(format!(
                    "{} Download client isn't configured yet",
                    protocol_name(protocol)
                )))
            }
            Err(e) => return Err(ReleaseError::DownloadClientUnavailable(e.0)),
        },
    };

    send_to_client(ctx, remote, &client, progress).await
}

async fn send_to_client(
    ctx: &AppContext,
    remote: &mut RemoteEpisode,
    client: &LiveDownloadClient,
    progress: &Progress,
) -> ReleaseResult<()> {
    let Some(series) = remote.series.clone() else {
        return Err(ReleaseError::Other("Series must be set".into()));
    };
    if remote.episodes.is_empty() {
        return Err(ReleaseError::Other("Episodes must have items".into()));
    }

    let indexer_id = remote.release.indexer_id.get();

    // Upstream `SeedConfigProvider.GetSeedConfiguration(remoteEpisode)`.
    remote.seed_configuration = if remote.release.download_protocol == DownloadProtocol::Torrent {
        indexer_seed_configuration(ctx, indexer_id, remote.parsed_episode_info.full_season)
            .await
            .map(|c| crate::models::TorrentSeedConfiguration {
                ratio: c.ratio,
                seed_time: c.seed_time,
            })
    } else {
        None
    };

    let url = remote.release.download_url.trim();
    if !url.is_empty() && !url.starts_with("magnet:") {
        if let Some(host) = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
        {
            wait_and_pulse(ctx, &host).await;
        }
    }

    let indexer = if indexer_id > 0 {
        IndexerService::new(ctx).find(indexer_id).await?
    } else {
        None
    };

    let tag_labels = if series.tags.is_empty() {
        Vec::new()
    } else {
        let all = TagService::new(ctx).all().await?;
        all.into_iter()
            .filter(|t| series.tags.contains(&t.id))
            .map(|t| t.label)
            .collect()
    };

    let release = &remote.release;
    let mut request = RemoteRelease {
        title: release.title.clone(),
        protocol: client_protocol(release.download_protocol),
        download_url: Some(release.download_url.clone()).filter(|u| !u.trim().is_empty()),
        magnet_url: release.magnet_url.clone().filter(|u| !u.trim().is_empty()),
        info_hash: release
            .info_hash
            .clone()
            .filter(|h| !h.trim().is_empty())
            .map(|h| h.to_uppercase()),
        indexer: release.indexer.clone(),
        indexer_id,
        indexer_priority: release.indexer_priority,
        file_content: None,
        is_recent: remote.is_recent_episode(chrono::Utc::now()),
        full_season: remote.parsed_episode_info.full_season,
        season_number: remote
            .mapped_season_number
            .or_else(|| remote.episodes.first().map(|e| e.season_number)),
        quality: Some(remote.parsed_episode_info.quality.quality.name.to_string()),
        release_group: remote.parsed_episode_info.release_group.clone(),
        languages: remote
            .languages
            .iter()
            .map(|l| l.name.to_string())
            .collect(),
        series: Some(ReleaseSeriesInfo {
            id: series.id.get(),
            tvdb_id: series.tvdb_id,
            title: series.title.clone(),
            title_slug: series.title_slug.clone(),
            year: series.year,
            network: series.network.clone(),
            tags: tag_labels,
        }),
        seed_configuration: remote.seed_configuration.map(|c| {
            sonarr_download::TorrentSeedConfiguration {
                ratio: c.ratio,
                seed_time: c.seed_time,
            }
        }),
        reject_blocklisted_torrent_hash: remote.release_source
            != crate::models::ReleaseSourceType::InteractiveSearch
            && indexer.as_ref().is_some_and(|i| {
                setting_bool(&i.settings, "rejectBlocklistedTorrentHashesWhileGrabbing")
            }),
    };

    // Upstream fetches the release through the indexer (`IIndexer.Download`),
    // so its cookies and request settings apply; the client then gets the
    // file instead of a URL it would fetch with a plain GET.
    if let Some(definition) = indexer.as_ref() {
        let link = request
            .download_url
            .clone()
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"));
        if let Some(link) = link {
            match IndexerService::new(ctx).instance(definition).await {
                Ok(live) => match live.download(&link).await {
                    Ok(sonarr_indexers::common::ReleaseDownload::File(bytes)) => {
                        request.file_content = Some(bytes);
                    }
                    Ok(sonarr_indexers::common::ReleaseDownload::Magnet(magnet)) => {
                        request.magnet_url = Some(magnet);
                        request.download_url = None;
                    }
                    Err(e) => {
                        let mapped = match e {
                            sonarr_indexers::IndexerError::ReleaseUnavailable(m) => {
                                DownloadClientError::ReleaseUnavailable(m)
                            }
                            sonarr_indexers::IndexerError::RequestLimitReached { retry_after } => {
                                DownloadClientError::ReleaseRateLimited {
                                    message: "Indexer request limit reached".to_string(),
                                    retry_after,
                                }
                            }
                            other => DownloadClientError::ReleaseDownload(other.to_string()),
                        };
                        return Err(map_client_error(ctx, remote, indexer_id, mapped).await);
                    }
                },
                // An indexer we cannot build cannot fetch; let the client try the URL.
                Err(e) => trace!("Indexer {indexer_id} is not available for the download: {e}"),
            }
        }
    }

    let indexer_status = ProviderStatusService::indexers(ctx);
    let download_id = match client.client.download(&request).await {
        Ok(id) => {
            if let Err(e) = record_provider_success(
                ctx,
                &ProviderStatusService::download_clients(ctx),
                ProviderType::DownloadClient,
                client.definition.id,
            )
            .await
            {
                error!("Unable to record download client success: {e}");
            }
            if let Err(e) =
                record_provider_success(ctx, &indexer_status, ProviderType::Indexer, indexer_id)
                    .await
            {
                error!("Unable to record indexer success: {e}");
            }
            id
        }
        Err(e) => return Err(map_client_error(ctx, remote, indexer_id, e).await),
    };

    DownloadClientService::new(ctx)
        .report_successful_download_client(client.protocol, client.definition.id);

    let event = EpisodeGrabbed {
        remote_episode: &*remote,
        download_client: client.client.name().to_string(),
        download_client_name: client.definition.name.clone(),
        download_client_id: client.definition.id,
        download_id: download_id.filter(|d| !d.trim().is_empty()),
    };

    progress.info(format!(
        "Report sent to {}. Indexer {}. {}",
        client.definition.name, remote.release.indexer, remote.release.title
    ));

    on_episode_grabbed(ctx, &event).await;
    Ok(())
}

/// Upstream's `EpisodeGrabbedEvent` handlers: history, download history,
/// pending clean-up and a queue refresh.
async fn on_episode_grabbed(ctx: &AppContext, event: &EpisodeGrabbed<'_>) {
    if let Err(e) = HistoryService::new(ctx).record_grabbed(event).await {
        error!("Unable to record grab history: {e}");
    }
    if let Err(e) = DownloadHistoryService::new(ctx).record_grabbed(event).await {
        error!("Unable to record download history: {e}");
    }
    if let Err(e) = PendingReleaseService::new(ctx)
        .remove_grabbed(event.remote_episode)
        .await
    {
        error!("Unable to remove grabbed pending releases: {e}");
    }
    // `DownloadMonitoringService.Handle(EpisodeGrabbedEvent)`.
    queue_refresh_debounced(ctx);
    publish_queue_changed(ctx).await;
    publish_grabbed_episodes(ctx, event.remote_episode).await;

    // `NotificationService.Handle(EpisodeGrabbedEvent)`.
    let input = GrabInput {
        remote_episode: event.remote_episode.clone(),
        download_client: Some(DownloadClientRef {
            name: event.download_client_name.clone(),
            type_name: event.download_client.clone(),
        }),
        download_id: event.download_id.clone(),
    };
    let dispatcher = NotificationDispatcher::new(ctx);
    dispatch_in_background(ctx, async move { dispatcher.on_grab(&input).await });
}

/// `EpisodeControllerWithSignalR.Handle(EpisodeGrabbedEvent)`: an `episode`
/// update per grabbed episode, with `grabbed: true`.
async fn publish_grabbed_episodes(ctx: &AppContext, remote: &RemoteEpisode) {
    let notification = ImportNotification::EpisodesUpdated {
        episode_ids: remote.episodes.iter().map(|e| e.id).collect(),
    };
    for mut event in render(ctx, &notification).await {
        if let Some(Value::Object(resource)) = event.resource.as_mut() {
            resource.insert("grabbed".into(), Value::Bool(true));
        }
        ctx.events().publish(event);
    }
}

/// Records a provider success; reports `ProviderStatusChangedEvent` to the
/// health checks when it changed the status (upstream publishes only when
/// the escalation level was above 0).
pub(crate) async fn record_provider_success<R: StatusRow>(
    ctx: &AppContext,
    status: &ProviderStatusService<R>,
    kind: ProviderType,
    provider_id: i32,
) -> crate::services::providers::ProviderResult<()> {
    if provider_id <= 0 {
        return Ok(());
    }
    let before = status.status(provider_id).await?.escalation_level();
    status.record_success(provider_id).await?;
    if before > 0 {
        raise_health_event(ctx, HealthEvent::ProviderStatusChanged(kind));
    }
    Ok(())
}

/// Reports `ProviderStatusChangedEvent` after a recorded failure (upstream
/// publishes it on every failure).
pub(crate) fn provider_failure_recorded(ctx: &AppContext, kind: ProviderType, provider_id: i32) {
    if provider_id > 0 {
        raise_health_event(ctx, HealthEvent::ProviderStatusChanged(kind));
    }
}

async fn map_client_error(
    ctx: &AppContext,
    remote: &RemoteEpisode,
    indexer_id: i32,
    e: DownloadClientError,
) -> ReleaseError {
    let status = ProviderStatusService::indexers(ctx);
    match e {
        DownloadClientError::ReleaseUnavailable(m) => {
            trace!("Release {} no longer available on indexer.", remote);
            ReleaseError::ReleaseUnavailable(m)
        }
        DownloadClientError::ReleaseBlocked(m) => {
            trace!(
                "Release {} previously added to blocklist, not sending to download client again.",
                remote
            );
            ReleaseError::ReleaseBlocked(m)
        }
        DownloadClientError::Rejected(m) => {
            trace!(
                "Release {} rejected by download client, possible duplicate.",
                remote
            );
            ReleaseError::Rejected(m)
        }
        DownloadClientError::ReleaseDownload(m) => {
            match status.record_failure(indexer_id, None).await {
                Ok(()) => provider_failure_recorded(ctx, ProviderType::Indexer, indexer_id),
                Err(e) => error!("Unable to record indexer failure: {e}"),
            }
            ReleaseError::ReleaseDownload(m)
        }
        DownloadClientError::ReleaseRateLimited {
            message,
            retry_after,
        } => {
            match status.record_failure(indexer_id, retry_after).await {
                Ok(()) => provider_failure_recorded(ctx, ProviderType::Indexer, indexer_id),
                Err(e) => error!("Unable to record indexer failure: {e}"),
            }
            ReleaseError::ReleaseDownload(message)
        }
        DownloadClientError::Auth(m) => ReleaseError::DownloadClientAuthentication(m),
        DownloadClientError::Unavailable(m) => ReleaseError::DownloadClientUnavailable(m),
        DownloadClientError::Http(e) => {
            ReleaseError::DownloadClientUnavailable(e.without_url().to_string())
        }
        other => ReleaseError::Other(other.to_string()),
    }
}
