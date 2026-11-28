//! The download queue (upstream `Queue/QueueService.cs` as used by API v3:
//! one item per episode) plus the queue part of
//! `Download/Pending/PendingReleaseService.cs` (delayed releases), and the
//! queue actions of `QueueController` (remove, blocklist, ignore).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sonarr_db::repositories::media::{
    PendingReleaseRepository, PendingReleaseRow, SeriesRepository,
};
use sonarr_db::repositories::profiles::{
    ConfigRepository, DelayProfileRepository, QualityProfileRepository,
};
use sonarr_db::repositories::providers::{DownloadClientRepository, IndexerRepository};

use super::blocklist::BlocklistService;
use super::download_clients::client_by_id;
use super::error::{ActivityError, ActivityResult};
use super::failed;
use super::hash::hash_int31;
use super::lookup::parsing_service;
use super::mapping::series_from_row;
use super::tracked::{self, TrackedDownload, TrackedDownloadStatus, TrackedDownloadStatusMessage};
use crate::app::{AppContext, ResourceAction, ResourceEvent};
use crate::decision::ports::{
    PendingReleaseLookup, PortResult, QueueItem, QueueLookup, TrackedDownloadState,
};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{
    DownloadProtocol, Episode, Language, ParsedEpisodeInfo, Quality, QualityModel, ReleaseInfo,
    ReleaseSourceType, RemoteEpisode, Series, SeriesMatchType,
};
use crate::parsing::{validate_for_series_type, NoIndexers, RemoteEpisodeAggregator};
use crate::services::imports::completed::local_item;

int_enum! {
    /// `QueueStatus`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum QueueStatus {
        #[default]
        Unknown = 0,
        Queued = 1,
        Paused = 2,
        Downloading = 3,
        Completed = 4,
        Failed = 5,
        Warning = 6,
        Delay = 7,
        DownloadClientUnavailable = 8,
        Fallback = 9,
    }
}

int_enum! {
    /// `PendingReleaseReason`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub enum PendingReleaseReason {
        #[default]
        Delay = 0,
        DownloadClientUnavailable = 1,
        Fallback = 2,
    }
}

fn status_from_item(s: sonarr_download::DownloadItemStatus) -> QueueStatus {
    use sonarr_download::DownloadItemStatus as S;
    match s {
        S::Queued => QueueStatus::Queued,
        S::Paused => QueueStatus::Paused,
        S::Downloading => QueueStatus::Downloading,
        S::Completed => QueueStatus::Completed,
        S::Failed => QueueStatus::Failed,
        S::Warning => QueueStatus::Warning,
    }
}

/// A queue item (`Queue`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueEntry {
    pub id: i32,
    pub series: Option<Series>,
    pub episode: Option<Episode>,
    pub languages: Vec<Language>,
    pub quality: QualityModel,
    pub title: String,
    /// Bytes (upstream `decimal`).
    pub size: f64,
    pub size_left: f64,
    pub time_left: Option<Duration>,
    pub estimated_completion_time: Option<DateTime<Utc>>,
    pub added: Option<DateTime<Utc>>,
    pub status: QueueStatus,
    /// `None` for pending releases.
    pub tracked_download_status: Option<TrackedDownloadStatus>,
    pub tracked_download_state: Option<TrackedDownloadState>,
    pub status_messages: Vec<TrackedDownloadStatusMessage>,
    pub error_message: Option<String>,
    pub remote_episode: Option<RemoteEpisode>,
    pub download_id: Option<String>,
    pub protocol: DownloadProtocol,
    pub download_client: Option<String>,
    pub download_client_has_post_import_category: bool,
    pub indexer: Option<String>,
    pub output_path: Option<String>,
    /// The `PendingReleases` row of a pending item.
    pub pending_release_id: Option<i32>,
}

/// The queue built from the last tracked download refresh (upstream's
/// static `_queue`).
#[derive(Debug, Default)]
pub struct QueueStore {
    entries: Mutex<Vec<QueueEntry>>,
}

