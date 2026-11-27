//! What the release API does (upstream `ReleaseController`,
//! `ReleasePushController` and `QueueActionController.Grab`): interactive
//! searches whose remote episodes are cached for 30 minutes, grabbing a
//! cached release (with the user's overrides), pushed releases and grabbing
//! pending releases from the queue.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tracing::debug;

use super::decisions::{parsing_service, prioritize, Decider};
use super::download::download_report;
use super::error::{ReleaseError, ReleaseResult};
use super::fetch::fetch_rss;
use super::process::process_decision;
use super::progress::Progress;
use super::search::ReleaseSearchService;
use crate::app::AppContext;
use crate::decision::DownloadDecision;
use crate::ids::{EpisodeId, IndexerId, SeriesId};
use crate::models::{Language, QualityModel, ReleaseInfo, RemoteEpisode};
use crate::services::activity::queue::QueueService;
use crate::services::episodes::EpisodeService;
use crate::services::providers::{DownloadClientService, IndexerService};

/// How long interactive search results can be grabbed.
pub const CACHE_DURATION: Duration = Duration::from_secs(30 * 60);

/// Upstream `ReleaseController._remoteEpisodeCache`.
#[derive(Default)]
struct RemoteEpisodeCache(Mutex<HashMap<String, (Instant, RemoteEpisode)>>);

impl RemoteEpisodeCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Instant, RemoteEpisode)>> {
        match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

/// Upstream `GetCacheKey`: `"{indexerId}_{guid}"`.
pub fn cache_key(indexer_id: i32, guid: &str) -> String {
    format!("{indexer_id}_{guid}")
}

/// Caches a decision's remote episode for [`CACHE_DURATION`].
pub fn cache_remote_episode(ctx: &AppContext, remote: &RemoteEpisode) {
    let cache = ctx.extensions().get_or_init(RemoteEpisodeCache::default);
    let mut map = cache.lock();
    let now = Instant::now();
    map.retain(|_, (expires, _)| *expires > now);
    map.insert(
        cache_key(remote.release.indexer_id.get(), &remote.release.guid),
        (now + CACHE_DURATION, remote.clone()),
    );
}

/// The cached remote episode for `key`, while it has not expired.
pub fn cached_remote_episode(ctx: &AppContext, key: &str) -> Option<RemoteEpisode> {
    let cache = ctx.extensions().get_or_init(RemoteEpisodeCache::default);
    let map = cache.lock();
    map.get(key)
        .filter(|(expires, _)| *expires > Instant::now())
        .map(|(_, r)| r.clone())
}

/// `GET /release?episodeId=`: an interactive episode search, prioritised.
pub async fn interactive_episode_search(
    ctx: &AppContext,
    episode_id: EpisodeId,
) -> ReleaseResult<Vec<DownloadDecision>> {
    let search = ReleaseSearchService::load(ctx, Progress::none()).await?;
    let decisions = search.episode_search_by_id(episode_id, true, true).await?;
    prioritize(ctx, decisions, &search.decider().settings).await
}

/// `GET /release?seriesId=&seasonNumber=`: an interactive season search,
/// prioritised.
pub async fn interactive_season_search(
    ctx: &AppContext,
    series_id: SeriesId,
    season_number: i32,
) -> ReleaseResult<Vec<DownloadDecision>> {
    let search = ReleaseSearchService::load(ctx, Progress::none()).await?;
    let decisions = search
        .season_search(series_id, season_number, false, false, true, true)
        .await?;
    prioritize(ctx, decisions, &search.decider().settings).await
}

/// `GET /release` without parameters: the RSS feeds, decided and
/// prioritised (nothing is grabbed).
pub async fn rss_releases(ctx: &AppContext) -> ReleaseResult<Vec<DownloadDecision>> {
    let reports = fetch_rss(ctx).await?;
    let decider = Decider::load(ctx).await?;
    let decisions = decider
        .maker
        .rss_decisions(reports, false, &decider.settings)
        .await;
    prioritize(ctx, decisions, &decider.settings).await
}

/// The user's choices sent with `POST /release`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GrabRequest {
    pub indexer_id: i32,
    pub guid: String,
    pub series_id: Option<SeriesId>,
    pub episode_id: Option<EpisodeId>,
    pub episode_ids: Option<Vec<EpisodeId>>,
    pub quality: Option<QualityModel>,
    pub languages: Option<Vec<Language>>,
    pub download_client_id: Option<i32>,
    pub should_override: bool,
}

