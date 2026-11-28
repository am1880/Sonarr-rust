//! Import flows on temporary folders and an in-memory database: disk scans,
//! completed and failed downloads, upgrades, rejections, failure paths and
//! manual import. Media info is injected (ffprobe is not needed).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use sonarr_core::app::{AppContext, ResourceAction, ResourceEvent};
use sonarr_core::decision::ports::{EpisodeHistoryEventType, TrackedDownloadState};
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::{
    DownloadProtocol, Episode, Language, MediaInfo, MediaInfoAudioStream, Quality, QualityModel,
    ReleaseInfo, RemoteEpisode, Series,
};
use sonarr_core::services::activity::blocklist::BlocklistService;
use sonarr_core::services::activity::download_clients::pin_client;
use sonarr_core::services::activity::download_history::{
    DownloadHistoryEventType, DownloadHistoryService,
};
use sonarr_core::services::activity::history::{EpisodeGrabbed, EpisodeHistory, HistoryService};
use sonarr_core::services::activity::tracked::{self, refresh_tracked_downloads};
use sonarr_core::services::commands::types::{ImportMode, ManualImport, ManualImportFile};
use sonarr_core::services::commands::{
    CommandBody, CommandPriority, CommandQueueManager, CommandTrigger,
};
use sonarr_core::services::episodes::{EpisodeFileService, EpisodeService};
use sonarr_core::services::imports::decision_maker::{get_import_decisions, DecisionRequest};
use sonarr_core::services::imports::disk_scan::scan;
use sonarr_core::services::imports::downloaded::process_path;
use sonarr_core::services::imports::events::{on_series_scanned, SeriesScanSkippedReason};
use sonarr_core::services::imports::manual::{media_files, reprocess_item, ReprocessRequest};
use sonarr_core::services::imports::{
    self as imports, set_media_info_provider, ImportEnv, ImportRejectionReason, ImportResultType,
    MediaInfoProvider,
};
use sonarr_core::services::series::SeriesService;
use sonarr_core::services::settings::ConfigService;
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow, SeriesRepository, SeriesRow};
use sonarr_db::repositories::profiles::{
    QualityProfileRepository, RootFolderRepository, RootFolderRow,
};
use sonarr_db::repositories::providers::{DownloadClientRepository, DownloadClientRow};
use sonarr_db::{Database, DbKind};
use sonarr_download::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus, RemoteRelease,
    ValidationFailure,
};

// ---- Fixture ----------------------------------------------------------------

/// Media info by file name: "sample" files run 20 seconds, others 45 minutes.
struct FakeMediaInfo;

#[async_trait]
impl MediaInfoProvider for FakeMediaInfo {
    async fn media_info(&self, path: &str) -> Option<MediaInfo> {
        let run_time = if path.to_lowercase().contains("sample") {
            Duration::from_secs(20)
        } else {
            Duration::from_secs(45 * 60)
        };
        // SD files report an SD resolution (media info outranks the name).
        let (width, height) = if path.contains("SDTV") {
            (720, 480)
        } else {
            (1280, 720)
        };
        Some(MediaInfo {
            schema_revision: 14,
            width,
            height,
            run_time,
            audio_streams: vec![MediaInfoAudioStream {
                language: Some("eng".into()),
                channels: 2,
                ..Default::default()
            }],
            ..Default::default()
        })
    }
}

struct Fixture {
    ctx: AppContext,
    _dir: tempfile::TempDir,
    root: PathBuf,
    tv: PathBuf,
    downloads: PathBuf,
    series: Series,
    episodes: Vec<Episode>,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl Fixture {
    async fn new() -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let ctx = AppContext::new(db, None, root.join("config"), reqwest::Client::new());
        sonarr_core::services::settings::on_startup(&ctx)
            .await
            .unwrap();
        set_media_info_provider(&ctx, Arc::new(FakeMediaInfo));
        let config = ConfigService::new(&ctx);
        config
            .set_value("SkipFreeSpaceCheckWhenImporting", "True")
            .await
            .unwrap();

        let tv = root.join("tv");
        let downloads = root.join("downloads");
        std::fs::create_dir_all(&tv).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        let pool = ctx.main_db().pool();
        RootFolderRepository::new(pool)
            .insert(RootFolderRow {
                id: 0,
                path: s(&tv),
            })
            .await
            .unwrap();

        let profile_id = QualityProfileRepository::new(pool).all().await.unwrap()[0].id;
        let series_path = tv.join("Series Title");
        let series_id = SeriesRepository::new(pool)
            .insert(&SeriesRow {
                tvdb_id: 1234,
                title: "Series Title".into(),
                clean_title: "seriestitle".into(),
                sort_title: Some("series title".into()),
                title_slug: Some("series-title".into()),
                path: s(&series_path),
                images: serde_json::json!([]),
                monitored: true,
                season_folder: true,
                runtime: 45,
                quality_profile_id: profile_id,
                original_language: 1,
                year: 2020,
                added: Utc::now(),
                ..Default::default()
            })
            .await
            .unwrap();
        let repo = EpisodeRepository::new(pool);
        for n in 1..=3 {
            repo.insert(&EpisodeRow {
                series_id,
                season_number: 1,
                episode_number: n,
                title: Some(format!("Episode {n}")),
                monitored: true,
                air_date_utc: Some(Utc.with_ymd_and_hms(2020, 1, n as u32, 1, 0, 0).unwrap()),
                air_date: Some(format!("2020-01-{n:02}")),
                ..Default::default()
            })
            .await
            .unwrap();
        }
        let series = SeriesService::new(&ctx)
            .get(SeriesId::new(series_id))
            .await
            .unwrap();
        let episodes = EpisodeService::new(&ctx)
            .by_series(series.id)
            .await
            .unwrap();
        Self {
            ctx,
            _dir: dir,
            root,
            tv,
            downloads,
            series,
            episodes,
        }
    }

