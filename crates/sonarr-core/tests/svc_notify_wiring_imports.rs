//! Notifications raised by imports: a real `Webhook` connection served by
//! wiremock receives the import (and upgrade), the import-complete event of
//! a tracked download, files removed by a scan or an upgrade, and the
//! manual-interaction event of a blocked download (once); a failing
//! connection does not fail the import.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use sonarr_core::app::AppContext;
use sonarr_core::decision::ports::TrackedDownloadState;
use sonarr_core::ids::SeriesId;
use sonarr_core::models::{
    DownloadProtocol, Episode, Language, MediaInfo, MediaInfoAudioStream, ReleaseInfo,
    RemoteEpisode, Series,
};
use sonarr_core::services::activity::download_clients::pin_client;
use sonarr_core::services::activity::download_history::DownloadHistoryService;
use sonarr_core::services::activity::history::{EpisodeGrabbed, HistoryService};
use sonarr_core::services::activity::tracked::{self, refresh_debounce_pending};
use sonarr_core::services::commands::types::ImportMode;
use sonarr_core::services::episodes::{EpisodeFileService, EpisodeService};
use sonarr_core::services::imports::disk_scan::scan;
use sonarr_core::services::imports::downloaded::process_path;
use sonarr_core::services::imports::{
    set_media_info_provider, ImportEnv, ImportResultType, MediaInfoProvider,
};
use sonarr_core::services::maintenance::notifications::wait_for_background_notifications;
use sonarr_core::services::providers::{
    NotificationExtra, NotificationService, ProviderDefinition, ProviderStatusService,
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
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

// ---- Fixture ----------------------------------------------------------------

/// Media info by file name: SD names report an SD resolution.
struct FakeMediaInfo;

#[async_trait]
impl MediaInfoProvider for FakeMediaInfo {
    async fn media_info(&self, path: &str) -> Option<MediaInfo> {
        let (width, height) = if path.contains("SDTV") {
            (720, 480)
        } else {
            (1280, 720)
        };
        Some(MediaInfo {
            schema_revision: 14,
            width,
            height,
            run_time: Duration::from_secs(45 * 60),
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
    downloads: PathBuf,
    series: Series,
    episodes: Vec<Episode>,
    hooks: MockServer,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn every_event() -> NotificationExtra {
    NotificationExtra {
        on_grab: true,
        on_download: true,
        on_upgrade: true,
        on_import_complete: true,
        on_rename: true,
        on_series_add: true,
        on_series_delete: true,
        on_episode_file_delete: true,
        on_episode_file_delete_for_upgrade: true,
        on_manual_interaction_required: true,
        ..Default::default()
    }
}

impl Fixture {
    async fn new(hook_status: u16) -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let ctx = AppContext::new(db, None, root.join("config"), reqwest::Client::new());
        sonarr_core::services::settings::on_startup(&ctx)
            .await
            .unwrap();
        set_media_info_provider(&ctx, Arc::new(FakeMediaInfo));
        ConfigService::new(&ctx)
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
        let series_id = SeriesRepository::new(pool)
            .insert(&SeriesRow {
                tvdb_id: 1234,
                title: "Series Title".into(),
                clean_title: "seriestitle".into(),
                sort_title: Some("series title".into()),
                title_slug: Some("series-title".into()),
                path: s(&tv.join("Series Title")),
                images: json!([]),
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

        let hooks = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(hook_status))
            .mount(&hooks)
            .await;
        let f = Self {
            ctx,
            _dir: dir,
            root,
            downloads,
            series,
            episodes,
            hooks,
        };
        f.webhook("Hook", "/hook", every_event()).await;
        f
    }

    async fn webhook(&self, name: &str, at: &str, extra: NotificationExtra) {
        NotificationService::new(&self.ctx)
            .create(ProviderDefinition {
                name: name.into(),
                implementation: "Webhook".into(),
                config_contract: "WebhookSettings".into(),
                settings: json!({"url": format!("{}{at}", self.hooks.uri()), "method": 1}),
                tags: BTreeSet::new(),
                extra,
                ..Default::default()
            })
            .await
            .unwrap();
    }

    /// The webhook bodies sent to `at`, after the background work is done.
    async fn sent(&self, at: &str) -> Vec<Value> {
        wait_for_background_notifications(&self.ctx).await;
        self.hooks
            .received_requests()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.url.path() == at)
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect()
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
        let event = EpisodeGrabbed {
            remote_episode: &remote,
            download_client: "Fake".into(),
            download_client_name: "Fake Client".into(),
            download_client_id: 1,
            download_id: Some(download_id.into()),
        };
        HistoryService::new(&self.ctx)
            .record_grabbed(&event)
            .await
            .unwrap();
        DownloadHistoryService::new(&self.ctx)
            .record_grabbed(&event)
            .await
            .unwrap();
    }
}

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![7u8; bytes]).unwrap();
}

struct FakeClient {
    definition: DownloadClientDefinition,
    items: Mutex<Vec<DownloadClientItem>>,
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
        _: &DownloadClientItem,
        _: bool,
    ) -> Result<(), DownloadClientError> {
        Ok(())
    }
    async fn mark_item_as_imported(
        &self,
        _: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        Ok(())
    }
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo::default())
    }
    async fn validate(&self) -> Vec<ValidationFailure> {
        Vec::new()
    }
}

