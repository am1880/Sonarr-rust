//! Health checks over an in-memory upstream schema, ported from upstream's
//! `HealthCheck/Checks/*Fixture.cs`, plus the service: result cache,
//! transitions and event-driven re-checks.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use serde_json::json;
use sonarr_core::app::{AppContext, ResourceAction, ResourceEvent};
use sonarr_core::disk::{DiskProvider, LocalDiskProvider, Mount, MountOptions};
use sonarr_core::services::activity::download_clients::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, RemoteRelease, ValidationFailure,
};
use sonarr_core::services::maintenance::health::checks::{self, *};
use sonarr_core::services::maintenance::health::{
    CheckContext, DownloadClientSource, HealthCheck, HealthCheckProvider, HealthCheckResult,
    HealthCheckService, HealthDownloadClient, HealthEnv, HealthEvent, HealthTransition,
    ProviderType,
};
use sonarr_core::services::maintenance::host::{HostSettings, StaticHostSettings};
use sonarr_core::services::providers::{
    BackoffPolicy, DownloadClientDefinition as DcDef, DownloadClientExtra, DownloadClientService,
    ImportListDefinition, ImportListExtra, ImportListService, IndexerDefinition, IndexerExtra,
    IndexerService, NotificationDefinition, NotificationExtra, NotificationService,
    ProviderDefinition, ProviderStatusService,
};
use sonarr_core::services::settings::ConfigService;
use sonarr_db::repositories::media::{SeriesRepository, SeriesRow};
use sonarr_db::repositories::profiles::{RootFolderRepository, RootFolderRow};
use sonarr_db::repositories::providers::IndexerStatusRow;
use sonarr_db::{Database, DbKind};

async fn context() -> (AppContext, tempfile::TempDir) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, dir.path(), reqwest::Client::new());
    (ctx, dir)
}

// ---- fakes ------------------------------------------------------------------

struct FakeClient {
    definition: DownloadClientDefinition,
    status: Result<DownloadClientInfo, String>,
    items_fail: bool,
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
        if self.items_fail {
            Err(DownloadClientError::Unavailable(
                "connection refused".into(),
            ))
        } else {
            Ok(Vec::new())
        }
    }
    async fn remove_item(
        &self,
        _: &DownloadClientItem,
        _: bool,
    ) -> Result<(), DownloadClientError> {
        Ok(())
    }
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        self.status
            .clone()
            .map_err(DownloadClientError::Unavailable)
    }
    async fn validate(&self) -> Vec<ValidationFailure> {
        Vec::new()
    }
}

#[derive(Default)]
struct FakeClients {
    clients: Vec<HealthDownloadClient>,
    /// Ids left out when blocked clients are filtered.
    blocked: Vec<i32>,
}

impl FakeClients {
    fn with(mut self, id: i32, implementation: &str, status: DownloadClientInfo) -> Self {
        self.clients
            .push(client(id, implementation, Ok(status), false));
        self
    }
}

fn client(
    id: i32,
    implementation: &str,
    status: Result<DownloadClientInfo, String>,
    items_fail: bool,
) -> HealthDownloadClient {
    HealthDownloadClient {
        id,
        name: format!("Client{id}"),
        implementation: implementation.into(),
        client: Arc::new(FakeClient {
            definition: DownloadClientDefinition {
                id,
                name: format!("Client{id}"),
                ..Default::default()
            },
            status,
            items_fail,
        }),
    }
}

#[async_trait]
impl DownloadClientSource for FakeClients {
    async fn download_clients(
        &self,
        _: &AppContext,
        filter_blocked: bool,
    ) -> Vec<HealthDownloadClient> {
        self.clients
            .iter()
            .filter(|c| !filter_blocked || !self.blocked.contains(&c.id))
            .cloned()
            .collect()
    }
}

fn env() -> HealthEnv {
    HealthEnv {
        download_clients: Arc::new(FakeClients::default()),
        ..Default::default()
    }
}

fn env_with(clients: FakeClients) -> HealthEnv {
    HealthEnv {
        download_clients: Arc::new(clients),
        ..Default::default()
    }
}

fn host(settings: HostSettings) -> HealthEnv {
    HealthEnv {
        host: Arc::new(StaticHostSettings(settings)),
        download_clients: Arc::new(FakeClients::default()),
        ..Default::default()
    }
}

async fn run(check: &dyn HealthCheckProvider, ctx: &AppContext, env: &HealthEnv) -> HealthCheck {
    check.check(&CheckContext { ctx, env }).await
}

fn assert_ok(c: &HealthCheck) {
    assert_eq!(c.kind, HealthCheckResult::Ok, "{c:?}");
}

fn assert_kind(c: &HealthCheck, kind: HealthCheckResult, wiki: &str) {
    assert_eq!(c.kind, kind, "{c:?}");
    assert_eq!(
        c.wiki_url.as_deref(),
        Some(format!("https://wiki.servarr.com/sonarr/system{wiki}").as_str())
    );
}

// ---- fixtures -----------------------------------------------------------------

fn newznab(name: &str, rss: bool, auto: bool, interactive: bool) -> IndexerDefinition {
    ProviderDefinition {
        name: name.into(),
        implementation: "Newznab".into(),
        config_contract: "NewznabSettings".into(),
        settings: json!({"baseUrl": "https://nzb.example", "apiPath": "/api", "apiKey": "secret", "categories": [5030]}),
        extra: IndexerExtra {
            enable_rss: rss,
            enable_automatic_search: auto,
            enable_interactive_search: interactive,
            ..Default::default()
        },
        ..Default::default()
    }
}

async fn add_indexer(ctx: &AppContext, d: IndexerDefinition) -> i32 {
    IndexerService::new(ctx).create(d).await.unwrap().id
}