    async fn env(&self) -> ImportEnv {
        ImportEnv::load(&self.ctx).await.unwrap()
    }

    fn series_path(&self) -> PathBuf {
        PathBuf::from(&self.series.path)
    }

    async fn files(&self) -> Vec<sonarr_core::models::EpisodeFile> {
        EpisodeFileService::new(&self.ctx)
            .by_series(self.series.id)
            .await
            .unwrap()
    }

    async fn episode(&self, n: usize) -> Episode {
        EpisodeService::new(&self.ctx)
            .get(self.episodes[n].id)
            .await
            .unwrap()
    }

    async fn grab(&self, episodes: &[Episode], title: &str, download_id: &str) {
        let mut remote = RemoteEpisode {
            series: Some(self.series.clone()),
            episodes: episodes.to_vec(),
            languages: vec![Language::ENGLISH],
            ..Default::default()
        };
        remote.release = ReleaseInfo {
            title: title.into(),
            indexer: "MyIndexer".into(),
            size: 1000,
            download_protocol: DownloadProtocol::Usenet,
            publish_date: Utc::now(),
            ..Default::default()
        };
        remote.parsed_episode_info = sonarr_parser::title::parse_title(title).unwrap();
        HistoryService::new(&self.ctx)
            .record_grabbed(&EpisodeGrabbed {
                remote_episode: &remote,
                download_client: "Fake".into(),
                download_client_name: "Fake Client".into(),
                download_client_id: 1,
                download_id: Some(download_id.into()),
            })
            .await
            .unwrap();
        DownloadHistoryService::new(&self.ctx)
            .record_grabbed(&EpisodeGrabbed {
                remote_episode: &remote,
                download_client: "Fake".into(),
                download_client_name: "Fake Client".into(),
                download_client_id: 1,
                download_id: Some(download_id.into()),
            })
            .await
            .unwrap();
    }
}

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![7u8; bytes]).unwrap();
}

fn drain(rx: &mut tokio::sync::broadcast::Receiver<ResourceEvent>) -> Vec<ResourceEvent> {
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(e);
    }
    out
}

// ---- Fake download client -----------------------------------------------------

struct FakeClient {
    definition: DownloadClientDefinition,
    protocol: sonarr_download::DownloadProtocol,
    items: Mutex<Vec<DownloadClientItem>>,
    removed: Mutex<Vec<(String, bool)>>,
    imported: Mutex<Vec<String>>,
}

#[async_trait]
impl DownloadClient for FakeClient {
    fn name(&self) -> &str {
        "Fake"
    }
    fn protocol(&self) -> sonarr_download::DownloadProtocol {
        self.protocol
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
        delete_data: bool,
    ) -> Result<(), DownloadClientError> {
        self.removed
            .lock()
            .unwrap()
            .push((item.download_id.clone(), delete_data));
        Ok(())
    }
    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        self.imported.lock().unwrap().push(item.download_id.clone());
        Ok(())
    }
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo::default())
    }
    async fn validate(&self) -> Vec<ValidationFailure> {
        Vec::new()
    }
}

async fn fake_client(
    f: &Fixture,
    protocol: sonarr_download::DownloadProtocol,
    items: Vec<DownloadClientItem>,
) -> Arc<FakeClient> {
    let id = DownloadClientRepository::new(f.ctx.main_db().pool())
        .insert(&mut DownloadClientRow {
            enable: true,
            name: "Fake Client".into(),
            implementation: "Sabnzbd".into(),
            config_contract: "SabnzbdSettings".into(),
            settings: serde_json::json!({}),
            priority: 1,
            remove_completed_downloads: true,
            remove_failed_downloads: true,
            ..Default::default()
        })
        .await
        .unwrap();
    let items = items
        .into_iter()
        .map(|mut i| {
            i.client_info.id = id;
            i.client_info.protocol = protocol;
            i
        })
        .collect();
    let client = Arc::new(FakeClient {
        definition: DownloadClientDefinition {
            id,
            name: "Fake Client".into(),
            ..Default::default()
        },
        protocol,
        items: Mutex::new(items),
        removed: Mutex::new(Vec::new()),
        imported: Mutex::new(Vec::new()),
    });
    pin_client(&f.ctx, id, client.clone());
    client
}

