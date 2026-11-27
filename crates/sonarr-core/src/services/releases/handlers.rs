//! Command handlers: upstream `Indexers/RssSyncService.cs`,
//! `IndexerSearch/EpisodeSearchService.cs`, `SeasonSearchService.cs` and
//! `SeriesSearchService.cs`.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use tracing::{debug, error};

use super::decisions::Decider;
use super::error::{ReleaseError, ReleaseResult};
use super::fetch::fetch_rss;
use super::pending::PendingReleaseService;
use super::process::{process_decisions, ProcessedDecisions};
use super::progress::Progress;
use super::search::ReleaseSearchService;
use crate::app::AppContext;
use crate::decision::DownloadDecision;
use crate::ids::{EpisodeId, SeriesId};
use crate::models::Episode;
use crate::services::activity::queue::QueueService;
use crate::services::commands::types::{
    CutoffUnmetEpisodeSearch, EpisodeSearch, MissingEpisodeSearch, SeasonSearch, SeriesSearch,
};
use crate::services::commands::{CommandError, CommandModel, CommandTrigger, HandlerRegistry};
use crate::services::episodes::{EpisodeService, MonitoredFilter, PagingSpec, SortDirection};

impl From<ReleaseError> for CommandError {
    fn from(e: ReleaseError) -> Self {
        match e {
            ReleaseError::SearchFailed(m) => CommandError::Failed(m),
            other => CommandError::Other(other.to_string()),
        }
    }
}

/// Registers `RssSync`, `EpisodeSearch`, `SeasonSearch`, `SeriesSearch`,
/// `MissingEpisodeSearch` and `CutoffUnmetEpisodeSearch`.
pub fn register(registry: &mut HandlerRegistry) {
    registry.register_fn("RssSync", |ctx, command| async move {
        rss_sync(&ctx, &Progress::for_command(&ctx, &command))
            .await
            .map(|_| ())
            .map_err(CommandError::from)
    });
    registry.register_fn("EpisodeSearch", |ctx, command| async move {
        episode_search(&ctx, &command)
            .await
            .map_err(CommandError::from)
    });
    registry.register_fn("SeasonSearch", |ctx, command| async move {
        season_search(&ctx, &command)
            .await
            .map_err(CommandError::from)
    });
    registry.register_fn("SeriesSearch", |ctx, command| async move {
        series_search(&ctx, &command)
            .await
            .map_err(CommandError::from)
    });
    registry.register_fn("MissingEpisodeSearch", |ctx, command| async move {
        missing_episode_search(&ctx, &command)
            .await
            .map_err(CommandError::from)
    });
    registry.register_fn("CutoffUnmetEpisodeSearch", |ctx, command| async move {
        cutoff_unmet_episode_search(&ctx, &command)
            .await
            .map_err(CommandError::from)
    });
}

fn typed<T: serde::de::DeserializeOwned>(command: &CommandModel) -> ReleaseResult<T> {
    command
        .body
        .typed::<T>()
        .map_err(|e| ReleaseError::Other(e.to_string()))
}

fn user_invoked(command: &CommandModel) -> bool {
    command.trigger == CommandTrigger::Manual
}

/// Upstream `RssSyncService.Sync`: fetch the feeds, add the pending
/// releases, decide, grab / store as pending, and drop pending releases that
/// are now rejected.
pub async fn rss_sync(ctx: &AppContext, progress: &Progress) -> ReleaseResult<ProcessedDecisions> {
    progress.info("Starting RSS Sync");

    let rss = fetch_rss(ctx).await?;
    let pending_service = PendingReleaseService::new(ctx);
    let pending = pending_service.get_pending().await?;

    let mut reports = rss;
    reports.extend(pending.iter().map(|p| p.release.clone()));
    let found = reports.len();

    let decider = Decider::load(ctx).await?;
    let decisions = decider
        .maker
        .rss_decisions(reports, false, &decider.settings)
        .await;
    let processed =
        process_decisions(ctx, decisions, &decider.settings, &pending, progress).await?;

    let mut message = format!(
        "RSS Sync Completed. Reports found: {}, Reports grabbed: {}",
        found,
        processed.grabbed.len()
    );
    if !processed.pending.is_empty() {
        message.push_str(&format!(", Reports pending: {}", processed.pending.len()));
    }
    progress.info(message);

    // `RssSyncCompleteEvent` → `PendingReleaseService.RemoveRejected`.
    pending_service.remove_rejected(&processed.rejected).await?;

    Ok(processed)
}

