//! Activity services over an in-memory database: history recording and
//! lookups, blocklist matching, marking as failed, tracked downloads with a
//! fake download client, queue ids, removal and pending releases.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use sonarr_core::app::AppContext;
use sonarr_core::decision::ports::{
    BlocklistLookup, EpisodeHistoryEventType, HistoryLookup, PendingReleaseLookup, QueueLookup,
    TrackedDownloadState,
};
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::{
    DownloadProtocol, Episode, Language, Quality, QualityModel, ReleaseInfo, RemoteEpisode, Series,
};
use sonarr_core::services::activity::blocklist::{BlocklistItem, BlocklistService};
use sonarr_core::services::activity::download_clients::pin_client;
use sonarr_core::services::activity::failed::mark_as_failed_history;
use sonarr_core::services::activity::hash::hash_int31;
use sonarr_core::services::activity::history::{EpisodeGrabbed, HistoryService};
use sonarr_core::services::activity::queue::{
    pending_queue_id, QueueService, QueueStatus, RemoveOptions,
};
use sonarr_core::services::activity::tracked::{self, refresh_tracked_downloads};
use sonarr_db::repositories::media::{
    EpisodeRepository, EpisodeRow, PendingReleaseRepository, PendingReleaseRow, SeriesRepository,
    SeriesRow,
};
use sonarr_db::repositories::providers::{DownloadClientRepository, DownloadClientRow};
use sonarr_db::{Database, DbKind};
use sonarr_download::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, RemoteRelease,
    ValidationFailure,
};

async fn context() -> (AppContext, tempfile::TempDir) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, dir.path(), reqwest::Client::new());
    (ctx, dir)
}

/// Inserts "Series Title" with S01E01 and S01E02; returns (series, episodes).
async fn seed_series(ctx: &AppContext) -> (Series, Vec<Episode>) {
    let pool = ctx.main_db().pool();
    let row = SeriesRow {
        tvdb_id: 1234,
        title: "Series Title".into(),
        clean_title: "seriestitle".into(),
        sort_title: Some("series title".into()),
        title_slug: Some("series-title".into()),
        path: "/tv/Series Title".into(),
        images: serde_json::json!([]),
        monitored: true,
        quality_profile_id: 1,
        year: 2020,
        added: Utc::now(),
        ..Default::default()
    };
    let series_id = SeriesRepository::new(pool).insert(&row).await.unwrap();
    let repo = EpisodeRepository::new(pool);
    let mut episodes = Vec::new();
    for n in 1..=2 {
        let id = repo
            .insert(&EpisodeRow {
                series_id,
                season_number: 1,
                episode_number: n,
                title: Some(format!("Episode {n}")),
                monitored: true,
                ..Default::default()
            })
            .await
            .unwrap();
        episodes.push(Episode {
            id: EpisodeId::new(id),
            series_id: SeriesId::new(series_id),
            season_number: 1,
            episode_number: n,
            ..Default::default()
        });
    }
    let series = Series {
        id: SeriesId::new(series_id),
        title: "Series Title".into(),
        ..Default::default()
    };
    (series, episodes)
}

fn remote(series: &Series, episodes: &[Episode], protocol: DownloadProtocol) -> RemoteEpisode {
    let mut r = RemoteEpisode {
        series: Some(series.clone()),
        episodes: episodes.to_vec(),
        languages: vec![Language::ENGLISH],
        ..Default::default()
    };
    r.release = ReleaseInfo {
        title: "Series.Title.S01E01.720p.HDTV-GRP".into(),
        indexer: "MyIndexer".into(),
        size: 1000,
        download_protocol: protocol,
        publish_date: Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap(),
        info_hash: (protocol == DownloadProtocol::Torrent).then(|| "ABCDEF".to_string()),
        ..Default::default()
    };
    r.parsed_episode_info.quality = QualityModel::from(Quality::HDTV_720P);
    r.parsed_episode_info.release_group = Some("GRP".into());
    r
}