fn completed_item(id: &str, title: &str, output: &Path, can_move: bool) -> DownloadClientItem {
    DownloadClientItem {
        client_info: DownloadClientItemClientInfo {
            type_name: "Fake".into(),
            name: "Fake Client".into(),
            ..Default::default()
        },
        download_id: id.into(),
        title: title.into(),
        total_size: 1000,
        output_path: Some(s(output)),
        status: DownloadItemStatus::Completed,
        can_be_removed: true,
        can_move_files: can_move,
        ..Default::default()
    }
}

// ---- Disk scan ------------------------------------------------------------------

#[tokio::test]
async fn rescan_imports_an_existing_file_in_place() {
    let f = Fixture::new().await;
    let file = f
        .series_path()
        .join("Season 1")
        .join("Series.Title.S01E01.720p.HDTV-GRP.mkv");
    write(&file, 2048);
    let mut events = f.ctx.events().subscribe();
    let scanned = Arc::new(Mutex::new(Vec::new()));
    let seen = scanned.clone();
    on_series_scanned(&f.ctx, move |_, e| {
        let seen = seen.clone();
        async move { seen.lock().unwrap().push(e.skipped) }
    });

    scan(&f.env().await, &f.series, None).await.unwrap();

    let files = f.files().await;
    assert_eq!(files.len(), 1);
    let row = &files[0];
    assert_eq!(
        row.relative_path,
        "Season 1/Series.Title.S01E01.720p.HDTV-GRP.mkv"
    );
    assert_eq!(row.size, 2048);
    assert_eq!(row.quality.quality, Quality::HDTV_720P);
    assert_eq!(row.release_group.as_deref(), Some("GRP"));
    assert!(row.media_info.is_some());
    assert!(file.exists(), "imported in place");
    assert_eq!(f.episode(0).await.episode_file_id, row.id);
    assert_eq!(f.episode(1).await.episode_file_id.get(), 0);
    // An existing file records no import history.
    assert!(HistoryService::new(&f.ctx)
        .find_by_episode_id(f.episodes[0].id)
        .await
        .unwrap()
        .is_empty());

    let events = drain(&mut events);
    assert!(events
        .iter()
        .any(|e| e.name == "episodefile" && e.action == ResourceAction::Updated));
    assert!(events.iter().any(|e| e.name == "episode"));
    assert!(events.iter().any(|e| e.name == "series"));
    assert_eq!(scanned.lock().unwrap().as_slice(), [None]);

    // Scanning again changes nothing.
    scan(&f.env().await, &f.series, None).await.unwrap();
    assert_eq!(f.files().await.len(), 1);
}

#[tokio::test]
async fn rescan_removes_rows_of_vanished_files() {
    let f = Fixture::new().await;
    let file = f
        .series_path()
        .join("Season 1")
        .join("Series.Title.S01E02.720p.HDTV-GRP.mkv");
    write(&file, 100);
    scan(&f.env().await, &f.series, None).await.unwrap();
    assert_eq!(f.files().await.len(), 1);
    // Keep the series folder (with another file) so the scan runs.
    write(&f.series_path().join("notes.txt"), 1);
    std::fs::remove_file(&file).unwrap();

    let mut events = f.ctx.events().subscribe();
    scan(&f.env().await, &f.series, None).await.unwrap();

    assert!(f.files().await.is_empty());
    let episode = f.episode(1).await;
    assert_eq!(episode.episode_file_id.get(), 0);
    assert!(episode.monitored, "missing files do not unmonitor");
    let events = drain(&mut events);
    assert!(events
        .iter()
        .any(|e| e.name == "episodefile" && e.action == ResourceAction::Deleted));
    // History records the deletion.
    let history = HistoryService::new(&f.ctx)
        .find_by_episode_id(f.episodes[1].id)
        .await
        .unwrap();
    assert_eq!(
        history[0].event_type,
        EpisodeHistoryEventType::EpisodeFileDeleted
    );
    assert_eq!(history[0].data_value("reason"), Some("MissingFromDisk"));
}

