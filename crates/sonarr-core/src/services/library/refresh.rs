//! `RefreshSeries` (upstream `Tv/RefreshSeriesService.cs` with the handlers
//! of the events it publishes): metadata refresh through
//! [`crate::tv::refresh_series::RefreshSeriesService`], media covers,
//! `RescanSeries` per the rescan rules, and the post-scan work of
//! `SeriesScannedHandler` / `EpisodeRefreshedService`.
//!
//! Upstream scans the series in-process and reacts to
//! `SeriesScannedEvent`. Here the scan is the `RescanSeries` command
//! (implemented by the imports area), so a listener on the command
//! broadcasts runs the post-scan work when a `RescanSeries` finishes,
//! whether it completed or failed.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use sonarr_metadata::{RemoteSeries, SeriesInfo, SeriesMetadataSource};
use sonarr_parser::Language;
use tokio::sync::{broadcast, mpsc};

use super::covers::ensure_covers;
use crate::app::{AppContext, ResourceAction, ResourceEvent};
use crate::ids::{CommandId, SeriesId};
use crate::models::{Series, SeriesStatus};
use crate::services::commands::{
    types, CommandBody, CommandError, CommandModel, CommandQueueManager, CommandTrigger,
};
use crate::services::maintenance::health::HealthEvent;
use crate::services::maintenance::notifications::{
    dispatch_in_background, raise_health_event, NotificationDispatcher,
};
use crate::services::series::commands::tv_trigger;
use crate::services::series::events::publish_series;
use crate::services::series::{
    CollectingEvents, DbEpisodeStore, DbTranslationStore, ManagedCommandQueue, SeriesError,
    SeriesService,
};
use crate::services::settings::ConfigService;
use crate::tv::commands::RefreshSeriesCommand;
use crate::tv::events::TvEvent;
use crate::tv::handlers::{RefreshedEpisodeSearchCache, SeriesScannedHandler};
use crate::tv::monitoring::EpisodeMonitoredService;
use crate::tv::ports::{EpisodeStore, SeriesScanner, TvEventSink};
use crate::tv::refresh_series::{RefreshSeriesService, RescanAfterRefresh};
use crate::tv::{TvError, TvResult};

pub(crate) fn failed(e: impl std::fmt::Display) -> CommandError {
    CommandError::Failed(e.to_string())
}

/// Upstream `RescanAfterRefreshType` from the config value.
pub fn rescan_after_refresh(value: i32) -> RescanAfterRefresh {
    match value {
        1 => RescanAfterRefresh::AfterManual,
        2 => RescanAfterRefresh::Never,
        _ => RescanAfterRefresh::Always,
    }
}

/// `EpisodeRefreshedService`'s cache, shared by the refresh and the
/// post-scan work.
pub fn search_cache(ctx: &AppContext) -> Arc<RefreshedEpisodeSearchCache> {
    ctx.extensions()
        .get_or_init(RefreshedEpisodeSearchCache::default)
}

/// [`TvEventSink`] forwarding to a channel, so the handler reacts to events
/// while the refresh runs.
struct ChannelEvents(mpsc::UnboundedSender<TvEvent>);

impl TvEventSink for ChannelEvents {
    fn publish(&self, event: TvEvent) {
        let _ = self.0.send(event);
    }
}

/// The metadata source, setting the command's progress message before each
/// fetch (upstream `ProgressInfo("Updating {0}", series.Title)`).
struct ProgressMetadata {
    inner: Arc<dyn SeriesMetadataSource>,
    queue: Arc<CommandQueueManager>,
    command_id: CommandId,
    titles: HashMap<i32, String>,
}

#[async_trait]
impl SeriesMetadataSource for ProgressMetadata {
    async fn get_series_info(
        &self,
        tvdb_id: i32,
        language: &str,
        season_type: &str,
    ) -> sonarr_metadata::Result<SeriesInfo> {
        if let Some(title) = self.titles.get(&tvdb_id) {
            self.queue
                .set_message(self.command_id, format!("Updating {title}"));
        }
        self.inner
            .get_series_info(tvdb_id, language, season_type)
            .await
    }

    async fn search_for_new_series(
        &self,
        term: &str,
        language: &str,
    ) -> sonarr_metadata::Result<Vec<RemoteSeries>> {
        self.inner.search_for_new_series(term, language).await
    }
}

/// [`SeriesScanner`] queuing `RescanSeries` for the series.
struct QueueRescan {
    ctx: AppContext,
}