async fn process(
    ctx: &AppContext,
    search: &ReleaseSearchService,
    decisions: Vec<DownloadDecision>,
    progress: &Progress,
) -> ReleaseResult<ProcessedDecisions> {
    process_decisions(ctx, decisions, &search.decider().settings, &[], progress).await
}

/// `Execute(EpisodeSearchCommand)`.
async fn episode_search(ctx: &AppContext, command: &CommandModel) -> ReleaseResult<()> {
    let body: EpisodeSearch = typed(command)?;
    let progress = Progress::for_command(ctx, command);
    let search = ReleaseSearchService::load(ctx, progress.clone()).await?;
    for episode_id in body.episode_ids.unwrap_or_default() {
        let decisions = search
            .episode_search_by_id(episode_id, user_invoked(command), false)
            .await?;
        let processed = process(ctx, &search, decisions, &progress).await?;
        progress.info(format!(
            "Episode search completed. {} reports downloaded.",
            processed.grabbed.len()
        ));
    }
    Ok(())
}

/// `Execute(SeasonSearchCommand)`.
async fn season_search(ctx: &AppContext, command: &CommandModel) -> ReleaseResult<()> {
    let body: SeasonSearch = typed(command)?;
    let progress = Progress::for_command(ctx, command);
    let search = ReleaseSearchService::load(ctx, progress.clone()).await?;
    let decisions = search
        .season_search(
            body.series_id,
            body.season_number,
            false,
            true,
            user_invoked(command),
            false,
        )
        .await?;
    let processed = process(ctx, &search, decisions, &progress).await?;
    progress.info(format!(
        "Season search completed. {} reports downloaded.",
        processed.grabbed.len()
    ));
    Ok(())
}

fn aired_before(e: &Episode, now: DateTime<Utc>) -> bool {
    e.air_date_utc.is_some_and(|a| a < now)
}

/// `Execute(SeriesSearchCommand)`.
async fn series_search(ctx: &AppContext, command: &CommandModel) -> ReleaseResult<()> {
    let body: SeriesSearch = typed(command)?;
    let progress = Progress::for_command(ctx, command);
    let episodes = EpisodeService::new(ctx);
    let series = episodes.series(body.series_id).await?;
    let search = ReleaseSearchService::load(ctx, progress.clone()).await?;
    let user = user_invoked(command);
    let mut downloaded = 0;

    if !series.seasons.iter().any(|s| s.monitored) {
        debug!(
            "No seasons of {} are monitored, searching for all monitored episodes",
            series.title
        );
        let now = Utc::now();
        let wanted: Vec<Episode> = episodes
            .by_series(series.id)
            .await?
            .into_iter()
            .filter(|e| e.monitored && !e.has_file() && aired_before(e, now))
            .collect();
        for episode in wanted {
            let decisions = search.episode_search(&episode, user, false).await?;
            downloaded += process(ctx, &search, decisions, &progress)
                .await?
                .grabbed
                .len();
        }
    } else {
        let mut seasons = series.seasons.clone();
        seasons.sort_by_key(|s| s.season_number);
        for season in seasons {
            if !season.monitored {
                debug!(
                    "Season {} of {} is not monitored, skipping search",
                    season.season_number, series.title
                );
                continue;
            }
            let decisions = search
                .season_search(series.id, season.season_number, false, true, user, false)
                .await?;
            downloaded += process(ctx, &search, decisions, &progress)
                .await?
                .grabbed
                .len();
        }
    }

    progress.info(format!(
        "Series search completed. {downloaded} reports downloaded."
    ));
    Ok(())
}

/// The episode ids in the download queue (`IQueueService.GetQueue`).
fn queued_episode_ids(ctx: &AppContext) -> HashSet<EpisodeId> {
    QueueService::new(ctx)
        .tracked_queue()
        .into_iter()
        .filter_map(|q| q.episode.map(|e| e.id))
        .collect()
}

fn paging(page_size: i64) -> PagingSpec {
    PagingSpec {
        page: 1,
        page_size,
        sort_key: Some("Episodes.Id".into()),
        sort_direction: SortDirection::Ascending,
    }
}

fn monitored_filter(monitored: bool) -> MonitoredFilter {
    if monitored {
        MonitoredFilter::Monitored
    } else {
        MonitoredFilter::Unmonitored
    }
}