async fn fake_client(f: &Fixture, items: Vec<DownloadClientItem>) {
    let id = DownloadClientRepository::new(f.ctx.main_db().pool())
        .insert(&mut DownloadClientRow {
            enable: true,
            name: "Fake Client".into(),
            implementation: "Sabnzbd".into(),
            config_contract: "SabnzbdSettings".into(),
            settings: json!({}),
            priority: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    let items = items
        .into_iter()
        .map(|mut i| {
            i.client_info.id = id;
            i.client_info.protocol = sonarr_download::DownloadProtocol::Usenet;
            i
        })
        .collect();
    let client = Arc::new(FakeClient {
        definition: DownloadClientDefinition {
            id,
            name: "Fake Client".into(),
            ..Default::default()
        },
        items: Mutex::new(items),
    });
    pin_client(&f.ctx, id, client);
}

fn completed_item(id: &str, title: &str, output: &Path) -> DownloadClientItem {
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
        can_move_files: true,
        ..Default::default()
    }
}

// ---- Tests ------------------------------------------------------------------------

#[tokio::test]
async fn a_completed_download_sends_download_and_import_complete() {
    let f = Fixture::new(200).await;
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    write(&folder.join(format!("{title}.mkv")), 4096);
    f.grab(&f.episodes[..1], title, "SAB_1").await;
    fake_client(&f, vec![completed_item("SAB_1", title, &folder)]).await;

    tracked::refresh_tracked_downloads(&f.ctx).await.unwrap();
    tracked::process_monitored_downloads(&f.ctx).await.unwrap();
    assert_eq!(
        tracked::store(&f.ctx).find("SAB_1").unwrap().state,
        TrackedDownloadState::Imported
    );

    let sent = f.sent("/hook").await;
    assert_eq!(sent.len(), 2, "{sent:#?}");
    // `EpisodeImportedEvent` first, then `DownloadCompletedEvent`.
    let download = &sent[0];
    assert_eq!(download["eventType"], "Download");
    assert_eq!(download["isUpgrade"], false);
    assert_eq!(download["series"]["title"], "Series Title");
    assert_eq!(download["episodes"][0]["episodeNumber"], 1);
    assert_eq!(download["downloadClient"], "Fake Client");
    assert_eq!(download["downloadClientType"], "Fake");
    assert_eq!(download["downloadId"], "SAB_1");
    assert_eq!(download["release"]["releaseTitle"], title);
    assert_eq!(download["release"]["indexer"], "MyIndexer");
    assert!(download["episodeFile"]["relativePath"]
        .as_str()
        .unwrap()
        .starts_with("Season 1/"));

    let complete = &sent[1];
    assert_eq!(complete["eventType"], "Download");
    assert_eq!(complete["fileCount"], 1);
    assert_eq!(complete["episodeFiles"].as_array().unwrap().len(), 1);
    assert_eq!(complete["downloadId"], "SAB_1");
    assert_eq!(complete["downloadClient"], "Fake Client");
    assert_eq!(complete["release"]["releaseTitle"], title);
    assert_eq!(complete["sourcePath"], s(&folder));
    assert_eq!(
        complete["destinationPath"],
        s(&f.series_path().join("Season 1"))
    );

    assert!(
        refresh_debounce_pending(&f.ctx),
        "imports refresh the queue"
    );
}

#[tokio::test]
async fn an_upgrade_sends_the_upgrade_and_the_replaced_file_delete() {
    let f = Fixture::new(200).await;
    let bin = f.root.join("recycle");
    std::fs::create_dir_all(&bin).unwrap();
    ConfigService::new(&f.ctx)
        .set_value("RecycleBin", &s(&bin))
        .await
        .unwrap();
    // A connection without upgrade notifications.
    f.webhook(
        "No upgrades",
        "/strict",
        NotificationExtra {
            on_upgrade: false,
            on_episode_file_delete_for_upgrade: false,
            ..every_event()
        },
    )
    .await;

    write(
        &f.series_path()
            .join("Season 1")
            .join("Series.Title.S01E03.SDTV-OLD.mkv"),
        10,
    );
    scan(&f.env().await, &f.series, None).await.unwrap();
    assert!(
        f.sent("/hook").await.is_empty(),
        "a scan of an existing file is not a new download"
    );

    let title = "Series.Title.S01E03.720p.HDTV-NEW";
    write(&f.downloads.join(title).join(format!("{title}.mkv")), 4096);
    let results = process_path(
        &f.env().await,
        &s(&f.downloads.join(title)),
        ImportMode::Move,
        Some(&f.series),
        None,
    )
    .await;
    assert_eq!(results[0].result(), ImportResultType::Imported);

    let sent = f.sent("/hook").await;
    assert_eq!(sent.len(), 2, "{sent:#?}");
    let delete = sent
        .iter()
        .find(|m| m["eventType"] == "EpisodeFileDelete")
        .expect("file delete");
    assert_eq!(delete["deleteReason"], "upgrade");
    assert_eq!(delete["episodes"][0]["episodeNumber"], 3);
    assert!(delete["episodeFile"]["relativePath"]
        .as_str()
        .unwrap()
        .contains("SDTV-OLD"));
    let upgrade = sent
        .iter()
        .find(|m| m["eventType"] == "Download")
        .expect("download");
    assert_eq!(upgrade["isUpgrade"], true);
    assert_eq!(upgrade["deletedFiles"].as_array().unwrap().len(), 1);
    assert!(upgrade["deletedFiles"][0]["recycleBinPath"]
        .as_str()
        .is_some_and(|p| p.starts_with(&s(&bin))));

    assert!(
        f.sent("/strict").await.is_empty(),
        "upgrades only go to connections that want them"
    );
}

#[tokio::test]
async fn a_scan_that_finds_a_file_missing_sends_the_file_delete() {
    let f = Fixture::new(200).await;
    let file = f
        .series_path()
        .join("Season 1")
        .join("Series.Title.S01E02.720p.HDTV-GRP.mkv");
    write(&file, 100);
    scan(&f.env().await, &f.series, None).await.unwrap();
    write(&f.series_path().join("notes.txt"), 1);
    std::fs::remove_file(&file).unwrap();

    scan(&f.env().await, &f.series, None).await.unwrap();
    assert!(f.files().await.is_empty());

    let sent = f.sent("/hook").await;
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(sent[0]["eventType"], "EpisodeFileDelete");
    assert_eq!(sent[0]["deleteReason"], "missingFromDisk");
    assert_eq!(sent[0]["episodes"][0]["episodeNumber"], 2);
    assert_eq!(sent[0]["series"]["title"], "Series Title");
}

#[tokio::test]
async fn a_blocked_download_asks_for_manual_interaction_once() {
    let f = Fixture::new(200).await;
    let title = "Unknown.Show.S01E01.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    write(&folder.join(format!("{title}.mkv")), 4096);
    let mut item = completed_item("SAB_9", title, &folder);
    item.category = Some("tv".into());
    fake_client(&f, vec![item]).await;

    tracked::refresh_tracked_downloads(&f.ctx).await.unwrap();
    let t = tracked::store(&f.ctx).find("SAB_9").unwrap();
    assert_eq!(t.state, TrackedDownloadState::ImportBlocked);
    tracked::refresh_tracked_downloads(&f.ctx).await.unwrap();

    let sent = f.sent("/hook").await;
    assert_eq!(sent.len(), 1, "sent once per download: {sent:#?}");
    let m = &sent[0];
    assert_eq!(m["eventType"], "ManualInteractionRequired");
    assert_eq!(m["downloadId"], "SAB_9");
    assert_eq!(m["downloadClient"], "Fake Client");
    assert_eq!(m["downloadInfo"]["title"], title);
    assert_eq!(m["downloadStatus"], "Warning");
    assert!(m["downloadStatusMessages"][0]["messages"][0]
        .as_str()
        .unwrap()
        .contains("Series title mismatch"));
}

#[tokio::test]
async fn a_failing_connection_does_not_fail_the_import() {
    let f = Fixture::new(500).await;
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let folder = f.downloads.join(title);
    write(&folder.join(format!("{title}.mkv")), 4096);
    f.grab(&f.episodes[..1], title, "SAB_1").await;
    fake_client(&f, vec![completed_item("SAB_1", title, &folder)]).await;

    tracked::refresh_tracked_downloads(&f.ctx).await.unwrap();
    tracked::process_monitored_downloads(&f.ctx).await.unwrap();
    assert_eq!(
        tracked::store(&f.ctx).find("SAB_1").unwrap().state,
        TrackedDownloadState::Imported
    );
    assert_eq!(f.files().await.len(), 1);
    assert_eq!(f.sent("/hook").await.len(), 2, "both were attempted");

    let id = NotificationService::new(&f.ctx).all().await.unwrap()[0].id;
    let status = ProviderStatusService::notifications(&f.ctx)
        .status(id)
        .await
        .unwrap();
    assert!(status.escalation_level >= 1, "the failure is recorded");
}

/// A manual import of files no download client tracks sends upstream's
/// `UntrackedDownloadCompletedEvent`: On Import (per file) and then one On
/// Import Complete for the series' season.
#[tokio::test]
async fn an_untracked_manual_import_sends_import_complete() {
    use sonarr_core::services::commands::types::{ManualImport, ManualImportFile};
    use sonarr_core::services::commands::{
        CommandBody, CommandPriority, CommandQueueManager, CommandTrigger,
    };

    let f = Fixture::new(200).await;
    let folder = f.downloads.join("manual");
    let first = folder.join("Series.Title.S01E01.720p.HDTV-GRP.mkv");
    let second = folder.join("Series.Title.S01E02.720p.HDTV-GRP.mkv");
    write(&first, 4096);
    write(&second, 4096);
    let file = |path: &Path, episode: &Episode| ManualImportFile {
        path: Some(s(path)),
        series_id: f.series.id,
        episode_ids: Some(vec![episode.id]),
        quality: Some(json!({
            "quality": {"id": 4, "name": "HDTV-720p"},
            "revision": {"version": 1, "real": 0, "isRepack": false}
        })),
        languages: Some(json!([{"id": 1, "name": "English"}])),
        release_group: Some("GRP".into()),
        ..Default::default()
    };
    let body = CommandBody::from_typed(&ManualImport {
        files: Some(vec![
            file(&first, &f.episodes[0]),
            file(&second, &f.episodes[1]),
        ]),
        import_mode: ImportMode::Copy,
    })
    .unwrap();
    let command = CommandQueueManager::for_context(&f.ctx)
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    sonarr_core::services::imports::manual_import(f.ctx.clone(), command)
        .await
        .unwrap();
    assert_eq!(f.files().await.len(), 2);

    let sent = f.sent("/hook").await;
    let complete: Vec<&Value> = sent
        .iter()
        .filter(|b| b.get("fileCount").is_some())
        .collect();
    assert_eq!(complete.len(), 1, "{sent:#?}");
    let complete = complete[0];
    assert_eq!(complete["eventType"], "Download");
    assert_eq!(complete["fileCount"], 2);
    assert_eq!(complete["sourcePath"], s(&folder));
    assert_eq!(
        complete["destinationPath"],
        s(&f.series_path().join("Season 1"))
    );
    assert_eq!(complete["series"]["title"], "Series Title");
    assert_eq!(complete["episodes"].as_array().unwrap().len(), 2);
    assert!(complete.get("downloadId").is_none_or(Value::is_null));
}