async fn block_indexer(ctx: &AppContext, id: i32, initial_failure_hours_ago: i64) {
    let svc = ProviderStatusService::indexers(ctx);
    let existing = svc.status(id).await.unwrap();
    let mut row = IndexerStatusRow {
        id: existing.id,
        provider_id: id,
        initial_failure: Some(Utc::now() - TimeDelta::hours(initial_failure_hours_ago)),
        most_recent_failure: Some(Utc::now()),
        escalation_level: 3,
        disabled_till: Some(Utc::now() + TimeDelta::hours(1)),
        ..Default::default()
    };
    svc.repository().upsert(&mut row).await.unwrap();
}

async fn add_series(ctx: &AppContext, title: &str, path: &str, status: i32) {
    let row = SeriesRow {
        tvdb_id: 1000 + title.len() as i32,
        title: title.into(),
        clean_title: title.to_lowercase(),
        title_slug: Some(title.to_lowercase()),
        path: path.into(),
        images: json!([]),
        monitored: true,
        quality_profile_id: 1,
        status,
        added: Utc::now(),
        ..Default::default()
    };
    SeriesRepository::new(ctx.main_db().pool())
        .insert(&row)
        .await
        .unwrap();
}

async fn add_root(ctx: &AppContext, path: &str) {
    RootFolderRepository::new(ctx.main_db().pool())
        .insert(RootFolderRow {
            id: 0,
            path: path.into(),
        })
        .await
        .unwrap();
}

// ---- indexers -----------------------------------------------------------------

#[tokio::test]
async fn indexer_rss_check() {
    let (ctx, _d) = context().await;
    let c = run(&IndexerRssCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#no-indexers-available-with-rss-sync-enabled-sonarr-will-not-grab-new-releases-automatically",
    );
    assert_eq!(
        c.message,
        "No indexers available with RSS sync enabled, Sonarr will not grab new releases automatically"
    );
    assert_eq!(c.source, "IndexerRssCheck");

    let id = add_indexer(&ctx, newznab("Nzb", true, true, true)).await;
    assert_ok(&run(&IndexerRssCheck, &ctx, &env()).await);

    block_indexer(&ctx, id, 1).await;
    let c = run(&IndexerRssCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#indexers-are-unavailable-due-to-failures",
    );
}

#[tokio::test]
async fn indexer_search_check() {
    let (ctx, _d) = context().await;
    let id = add_indexer(&ctx, newznab("Rss only", true, false, false)).await;
    let c = run(&IndexerSearchCheck, &ctx, &env()).await;
    assert!(
        c.message.contains("Automatic Search enabled"),
        "{}",
        c.message
    );
    assert_eq!(c.kind, HealthCheckResult::Warning);

    let mut d = IndexerService::new(&ctx).get(id).await.unwrap();
    d.extra.enable_automatic_search = true;
    IndexerService::new(&ctx).update(&d).await.unwrap();
    let c = run(&IndexerSearchCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#no-indexers-available-with-interactive-search-enabled",
    );

    d.extra.enable_interactive_search = true;
    IndexerService::new(&ctx).update(&d).await.unwrap();
    assert_ok(&run(&IndexerSearchCheck, &ctx, &env()).await);

    block_indexer(&ctx, id, 1).await;
    let c = run(&IndexerSearchCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#indexers-are-unavailable-due-to-failures",
    );
}

#[tokio::test]
async fn indexer_status_checks_short_and_long_term() {
    let (ctx, _d) = context().await;
    let a = add_indexer(&ctx, newznab("Alpha", true, true, true)).await;
    let _b = add_indexer(&ctx, newznab("Beta", true, true, true)).await;
    assert_ok(&run(&IndexerStatusCheck, &ctx, &env()).await);
    assert_ok(&run(&IndexerLongTermStatusCheck, &ctx, &env()).await);

    block_indexer(&ctx, a, 1).await;
    let c = run(&IndexerStatusCheck, &ctx, &env()).await;
    assert_eq!(c.kind, HealthCheckResult::Warning);
    assert_eq!(c.message, "Indexers unavailable due to failures: Alpha");
    assert_ok(&run(&IndexerLongTermStatusCheck, &ctx, &env()).await);

    block_indexer(&ctx, a, 7).await;
    assert_ok(&run(&IndexerStatusCheck, &ctx, &env()).await);
    let c = run(&IndexerLongTermStatusCheck, &ctx, &env()).await;
    assert_eq!(c.kind, HealthCheckResult::Warning);
    assert_eq!(
        c.message,
        "Indexers unavailable due to failures for more than 6 hours: Alpha"
    );
}

#[tokio::test]
async fn indexer_status_all_unavailable_is_an_error() {
    let (ctx, _d) = context().await;
    let a = add_indexer(&ctx, newznab("Alpha", true, true, true)).await;
    block_indexer(&ctx, a, 1).await;
    let c = run(&IndexerStatusCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#indexers-are-unavailable-due-to-failures",
    );
    assert_eq!(c.message, "All indexers are unavailable due to failures");
}