impl QueueStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<QueueEntry>> {
        match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

fn queue_store(ctx: &AppContext) -> Arc<QueueStore> {
    ctx.extensions().get_or_init(QueueStore::default)
}

/// Upstream `MapQueueItem`.
fn map_tracked(t: &TrackedDownload, episode: Option<&Episode>, now: DateTime<Utc>) -> QueueEntry {
    let remote = t.remote_episode.as_ref();
    let item = &t.download_item;
    let time_left = item.remaining_time;
    QueueEntry {
        id: hash_int31(&format!(
            "trackedDownload-{}-{}-ep{}",
            t.download_client,
            item.download_id,
            episode.map_or(0, |e| e.id.get())
        )),
        series: remote.and_then(|r| r.series.clone()),
        episode: episode.cloned(),
        languages: remote
            .map(|r| r.languages.clone())
            .unwrap_or_else(|| vec![Language::UNKNOWN]),
        quality: remote
            .map(|r| r.parsed_episode_info.quality)
            .unwrap_or_else(|| QualityModel::from(Quality::UNKNOWN)),
        title: sonarr_parser::title::remove_file_extension(&item.title),
        size: item.total_size as f64,
        size_left: item.remaining_size as f64,
        time_left,
        estimated_completion_time: time_left
            .and_then(|d| chrono::Duration::from_std(d).ok())
            .map(|d| now + d),
        added: t.added,
        status: status_from_item(item.status),
        tracked_download_status: Some(t.status),
        tracked_download_state: Some(t.state),
        status_messages: t.status_messages.clone(),
        error_message: item.message.clone(),
        remote_episode: remote.cloned(),
        download_id: Some(item.download_id.clone()),
        protocol: t.protocol,
        download_client: Some(item.client_info.name.clone()),
        download_client_has_post_import_category: item.client_info.has_post_import_category,
        indexer: t.indexer.clone(),
        output_path: item.output_path.clone(),
        pending_release_id: None,
    }
}

/// Builds the queue entries of tracked downloads (one per episode), ordered
/// by remaining time as upstream (unknown first).
pub fn queue_entries(trackable: &[TrackedDownload]) -> Vec<QueueEntry> {
    let now = Utc::now();
    let mut sorted: Vec<&TrackedDownload> = trackable.iter().filter(|t| t.is_trackable).collect();
    sorted.sort_by_key(|t| t.download_item.remaining_time);
    let mut out = Vec::new();
    for t in sorted {
        match t.remote_episode.as_ref().filter(|r| !r.episodes.is_empty()) {
            Some(r) => out.extend(r.episodes.iter().map(|e| map_tracked(t, Some(e), now))),
            None => out.push(map_tracked(t, None, now)),
        }
    }
    out
}

/// `Handle(TrackedDownloadRefreshedEvent)`: rebuilds the queue and tells
/// clients (`queue`, `queue/details` sync and the `queue/status` counts).
///
/// Upstream clients remap output paths to local paths in `GetItems`, so the
/// queue shows local paths; here items keep the client's paths, so map them
/// for the queue.
pub async fn on_tracked_downloads_refreshed(ctx: &AppContext, trackable: &[TrackedDownload]) {
    let mut local = Vec::with_capacity(trackable.len());
    for t in trackable.iter().filter(|t| t.is_trackable) {
        let mut t = t.clone();
        t.download_item = local_item(ctx, &t.download_item).await;
        local.push(t);
    }
    *queue_store(ctx).lock() = queue_entries(&local);
    publish_queue_changed(ctx).await;
}

/// Publishes the queue change events.
pub async fn publish_queue_changed(ctx: &AppContext) {
    let events = ctx.events();
    for name in ["queue", "queue/details"] {
        events.publish(ResourceEvent {
            name: name.into(),
            action: ResourceAction::Sync,
            resource: None,
        });
    }
    match QueueService::new(ctx).status().await {
        Ok(status) => events.publish(ResourceEvent {
            name: "queue/status".into(),
            action: ResourceAction::Updated,
            resource: Some(serde_json::json!({
                "totalCount": status.total_count,
                "count": status.count,
                "unknownCount": status.unknown_count,
                "errors": status.errors,
                "warnings": status.warnings,
                "unknownErrors": status.unknown_errors,
                "unknownWarnings": status.unknown_warnings,
            })),
        }),
        Err(e) => tracing::debug!(error = %e, "queue status unavailable"),
    }
}

/// `QueueStatusResource` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QueueStatusCounts {
    pub total_count: i32,
    pub count: i32,
    pub unknown_count: i32,
    pub errors: bool,
    pub warnings: bool,
    pub unknown_errors: bool,
    pub unknown_warnings: bool,
}