async fn grab(ctx: &AppContext, remote: &RemoteEpisode, download_id: &str) {
    HistoryService::new(ctx)
        .record_grabbed(&EpisodeGrabbed {
            remote_episode: remote,
            download_client: "Sabnzbd".into(),
            download_client_name: "SAB".into(),
            download_client_id: 1,
            download_id: Some(download_id.into()),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn records_grabbed_history_per_episode_with_upstream_keys() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    let r = remote(&series, &episodes, DownloadProtocol::Usenet);
    grab(&ctx, &r, "SAB_1").await;

    let history = HistoryService::new(&ctx);
    let items = history.find_by_download_id("SAB_1").await.unwrap();
    assert_eq!(items.len(), 2);
    let first = &items[0];
    assert_eq!(first.event_type, EpisodeHistoryEventType::Grabbed);
    assert_eq!(first.source_title, "Series.Title.S01E01.720p.HDTV-GRP");
    assert_eq!(first.quality.quality, Quality::HDTV_720P);
    assert_eq!(first.languages, vec![Language::ENGLISH]);
    for key in [
        "indexer",
        "downloadClient",
        "downloadClientName",
        "publishedDate",
        "size",
        "protocol",
        "releaseGroup",
        "indexerFlags",
        "releaseType",
    ] {
        assert!(first.data.contains_key(key), "missing data key {key}");
    }
    assert_eq!(first.data_value("Indexer"), Some("MyIndexer"));
    assert_eq!(
        first.data_value("publishedDate"),
        Some("2024-01-02T03:04:05Z")
    );
    assert_eq!(first.data_value("protocol"), Some("1"));

    // HistoryLookup port.
    let recent = HistoryLookup::most_recent_for_episode(&history, episodes[1].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recent.episode_id, episodes[1].id);
    assert_eq!(
        recent.data.get("indexer").map(String::as_str),
        Some("MyIndexer")
    );

    // Joined series query.
    let by_series = history.get_by_series(series.id, None).await.unwrap();
    assert_eq!(by_series.len(), 2);
    assert_eq!(by_series[0].series.title, "Series Title");
}

#[tokio::test]
async fn blocklist_matching_rules() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    let svc = BlocklistService::new(&ctx);

    let usenet = remote(&series, &episodes, DownloadProtocol::Usenet);
    svc.block(&usenet, "bad", None).await.unwrap();
    assert!(svc.blocklisted(series.id, &usenet.release).await.unwrap());
    // Same title, different publish date: a different NZB.
    let mut other_date = usenet.release.clone();
    other_date.publish_date = Utc::now();
    assert!(!svc.blocklisted(series.id, &other_date).await.unwrap());
    // Different indexer.
    let mut other_indexer = usenet.release.clone();
    other_indexer.indexer = "Other".into();
    assert!(!svc.blocklisted(series.id, &other_indexer).await.unwrap());
    // Usenet entries never match torrents.
    let mut as_torrent = usenet.release.clone();
    as_torrent.download_protocol = DownloadProtocol::Torrent;
    assert!(!svc.blocklisted(series.id, &as_torrent).await.unwrap());

    let torrent = remote(&series, &episodes, DownloadProtocol::Torrent);
    let mut torrent_entry = torrent.clone();
    torrent_entry.release.title = "Another.Release.S01E02".into();
    svc.block(&torrent_entry, "bad", None).await.unwrap();
    // Matched by info hash (case-insensitive), whatever the title.
    let mut by_hash = torrent.release.clone();
    by_hash.info_hash = Some("abcdef".into());
    assert!(svc.blocklisted(series.id, &by_hash).await.unwrap());
    assert!(svc
        .blocklisted_torrent_hash(series.id, "ABCDEF")
        .await
        .unwrap());
    // Without hash: title + same indexer.
    let mut no_hash = torrent_entry.release.clone();
    no_hash.info_hash = None;
    assert!(BlocklistLookup::is_blocklisted(&svc, series.id, &no_hash)
        .await
        .unwrap());
    no_hash.indexer = "Other".into();
    assert!(!svc.blocklisted(series.id, &no_hash).await.unwrap());
    // Other series.
    assert!(!svc.blocklisted(SeriesId::new(999), &by_hash).await.unwrap());
    // Torrent download-client port.
    assert!(
        sonarr_download::TorrentBlocklist::is_blocklisted_torrent_hash(
            &svc,
            series.id.get(),
            "ABCDEF"
        )
        .await
    );

    // Entry without indexer matches any indexer.
    svc.insert(&BlocklistItem {
        series_id: series.id,
        source_title: "No.Indexer.S01E01".into(),
        protocol: DownloadProtocol::Usenet,
        published_date: Some(usenet.release.publish_date),
        date: Utc::now(),
        ..Default::default()
    })
    .await
    .unwrap();
    let mut any = usenet.release.clone();
    any.title = "No.Indexer.S01E01".into();
    any.indexer = "Whatever".into();
    assert!(svc.blocklisted(series.id, &any).await.unwrap());

    let all = svc.all().await.unwrap();
    assert_eq!(all.len(), 3);
    svc.delete_many(&[all[0].id, all[1].id]).await.unwrap();
    assert_eq!(svc.all().await.unwrap().len(), 1);
    svc.clear().await.unwrap();
    assert!(svc.all().await.unwrap().is_empty());
}

#[tokio::test]
async fn mark_as_failed_records_history_and_blocklist() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    let r = remote(&series, &episodes, DownloadProtocol::Usenet);
    grab(&ctx, &r, "SAB_2").await;
    let history = HistoryService::new(&ctx);
    let grabbed = history.find_by_download_id("SAB_2").await.unwrap();

    mark_as_failed_history(&ctx, grabbed[0].id, None, None, false)
        .await
        .unwrap();

    let failed = history
        .find("SAB_2", EpisodeHistoryEventType::DownloadFailed)
        .await
        .unwrap();
    assert_eq!(failed.len(), 2);
    assert_eq!(
        failed[0].data_value("message"),
        Some("Manually marked as failed")
    );
    assert_eq!(failed[0].data_value("indexer"), Some("MyIndexer"));

    let blocklist = BlocklistService::new(&ctx);
    let entries = blocklist.all().await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].episode_ids.len(), 2);
    assert_eq!(entries[0].protocol, DownloadProtocol::Usenet);
    assert_eq!(entries[0].published_date, Some(r.release.publish_date));
    assert!(blocklist.blocklisted(series.id, &r.release).await.unwrap());

    // Not grabbed and no download id: an error.
    let missing = mark_as_failed_history(&ctx, 9999, None, None, false).await;
    assert!(missing.is_err());
}