#[tokio::test]
async fn indexer_download_client_check() {
    let (ctx, _d) = context().await;
    let mut d = newznab("Pinned", true, true, true);
    d.extra.download_client_id = 42;
    add_indexer(&ctx, d).await;
    let c = run(&IndexerDownloadClientCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#invalid-indexer-download-client-setting",
    );
    assert!(c.message.contains("Pinned"), "{}", c.message);

    let mut dc: DcDef = ProviderDefinition {
        name: "SAB".into(),
        implementation: "Sabnzbd".into(),
        config_contract: "SabnzbdSettings".into(),
        settings: json!({"host": "localhost", "port": 8080, "apiKey": "k", "tvCategory": "tv"}),
        extra: DownloadClientExtra {
            enable: true,
            priority: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    dc = DownloadClientService::new(&ctx).create(dc).await.unwrap();
    let mut idx = IndexerService::new(&ctx).all().await.unwrap().remove(0);
    idx.extra.download_client_id = dc.id;
    IndexerService::new(&ctx).update(&idx).await.unwrap();
    assert_ok(&run(&IndexerDownloadClientCheck, &ctx, &env()).await);
}

#[tokio::test]
async fn indexer_jackett_all_check() {
    let (ctx, _d) = context().await;
    let torznab = |name: &str, base: &str| ProviderDefinition {
        name: name.into(),
        implementation: "Torznab".into(),
        config_contract: "TorznabSettings".into(),
        settings: json!({"baseUrl": base, "apiPath": "/api", "apiKey": "k", "categories": [5030]}),
        extra: IndexerExtra {
            enable_rss: true,
            ..Default::default()
        },
        ..Default::default()
    };
    add_indexer(
        &ctx,
        torznab(
            "Fine",
            "http://jackett:9117/api/v2.0/indexers/one/results/torznab",
        ),
    )
    .await;
    assert_ok(&run(&IndexerJackettAllCheck, &ctx, &env()).await);
    add_indexer(
        &ctx,
        torznab(
            "All",
            "http://jackett:9117/api/v2.0/indexers/ALL/results/torznab",
        ),
    )
    .await;
    let c = run(&IndexerJackettAllCheck, &ctx, &env()).await;
    assert_kind(&c, HealthCheckResult::Warning, "#jackett-all-endpoint-used");
    assert!(c.message.contains("All"), "{}", c.message);
    assert!(!c.message.contains("Fine"), "{}", c.message);
}

// ---- download clients ---------------------------------------------------------

#[tokio::test]
async fn download_client_check() {
    let (ctx, _d) = context().await;
    let c = run(&DownloadClientCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#no-download-client-is-available",
    );
    assert_eq!(c.message, "No download client is available");

    let ok_env = env_with(FakeClients::default().with(1, "Sabnzbd", DownloadClientInfo::default()));
    assert_ok(&run(&DownloadClientCheck, &ctx, &ok_env).await);

    let failing = env_with(FakeClients {
        clients: vec![client(
            2,
            "Sabnzbd",
            Ok(DownloadClientInfo::default()),
            true,
        )],
        blocked: vec![],
    });
    let c = run(&DownloadClientCheck, &ctx, &failing).await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#unable-to-communicate-with-download-client",
    );
    // Upstream fills {errorMessage} with ex.Message (real-client finding:
    // ours showed "download client unavailable: ..." against qBittorrent).
    assert_eq!(
        c.message,
        "Unable to communicate with Client2. connection refused"
    );
}

#[tokio::test]
async fn download_client_status_check() {
    let (ctx, _d) = context().await;
    let clients = || {
        env_with(
            FakeClients::default()
                .with(1, "Sabnzbd", DownloadClientInfo::default())
                .with(2, "Nzbget", DownloadClientInfo::default()),
        )
    };
    assert_ok(&run(&DownloadClientStatusCheck, &ctx, &clients()).await);
    let status = ProviderStatusService::download_clients(&ctx);
    let mut row = sonarr_db::repositories::providers::DownloadClientStatusRow {
        provider_id: 1,
        initial_failure: Some(Utc::now()),
        disabled_till: Some(Utc::now() + TimeDelta::hours(1)),
        escalation_level: 2,
        ..Default::default()
    };
    status.repository().upsert(&mut row).await.unwrap();
    let c = run(&DownloadClientStatusCheck, &ctx, &clients()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#download-clients-are-unavailable-due-to-failures",
    );
    assert_eq!(
        c.message,
        "Download clients unavailable due to failures: Client1"
    );
}

#[tokio::test]
async fn download_client_folder_checks() {
    let (ctx, _d) = context().await;
    add_root(&ctx, "/tv").await;
    let info = DownloadClientInfo {
        is_localhost: true,
        output_root_folders: vec!["/tv".into()],
        sorting_mode: Some("TV Sorting".into()),
        removes_completed_downloads: true,
    };
    let e = env_with(FakeClients::default().with(1, "Sabnzbd", info));
    let c = run(&DownloadClientRootFolderCheck, &ctx, &e).await;
    assert_kind(&c, HealthCheckResult::Warning, "#downloads-in-root-folder");
    assert_eq!(
        c.message,
        "Download client Client1 places downloads in the root folder /tv. You should not download to a root folder."
    );
    let c = run(&DownloadClientSortingCheck, &ctx, &e).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#download-folder-and-library-folder-not-different-folders",
    );
    assert!(c.message.contains("TV Sorting"), "{}", c.message);
    let c = run(&DownloadClientRemovesCompletedDownloadsCheck, &ctx, &e).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#download-client-removes-completed-downloads",
    );

    // Blocked clients are skipped by these checks.
    let blocked = env_with(FakeClients {
        blocked: vec![1],
        ..FakeClients::default().with(
            1,
            "Sabnzbd",
            DownloadClientInfo {
                output_root_folders: vec!["/tv".into()],
                ..Default::default()
            },
        )
    });
    assert_ok(&run(&DownloadClientRootFolderCheck, &ctx, &blocked).await);

    // A status failure is not reported by these checks.
    let failing = env_with(FakeClients {
        clients: vec![client(3, "Sabnzbd", Err("down".into()), false)],
        blocked: vec![],
    });
    assert_ok(&run(&DownloadClientSortingCheck, &ctx, &failing).await);
}