/// Options of a queue removal (`DELETE /queue/{id}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveOptions {
    pub remove_from_client: bool,
    pub blocklist: bool,
    pub skip_redownload: bool,
    pub change_category: bool,
}

impl Default for RemoveOptions {
    fn default() -> Self {
        Self {
            remove_from_client: true,
            blocklist: false,
            skip_redownload: false,
            change_category: false,
        }
    }
}

fn len_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// Queue queries and actions.
#[derive(Debug, Clone)]
pub struct QueueService {
    ctx: AppContext,
}

impl QueueService {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    /// `IQueueService.GetQueue`: tracked downloads, one entry per episode.
    pub fn tracked_queue(&self) -> Vec<QueueEntry> {
        queue_store(&self.ctx).lock().clone()
    }

    /// `GetPendingQueue`: pending releases, one entry per episode, the
    /// best quality per episode.
    pub async fn pending_queue(&self) -> ActivityResult<Vec<QueueEntry>> {
        let pending = self.pending_releases().await?;
        let ctx = &self.ctx;
        let rss_interval = config_int(ctx, "rsssyncinterval", 15).await;
        let minimum_age = config_int(ctx, "minimumage", 0).await;
        let delay_profiles = DelayProfileRepository::new(ctx.main_db().pool())
            .all()
            .await?;
        let indexers = IndexerRepository::new(ctx.main_db().pool()).all().await?;
        let clients = DownloadClientRepository::new(ctx.main_db().pool())
            .all()
            .await?;
        let now = Utc::now();

        let mut queued = Vec::new();
        for p in &pending {
            let remote = &p.remote;
            let series = remote.series.as_ref();
            let release = &remote.release;
            // GetDelay: the first delay profile (by order) for the series' tags.
            let tags: HashSet<i32> = series
                .map(|s| s.tags.iter().map(|t| t.get()).collect())
                .unwrap_or_default();
            let mut matching: Vec<_> = delay_profiles
                .iter()
                .filter(|d| d.tags.is_empty() || d.tags.iter().any(|t| tags.contains(t)))
                .collect();
            matching.sort_by_key(|d| d.order);
            let delay = matching
                .first()
                .map_or(0, |d| match release.download_protocol {
                    DownloadProtocol::Torrent => d.torrent_delay,
                    DownloadProtocol::Usenet => d.usenet_delay,
                    DownloadProtocol::Unknown => 0,
                });
            let mut ect =
                release.publish_date + chrono::Duration::minutes(i64::from(delay.max(minimum_age)));
            // The next RSS sync time is not known here; `now` stands in for it.
            if ect < now {
                ect = now;
            } else {
                ect += chrono::Duration::minutes(i64::from(rss_interval));
            }
            let time_left = (ect - now).to_std().unwrap_or(Duration::ZERO);
            let download_client = indexers
                .iter()
                .find(|i| i.id == release.indexer_id.get())
                .filter(|i| i.download_client_id > 0)
                .and_then(|i| clients.iter().find(|c| c.id == i.download_client_id))
                .map(|c| c.name.clone());
            let status = match p.reason {
                PendingReleaseReason::Delay => QueueStatus::Delay,
                PendingReleaseReason::DownloadClientUnavailable => {
                    QueueStatus::DownloadClientUnavailable
                }
                PendingReleaseReason::Fallback => QueueStatus::Fallback,
            };
            let entry = |episode: Option<&Episode>| QueueEntry {
                id: pending_queue_id(p.id, episode.map_or(0, |e| e.id.get())),
                series: remote.series.clone(),
                episode: episode.cloned(),
                languages: remote.languages.clone(),
                quality: remote.parsed_episode_info.quality,
                title: p.title.clone(),
                size: release.size as f64,
                size_left: release.size as f64,
                remote_episode: Some(remote.clone()),
                time_left: Some(time_left),
                estimated_completion_time: Some(ect),
                added: Some(p.added),
                status,
                protocol: release.download_protocol,
                indexer: Some(release.indexer.clone()),
                download_client: download_client.clone(),
                pending_release_id: Some(p.id),
                ..Default::default()
            };
            if remote.episodes.is_empty() {
                let mut e = entry(None);
                e.error_message = Some("Unable to find matching episode(s)".into());
                queued.push(e);
            } else {
                queued.extend(remote.episodes.iter().map(|ep| entry(Some(ep))));
            }
        }

        // Best quality release per episode (by the series' profile order),
        // preferring the delay profile's protocol is not applied.
        let profiles = QualityProfileRepository::new(ctx.main_db().pool())
            .all()
            .await?;
        let rank = |q: &QueueEntry| -> (i32, i32, i32) {
            let profile = q
                .series
                .as_ref()
                .and_then(|s| profiles.iter().find(|p| p.id == s.quality_profile_id.get()));
            let index = profile.map_or(q.quality.quality.id, |p| {
                quality_index(&p.items, q.quality.quality.id)
            });
            (index, q.quality.revision.version, q.quality.revision.real)
        };
        let mut best: Vec<QueueEntry> = Vec::new();
        for q in queued.into_iter().filter(|q| q.episode.is_some()) {
            let eid = q.episode.as_ref().map(|e| e.id);
            match best
                .iter_mut()
                .find(|b| b.episode.as_ref().map(|e| e.id) == eid)
            {
                Some(existing) if rank(&q) > rank(existing) => *existing = q,
                Some(_) => {}
                None => best.push(q),
            }
        }
        Ok(best)
    }