#[tokio::test]
async fn missing_root_folder_skips_the_scan_without_deleting_rows() {
    let f = Fixture::new().await;
    write(
        &f.series_path()
            .join("Season 1")
            .join("Series.Title.S01E01.720p.HDTV-GRP.mkv"),
        100,
    );
    scan(&f.env().await, &f.series, None).await.unwrap();
    assert_eq!(f.files().await.len(), 1);

    let skipped = Arc::new(Mutex::new(Vec::new()));
    let seen = skipped.clone();
    on_series_scanned(&f.ctx, move |_, e| {
        let seen = seen.clone();
        async move { seen.lock().unwrap().push(e.skipped) }
    });

    // The whole root folder disappears (an unmounted drive).
    let moved = f.root.join("unmounted");
    std::fs::rename(&f.tv, &moved).unwrap();
    scan(&f.env().await, &f.series, None).await.unwrap();
    assert_eq!(f.files().await.len(), 1, "rows are kept");
    assert!(f.episode(0).await.has_file());

    // An empty root folder (mount point without the mount) is skipped too.
    std::fs::create_dir_all(&f.tv).unwrap();
    scan(&f.env().await, &f.series, None).await.unwrap();
    assert_eq!(f.files().await.len(), 1, "rows are kept");

    assert_eq!(
        skipped.lock().unwrap().as_slice(),
        [
            Some(SeriesScanSkippedReason::RootFolderDoesNotExist),
            Some(SeriesScanSkippedReason::RootFolderIsEmpty)
        ]
    );
}

// ---- Completed downloads ------------------------------------------------------

#[tokio::test]
async fn completed_download_is_moved_into_the_series_folder() {
    let f = Fixture::new().await;
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    let source = folder.join(format!("{title}.mkv"));
    write(&source, 4096);
    f.grab(&f.episodes[..1], title, "SAB_1").await;
    let client = fake_client(
        &f,
        sonarr_download::DownloadProtocol::Usenet,
        vec![completed_item("SAB_1", title, &folder, true)],
    )
    .await;

    refresh_tracked_downloads(&f.ctx).await.unwrap();
    let store = tracked::store(&f.ctx);
    assert_eq!(
        store.find("SAB_1").unwrap().state,
        TrackedDownloadState::ImportPending
    );
    // Refreshing queued the processing command.
    assert!(CommandQueueManager::for_context(&f.ctx)
        .all()
        .iter()
        .any(|c| c.name == "ProcessMonitoredDownloads"));

    tracked::process_monitored_downloads(&f.ctx).await.unwrap();

    let t = store.find("SAB_1").unwrap();
    assert_eq!(t.state, TrackedDownloadState::Imported);
    let files = f.files().await;
    assert_eq!(files.len(), 1);
    let dest = f.series_path().join(&files[0].relative_path);
    assert!(dest.exists(), "{dest:?}");
    assert!(files[0].relative_path.starts_with("Season 1/"));
    assert_eq!(files[0].scene_name.as_deref(), Some(title));
    assert!(!source.exists(), "moved");
    assert!(!folder.exists(), "emptied download folder is removed");
    assert_eq!(f.episode(0).await.episode_file_id, files[0].id);

    let history = HistoryService::new(&f.ctx)
        .find_by_download_id("SAB_1")
        .await
        .unwrap();
    let imported = history
        .iter()
        .find(|h| h.event_type == EpisodeHistoryEventType::DownloadFolderImported)
        .unwrap();
    assert_eq!(imported.episode_id, f.episodes[0].id);
    assert_eq!(
        imported.data_value("droppedPath"),
        Some(s(&source).as_str())
    );
    assert_eq!(imported.data_value("importedPath"), Some(s(&dest).as_str()));
    assert_eq!(
        imported.data_value("downloadClientName"),
        Some("Fake Client")
    );

    let dh = DownloadHistoryService::new(&f.ctx)
        .find_by_download_id("SAB_1")
        .await
        .unwrap();
    assert!(dh
        .iter()
        .any(|h| h.event_type == DownloadHistoryEventType::FileImported));
    assert!(dh
        .iter()
        .any(|h| h.event_type == DownloadHistoryEventType::DownloadImported));
    assert_eq!(client.imported.lock().unwrap().as_slice(), ["SAB_1"]);
    assert_eq!(
        client.removed.lock().unwrap().as_slice(),
        [("SAB_1".to_string(), true)]
    );
    assert!(t.removed);
}

#[tokio::test]
async fn seeding_torrent_is_copied_and_the_source_kept() {
    let f = Fixture::new().await;
    let title = "Series.Title.S01E02.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    let source = folder.join(format!("{title}.mkv"));
    write(&source, 4096);
    f.grab(&f.episodes[1..2], title, "HASH2").await;
    let mut item = completed_item("HASH2", title, &folder, false);
    item.can_be_removed = false;
    let client = fake_client(&f, sonarr_download::DownloadProtocol::Torrent, vec![item]).await;

    refresh_tracked_downloads(&f.ctx).await.unwrap();
    tracked::process_monitored_downloads(&f.ctx).await.unwrap();

    let files = f.files().await;
    assert_eq!(files.len(), 1);
    let dest = f.series_path().join(&files[0].relative_path);
    assert!(dest.exists());
    assert!(source.exists(), "the torrent keeps seeding from its file");
    assert_eq!(std::fs::read(&dest).unwrap().len(), 4096);
    assert_eq!(
        tracked::store(&f.ctx).find("HASH2").unwrap().state,
        TrackedDownloadState::Imported
    );
    assert!(
        client.removed.lock().unwrap().is_empty(),
        "not removable yet"
    );
}