#[tokio::test]
async fn import_mechanism_check() {
    let (ctx, _d) = context().await;
    // The baseline seeds the setting; upstream's check helps databases
    // that never had it.
    sqlx::query("DELETE FROM \"Config\" WHERE \"Key\" = 'enablecompleteddownloadhandling'")
        .execute(ctx.main_db().pool())
        .await
        .unwrap();
    let sab = || {
        env_with(FakeClients::default().with(
            1,
            "Sabnzbd",
            DownloadClientInfo {
                is_localhost: true,
                ..Default::default()
            },
        ))
    };
    let c = run(&ImportMechanismCheck, &ctx, &sab()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#completedfailed-download-handling",
    );
    assert!(c.message.ends_with(" (Sabnzbd)"), "{}", c.message);

    let remote = env_with(FakeClients::default().with(1, "Sabnzbd", DownloadClientInfo::default()));
    let c = run(&ImportMechanismCheck, &ctx, &remote).await;
    assert!(
        c.message.contains("Multi-Computer unsupported"),
        "{}",
        c.message
    );

    let config = ConfigService::new(&ctx);
    config
        .set_value("enablecompleteddownloadhandling", "False")
        .await
        .unwrap();
    let c = run(&ImportMechanismCheck, &ctx, &sab()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#completed-download-handling-is-disabled",
    );

    config
        .set_value("enablecompleteddownloadhandling", "True")
        .await
        .unwrap();
    assert_ok(&run(&ImportMechanismCheck, &ctx, &sab()).await);
}

#[tokio::test]
async fn remote_path_mapping_check() {
    let (ctx, dir) = context().await;
    let windows = DownloadClientInfo {
        is_localhost: false,
        output_root_folders: vec!["C:\\Downloads".into()],
        ..Default::default()
    };
    let e = env_with(FakeClients::default().with(1, "Sabnzbd", windows));
    let c = run(&RemotePathMappingCheck, &ctx, &e).await;
    assert_kind(&c, HealthCheckResult::Error, "#bad-remote-path-mapping");
    assert!(c.message.contains("C:\\Downloads"), "{}", c.message);

    let missing = dir.path().join("missing").display().to_string();
    let docker = HealthEnv {
        host: Arc::new(StaticHostSettings(HostSettings {
            is_docker: true,
            ..Default::default()
        })),
        ..env_with(FakeClients::default().with(
            1,
            "Sabnzbd",
            DownloadClientInfo {
                is_localhost: true,
                output_root_folders: vec![missing.clone()],
                ..Default::default()
            },
        ))
    };
    let c = run(&RemotePathMappingCheck, &ctx, &docker).await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#docker-bad-remote-path-mapping",
    );
    assert!(c.message.contains(&missing), "{}", c.message);

    let present = env_with(FakeClients::default().with(
        1,
        "Sabnzbd",
        DownloadClientInfo {
            is_localhost: true,
            output_root_folders: vec![dir.path().display().to_string()],
            ..Default::default()
        },
    ));
    assert_ok(&run(&RemotePathMappingCheck, &ctx, &present).await);

    // Without completed download handling the folders do not matter.
    ConfigService::new(&ctx)
        .set_value("enablecompleteddownloadhandling", "False")
        .await
        .unwrap();
    assert_ok(&run(&RemotePathMappingCheck, &ctx, &e).await);
}