/// `POST /release`: grabs a release found by an interactive search.
///
/// Errors: [`ReleaseError::NotFound`] (404 upstream) when the release is no
/// longer cached or its episodes are unknown; [`ReleaseError::ReleaseDownload`]
/// (409) when the indexer would not hand out the release.
pub async fn grab_release(ctx: &AppContext, request: &GrabRequest) -> ReleaseResult<()> {
    let Some(mut remote) =
        cached_remote_episode(ctx, &cache_key(request.indexer_id, &request.guid))
    else {
        debug!("Couldn't find requested release in cache, cache timeout probably expired.");
        return Err(ReleaseError::NotFound(
            "Couldn't find requested release in cache, try searching again".into(),
        ));
    };

    let episodes = EpisodeService::new(ctx);

    if request.should_override {
        let (Some(series_id), Some(episode_ids), Some(quality), Some(languages)) = (
            request.series_id,
            request.episode_ids.as_ref().filter(|ids| !ids.is_empty()),
            request.quality,
            request.languages.as_ref(),
        ) else {
            return Err(ReleaseError::Other(
                "Value cannot be null when overriding a release".into(),
            ));
        };
        // A copy, so the cached remote episode is not changed.
        let mut parsed = remote.parsed_episode_info.clone();
        parsed.quality = quality;
        remote = RemoteEpisode {
            release: remote.release.clone(),
            parsed_episode_info: parsed,
            scene_mapping: remote.scene_mapping.clone(),
            mapped_season_number: remote.mapped_season_number,
            episode_requested: remote.episode_requested,
            download_allowed: remote.download_allowed,
            seed_configuration: remote.seed_configuration,
            custom_formats: remote.custom_formats.clone(),
            custom_format_score: remote.custom_format_score,
            series_match_type: remote.series_match_type,
            release_source: remote.release_source,
            series: Some(episodes.series(series_id).await?),
            episodes: episodes.get_many(episode_ids).await?,
            languages: languages.clone(),
            ambiguous_series: Vec::new(),
        };
    }

    match remote.series.clone() {
        None => {
            if let Some(episode_id) = request.episode_id {
                let episode = episodes.get(episode_id).await?;
                remote.series = Some(episodes.series(episode.series_id).await?);
                remote.episodes = vec![episode];
            } else if let Some(series_id) = request.series_id {
                let series = episodes.series(series_id).await?;
                let found = parsing_service(ctx)
                    .await?
                    .get_episodes(&remote.parsed_episode_info, &series, true, None)
                    .await
                    .map_err(ReleaseError::port)?;
                if found.is_empty() {
                    return Err(ReleaseError::NotFound(
                        "Unable to parse episodes in the release, will need to be manually provided"
                            .into(),
                    ));
                }
                remote.series = Some(series);
                remote.episodes = found;
            } else {
                return Err(ReleaseError::NotFound(
                    "Unable to find matching series and episodes, will need to be manually provided"
                        .into(),
                ));
            }
        }
        Some(series) if remote.episodes.is_empty() => {
            let mut found = parsing_service(ctx)
                .await?
                .get_episodes(&remote.parsed_episode_info, &series, true, None)
                .await
                .map_err(ReleaseError::port)?;
            if found.is_empty() {
                if let Some(episode_id) = request.episode_id {
                    found = vec![episodes.get(episode_id).await?];
                }
            }
            remote.episodes = found;
        }
        Some(_) => {}
    }

    if remote.episodes.is_empty() {
        return Err(ReleaseError::NotFound(
            "Unable to parse episodes in the release, will need to be manually provided".into(),
        ));
    }

    download_report(
        ctx,
        &mut remote,
        request.download_client_id,
        false,
        &Progress::none(),
    )
    .await
}