/// A download client returning fixed items and recording removals.
struct FakeClient {
    definition: DownloadClientDefinition,
    items: Mutex<Vec<DownloadClientItem>>,
    removed: Mutex<Vec<String>>,
    removed_paths: Mutex<Vec<Option<String>>>,
}

#[async_trait]
impl DownloadClient for FakeClient {
    fn name(&self) -> &str {
        "Fake"
    }
    fn protocol(&self) -> sonarr_download::DownloadProtocol {
        sonarr_download::DownloadProtocol::Usenet
    }
    fn definition(&self) -> &DownloadClientDefinition {
        &self.definition
    }
    async fn download(&self, _: &RemoteRelease) -> Result<Option<String>, DownloadClientError> {
        Ok(None)
    }
    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        Ok(self.items.lock().unwrap().clone())
    }
    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        _: bool,
    ) -> Result<(), DownloadClientError> {
        self.removed.lock().unwrap().push(item.download_id.clone());
        self.removed_paths
            .lock()
            .unwrap()
            .push(item.output_path.clone());
        Ok(())
    }
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo::default())
    }
    async fn validate(&self) -> Vec<ValidationFailure> {
        Vec::new()
    }
}

fn item(client_id: i32, id: &str, title: &str, remaining: u64) -> DownloadClientItem {
    DownloadClientItem {
        client_info: DownloadClientItemClientInfo {
            protocol: sonarr_download::DownloadProtocol::Usenet,
            type_name: "Fake".into(),
            id: client_id,
            name: "Fake SAB".into(),
            ..Default::default()
        },
        download_id: id.into(),
        title: title.into(),
        total_size: 1000,
        remaining_size: 400,
        remaining_time: Some(std::time::Duration::from_secs(remaining)),
        status: DownloadItemStatus::Downloading,
        can_be_removed: true,
        can_move_files: true,
        ..Default::default()
    }
}

