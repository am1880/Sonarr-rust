//! The `ImportListSync` command end to end against an in-memory upstream
//! database, with the lists and SkyHook served by wiremock: series added
//! once with the list's options, excluded and existing series skipped,
//! failure isolation, refresh intervals, item sync and the list-sync
//! clean-up levels.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, Utc};
use serde_json::json;
use sonarr_core::app::AppContext;
use sonarr_core::ids::{SeriesId, TagId};
use sonarr_core::models::{MonitorType, NewItemMonitorType, Series, SeriesType};
use sonarr_core::services::commands::{CommandBody, HandlerRegistry};
use sonarr_core::services::import_lists::{
    self, install_endpoints, ImportListEndpoints, ImportListItemService, ImportListSyncService,
};
use sonarr_core::services::providers::{
    ImportListDefinition, ImportListExtra, ImportListService, ProviderDefinition,
    ProviderStatusService,
};
use sonarr_core::services::series::{DbSeriesStore, RootFolderService, SeriesService};
use sonarr_core::services::settings::ConfigService;
use sonarr_core::tv::ports::SeriesStore;
use sonarr_db::repositories::profiles::{ImportListExclusionRepository, ImportListExclusionRow};
use sonarr_db::{Database, DbKind};
use sonarr_metadata::CloudUrls;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SHOW_75978: &str = include_str!("../../sonarr-metadata/tests/fixtures/show_75978.json");
const SEARCH_IMDB: &str =
    include_str!("../../sonarr-metadata/tests/fixtures/search_imdb_tt0496424.json");

struct Env {
    ctx: AppContext,
    server: MockServer,
    root: String,
    profile: i32,
    _app_data: tempfile::TempDir,
    _media: tempfile::TempDir,
}

async fn env() -> Env {
    let server = MockServer::start().await;
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, app_data.path(), reqwest::Client::new())
        .with_cloud_urls(CloudUrls::with_single_base(&server.uri()).unwrap());
    install_endpoints(
        &ctx,
        ImportListEndpoints::with_single_base(&server.uri()).unwrap(),
    );
    let root = media.path().to_string_lossy().to_string();
    RootFolderService::new(&ctx).add(&root).await.unwrap();
    let profile = sqlx::query(
        "INSERT INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") VALUES ('Any', 1, '[]', 1, '[]', 0, 0, 1)",
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap()
    .last_insert_rowid() as i32;
    Env {
        ctx,
        server,
        root,
        profile,
        _app_data: app_data,
        _media: media,
    }
}

fn ok_json(body: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn mount_show(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/eng/75978/official"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(SHOW_75978.as_bytes().to_vec(), "application/json"),
        )
        .mount(server)
        .await;
}

impl Env {
    async fn custom_list(&self, name: &str, route: &str, tags: &[i32]) -> ImportListDefinition {
        let d = ProviderDefinition {
            id: 0,
            name: name.into(),
            implementation: "CustomImport".into(),
            config_contract: "CustomSettings".into(),
            settings: json!({"baseUrl": format!("{}{route}", self.server.uri())}),
            tags: tags.iter().copied().collect::<BTreeSet<_>>(),
            extra: ImportListExtra {
                enable_automatic_add: true,
                search_for_missing_episodes: false,
                root_folder_path: self.root.clone(),
                should_monitor: MonitorType::FirstSeason.as_i32(),
                monitor_new_items: NewItemMonitorType::None.as_i32(),
                quality_profile_id: self.profile,
                series_type: SeriesType::Anime.as_i32(),
                season_folder: false,
                ..Default::default()
            },
        };
        ImportListService::new(&self.ctx).create(d).await.unwrap()
    }

    async fn insert_series(&self, tvdb_id: i32, tmdb_id: i32, title: &str) -> Series {
        DbSeriesStore::new(self.ctx.main_db().pool())
            .insert(Series {
                tvdb_id,
                tmdb_id,
                title: title.into(),
                clean_title: title.to_lowercase(),
                sort_title: title.to_lowercase(),
                title_slug: title.to_lowercase().replace(' ', "-"),
                path: format!("{}/{title}", self.root),
                quality_profile_id: sonarr_core::ids::QualityProfileId::new(self.profile),
                monitored: true,
                added: Utc::now(),
                ..Default::default()
            })
            .await
            .unwrap()
    }