    /// Tracked and pending entries together.
    pub async fn full_queue(&self) -> ActivityResult<Vec<QueueEntry>> {
        let mut all = self.tracked_queue();
        all.extend(self.pending_queue().await?);
        Ok(all)
    }

    /// `QueueStatusController.GetQueueStatus`.
    pub async fn status(&self) -> ActivityResult<QueueStatusCounts> {
        let queue = self.tracked_queue();
        let pending = self.pending_queue().await?;
        let known = |q: &&QueueEntry| q.series.is_some();
        let unknown = |q: &&QueueEntry| q.series.is_none();
        let has = |q: &QueueEntry, s: TrackedDownloadStatus| q.tracked_download_status == Some(s);
        Ok(QueueStatusCounts {
            total_count: len_i32(queue.len() + pending.len()),
            count: len_i32(queue.iter().filter(known).count() + pending.len()),
            unknown_count: len_i32(queue.iter().filter(unknown).count()),
            errors: queue
                .iter()
                .filter(known)
                .any(|q| has(q, TrackedDownloadStatus::Error)),
            warnings: queue
                .iter()
                .filter(known)
                .any(|q| has(q, TrackedDownloadStatus::Warning)),
            unknown_errors: queue
                .iter()
                .filter(unknown)
                .any(|q| has(q, TrackedDownloadStatus::Error)),
            unknown_warnings: queue
                .iter()
                .filter(unknown)
                .any(|q| has(q, TrackedDownloadStatus::Warning)),
        })
    }

    /// `FindPendingQueueItem`.
    pub async fn find_pending(&self, id: i32) -> ActivityResult<Option<QueueEntry>> {
        Ok(self.pending_queue().await?.into_iter().find(|q| q.id == id))
    }

    /// The tracked download of a queue id (`GetTrackedDownload`): 404 when
    /// unknown.
    pub fn find_tracked(&self, id: i32) -> ActivityResult<TrackedDownload> {
        let entry = self
            .tracked_queue()
            .into_iter()
            .find(|q| q.id == id)
            .ok_or_else(|| ActivityError::NotFound(String::new()))?;
        entry
            .download_id
            .as_deref()
            .and_then(|d| tracked::store(&self.ctx).find(d))
            .ok_or_else(|| ActivityError::NotFound(String::new()))
    }