#[async_trait]
impl SeriesScanner for QueueRescan {
    async fn scan(&self, series: &Series) -> TvResult<()> {
        queue_rescan(&self.ctx, Some(series.id))
            .await
            .map(|_| ())
            .map_err(|e| TvError::Port(e.to_string()))
    }
}

/// Queues `RescanSeries` (all series when `series_id` is `None`).
pub async fn queue_rescan(
    ctx: &AppContext,
    series_id: Option<SeriesId>,
) -> Result<CommandModel, CommandError> {
    // Make sure the post-scan work runs when it finishes.
    start_scan_listener(ctx);
    let body = CommandBody::from_typed(&types::RescanSeries { series_id })?;
    ManagedCommandQueue::new(ctx)
        .push_body(body, CommandTrigger::Unspecified)
        .await
        .map_err(failed)
}

/// Broadcasts the `series` changes of collected `tv` events.
pub(crate) async fn publish_tv_events(ctx: &AppContext, events: Vec<TvEvent>) {
    for event in events {
        handle_event(ctx, event).await;
    }
}

/// What the handlers of `tv` events do here.
async fn handle_event(ctx: &AppContext, event: TvEvent) {
    match event {
        TvEvent::SeriesUpdated(series) => {
            // `XemService.Handle(SeriesUpdatedEvent)`,
            // `MediaCoverService.HandleAsync(SeriesUpdatedEvent)`, then the
            // controller's broadcast.
            crate::services::scene_mappings::on_series_updated(ctx, &series).await;
            ensure_covers(ctx, &series).await;
            publish_series(ctx, ResourceAction::Updated, &series).await;
        }
        TvEvent::SeriesEdited { series, .. } => {
            publish_series(ctx, ResourceAction::Updated, &series).await;
        }
        TvEvent::SeriesMoved { series, .. } => {
            publish_series(ctx, ResourceAction::Updated, &series).await;
            raise_health_event(ctx, HealthEvent::SeriesMoved);
        }
        TvEvent::SeriesRefreshStarting { manual_trigger } => {
            crate::services::scene_mappings::on_series_refresh_starting(ctx, manual_trigger).await;
        }
        TvEvent::SeriesRefreshComplete => {
            raise_health_event(ctx, HealthEvent::SeriesRefreshComplete);
        }
        TvEvent::SeriesAddCompleted(series) => {
            // `NotificationService.Handle(SeriesAddCompletedEvent)`.
            let dispatcher = NotificationDispatcher::new(ctx);
            dispatch_in_background(ctx, async move { dispatcher.on_series_add(&series).await });
        }
        TvEvent::SeriesBulkEdited(list) => {
            for series in &list {
                publish_series(ctx, ResourceAction::Updated, series).await;
            }
        }
        event @ TvEvent::EpisodeInfoRefreshed { .. } => {
            search_cache(ctx).on_episode_info_refreshed(&event, Utc::now());
        }
        TvEvent::SeriesScanSkipped { series, .. } => {
            if let Err(e) = series_scanned(ctx, series.id).await {
                tracing::error!("Post-scan work for {} failed: {e}", series);
            }
        }
        _ => {}
    }
}

/// Upstream `SeriesScannedHandler` (`SeriesScannedEvent` /
/// `SeriesScanSkippedEvent`): the post-add actions of a new series
/// (monitoring, searches, clearing the add options), else a search for the
/// episodes the last refresh added.
pub async fn series_scanned(ctx: &AppContext, series_id: SeriesId) -> Result<(), SeriesError> {
    let svc = SeriesService::new(ctx);
    let Some(series) = svc.find(series_id).await? else {
        return Ok(());
    };
    let events = CollectingEvents::default();
    let tv = svc.tv_service(&events).await?;
    let episodes: Arc<dyn EpisodeStore> = Arc::new(DbEpisodeStore::new(ctx.main_db().pool()));
    let handler = SeriesScannedHandler {
        series_service: tv.clone(),
        monitored_service: Arc::new(EpisodeMonitoredService::new(tv, episodes.clone())),
        commands: Arc::new(ManagedCommandQueue::new(ctx)),
        episodes,
        search_cache: search_cache(ctx),
    };
    let result = handler.handle(series, Utc::now()).await;
    Box::pin(publish_tv_events(ctx, events.take())).await;
    result?;
    Ok(())
}