    fn sync(&self) -> ImportListSyncService {
        ImportListSyncService::new(&self.ctx)
    }
}

#[tokio::test]
async fn sync_adds_new_series_with_list_options_and_skips_excluded_and_existing() {
    let e = env().await;
    mount_show(&e.server).await;
    Mock::given(method("GET"))
        .and(path("/list"))
        .respond_with(ok_json(json!([
            {"title": "Family Guy", "tvdbId": 75978},
            {"title": "Excluded", "tvdbId": 111},
            {"title": "Existing", "tvdbId": 222},
            {"title": "Family Guy again", "tvdbId": 75978}
        ])))
        .expect(1)
        .mount(&e.server)
        .await;
    let list = e.custom_list("Custom", "/list", &[7]).await;
    ImportListExclusionRepository::new(e.ctx.main_db().pool())
        .insert(ImportListExclusionRow {
            id: 0,
            tvdb_id: 111,
            title: "Excluded".into(),
        })
        .await
        .unwrap();
    e.insert_series(222, 2, "Existing").await;

    let summary = e.sync().execute(None).await.unwrap();
    assert_eq!(summary.items_found, 4);
    assert_eq!(summary.series_to_add, 1);
    assert_eq!(summary.added.len(), 1);
    assert_eq!(
        summary.message,
        "Import List Sync Completed. Items found: 4, Series added: 1"
    );

    let series = SeriesService::new(&e.ctx);
    let added = series.find_by_tvdb_id(75978).await.unwrap().unwrap();
    assert!(added.path.starts_with(&e.root));
    assert_eq!(added.quality_profile_id.get(), e.profile);
    assert_eq!(added.series_type, SeriesType::Anime);
    assert!(!added.season_folder);
    assert!(added.monitored);
    assert_eq!(added.monitor_new_items, NewItemMonitorType::None);
    assert_eq!(added.tags, BTreeSet::from([TagId::new(7)]));
    let options = added.add_options.unwrap();
    assert_eq!(options.monitor, MonitorType::FirstSeason);
    assert!(!options.search_for_missing_episodes);
    assert_eq!(series.all().await.unwrap().len(), 2);

    // Items are stored for the list, status records the sync.
    let items = ImportListItemService::new(&e.ctx)
        .get_all_for_lists(&[list.id])
        .await
        .unwrap();
    assert_eq!(items.len(), 4);
    let status = ProviderStatusService::import_lists(&e.ctx)
        .status(list.id)
        .await
        .unwrap();
    assert!(status.last_info_sync.is_some());
    assert!(!status.has_removed_item_since_last_clean);

    // Within the six hour refresh interval the list is not fetched again
    // (`expect(1)` above), and nothing is added twice.
    let again = e.sync().execute(None).await.unwrap();
    assert_eq!(again.items_found, 0);
    assert_eq!(series.all().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_failing_list_does_not_stop_the_others() {
    let e = env().await;
    mount_show(&e.server).await;
    Mock::given(method("GET"))
        .and(path("/broken"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/good"))
        .respond_with(ok_json(json!([{"title": "Family Guy", "tvdbId": 75978}])))
        .mount(&e.server)
        .await;
    let broken = e.custom_list("Broken", "/broken", &[]).await;
    let good = e.custom_list("Good", "/good", &[]).await;

    let summary = e.sync().execute(None).await.unwrap();
    assert_eq!(summary.added.len(), 1);
    let status = ProviderStatusService::import_lists(&e.ctx);
    let failed = status.status(broken.id).await.unwrap();
    assert_eq!(failed.escalation_level, 1);
    assert!(failed.last_info_sync.is_none());
    let ok = status.status(good.id).await.unwrap();
    assert_eq!(ok.escalation_level, 0);
    assert!(ok.last_info_sync.is_some());
    assert!(ImportListItemService::new(&e.ctx)
        .get_all_for_lists(&[broken.id])
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn refresh_interval_is_respected_and_single_list_sync_ignores_it() {
    let e = env().await;
    Mock::given(method("GET"))
        .and(path("/list"))
        .respond_with(ok_json(json!([{"title": "Unknown", "tvdbId": 0}])))
        .expect(2)
        .mount(&e.server)
        .await;
    let list = e.custom_list("Custom", "/list", &[]).await;
    let status = ProviderStatusService::import_lists(&e.ctx);
    // Synced five hours ago: not due (six hour interval).
    status
        .update_list_sync_status_at(list.id, false, Utc::now() - Duration::hours(5))
        .await
        .unwrap();
    assert_eq!(e.sync().execute(None).await.unwrap().items_found, 0);
    // Seven hours ago: due.
    status
        .update_list_sync_status_at(list.id, false, Utc::now() - Duration::hours(7))
        .await
        .unwrap();
    let summary = e.sync().execute(None).await.unwrap();
    assert_eq!(summary.items_found, 1);
    assert_eq!(summary.series_to_add, 0);
    // A sync of one list (after a save) fetches it whatever the interval.
    let single = e.sync().execute(Some(list.id)).await.unwrap();
    assert_eq!(single.items_found, 1);
}

#[tokio::test]
async fn items_missing_a_tvdb_id_are_mapped_through_skyhook() {
    let e = env().await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/"))
        .and(query_param("term", "imdb:tt0496424"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(SEARCH_IMDB.as_bytes().to_vec(), "application/json"),
        )
        .expect(1)
        .mount(&e.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/list/ls000001/export"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "Position,Const,Created,Modified,Description,Title\n1,tt0496424,,,,30 Rock\n",
        ))
        .mount(&e.server)
        .await;
    let list = ImportListService::new(&e.ctx)
        .create(ProviderDefinition {
            name: "IMDb".into(),
            implementation: "ImdbListImport".into(),
            config_contract: "ImdbListSettings".into(),
            settings: json!({"listId": "ls000001"}),
            extra: ImportListExtra {
                enable_automatic_add: true,
                root_folder_path: e.root.clone(),
                quality_profile_id: e.profile,
                should_monitor: MonitorType::All.as_i32(),
                ..Default::default()
            },
            ..Default::default()
        })
        .await
        .unwrap();
    // Mapped to TVDB 79488; its metadata is not served, so the add fails
    // and is skipped (upstream adds with `ignoreErrors`).
    let summary = e.sync().execute(Some(list.id)).await.unwrap();
    assert_eq!(summary.items_found, 1);
    assert_eq!(summary.series_to_add, 1);
    assert!(summary.added.is_empty());
}

#[tokio::test]
async fn item_sync_updates_and_removes_list_items() {
    let e = env().await;
    let list = e.custom_list("Custom", "/list", &[]).await;
    let items = ImportListItemService::new(&e.ctx);
    let first = vec![
        import_lists::ImportListItem {
            title: "A".into(),
            tvdb_id: 1,
            ..Default::default()
        },
        import_lists::ImportListItem {
            title: "B".into(),
            imdb_id: Some("tt1".into()),
            ..Default::default()
        },
    ];
    assert_eq!(
        items.sync_series_for_list(&first, list.id).await.unwrap(),
        0
    );
    let second = vec![import_lists::ImportListItem {
        title: "A renamed".into(),
        tvdb_id: 1,
        year: 2001,
        ..Default::default()
    }];
    assert_eq!(
        items.sync_series_for_list(&second, list.id).await.unwrap(),
        1
    );
    let stored = items.get_all_for_lists(&[list.id]).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].title, "A renamed");
    assert_eq!(stored[0].year, 2001);
    items.delete_for_list(list.id).await.unwrap();
    assert!(items.all().await.unwrap().is_empty());
}

async fn set_level(ctx: &AppContext, level: &str, tag: i32) {
    ConfigService::new(ctx)
        .save_values(BTreeMap::from([
            ("listsynclevel".to_string(), level.to_string()),
            ("listsynctag".to_string(), tag.to_string()),
        ]))
        .await
        .unwrap();
}

/// A list that has been synced and has removed items since the last clean,
/// whose items hold only `on_list`.
async fn pending_clean(e: &Env, on_list: i32) -> ImportListDefinition {
    let list = e.custom_list("Custom", "/list", &[]).await;
    ImportListItemService::new(&e.ctx)
        .sync_series_for_list(
            &[import_lists::ImportListItem {
                title: "Kept".into(),
                tvdb_id: on_list,
                ..Default::default()
            }],
            list.id,
        )
        .await
        .unwrap();
    ProviderStatusService::import_lists(&e.ctx)
        .update_list_sync_status(list.id, true)
        .await
        .unwrap();
    list
}

async fn stored(e: &Env, id: SeriesId) -> Series {
    SeriesService::new(&e.ctx).get(id).await.unwrap()
}

#[tokio::test]
async fn clean_up_keep_and_unmonitor() {
    let e = env().await;
    let kept = e.insert_series(1, 10, "Kept").await;
    let gone = e.insert_series(2, 20, "Gone").await;
    let list = pending_clean(&e, 1).await;
    set_level(&e.ctx, "KeepAndUnmonitor", 0).await;
    e.sync().try_clean_library().await.unwrap();
    assert!(stored(&e, kept.id).await.monitored);
    assert!(!stored(&e, gone.id).await.monitored);
    let status = ProviderStatusService::import_lists(&e.ctx)
        .status(list.id)
        .await
        .unwrap();
    assert!(!status.has_removed_item_since_last_clean);
}

#[tokio::test]
async fn clean_up_keep_and_tag() {
    let e = env().await;
    let kept = e.insert_series(1, 10, "Kept").await;
    let gone = e.insert_series(2, 20, "Gone").await;
    pending_clean(&e, 1).await;
    set_level(&e.ctx, "KeepAndTag", 5).await;
    e.sync().try_clean_library().await.unwrap();
    assert!(stored(&e, kept.id).await.tags.is_empty());
    let tagged = stored(&e, gone.id).await;
    assert_eq!(tagged.tags, BTreeSet::from([TagId::new(5)]));
    assert!(tagged.monitored);
}

#[tokio::test]
async fn clean_up_log_only_and_disabled_change_nothing() {
    let e = env().await;
    let gone = e.insert_series(2, 20, "Gone").await;
    let list = pending_clean(&e, 1).await;
    let status = ProviderStatusService::import_lists(&e.ctx);

    // Disabled: no clean at all, the pending flag stays.
    set_level(&e.ctx, "Disabled", 0).await;
    e.sync().try_clean_library().await.unwrap();
    assert!(
        status
            .status(list.id)
            .await
            .unwrap()
            .has_removed_item_since_last_clean
    );

    // Log only: series untouched, lists marked as cleaned.
    set_level(&e.ctx, "LogOnly", 0).await;
    e.sync().try_clean_library().await.unwrap();
    assert!(stored(&e, gone.id).await.monitored);
    assert!(
        !status
            .status(list.id)
            .await
            .unwrap()
            .has_removed_item_since_last_clean
    );
}

#[tokio::test]
async fn clean_up_waits_for_every_list_to_sync() {
    let e = env().await;
    let gone = e.insert_series(2, 20, "Gone").await;
    pending_clean(&e, 1).await;
    // A second enabled list that never synced blocks the clean-up.
    e.custom_list("Never synced", "/other", &[]).await;
    set_level(&e.ctx, "KeepAndUnmonitor", 0).await;
    e.sync().try_clean_library().await.unwrap();
    assert!(stored(&e, gone.id).await.monitored);
}

#[tokio::test]
async fn command_handler_is_registered() {
    let mut registry = HandlerRegistry::new();
    import_lists::register_handlers(&mut registry);
    assert!(registry.contains("ImportListSync"));
    assert!(registry.contains("ImportListSyncCommand"));
    let body = CommandBody::new("ImportListSync").unwrap();
    assert_eq!(body.name, "ImportListSync");
}