    /// `RemoveAction(id, ...)`.
    pub async fn remove(&self, id: i32, options: RemoveOptions) -> ActivityResult<()> {
        if let Some(pending) = self.find_pending(id).await? {
            self.remove_pending(&pending, options.blocklist).await?;
            publish_queue_changed(&self.ctx).await;
            return Ok(());
        }
        let tracked = self.find_tracked(id)?;
        self.remove_tracked(&tracked, options).await?;
        tracked::stop_tracking(
            &self.ctx,
            std::slice::from_ref(&tracked.download_item.download_id),
        )
        .await
    }

    /// `RemoveMany(ids, ...)`: unknown ids are skipped.
    pub async fn remove_many(&self, ids: &[i32], options: RemoveOptions) -> ActivityResult<()> {
        let pending = self.pending_queue().await?;
        let tracked_queue = self.tracked_queue();
        let store = tracked::store(&self.ctx);
        let mut pending_done = HashSet::new();
        let mut tracked_ids: Vec<String> = Vec::new();
        let mut tracked_items = Vec::new();
        let mut removed_pending = false;
        for id in ids {
            if let Some(p) = pending.iter().find(|q| q.id == *id) {
                if pending_done.insert(p.id) {
                    self.remove_pending(p, options.blocklist).await?;
                    removed_pending = true;
                }
                continue;
            }
            let Some(download_id) = tracked_queue
                .iter()
                .find(|q| q.id == *id)
                .and_then(|q| q.download_id.clone())
            else {
                continue;
            };
            if tracked_ids.contains(&download_id) {
                continue;
            }
            if let Some(t) = store.find(&download_id) {
                tracked_ids.push(download_id);
                tracked_items.push(t);
            }
        }
        for t in &tracked_items {
            self.remove_tracked(t, options).await?;
        }
        if !tracked_ids.is_empty() {
            tracked::stop_tracking(&self.ctx, &tracked_ids).await?;
        } else if removed_pending {
            publish_queue_changed(&self.ctx).await;
        }
        Ok(())
    }

    async fn remove_tracked(
        &self,
        t: &TrackedDownload,
        options: RemoveOptions,
    ) -> ActivityResult<()> {
        if options.remove_from_client {
            let client = client_by_id(&self.ctx, t.download_client)
                .await?
                .ok_or_else(|| ActivityError::BadRequest(String::new()))?;
            // Clients delete data by its local path (upstream items carry
            // remapped paths).
            let local = local_item(&self.ctx, &t.download_item).await;
            client.remove_item(&local, true).await?;
        } else if options.change_category {
            let client = client_by_id(&self.ctx, t.download_client)
                .await?
                .ok_or_else(|| ActivityError::BadRequest(String::new()))?;
            if !t.download_item.client_info.has_post_import_category {
                return Err(ActivityError::BadRequest(format!(
                    "Queue item with ID {} does not support category changing.",
                    t.download_item.download_id
                )));
            }
            client.mark_item_as_imported(&t.download_item).await?;
        }
        if options.blocklist {
            failed::mark_as_failed_tracked(&self.ctx, t, None, None, options.skip_redownload)
                .await?;
        }
        if !options.remove_from_client && !options.blocklist && !options.change_category {
            failed::ignore_download(&self.ctx, t).await?;
        }
        Ok(())
    }

    /// `Remove(pendingRelease, blocklist)`: optionally blocklists, then
    /// deletes every pending release of the series for the same episodes.
    async fn remove_pending(&self, entry: &QueueEntry, blocklist: bool) -> ActivityResult<()> {
        if blocklist {
            if let Some(remote) = &entry.remote_episode {
                BlocklistService::new(&self.ctx)
                    .block(remote, "Pending release manually blocklisted", None)
                    .await?;
            }
        }
        let Some(pending_id) = entry.pending_release_id else {
            return Ok(());
        };
        let repo = PendingReleaseRepository::new(self.ctx.main_db().pool());
        let Some(target) = repo.find(pending_id).await? else {
            return Ok(());
        };
        let target_parsed = parsed_info(&target);
        let ids: Vec<i32> = repo
            .all_by_series_id(target.series_id)
            .await?
            .iter()
            .filter(|r| {
                let p = parsed_info(r);
                p.season_numbers == target_parsed.season_numbers
                    && p.episode_numbers == target_parsed.episode_numbers
            })
            .map(|r| r.id)
            .collect();
        repo.delete_many(&ids).await?;
        Ok(())
    }