async fn fake_client(ctx: &AppContext, items: Vec<DownloadClientItem>) -> (i32, Arc<FakeClient>) {
    fake_client_with(ctx, items, serde_json::json!({})).await
}

async fn fake_client_with(
    ctx: &AppContext,
    items: Vec<DownloadClientItem>,
    settings: serde_json::Value,
) -> (i32, Arc<FakeClient>) {
    let mut row = DownloadClientRow {
        enable: true,
        name: "Fake SAB".into(),
        implementation: "Sabnzbd".into(),
        config_contract: "SabnzbdSettings".into(),
        settings,
        priority: 1,
        remove_completed_downloads: true,
        remove_failed_downloads: true,
        ..Default::default()
    };
    let id = DownloadClientRepository::new(ctx.main_db().pool())
        .insert(&mut row)
        .await
        .unwrap();
    let items = items
        .into_iter()
        .map(|mut i| {
            i.client_info.id = id;
            i
        })
        .collect();
    let client = Arc::new(FakeClient {
        definition: DownloadClientDefinition {
            id,
            name: "Fake SAB".into(),
            ..Default::default()
        },
        items: Mutex::new(items),
        removed: Mutex::new(Vec::new()),
        removed_paths: Mutex::new(Vec::new()),
    });
    pin_client(ctx, id, client.clone());
    (id, client)
}