/// Real-client finding (NZBGet / Flood in Docker): the check reported the
/// client's own folder (`/downloads`) as missing although a remote path
/// mapping maps it to an existing local folder. Upstream clients remap
/// their output root folders in `GetStatus`.
#[tokio::test]
async fn remote_path_mapping_check_maps_the_client_folders() {
    let (ctx, dir) = context().await;
    let mut row = sonarr_db::repositories::providers::DownloadClientRow {
        enable: true,
        name: "nzbget".into(),
        implementation: "Nzbget".into(),
        config_contract: "NzbgetSettings".into(),
        settings: serde_json::json!({"host": "nas"}),
        priority: 1,
        ..Default::default()
    };
    let id =
        sonarr_db::repositories::providers::DownloadClientRepository::new(ctx.main_db().pool())
            .insert(&mut row)
            .await
            .unwrap();
    sonarr_core::services::settings::RemotePathMappingService::new(&ctx)
        .add(&sonarr_core::disk::RemotePathMapping {
            host: "nas".into(),
            remote_path: "/downloads".into(),
            local_path: dir.path().display().to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let e = env_with(FakeClients::default().with(
        id,
        "Nzbget",
        DownloadClientInfo {
            is_localhost: false,
            output_root_folders: vec!["/downloads".into()],
            ..Default::default()
        },
    ));
    assert_ok(&run(&RemotePathMappingCheck, &ctx, &e).await);
}

// ---- library ------------------------------------------------------------------

#[tokio::test]
async fn root_folder_check() {
    let (ctx, dir) = context().await;
    let present = dir.path().join("tv");
    std::fs::create_dir_all(&present).unwrap();
    let present = present.display().to_string();
    add_root(&ctx, &present).await;
    add_series(&ctx, "Present", &format!("{present}/Present"), 0).await;
    assert_ok(&run(&RootFolderCheck, &ctx, &env()).await);

    add_root(&ctx, "/nonexistent/tv").await;
    add_series(&ctx, "Gone", "/nonexistent/tv/Gone", 0).await;
    let c = run(&RootFolderCheck, &ctx, &env()).await;
    assert_kind(&c, HealthCheckResult::Error, "#missing-root-folder");
    assert_eq!(c.message, "Missing root folder: /nonexistent/tv");

    add_series(&ctx, "Elsewhere", "/other/place/Elsewhere", 0).await;
    let c = run(&RootFolderCheck, &ctx, &env()).await;
    assert_eq!(
        c.message,
        "Multiple root folders are missing: /nonexistent/tv | /other/place"
    );
}

#[tokio::test]
async fn removed_series_check() {
    let (ctx, _d) = context().await;
    add_series(&ctx, "Alive", "/tv/Alive", 0).await;
    assert_ok(&run(&RemovedSeriesCheck, &ctx, &env()).await);
    add_series(&ctx, "Dead", "/tv/Dead", -1).await;
    let c = run(&RemovedSeriesCheck, &ctx, &env()).await;
    assert_kind(&c, HealthCheckResult::Error, "#series-removed-from-thetvdb");
    assert_eq!(
        c.message,
        "Series Dead (tvdbid 1004) was removed from TheTVDB"
    );
    add_series(&ctx, "Gone too", "/tv/Gone", -1).await;
    let c = run(&RemovedSeriesCheck, &ctx, &env()).await;
    assert!(
        c.message
            .starts_with("Series Dead (tvdbid 1004), Gone too (tvdbid 1008) were removed"),
        "{}",
        c.message
    );

    // Only a series update to `deleted` re-runs it.
    let check = RemovedSeriesCheck;
    assert!(!check.should_check_on_event(&HealthEvent::SeriesUpdated { deleted: false }));
    assert!(check.should_check_on_event(&HealthEvent::SeriesUpdated { deleted: true }));
    assert!(check.should_check_on_event(&HealthEvent::SeriesRefreshComplete));
}

#[tokio::test]
async fn mount_check() {
    let (ctx, _d) = context().await;
    add_series(&ctx, "Show", "/media/ro/Show", 0).await;
    let mount = |ro: bool| Mount {
        name: "/dev/sdb1".into(),
        root_directory: "/media/ro".into(),
        drive_format: "ext4".into(),
        mount_options: MountOptions::parse(if ro { "ro,relatime" } else { "rw,relatime" }),
        ..Default::default()
    };
    let disk = |ro: bool| -> Arc<dyn DiskProvider> {
        Arc::new(
            LocalDiskProvider::new()
                .without_symlink_resolution()
                .with_mount_source(move || vec![mount(ro)]),
        )
    };
    let e = |ro| HealthEnv {
        disk: disk(ro),
        ..env()
    };
    assert_ok(&run(&MountCheck, &ctx, &e(false)).await);
    let c = run(&MountCheck, &ctx, &e(true)).await;
    assert_kind(&c, HealthCheckResult::Error, "#series-mount-ro");
    assert_eq!(
        c.message,
        "Mount containing a series path is mounted read-only: /dev/sdb1 (/media/ro/Show)"
    );
}

#[tokio::test]
async fn recycling_bin_check() {
    let (ctx, dir) = context().await;
    assert_ok(&run(&RecyclingBinCheck, &ctx, &env()).await);
    let config = ConfigService::new(&ctx);
    config
        .set_value("recyclebin", "/nonexistent/recycle")
        .await
        .unwrap();
    let c = run(&RecyclingBinCheck, &ctx, &env()).await;
    assert_kind(&c, HealthCheckResult::Error, "#cannot-write-recycle-bin");
    assert!(c.message.contains("/nonexistent/recycle"), "{}", c.message);
    config
        .set_value("recyclebin", &dir.path().display().to_string())
        .await
        .unwrap();
    assert_ok(&run(&RecyclingBinCheck, &ctx, &env()).await);
}

async fn add_import_list(ctx: &AppContext, name: &str, root: &str) -> i32 {
    let d: ImportListDefinition = ProviderDefinition {
        name: name.into(),
        implementation: "SonarrImport".into(),
        config_contract: "SonarrSettings".into(),
        settings: json!({}),
        extra: ImportListExtra {
            enable_automatic_add: true,
            root_folder_path: root.into(),
            ..Default::default()
        },
        ..Default::default()
    };
    ImportListService::new(ctx).create(d).await.unwrap().id
}

#[tokio::test]
async fn import_list_root_folder_check() {
    let (ctx, dir) = context().await;
    let root = dir.path().display().to_string();
    add_root(&ctx, &root).await;
    add_import_list(&ctx, "Good", &root).await;
    assert_ok(&run(&ImportListRootFolderCheck, &ctx, &env()).await);
    add_import_list(&ctx, "Bad", "/missing").await;
    add_import_list(&ctx, "Worse", "/missing").await;
    let c = run(&ImportListRootFolderCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#import-list-missing-root-folder",
    );
    assert_eq!(
        c.message,
        "Missing root folder for import list(s): /missing (Bad, Worse)"
    );
    add_import_list(&ctx, "Other", "/elsewhere").await;
    let c = run(&ImportListRootFolderCheck, &ctx, &env()).await;
    assert_eq!(
        c.message,
        "Multiple root folders are missing for import lists: /missing (Bad, Worse) | /elsewhere (Other)"
    );
}

// ---- provider status ------------------------------------------------------------

#[tokio::test]
async fn notification_and_import_list_status_checks() {
    let (ctx, _d) = context().await;
    let hook: NotificationDefinition = ProviderDefinition {
        name: "Hook".into(),
        implementation: "Webhook".into(),
        config_contract: "WebhookSettings".into(),
        settings: json!({"url": "http://localhost:1/hook", "method": 1}),
        extra: NotificationExtra {
            on_grab: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let hook = NotificationService::new(&ctx).create(hook).await.unwrap();
    assert_ok(&run(&NotificationStatusCheck, &ctx, &env()).await);
    let status = ProviderStatusService::notifications(&ctx);
    let mut row = sonarr_db::repositories::providers::NotificationStatusRow {
        provider_id: hook.id,
        initial_failure: Some(Utc::now()),
        disabled_till: Some(Utc::now() + TimeDelta::hours(1)),
        escalation_level: 2,
        ..Default::default()
    };
    status.repository().upsert(&mut row).await.unwrap();
    let c = run(&NotificationStatusCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#notifications-are-unavailable-due-to-failures",
    );
    assert_eq!(
        c.message,
        "All notifications are unavailable due to failures"
    );

    let list = add_import_list(&ctx, "List", "/tv").await;
    add_import_list(&ctx, "Other", "/tv").await;
    assert_ok(&run(&ImportListStatusCheck, &ctx, &env()).await);
    let status = ProviderStatusService::import_lists(&ctx);
    let mut row = sonarr_db::repositories::providers::ImportListStatusRow {
        provider_id: list,
        initial_failure: Some(Utc::now()),
        disabled_till: Some(Utc::now() + TimeDelta::hours(1)),
        escalation_level: 2,
        ..Default::default()
    };
    status.repository().upsert(&mut row).await.unwrap();
    let c = run(&ImportListStatusCheck, &ctx, &env()).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#import-lists-are-unavailable-due-to-failures",
    );
    assert_eq!(c.message, "Lists unavailable due to failures: List");
    let _ = BackoffPolicy::DEFAULT;
}

// ---- system -----------------------------------------------------------------------

#[tokio::test]
async fn system_time_check() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    let (ctx, _d) = context().await;
    let ctx =
        ctx.with_cloud_urls(sonarr_metadata::CloudUrls::with_single_base(&server.uri()).unwrap());
    Mock::given(method("GET"))
        .and(path("/services/time"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "dateTimeUtc": (Utc::now() - TimeDelta::days(2)).to_rfc3339()
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let c = run(&SystemTimeCheck, &ctx, &env()).await;
    assert_kind(&c, HealthCheckResult::Error, "#system-time-off");
    assert!(
        c.message
            .starts_with("System time is off by more than 1 day"),
        "{}",
        c.message
    );

    Mock::given(method("GET"))
        .and(path("/services/time"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "dateTimeUtc": Utc::now().to_rfc3339()
        })))
        .mount(&server)
        .await;
    assert_ok(&run(&SystemTimeCheck, &ctx, &env()).await);
}

#[tokio::test]
async fn proxy_check() {
    let (ctx, _d) = context().await;
    assert_ok(&run(&ProxyCheck, &ctx, &env()).await);
    let config = ConfigService::new(&ctx);
    config.set_value("proxyenabled", "True").await.unwrap();
    config
        .set_value("proxyhostname", "no-such-host.invalid")
        .await
        .unwrap();
    config.set_value("proxyport", "8080").await.unwrap();
    let c = run(&ProxyCheck, &ctx, &env()).await;
    assert_kind(&c, HealthCheckResult::Error, "#proxy-failed-resolve-ip");
    assert!(c.message.contains("no-such-host.invalid"), "{}", c.message);
}

// ---- host ---------------------------------------------------------------------------

fn base_host() -> HostSettings {
    HostSettings {
        api_key: "a".repeat(32),
        allowed_hosts: "sonarr.local".into(),
        authentication_method: "Forms".into(),
        authentication_required: "Enabled".into(),
        update_mechanism: "Docker".into(),
        startup_folder: PathBuf::from("/app/sonarr/bin"),
        app_data: PathBuf::from("/config"),
        is_docker: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn host_checks_healthy_defaults() {
    let (ctx, _d) = context().await;
    let e = host(base_host());
    for check in [
        &AllowedHostsCheck as &dyn HealthCheckProvider,
        &ApiKeyValidationCheck,
        &AppDataLocationCheck,
        &PackageGlobalMessageCheck,
        &PasswordResetTokenCheck,
        &OidcConfigurationCheck,
        &UpdateCheck,
    ] {
        assert_ok(&run(check, &ctx, &e).await);
    }
}

#[tokio::test]
async fn api_key_and_app_data_checks() {
    let (ctx, _d) = context().await;
    let c = run(
        &ApiKeyValidationCheck,
        &ctx,
        &host(HostSettings {
            api_key: "short".into(),
            ..base_host()
        }),
    )
    .await;
    assert_kind(&c, HealthCheckResult::Warning, "#invalid-api-key");
    assert_eq!(
        c.message,
        "Please update your API key to be at least 20 characters long. You can do this via settings or the config file"
    );

    // AppDataLocationFixture.
    let inside = HostSettings {
        app_data: PathBuf::from("/app/sonarr/bin/data"),
        ..base_host()
    };
    let c = run(&AppDataLocationCheck, &ctx, &host(inside)).await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#updating-will-not-be-possible-to-prevent-deleting-appdata-on-update",
    );
    let same = HostSettings {
        app_data: PathBuf::from("/app/sonarr/bin"),
        ..base_host()
    };
    assert_eq!(
        run(&AppDataLocationCheck, &ctx, &host(same)).await.kind,
        HealthCheckResult::Warning
    );
    let sibling = HostSettings {
        app_data: PathBuf::from("/app/sonarr/binary"),
        ..base_host()
    };
    assert_ok(&run(&AppDataLocationCheck, &ctx, &host(sibling)).await);
}

#[tokio::test]
async fn allowed_hosts_check() {
    // AllowedHostsCheckFixture.
    let (ctx, _d) = context().await;
    let with = |hosts: &str, required: &str| {
        host(HostSettings {
            allowed_hosts: hosts.into(),
            authentication_required: required.into(),
            ..base_host()
        })
    };
    assert_ok(&run(&AllowedHostsCheck, &ctx, &with("", "Enabled")).await);
    let c = run(
        &AllowedHostsCheck,
        &ctx,
        &with("", "DisabledForLocalAddresses"),
    )
    .await;
    assert_kind(
        &c,
        HealthCheckResult::Warning,
        "#allowed-hosts-not-configured",
    );
    assert_eq!(
        run(
            &AllowedHostsCheck,
            &ctx,
            &with("*", "DisabledForLocalAddresses")
        )
        .await
        .kind,
        HealthCheckResult::Warning
    );
    assert_ok(
        &run(
            &AllowedHostsCheck,
            &ctx,
            &with("sonarr.local", "DisabledForLocalAddresses"),
        )
        .await,
    );
    assert_eq!(
        checks::parse_allowed_hosts("::1, 2001:db8::1, [fe80::1]"),
        ["[::1]", "[2001:db8::1]", "[fe80::1]"]
    );
}

#[tokio::test]
async fn package_message_and_update_checks() {
    let (ctx, dir) = context().await;
    for (msg, kind, text) in [
        (
            "Error:Broken package",
            HealthCheckResult::Error,
            "Broken package",
        ),
        ("Warn:Careful", HealthCheckResult::Warning, "Careful"),
        ("Hello", HealthCheckResult::Notice, "Hello"),
    ] {
        let c = run(
            &PackageGlobalMessageCheck,
            &ctx,
            &host(HostSettings {
                package_global_message: Some(msg.into()),
                ..base_host()
            }),
        )
        .await;
        assert_kind(&c, kind, "#package-maintainer-message");
        assert_eq!(c.message, text);
    }

    // UpdateCheckFixture: built-in updates outside Docker need writable
    // folders; Docker never checks them.
    let builtin = |startup: PathBuf, docker: bool| {
        host(HostSettings {
            update_automatically: true,
            update_mechanism: "BuiltIn".into(),
            startup_folder: startup,
            is_docker: docker,
            user_name: "sonarr".into(),
            ..base_host()
        })
    };
    let c = run(
        &UpdateCheck,
        &ctx,
        &builtin(PathBuf::from("/nonexistent/bin"), false),
    )
    .await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#cannot-install-update-because-startup-folder-is-not-writable-by-the-user",
    );
    assert!(
        c.message
            .starts_with("Cannot install update because startup folder '/nonexistent/bin'"),
        "{}",
        c.message
    );
    let c = run(
        &UpdateCheck,
        &ctx,
        &builtin(dir.path().to_path_buf(), false),
    )
    .await;
    assert_kind(
        &c,
        HealthCheckResult::Error,
        "#cannot-install-update-because-ui-folder-is-not-writable-by-the-user",
    );
    std::fs::create_dir_all(dir.path().join("UI")).unwrap();
    assert_ok(
        &run(
            &UpdateCheck,
            &ctx,
            &builtin(dir.path().to_path_buf(), false),
        )
        .await,
    );
    assert_ok(
        &run(
            &UpdateCheck,
            &ctx,
            &builtin(PathBuf::from("/nonexistent/bin"), true),
        )
        .await,
    );
}

#[tokio::test]
async fn reset_token_and_oidc_checks() {
    let (ctx, _d) = context().await;
    let c = run(
        &PasswordResetTokenCheck,
        &ctx,
        &host(HostSettings {
            reset_token: Some("short".into()),
            ..base_host()
        }),
    )
    .await;
    assert_kind(&c, HealthCheckResult::Warning, "#password-reset-token");
    let c = run(
        &PasswordResetTokenCheck,
        &ctx,
        &host(HostSettings {
            reset_token: Some("x".repeat(20)),
            ..base_host()
        }),
    )
    .await;
    assert_eq!(c.kind, HealthCheckResult::Notice);

    let oidc = |authority: &str| {
        host(HostSettings {
            authentication_method: "Oidc".into(),
            oidc_authority: authority.into(),
            oidc_client_id: "id".into(),
            oidc_client_secret: "s".into(),
            oidc_user_identifier: "sub".into(),
            oidc_scopes: "openid profile".into(),
            ..base_host()
        })
    };
    assert_eq!(
        run(&OidcConfigurationCheck, &ctx, &oidc("http://idp"))
            .await
            .message,
        "The OIDC Authority must start with 'https://'"
    );
    assert_ok(&run(&OidcConfigurationCheck, &ctx, &oidc("HTTPS://idp")).await);
    let c = run(&OidcConfigurationCheck, &ctx, &oidc("")).await;
    assert_kind(&c, HealthCheckResult::Error, "#oidc-not-configured");
}

// ---- the service ---------------------------------------------------------------------

/// A check whose result the test sets.
struct Switch {
    source: &'static str,
    on: &'static [sonarr_core::services::maintenance::health::CheckOn],
    result: Mutex<HealthCheckResult>,
    runs: Mutex<usize>,
}

impl Switch {
    fn new(
        source: &'static str,
        on: &'static [sonarr_core::services::maintenance::health::CheckOn],
    ) -> Arc<Self> {
        Arc::new(Self {
            source,
            on,
            result: Mutex::new(HealthCheckResult::Ok),
            runs: Mutex::new(0),
        })
    }

    fn set(&self, r: HealthCheckResult) {
        *self.result.lock().unwrap() = r;
    }

    fn runs(&self) -> usize {
        *self.runs.lock().unwrap()
    }
}

#[async_trait]
impl HealthCheckProvider for Switch {
    fn source(&self) -> &'static str {
        self.source
    }
    fn check_on(&self) -> &'static [sonarr_core::services::maintenance::health::CheckOn] {
        self.on
    }
    async fn check(&self, _: &CheckContext<'_>) -> HealthCheck {
        *self.runs.lock().unwrap() += 1;
        let kind = *self.result.lock().unwrap();
        if kind == HealthCheckResult::Ok {
            sonarr_core::services::maintenance::health::ok(self.source)
        } else {
            sonarr_core::services::maintenance::health::failed(
                self.source,
                kind,
                format!("{} failed", self.source),
                None,
            )
        }
    }
}