#[tokio::test]
async fn upgrade_replaces_the_old_file_and_recycles_it() {
    let f = Fixture::new().await;
    let bin = f.root.join("recycle");
    std::fs::create_dir_all(&bin).unwrap();
    ConfigService::new(&f.ctx)
        .set_value("RecycleBin", &s(&bin))
        .await
        .unwrap();

    let old = f
        .series_path()
        .join("Season 1")
        .join("Series.Title.S01E03.SDTV-OLD.mkv");
    write(&old, 10);
    scan(&f.env().await, &f.series, None).await.unwrap();
    let old_row = f.files().await.remove(0);
    assert_eq!(old_row.quality.quality, Quality::SDTV);

    let title = "Series.Title.S01E03.720p.HDTV-NEW";
    let source = f.downloads.join(title).join(format!("{title}.mkv"));
    write(&source, 4096);
    let results = process_path(
        &f.env().await,
        &s(&f.downloads.join(title)),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].result(),
        ImportResultType::Imported,
        "{:?}",
        results[0].errors
    );

    let files = f.files().await;
    assert_eq!(files.len(), 1);
    assert_ne!(files[0].id, old_row.id);
    assert_eq!(files[0].quality.quality, Quality::HDTV_720P);
    assert!(!old.exists());
    let recycled = bin
        .join("Series Title")
        .join("Season 1")
        .join("Series.Title.S01E03.SDTV-OLD.mkv");
    assert!(recycled.exists(), "old file is in the recycle bin");
    assert_eq!(f.episode(2).await.episode_file_id, files[0].id);
    assert!(f.series_path().join(&files[0].relative_path).exists());
}