/// Real-client finding: the queue showed the client's own output path
/// (`/downloads/...` inside its container) and queue removal passed that
/// path to the client for data deletion; upstream clients remap output
/// paths to local paths in `GetItems`.
#[tokio::test]
async fn queue_shows_and_removes_by_the_remapped_local_path() {
    let (ctx, _dir) = context().await;
    seed_series(&ctx).await;
    let local = tempfile::tempdir().unwrap();
    let local_path = local.path().to_string_lossy().to_string();
    sonarr_core::services::settings::RemotePathMappingService::new(&ctx)
        .add(&sonarr_core::disk::RemotePathMapping {
            host: "sab".into(),
            remote_path: "/downloads".into(),
            local_path: local_path.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut it = item(0, "SAB_P", "Series.Title.S01E01.720p.HDTV-GRP", 30);
    it.output_path = Some("/downloads/tv/Series.Title.S01E01.720p.HDTV-GRP".into());
    let (_, client) = fake_client_with(&ctx, vec![it], serde_json::json!({"host": "sab"})).await;

    refresh_tracked_downloads(&ctx).await.unwrap();

    let queue = QueueService::new(&ctx);
    let entries = queue.tracked_queue();
    assert_eq!(entries.len(), 1);
    let expected = std::path::Path::new(&local_path)
        .join("tv/Series.Title.S01E01.720p.HDTV-GRP")
        .to_string_lossy()
        .to_string();
    assert_eq!(entries[0].output_path.as_deref(), Some(expected.as_str()));

    queue
        .remove(entries[0].id, RemoveOptions::default())
        .await
        .unwrap();
    assert_eq!(
        client.removed_paths.lock().unwrap().as_slice(),
        [Some(expected)]
    );
}

#[tokio::test]
async fn tracks_downloads_and_builds_the_queue() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    let (client_id, client) = fake_client(
        &ctx,
        vec![
            item(0, "SAB_A", "Series.Title.S01E01.720p.HDTV-GRP", 30),
            item(0, "SAB_B", "Totally.Unknown.Show.S03E04.1080p.WEB-DL", 10),
        ],
    )
    .await;
    let mut events = ctx.events().subscribe();

    refresh_tracked_downloads(&ctx).await.unwrap();

    let queue = QueueService::new(&ctx);
    let entries = queue.tracked_queue();
    assert_eq!(entries.len(), 2);
    // Ordered by time left.
    assert_eq!(entries[0].download_id.as_deref(), Some("SAB_B"));
    let known = &entries[1];
    assert_eq!(known.series.as_ref().map(|s| s.id), Some(series.id));
    assert_eq!(known.episode.as_ref().map(|e| e.id), Some(episodes[0].id));
    assert_eq!(
        known.id,
        hash_int31(&format!(
            "trackedDownload-{client_id}-SAB_A-ep{}",
            episodes[0].id
        ))
    );
    assert_eq!(known.status, QueueStatus::Downloading);
    assert_eq!(
        known.tracked_download_state,
        Some(TrackedDownloadState::Downloading)
    );
    assert_eq!(known.title, "Series.Title.S01E01.720p.HDTV-GRP");
    assert_eq!(known.download_client.as_deref(), Some("Fake SAB"));
    assert_eq!(known.size_left, 400.0);
    assert!(known.estimated_completion_time.is_some());
    let unknown = &entries[0];
    assert!(unknown.series.is_none());
    assert_eq!(
        unknown.id,
        hash_int31(&format!("trackedDownload-{client_id}-SAB_B-ep0"))
    );

    let status = queue.status().await.unwrap();
    assert_eq!(
        (status.total_count, status.count, status.unknown_count),
        (2, 1, 1)
    );

    // QueueLookup port.
    let items = QueueLookup::queue(&queue).await.unwrap();
    assert_eq!(items.len(), 2);

    // Queue events were published.
    let mut names = Vec::new();
    while let Ok(e) = events.try_recv() {
        names.push(e.name);
    }
    assert!(names.contains(&"queue".to_string()));
    assert!(names.contains(&"queue/status".to_string()));

    // Removing without client removal or blocklisting ignores the download.
    queue
        .remove(
            known.id,
            RemoveOptions {
                remove_from_client: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let ignored = HistoryService::new(&ctx)
        .find("SAB_A", EpisodeHistoryEventType::DownloadIgnored)
        .await
        .unwrap();
    assert_eq!(ignored.len(), 1);
    assert!(tracked::store(&ctx).find("SAB_A").is_none());
    assert_eq!(queue.tracked_queue().len(), 1);

    // Removing from the client calls the client.
    queue
        .remove(unknown.id, RemoveOptions::default())
        .await
        .unwrap();
    assert_eq!(
        client.removed.lock().unwrap().as_slice(),
        ["SAB_B".to_string()]
    );
    assert!(queue.tracked_queue().is_empty());

    // The ignored download stays out of the queue on the next refresh.
    refresh_tracked_downloads(&ctx).await.unwrap();
    let ids: Vec<_> = queue
        .tracked_queue()
        .into_iter()
        .filter_map(|e| e.download_id)
        .collect();
    assert_eq!(ids, vec!["SAB_B".to_string()]);

    // Unknown queue ids are a not-found error.
    assert!(queue.remove(12345, RemoveOptions::default()).await.is_err());
}

#[tokio::test]
async fn matches_downloads_through_grab_history_first() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    // The client renamed the job; only the grab history knows the episode.
    let r = remote(&series, &episodes[1..], DownloadProtocol::Usenet);
    let mut r = r;
    r.release.title = "Series.Title.S01E02.720p.HDTV-GRP".into();
    grab(&ctx, &r, "SAB_H").await;
    fake_client(&ctx, vec![item(0, "SAB_H", "job_12345", 5)]).await;

    refresh_tracked_downloads(&ctx).await.unwrap();

    let t = tracked::store(&ctx).find("SAB_H").unwrap();
    let remote = t.remote_episode.unwrap();
    assert_eq!(remote.series.map(|s| s.id), Some(series.id));
    assert_eq!(
        remote.episodes.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![episodes[1].id]
    );
    assert_eq!(t.indexer.as_deref(), Some("MyIndexer"));
    assert!(t.added.is_some());
}

#[tokio::test]
async fn failed_items_become_failed_pending() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    grab(
        &ctx,
        &remote(&series, &episodes[..1], DownloadProtocol::Usenet),
        "SAB_F",
    )
    .await;
    let mut failed = item(0, "SAB_F", "Series.Title.S01E01.720p.HDTV-GRP", 0);
    failed.status = DownloadItemStatus::Failed;
    let mut foreign = item(0, "SAB_X", "Series.Title.S01E02.720p.HDTV-GRP", 0);
    foreign.status = DownloadItemStatus::Failed;
    let (_, client) = fake_client(&ctx, vec![failed, foreign]).await;

    refresh_tracked_downloads(&ctx).await.unwrap();
    let store = tracked::store(&ctx);
    assert_eq!(
        store.find("SAB_F").unwrap().state,
        TrackedDownloadState::FailedPending
    );
    // Not grabbed by Sonarr: only a warning.
    let x = store.find("SAB_X").unwrap();
    assert_eq!(x.state, TrackedDownloadState::Downloading);
    assert_eq!(x.status_messages.len(), 1);

    tracked::process_monitored_downloads(&ctx).await.unwrap();
    assert_eq!(
        store.find("SAB_F").unwrap().state,
        TrackedDownloadState::Failed
    );
    assert_eq!(BlocklistService::new(&ctx).all().await.unwrap().len(), 1);
    assert_eq!(
        client.removed.lock().unwrap().as_slice(),
        ["SAB_F".to_string()]
    );
}

#[tokio::test]
async fn pending_releases_appear_in_the_queue() {
    let (ctx, _dir) = context().await;
    let (series, episodes) = seed_series(&ctx).await;
    let parsed = sonarr_parser::title::parse_title("Series.Title.S01E02.720p.HDTV-GRP").unwrap();
    let release = ReleaseInfo {
        title: "Series.Title.S01E02.720p.HDTV-GRP".into(),
        indexer: "MyIndexer".into(),
        size: 500,
        download_protocol: DownloadProtocol::Usenet,
        publish_date: Utc::now(),
        ..Default::default()
    };
    let id = PendingReleaseRepository::new(ctx.main_db().pool())
        .insert(&PendingReleaseRow {
            series_id: series.id.get(),
            title: release.title.clone(),
            added: Utc::now(),
            parsed_episode_info: serde_json::to_value(&parsed).unwrap(),
            release: serde_json::to_value(&release).unwrap(),
            reason: 0,
            additional_info: None,
            ..Default::default()
        })
        .await
        .unwrap();

    let queue = QueueService::new(&ctx);
    let pending = queue.pending_queue().await.unwrap();
    assert_eq!(pending.len(), 1);
    let p = &pending[0];
    assert_eq!(p.id, pending_queue_id(id, episodes[1].id.get()));
    assert_eq!(p.status, QueueStatus::Delay);
    assert_eq!(p.episode.as_ref().map(|e| e.id), Some(episodes[1].id));
    assert_eq!(p.size, 500.0);
    assert!(p.tracked_download_status.is_none());
    assert_eq!(queue.status().await.unwrap().count, 1);

    let remotes = PendingReleaseLookup::pending_queue(&queue).await.unwrap();
    assert_eq!(remotes.len(), 1);
    let oldest = queue
        .oldest_pending_release(series.id, &[episodes[1].id])
        .await
        .unwrap();
    assert!(oldest.is_some());

    // Grabbing is not available yet; removing deletes the row and can blocklist.
    assert!(queue.grab(p.id).await.is_err());
    queue
        .remove(
            p.id,
            RemoveOptions {
                blocklist: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(queue.pending_queue().await.unwrap().is_empty());
    assert_eq!(BlocklistService::new(&ctx).all().await.unwrap().len(), 1);
}

#[test]
fn queue_id_matches_upstream_hash() {
    // SHA-1("abc") starts a9 99 3e 36.
    assert_eq!(hash_int31("abc"), 0x363e_99a9);
}