use sonarr_core::services::maintenance::health::{CheckOn, CheckOnCondition, EventKind};

const ON_INDEXER: &[CheckOn] = &[CheckOn::always(EventKind::ProviderUpdated(
    ProviderType::Indexer,
))];
const ON_IMPORT_FAILED_ONLY: &[CheckOn] = &[CheckOn::when(
    EventKind::EpisodeImported,
    CheckOnCondition::FailedOnly,
)];

#[tokio::test]
async fn results_cache_and_transitions() {
    let (ctx, _d) = context().await;
    let a = Switch::new("ACheck", ON_INDEXER);
    let b = Switch::new("BCheck", &[]);
    let service = HealthCheckService::new(env(), vec![a.clone(), b.clone()]);
    service.set_started_at(Utc::now());
    let mut events = ctx.events().subscribe();

    assert!(service.run_startup(&ctx).await.is_empty());
    assert!(service.results().is_empty());
    let e = events.recv().await.unwrap();
    assert_eq!(
        (e.name.as_str(), e.action),
        ("health", ResourceAction::Sync)
    );

    a.set(HealthCheckResult::Warning);
    let t = service.run_command(&ctx, true).await;
    assert_eq!(t.len(), 1);
    assert!(
        matches!(&t[0], HealthTransition::Failed { check, in_startup_grace_period: true } if check.source == "ACheck")
    );
    assert_eq!(service.results().len(), 1);
    assert_eq!(
        service.results()[0].wiki_url.as_deref(),
        Some("https://wiki.servarr.com/sonarr/system#acheck-failed")
    );

    // Still failing: no new transition.
    assert!(service.run_command(&ctx, true).await.is_empty());

    a.set(HealthCheckResult::Ok);
    let t = service.run_command(&ctx, false).await;
    assert!(
        matches!(&t[0], HealthTransition::Restored { previous, .. } if previous.source == "ACheck")
    );
    assert!(service.results().is_empty());
}