/// Upstream `ReleasePushController.ResolveIndexer`.
async fn resolve_push_indexer(ctx: &AppContext, release: &mut ReleaseInfo) -> ReleaseResult<()> {
    let service = IndexerService::new(ctx);
    if release.indexer_id.get() == 0 && !release.indexer.trim().is_empty() {
        let found = service
            .all()
            .await?
            .into_iter()
            .find(|d| d.name.eq_ignore_ascii_case(&release.indexer));
        match found {
            Some(d) => {
                release.indexer_id = IndexerId::new(d.id);
                debug!(
                    "Push Release {} associated with indexer {} - {}.",
                    release.title, d.id, release.indexer
                );
            }
            None => debug!(
                "Push Release {} not associated with known indexer {}.",
                release.title, release.indexer
            ),
        }
    } else if release.indexer_id.get() != 0 && release.indexer.trim().is_empty() {
        match service.find(release.indexer_id.get()).await? {
            Some(d) => {
                release.indexer = d.name;
                debug!(
                    "Push Release {} associated with indexer {} - {}.",
                    release.title,
                    release.indexer_id.get(),
                    release.indexer
                );
            }
            None => {
                debug!(
                    "Push Release {} not associated with known indexer {}.",
                    release.title,
                    release.indexer_id.get()
                );
                release.indexer_id = IndexerId::new(0);
            }
        }
    } else {
        debug!(
            "Push Release {} not associated with an indexer.",
            release.title
        );
    }
    Ok(())
}

/// Upstream `ReleasePushController.ResolveDownloadClientId`.
async fn resolve_push_client(
    ctx: &AppContext,
    download_client_id: Option<i32>,
    download_client: Option<&str>,
    title: &str,
) -> ReleaseResult<Option<i32>> {
    let id = download_client_id.unwrap_or(0);
    if let (0, Some(name)) = (id, download_client.filter(|n| !n.trim().is_empty())) {
        let found = DownloadClientService::new(ctx)
            .all()
            .await?
            .into_iter()
            .find(|d| d.name.eq_ignore_ascii_case(name));
        if let Some(d) = found {
            debug!(
                "Push Release {} associated with download client {} - {}.",
                title, id, name
            );
            return Ok(Some(d.id));
        }
        debug!(
            "Push Release {} not associated with known download client {}.",
            title, name
        );
    }
    Ok(download_client_id)
}

/// The push lock (upstream `ReleasePushController.PushLock`).
#[derive(Default)]
struct PushLock(tokio::sync::Mutex<()>);

/// `POST /release/push`: decides on a pushed release and grabs it (or
/// stores it as pending). `None` when the title could not be parsed.
pub async fn push_release(
    ctx: &AppContext,
    mut release: ReleaseInfo,
    download_client_id: Option<i32>,
    download_client: Option<&str>,
) -> ReleaseResult<Option<DownloadDecision>> {
    release.guid = format!("PUSH-{}", release.download_url);
    resolve_push_indexer(ctx, &mut release).await?;
    let client_id =
        resolve_push_client(ctx, download_client_id, download_client, &release.title).await?;

    let lock = ctx.extensions().get_or_init(PushLock::default);
    let _guard = lock.0.lock().await;
    let decider = Decider::load(ctx).await?;
    let decision = decider
        .maker
        .rss_decisions(vec![release], true, &decider.settings)
        .await
        .into_iter()
        .next();
    process_decision(ctx, decision.as_ref(), client_id, &Progress::none()).await?;
    Ok(decision)
}

/// `POST /queue/grab/{id}`: grabs a pending release now.
pub async fn grab_pending(ctx: &AppContext, queue_id: i32) -> ReleaseResult<()> {
    let Some(entry) = QueueService::new(ctx).find_pending(queue_id).await? else {
        return Err(ReleaseError::NotFound(String::new()));
    };
    let Some(mut remote) = entry.remote_episode else {
        return Err(ReleaseError::NotFound(String::new()));
    };
    download_report(ctx, &mut remote, None, false, &Progress::none()).await
}