    /// `POST /queue/grab/{id}`: grabbing a pending release needs the
    /// download service, which does not exist yet.
    pub async fn grab(&self, id: i32) -> ActivityResult<()> {
        if self.find_pending(id).await?.is_none() {
            return Err(ActivityError::NotFound(String::new()));
        }
        Err(ActivityError::InvalidOperation(
            "Grabbing pending releases is not supported yet".into(),
        ))
    }

    /// Pending releases (not `Fallback`) of existing series with their
    /// remote episodes (`IncludeRemoteEpisodes`).
    async fn pending_releases(&self) -> ActivityResult<Vec<PendingRelease>> {
        let ctx = &self.ctx;
        let rows = PendingReleaseRepository::new(ctx.main_db().pool())
            .all()
            .await?;
        let rows: Vec<PendingReleaseRow> = rows
            .into_iter()
            .filter(|r| r.reason != PendingReleaseReason::Fallback.as_i32())
            .collect();
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let series_ids: Vec<i32> = rows
            .iter()
            .map(|r| r.series_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let series: HashMap<i32, Series> = SeriesRepository::new(ctx.main_db().pool())
            .find_many(&series_ids)
            .await?
            .iter()
            .map(|r| (r.id, series_from_row(r)))
            .collect();
        let parsing = parsing_service(ctx).await?;
        let aggregator = RemoteEpisodeAggregator::new(Arc::new(NoIndexers));
        let mut out = Vec::new();
        for row in rows {
            let Some(series) = series.get(&row.series_id) else {
                continue;
            };
            let mut parsed = parsed_info(&row);
            if parsed.languages.is_empty() {
                parsed.languages = sonarr_parser::language::parse_languages(&row.title);
            }
            let release: ReleaseInfo =
                serde_json::from_value(row.release.clone()).unwrap_or_default();
            let info = row.additional_info.as_ref();
            let mut remote = RemoteEpisode {
                series: Some(series.clone()),
                series_match_type: info
                    .and_then(|i| i.get("seriesMatchType"))
                    .and_then(enum_value)
                    .and_then(|v| match v {
                        EnumValue::Int(i) => SeriesMatchType::from_i32(i),
                        EnumValue::Name(n) => [
                            SeriesMatchType::Unknown,
                            SeriesMatchType::Title,
                            SeriesMatchType::Alias,
                            SeriesMatchType::Id,
                        ]
                        .into_iter()
                        .find(|t| format!("{t:?}").eq_ignore_ascii_case(&n)),
                    })
                    .unwrap_or_default(),
                release_source: info
                    .and_then(|i| i.get("releaseSource"))
                    .and_then(enum_value)
                    .and_then(|v| match v {
                        EnumValue::Int(i) => ReleaseSourceType::from_i32(i),
                        EnumValue::Name(n) => [
                            ReleaseSourceType::Unknown,
                            ReleaseSourceType::Rss,
                            ReleaseSourceType::Search,
                            ReleaseSourceType::UserInvokedSearch,
                            ReleaseSourceType::InteractiveSearch,
                            ReleaseSourceType::ReleasePush,
                        ]
                        .into_iter()
                        .find(|t| format!("{t:?}").eq_ignore_ascii_case(&n)),
                    })
                    .unwrap_or_default(),
                mapped_season_number: parsed.season_numbers.first().copied(),
                parsed_episode_info: parsed.clone(),
                release,
                ..Default::default()
            };
            if validate_for_series_type(&parsed, series, false) {
                match parsing.map_to_series(&parsed, series).await {
                    Ok(mapped) => {
                        remote.mapped_season_number = mapped.mapped_season_number;
                        remote.episodes = mapped.episodes;
                    }
                    Err(e) => tracing::debug!(error = %e, "unable to map pending release"),
                }
            }
            aggregator.augment(&mut remote).await;
            out.push(PendingRelease {
                id: row.id,
                title: row.title.clone(),
                added: row.added,
                reason: PendingReleaseReason::from_i32(row.reason).unwrap_or_default(),
                remote,
            });
        }
        Ok(out)
    }
}

enum EnumValue {
    Int(i32),
    Name(String),
}

fn enum_value(v: &serde_json::Value) -> Option<EnumValue> {
    match v {
        serde_json::Value::Number(n) => n
            .as_i64()
            .and_then(|i| i32::try_from(i).ok())
            .map(EnumValue::Int),
        serde_json::Value::String(s) => Some(match s.parse::<i32>() {
            Ok(i) => EnumValue::Int(i),
            Err(_) => EnumValue::Name(s.clone()),
        }),
        _ => None,
    }
}

/// A pending release with its remote episode.
#[derive(Debug, Clone)]
struct PendingRelease {
    id: i32,
    title: String,
    added: DateTime<Utc>,
    reason: PendingReleaseReason,
    remote: RemoteEpisode,
}

fn parsed_info(row: &PendingReleaseRow) -> ParsedEpisodeInfo {
    serde_json::from_value(row.parsed_episode_info.clone()).unwrap_or_default()
}

/// `GetQueueId(pendingRelease, episode)`.
pub fn pending_queue_id(pending_release_id: i32, episode_id: i32) -> i32 {
    hash_int31(&format!("pending-{pending_release_id}-ep{episode_id}"))
}

/// Position of a quality in a profile's `Items` (groups share their index);
/// `-1` when absent. Higher is better.
pub fn quality_index(items: &[serde_json::Value], quality_id: i32) -> i32 {
    for (i, item) in items.iter().enumerate() {
        let index = i32::try_from(i).unwrap_or(i32::MAX);
        let direct = item.get("quality").and_then(quality_id_of);
        if direct == Some(quality_id) {
            return index;
        }
        if let Some(children) = item.get("items").and_then(|v| v.as_array()) {
            if children
                .iter()
                .any(|c| c.get("quality").and_then(quality_id_of) == Some(quality_id))
            {
                return index;
            }
        }
    }
    -1
}

fn quality_id_of(v: &serde_json::Value) -> Option<i32> {
    v.as_i64()
        .or_else(|| v.get("id").and_then(|i| i.as_i64()))
        .and_then(|i| i32::try_from(i).ok())
}

async fn config_int(ctx: &AppContext, key: &str, default: i32) -> i32 {
    ConfigRepository::new(ctx.main_db().pool())
        .get_value(key)
        .await
        .ok()
        .flatten()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn queue_item(q: QueueEntry) -> QueueItem {
    QueueItem {
        remote_episode: q.remote_episode,
        size: q.size,
        tracked_download_state: q.tracked_download_state,
    }
}

#[async_trait]
impl QueueLookup for QueueService {
    async fn queue(&self) -> PortResult<Vec<QueueItem>> {
        Ok(self.tracked_queue().into_iter().map(queue_item).collect())
    }
}

#[async_trait]
impl PendingReleaseLookup for QueueService {
    async fn pending_queue(&self) -> PortResult<Vec<RemoteEpisode>> {
        Ok(self
            .pending_releases()
            .await
            .map_err(Box::new)?
            .into_iter()
            .map(|p| p.remote)
            .collect())
    }

    async fn oldest_pending_release(
        &self,
        series_id: SeriesId,
        episode_ids: &[EpisodeId],
    ) -> PortResult<Option<RemoteEpisode>> {
        let now = Utc::now();
        Ok(self
            .pending_releases()
            .await
            .map_err(Box::new)?
            .into_iter()
            .map(|p| p.remote)
            .filter(|r| r.series.as_ref().is_some_and(|s| s.id == series_id))
            .filter(|r| r.episodes.iter().any(|e| episode_ids.contains(&e.id)))
            .max_by(|a, b| {
                a.release
                    .age_hours(now)
                    .partial_cmp(&b.release.age_hours(now))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quality_index_handles_groups() {
        let items = vec![
            json!({"quality": 1, "items": [], "allowed": true}),
            json!({"id": 1000, "name": "g", "items": [{"quality": 4}, {"quality": 9}]}),
        ];
        assert_eq!(quality_index(&items, 1), 0);
        assert_eq!(quality_index(&items, 9), 1);
        assert_eq!(quality_index(&items, 7), -1);
    }
}