#[tokio::test]
async fn events_select_and_rerun_checks() {
    let (ctx, _d) = context().await;
    let a = Switch::new("IndexerThing", ON_INDEXER);
    let b = Switch::new("ImportThing", ON_IMPORT_FAILED_ONLY);
    let service = Arc::new(HealthCheckService::new(env(), vec![a.clone(), b.clone()]));
    service.set_started_at(Utc::now());

    // Resource changes on the bus map to upstream's events.
    let indexer_updated = ResourceEvent {
        name: "indexer".into(),
        action: ResourceAction::Updated,
        resource: None,
    };
    assert_eq!(
        HealthEvent::from_resource_event(&indexer_updated),
        vec![HealthEvent::ProviderUpdated(ProviderType::Indexer)]
    );
    assert_eq!(
        HealthEvent::from_resource_event(&ResourceEvent {
            name: "series".into(),
            action: ResourceAction::Updated,
            resource: Some(json!({"status": "deleted"})),
        }),
        vec![HealthEvent::SeriesUpdated { deleted: true }]
    );
    assert!(HealthEvent::from_resource_event(&ResourceEvent {
        name: "command".into(),
        action: ResourceAction::Updated,
        resource: None,
    })
    .is_empty());

    assert_eq!(
        service.checks_for_event(&HealthEvent::ProviderUpdated(ProviderType::Indexer)),
        vec!["IndexerThing"]
    );
    // FailedOnly: not selected while the check passes.
    assert!(service
        .checks_for_event(&HealthEvent::EpisodeImported)
        .is_empty());
    b.set(HealthCheckResult::Error);
    service.run_sources(&ctx, &["ImportThing"]).await;
    assert_eq!(
        service.checks_for_event(&HealthEvent::EpisodeImported),
        vec!["ImportThing"]
    );

    // An event queues its checks; the debounce runs them.
    let before = a.runs();
    a.set(HealthCheckResult::Error);
    service
        .handle_event(&ctx, HealthEvent::ProviderUpdated(ProviderType::Indexer))
        .await;
    let t = service.flush_pending(&ctx).await;
    assert_eq!(a.runs(), before + 1);
    assert!(
        matches!(&t[0], HealthTransition::Failed { check, .. } if check.source == "IndexerThing")
    );
    assert!(service.flush_pending(&ctx).await.is_empty());
}