/// Upstream `SearchForBulkEpisodes`: grouped by series and season (a season
/// search for several episodes of one season), least recently searched
/// first.
async fn search_bulk(
    ctx: &AppContext,
    command: &CommandModel,
    episodes: Vec<Episode>,
    monitored_only: bool,
) -> ReleaseResult<()> {
    let progress = Progress::for_command(ctx, command);
    progress.info(format!("Performing search for {} episodes", episodes.len()));
    let search = ReleaseSearchService::load(ctx, progress.clone()).await?;
    let user = user_invoked(command);
    let total = episodes.len();

    let mut groups: Vec<(SeriesId, i32, Vec<Episode>)> = Vec::new();
    let mut series_order: Vec<SeriesId> = Vec::new();
    for e in &episodes {
        if !series_order.contains(&e.series_id) {
            series_order.push(e.series_id);
        }
    }
    for series_id in series_order {
        for e in episodes.iter().filter(|e| e.series_id == series_id) {
            match groups
                .iter_mut()
                .find(|(s, n, _)| *s == series_id && *n == e.season_number)
            {
                Some((_, _, g)) => g.push(e.clone()),
                None => groups.push((series_id, e.season_number, vec![e.clone()])),
            }
        }
    }
    groups.sort_by_key(|(_, _, g)| g.iter().map(|e| e.last_search_time).min().flatten());

    let mut downloaded = 0;
    for (series_id, season_number, group) in groups {
        let decisions = if group.len() > 1 {
            match search
                .season_search_episodes(
                    series_id,
                    season_number,
                    group,
                    monitored_only,
                    user,
                    false,
                )
                .await
            {
                Ok(d) => d,
                Err(e) => {
                    error!(
                        "Unable to search for episodes in season {} of [{}]: {}",
                        season_number,
                        series_id.get(),
                        e
                    );
                    continue;
                }
            }
        } else {
            let Some(episode) = group.first() else {
                continue;
            };
            match search.episode_search(episode, user, false).await {
                Ok(d) => d,
                Err(e) => {
                    error!(
                        "Unable to search for episode: [{}]: {}",
                        episode.id.get(),
                        e
                    );
                    continue;
                }
            }
        };
        downloaded += process(ctx, &search, decisions, &progress)
            .await?
            .grabbed
            .len();
    }

    progress.info(format!(
        "Completed search for {total} episodes. {downloaded} reports downloaded."
    ));
    Ok(())
}

/// `Execute(MissingEpisodeSearchCommand)`.
async fn missing_episode_search(ctx: &AppContext, command: &CommandModel) -> ReleaseResult<()> {
    let body: MissingEpisodeSearch = typed(command)?;
    let monitored = body.monitored;
    let service = EpisodeService::new(ctx);
    let now = Utc::now();

    let episodes: Vec<Episode> = match body.series_id {
        Some(series_id) => service
            .by_series(series_id)
            .await?
            .into_iter()
            .filter(|e| e.monitored == monitored && !e.has_file() && aired_before(e, now))
            .collect(),
        None => service
            .missing(&paging(1_000_000), monitored_filter(monitored))
            .await?
            .records
            .into_iter()
            .map(|r| r.episode)
            .collect(),
    };

    let queued = queued_episode_ids(ctx);
    let missing = episodes
        .into_iter()
        .filter(|e| !queued.contains(&e.id))
        .collect();
    search_bulk(ctx, command, missing, monitored).await
}

/// `Execute(CutoffUnmetEpisodeSearchCommand)`.
async fn cutoff_unmet_episode_search(
    ctx: &AppContext,
    command: &CommandModel,
) -> ReleaseResult<()> {
    let body: CutoffUnmetEpisodeSearch = typed(command)?;
    let monitored = body.monitored;
    let episodes: Vec<Episode> = EpisodeService::new(ctx)
        .cutoff_unmet(&paging(100_000), monitored_filter(monitored))
        .await?
        .records
        .into_iter()
        .map(|r| r.episode)
        .filter(|e| body.series_id.is_none_or(|s| e.series_id == s))
        .collect();

    let queued = queued_episode_ids(ctx);
    let unmet = episodes
        .into_iter()
        .filter(|e| !queued.contains(&e.id))
        .collect();
    search_bulk(ctx, command, unmet, monitored).await
}