#[tokio::test]
async fn a_lower_quality_is_not_an_upgrade() {
    let f = Fixture::new().await;
    write(
        &f.series_path()
            .join("Season 1")
            .join("Series.Title.S01E03.720p.HDTV-GRP.mkv"),
        10,
    );
    scan(&f.env().await, &f.series, None).await.unwrap();

    let title = "Series.Title.S01E03.SDTV-LOW";
    let source = f.downloads.join(title).join(format!("{title}.mkv"));
    write(&source, 100);
    let results = process_path(
        &f.env().await,
        &s(&f.downloads.join(title)),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(results[0].result(), ImportResultType::Rejected);
    assert_eq!(
        results[0].decision.rejections[0].reason,
        ImportRejectionReason::NotQualityUpgrade
    );
    assert_eq!(
        results[0].decision.rejections[0].message,
        "Not an upgrade for existing episode file(s). Existing quality: HDTV-720p. New Quality SDTV."
    );
    assert!(source.exists());
}

#[tokio::test]
async fn samples_and_already_imported_files_are_rejected() {
    let f = Fixture::new().await;
    let env = f.env().await;

    // Sample: the injected runtime is 20 seconds.
    let sample = f
        .downloads
        .join("Series.Title.S01E01.720p.HDTV-GRP")
        .join("Series.Title.S01E01.720p.HDTV-GRP.sample.mkv");
    write(&sample, 10);
    let decisions = get_import_decisions(
        &env,
        &[s(&sample)],
        &f.series,
        DecisionRequest {
            scene_source: true,
            ..Default::default()
        },
    )
    .await;
    let reasons: Vec<_> = decisions[0].rejections.iter().map(|r| r.reason).collect();
    assert_eq!(reasons, [ImportRejectionReason::Sample]);
    assert_eq!(decisions[0].rejections[0].message, "Sample");

    // Already imported: the episode has a file and the download was imported.
    let existing = f
        .series_path()
        .join("Season 1")
        .join("Series.Title.S01E02.720p.HDTV-GRP.mkv");
    write(&existing, 10);
    scan(&env, &f.series, None).await.unwrap();
    HistoryService::new(&f.ctx)
        .insert(&EpisodeHistory {
            episode_id: f.episodes[1].id,
            series_id: f.series.id,
            source_title: "Series.Title.S01E02.720p.HDTV-GRP".into(),
            date: Utc::now(),
            event_type: EpisodeHistoryEventType::DownloadFolderImported,
            download_id: Some("SAB_9".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let again = f
        .downloads
        .join("Series.Title.S01E02.720p.HDTV-GRP")
        .join("Series.Title.S01E02.720p.HDTV-GRP.mkv");
    write(&again, 10);
    let item = completed_item(
        "SAB_9",
        "Series.Title.S01E02.720p.HDTV-GRP",
        again.parent().unwrap(),
        true,
    );
    let decisions = get_import_decisions(
        &env,
        &[s(&again)],
        &f.series,
        DecisionRequest {
            download_client_item: Some(&item),
            scene_source: true,
            ..Default::default()
        },
    )
    .await;
    let rejection = decisions[0]
        .rejections
        .iter()
        .find(|r| r.reason == ImportRejectionReason::EpisodeAlreadyImported)
        .expect("already imported");
    assert!(rejection
        .message
        .starts_with("Episode file already imported at "));

    // Unparseable files.
    let junk = f.downloads.join("junk").join("abc.mkv");
    write(&junk, 10);
    let decisions =
        get_import_decisions(&env, &[s(&junk)], &f.series, DecisionRequest::default()).await;
    assert_eq!(
        decisions[0].rejections[0].reason,
        ImportRejectionReason::UnableToParse
    );
}

#[tokio::test]
async fn failed_download_is_blocklisted_and_searched_again() {
    let f = Fixture::new().await;
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    f.grab(&f.episodes[..1], title, "SAB_F").await;
    let mut item = completed_item("SAB_F", title, &f.downloads.join(title), true);
    item.status = DownloadItemStatus::Failed;
    item.message = Some("Unpacking failed".into());
    let client = fake_client(&f, sonarr_download::DownloadProtocol::Usenet, vec![item]).await;

    refresh_tracked_downloads(&f.ctx).await.unwrap();
    assert_eq!(
        tracked::store(&f.ctx).find("SAB_F").unwrap().state,
        TrackedDownloadState::FailedPending
    );
    tracked::process_monitored_downloads(&f.ctx).await.unwrap();

    let t = tracked::store(&f.ctx).find("SAB_F").unwrap();
    assert_eq!(t.state, TrackedDownloadState::Failed);
    assert!(t.removed);
    let blocklist = BlocklistService::new(&f.ctx).all().await.unwrap();
    assert_eq!(blocklist.len(), 1);
    let failed = HistoryService::new(&f.ctx)
        .find("SAB_F", EpisodeHistoryEventType::DownloadFailed)
        .await
        .unwrap();
    assert_eq!(failed[0].data_value("message"), Some("Unpacking failed"));
    assert_eq!(client.removed.lock().unwrap().len(), 1);

    let search = CommandQueueManager::for_context(&f.ctx)
        .all()
        .into_iter()
        .find(|c| c.name == "EpisodeSearch")
        .expect("re-download search queued");
    let body: sonarr_core::services::commands::types::EpisodeSearch = search.body.typed().unwrap();
    assert_eq!(body.episode_ids, Some(vec![f.episodes[0].id]));
}

#[tokio::test]
async fn redownload_respects_the_setting() {
    let f = Fixture::new().await;
    ConfigService::new(&f.ctx)
        .set_value("AutoRedownloadFailed", "False")
        .await
        .unwrap();
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    f.grab(&f.episodes[..1], title, "SAB_G").await;
    let mut item = completed_item("SAB_G", title, &f.downloads.join(title), true);
    item.status = DownloadItemStatus::Failed;
    fake_client(&f, sonarr_download::DownloadProtocol::Usenet, vec![item]).await;
    refresh_tracked_downloads(&f.ctx).await.unwrap();
    tracked::process_monitored_downloads(&f.ctx).await.unwrap();
    assert_eq!(BlocklistService::new(&f.ctx).all().await.unwrap().len(), 1);
    assert!(!CommandQueueManager::for_context(&f.ctx)
        .all()
        .iter()
        .any(|c| c.name == "EpisodeSearch"));
}

#[tokio::test]
async fn a_failing_destination_leaves_the_source_intact() {
    let f = Fixture::new().await;
    // The season folder path is taken by a regular file: folders cannot be
    // created and the transfer fails.
    std::fs::create_dir_all(f.series_path()).unwrap();
    write(&f.series_path().join("Season 1"), 1);

    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let source = f.downloads.join(title).join(format!("{title}.mkv"));
    write(&source, 4096);
    let results = process_path(
        &f.env().await,
        &s(&f.downloads.join(title)),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].result(), ImportResultType::Skipped);
    assert_eq!(results[0].errors, ["Failed to import episode"]);
    assert!(source.exists(), "source kept");
    assert_eq!(std::fs::read(&source).unwrap().len(), 4096);
    assert!(f.files().await.is_empty());
    assert!(!f.episode(0).await.has_file());
}

#[tokio::test]
async fn importing_into_a_missing_root_folder_fails_without_touching_files() {
    let f = Fixture::new().await;
    std::fs::remove_dir_all(&f.tv).unwrap();
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let source = f.downloads.join(title).join(format!("{title}.mkv"));
    write(&source, 100);
    let results = process_path(
        &f.env().await,
        &s(&f.downloads.join(title)),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(
        results[0].errors,
        ["Failed to import episode, Root folder missing."]
    );
    assert!(source.exists());
    assert!(
        !f.tv.exists(),
        "no folders are created under a missing root"
    );
}

#[tokio::test]
async fn series_folder_is_never_processed_as_a_download() {
    let f = Fixture::new().await;
    write(
        &f.series_path()
            .join("Season 1")
            .join("Series.Title.S01E01.720p.HDTV-GRP.mkv"),
        10,
    );
    let results = process_path(
        &f.env().await,
        &f.series.path,
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].decision.rejections[0].reason,
        ImportRejectionReason::SeriesFolder
    );
    assert_eq!(
        results[0].errors,
        ["Import path is mapped to a series folder"]
    );
}

// ---- Manual import --------------------------------------------------------------

#[tokio::test]
async fn manual_import_lists_reprocesses_and_imports() {
    let f = Fixture::new().await;
    let title = "Series.Title.S01E02.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    let source = folder.join(format!("{title}.mkv"));
    write(&source, 4096);
    let env = f.env().await;

    let items = media_files(&env, Some(&s(&folder)), None, None, true)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.path, s(&source));
    assert_eq!(item.relative_path, format!("{title}.mkv"));
    assert_eq!(item.folder_name.as_deref(), Some(title));
    assert_eq!(item.series.as_ref().map(|s| s.id), Some(f.series.id));
    assert_eq!(item.season_number, Some(1));
    assert_eq!(item.episodes.len(), 1);
    assert_eq!(item.episodes[0].id, f.episodes[1].id);
    assert_eq!(item.quality.map(|q| q.quality), Some(Quality::HDTV_720P));
    assert!(item.rejections.is_empty(), "{:?}", item.rejections);

    // Reassign to episode 3 with another quality.
    let processed = reprocess_item(
        &env,
        &ReprocessRequest {
            path: s(&source),
            series_id: f.series.id,
            season_number: Some(1),
            episode_ids: vec![f.episodes[2].id],
            quality: QualityModel::from(Quality::WEBDL_720P),
            languages: Some(vec![Language::ENGLISH]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(processed.episodes[0].id, f.episodes[2].id);
    assert_eq!(
        processed.quality.map(|q| q.quality),
        Some(Quality::WEBDL_720P)
    );
    assert!(processed.rejections.is_empty());

    // Season chosen but no episodes.
    let no_episodes = reprocess_item(
        &env,
        &ReprocessRequest {
            path: s(&source),
            series_id: f.series.id,
            season_number: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        no_episodes.rejections[0].reason,
        ImportRejectionReason::NoEpisodes
    );

    // The command imports with the chosen values.
    let body = CommandBody::from_typed(&ManualImport {
        files: Some(vec![ManualImportFile {
            path: Some(s(&source)),
            folder_name: Some(title.into()),
            series_id: f.series.id,
            episode_ids: Some(vec![f.episodes[2].id]),
            quality: Some(serde_json::json!({
                "quality": {"id": 5, "name": "WEBDL-720p"},
                "revision": {"version": 2, "real": 0, "isRepack": false}
            })),
            languages: Some(serde_json::json!([{"id": 1, "name": "English"}])),
            release_group: Some("GRP".into()),
            release_type: Some(serde_json::json!("singleEpisode")),
            ..Default::default()
        }]),
        import_mode: ImportMode::Copy,
    })
    .unwrap();
    let command = CommandQueueManager::for_context(&f.ctx)
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    imports::manual_import(f.ctx.clone(), command)
        .await
        .unwrap();

    let files = f.files().await;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].quality.quality, Quality::WEBDL_720P);
    assert_eq!(files[0].quality.revision.version, 2);
    assert_eq!(files[0].release_group.as_deref(), Some("GRP"));
    assert_eq!(f.episode(2).await.episode_file_id, files[0].id);
    assert!(source.exists(), "copy mode keeps the source");
    let history = HistoryService::new(&f.ctx)
        .find_by_episode_id(f.episodes[2].id)
        .await
        .unwrap();
    assert_eq!(
        history[0].event_type,
        EpisodeHistoryEventType::DownloadFolderImported
    );

    // Listing the series shows the imported file.
    let listed =
        sonarr_core::services::imports::manual::media_files_for_series(&env, f.series.id, None)
            .await
            .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].episode_file_id, Some(files[0].id));
    assert_eq!(
        listed[0].episodes[0].id,
        EpisodeId::new(f.episodes[2].id.get())
    );
}

#[tokio::test]
async fn downloaded_episodes_scan_command_imports_a_folder() {
    let f = Fixture::new().await;
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    write(&folder.join(format!("{title}.mkv")), 100);
    let body = CommandBody::from_typed(
        &sonarr_core::services::commands::types::DownloadedEpisodesScan {
            path: Some(s(&folder)),
            download_client_id: None,
            import_mode: ImportMode::Move,
        },
    )
    .unwrap();
    let command = CommandQueueManager::for_context(&f.ctx)
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    imports::downloaded_episodes_scan(f.ctx.clone(), command)
        .await
        .unwrap();
    assert_eq!(f.files().await.len(), 1);
    assert!(!folder.exists());

    // A path is required.
    let body = CommandBody::from_typed(
        &sonarr_core::services::commands::types::DownloadedEpisodesScan::default(),
    )
    .unwrap();
    let command = CommandQueueManager::for_context(&f.ctx)
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    let err = imports::downloaded_episodes_scan(f.ctx.clone(), command)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "A path must be provided");
}

/// Upstream completes a scan that imported nothing as `unsuccessful` with
/// the progress message "Failed to import" (seen in 4.0.20's /command).
#[tokio::test]
async fn downloaded_episodes_scan_that_imports_nothing_says_so() {
    let f = Fixture::new().await;
    let file = f.downloads.join("random_download.mkv");
    write(&file, 100);
    let body = CommandBody::from_typed(
        &sonarr_core::services::commands::types::DownloadedEpisodesScan {
            path: Some(s(&file)),
            download_client_id: None,
            import_mode: ImportMode::Move,
        },
    )
    .unwrap();
    let queue = CommandQueueManager::for_context(&f.ctx);
    let command = queue
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    let id = command.id;
    imports::downloaded_episodes_scan(f.ctx.clone(), command)
        .await
        .unwrap();
    let after = queue.find(id).unwrap();
    assert_eq!(after.message.as_deref(), Some("Failed to import"));
    assert_eq!(
        after.result,
        sonarr_core::services::commands::CommandResult::Unsuccessful
    );
    assert!(file.exists());
}

#[tokio::test]
async fn rescan_command_scans_every_series() {
    let f = Fixture::new().await;
    write(
        &f.series_path()
            .join("Season 1")
            .join("Series.Title.S01E01.720p.HDTV-GRP.mkv"),
        10,
    );
    let body =
        CommandBody::from_typed(&sonarr_core::services::commands::types::RescanSeries::default())
            .unwrap();
    let command = CommandQueueManager::for_context(&f.ctx)
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    imports::rescan_series(f.ctx.clone(), command)
        .await
        .unwrap();
    assert_eq!(f.files().await.len(), 1);
}

/// Upstream v4 `ScriptImportDecider`: with `UseScriptImport` the script is
/// run with the source and destination; `[MoveStatus] MoveComplete` means
/// it placed the file itself (here at another name it reports with
/// `[MediaFile]`), `DeferMove` lets Sonarr transfer as usual, and a failing
/// script fails the import without touching the source.
#[cfg(unix)]
#[tokio::test]
async fn script_import_decides_how_the_file_is_placed() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new().await;
    let script = f.root.join("import.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\n\
         case \"$1\" in\n\
         *E01*) out=\"$(dirname \"$2\")/custom-name.mkv\"; mkdir -p \"$(dirname \"$2\")\"; mv \"$1\" \"$out\";\n\
                echo \"[MediaFile] $out\"; echo '[MoveStatus] MoveComplete' ;;\n\
         *E02*) echo \"series=$Sonarr_Series_Title\"; echo '[MoveStatus] DeferMove' ;;\n\
         *) echo 'broken' >&2; exit 2 ;;\n\
         esac\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = ConfigService::new(&f.ctx);
    config.set_value("UseScriptImport", "True").await.unwrap();
    config
        .set_value("ScriptImportPath", &s(&script))
        .await
        .unwrap();

    let import = |title: &'static str| {
        let source = f.downloads.join(title).join(format!("{title}.mkv"));
        write(&source, 4096);
        source
    };
    let first = import("Series.Title.S01E01.720p.HDTV-GRP");
    let results = process_path(
        &f.env().await,
        &s(first.parent().unwrap()),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(
        results[0].result(),
        ImportResultType::Imported,
        "{:?}",
        results[0].errors
    );
    let files = f.files().await;
    assert_eq!(files.len(), 1);
    assert!(
        files[0].relative_path.ends_with("custom-name.mkv"),
        "{}",
        files[0].relative_path
    );
    assert!(f.series_path().join(&files[0].relative_path).exists());
    assert!(!first.exists());

    let second = import("Series.Title.S01E02.720p.HDTV-GRP");
    let results = process_path(
        &f.env().await,
        &s(second.parent().unwrap()),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(
        results[0].result(),
        ImportResultType::Imported,
        "{:?}",
        results[0].errors
    );
    let files = f.files().await;
    assert_eq!(files.len(), 2);
    let deferred = files
        .iter()
        .find(|x| !x.relative_path.ends_with("custom-name.mkv"))
        .unwrap();
    assert!(
        deferred.relative_path.contains("S01E02"),
        "{}",
        deferred.relative_path
    );
    assert!(f.series_path().join(&deferred.relative_path).exists());

    let third = import("Series.Title.S01E03.720p.HDTV-GRP");
    let results = process_path(
        &f.env().await,
        &s(third.parent().unwrap()),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_ne!(results[0].result(), ImportResultType::Imported);
    assert!(third.exists(), "the source stays when the script fails");
    assert_eq!(f.files().await.len(), 2);
}