#[tokio::test]
async fn bus_events_rerun_checks_through_the_listener() {
    let (ctx, _d) = context().await;
    let service = HealthCheckService::for_context(&ctx);
    service.set_env(env());
    service.set_started_at(Utc::now());
    let _listener = sonarr_core::services::maintenance::health::spawn_event_listener(&ctx);
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    // No indexers: adding one is `ProviderAdded<IIndexer>`, which re-runs
    // IndexerRssCheck (after the 5 s debounce).
    let mut events = ctx.events().subscribe();
    ctx.events().publish(ResourceEvent {
        name: "indexer".into(),
        action: ResourceAction::Created,
        resource: None,
    });
    let health = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let e = events.recv().await.unwrap();
            if e.name == "health" {
                break;
            }
        }
    })
    .await;
    assert!(health.is_ok(), "no health run after the event");
    let sources: Vec<String> = service.results().into_iter().map(|c| c.source).collect();
    assert!(
        sources.contains(&"IndexerRssCheck".to_string()),
        "{sources:?}"
    );
    assert!(!sources.contains(&"MountCheck".to_string()), "{sources:?}");
}

#[test]
fn every_check_is_registered_once() {
    let all = checks::all();
    let mut names: Vec<&str> = all.iter().map(|c| c.source()).collect();
    assert_eq!(names.len(), 30);
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 30);
}