/// Marker for the running `RescanSeries` listener.
struct ScanListener;

/// Starts (once per application) the listener running [`series_scanned`]
/// when a `RescanSeries` command finishes.
pub fn start_scan_listener(ctx: &AppContext) {
    ctx.extensions().get_or_init(|| {
        let mut rx = ctx.events().subscribe();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if let Some(target) = finished_rescan(&event) {
                            let ctx = ctx.clone();
                            tokio::spawn(async move { after_rescan(&ctx, target).await });
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("Missed {n} events while waiting for series scans");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        ScanListener
    });
}

/// `Some(series id or None for all)` when the event is a finished
/// `RescanSeries` command.
fn finished_rescan(event: &ResourceEvent) -> Option<Option<SeriesId>> {
    if event.name != "command" {
        return None;
    }
    let resource = event.resource.as_ref()?;
    if resource.get("name")?.as_str()? != "RescanSeries" {
        return None;
    }
    match resource.get("status")?.as_str()? {
        "completed" | "failed" => {}
        _ => return None,
    }
    Some(
        resource
            .get("body")
            .and_then(|b| b.get("seriesId"))
            .and_then(serde_json::Value::as_i64)
            .and_then(|id| i32::try_from(id).ok())
            .map(SeriesId::new),
    )
}

async fn after_rescan(ctx: &AppContext, target: Option<SeriesId>) {
    let ids = match target {
        Some(id) => vec![id],
        None => match SeriesService::new(ctx).all().await {
            Ok(all) => all.iter().map(|s| s.id).collect(),
            Err(e) => {
                tracing::error!("Unable to load series after a scan: {e}");
                return;
            }
        },
    };
    for id in ids {
        if let Err(e) = series_scanned(ctx, id).await {
            tracing::error!("Post-scan work for series {id} failed: {e}");
        }
    }
}

/// The `RefreshSeries` handler.
pub async fn refresh_series(ctx: &AppContext, command: &CommandModel) -> Result<(), CommandError> {
    start_scan_listener(ctx);
    let body: types::RefreshSeries = command.body.typed()?;
    let trigger = tv_trigger(command.trigger);
    let pool = ctx.main_db().pool();
    let svc = SeriesService::new(ctx);

    let all = svc.all().await.map_err(failed)?;
    let titles: HashMap<i32, String> = all.iter().map(|s| (s.tvdb_id, s.title.clone())).collect();
    // The metadata language of a targeted single series.
    let language = match body.series_ids.as_slice() {
        [only] => all
            .iter()
            .find(|s| s.id == *only)
            .map(|s| s.language)
            .filter(|l| l.id > 0)
            .unwrap_or(Language::ENGLISH),
        _ => Language::ENGLISH,
    };

    let config = ConfigService::new(ctx).load().await.map_err(failed)?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let tv = svc
        .tv_service_with(Arc::new(ChannelEvents(tx)))
        .await
        .map_err(failed)?;
    let service = RefreshSeriesService {
        metadata: Arc::new(ProgressMetadata {
            inner: svc.metadata(),
            queue: CommandQueueManager::for_context(ctx),
            command_id: command.id,
            titles,
        }),
        series_service: tv,
        episodes: Arc::new(DbEpisodeStore::new(pool)),
        translations: Arc::new(DbTranslationStore::new(pool)),
        scanner: Arc::new(QueueRescan { ctx: ctx.clone() }),
        rescan_after_refresh: rescan_after_refresh(config.rescan_after_refresh),
        language,
    };
    let refresh = RefreshSeriesCommand::new(body.series_ids.clone(), body.is_new_series);

    let work = async move {
        // Dropping the service closes the event channel.
        service.execute(&refresh, trigger, Utc::now()).await
    };
    let consume = async {
        while let Some(event) = rx.recv().await {
            handle_event(ctx, event).await;
        }
    };
    let (report, ()) = tokio::join!(work, consume);
    let report = report.map_err(failed)?;

    // Upstream rethrows a failed targeted refresh (a series removed from
    // TheTVDB is only logged).
    if !body.series_ids.is_empty() && !report.failed.is_empty() {
        let failed_ids = svc.get_many(&report.failed).await.map_err(failed)?;
        if let Some(s) = failed_ids
            .iter()
            .find(|s| s.status != SeriesStatus::Deleted)
        {
            return Err(CommandError::failed(format!(
                "Couldn't refresh info for {s}"
            )));
        }
    }
    Ok(())
}
