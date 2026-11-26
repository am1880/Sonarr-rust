//! `services::series` against an in-memory upstream-schema database, with
//! SkyHook served by wiremock.

use std::collections::BTreeSet;

use chrono::{Duration, TimeZone, Utc};
use sonarr_core::app::AppContext;
use sonarr_core::ids::{QualityProfileId, SeriesId, TagId};
use sonarr_core::models::{
    AddSeriesOptions, MediaCover, MediaCoverType, MonitorType, Season, Series, SeriesType,
};
use sonarr_core::parsing::ports::SeriesFinder;
use sonarr_core::services::series::{
    commands::parse_command, media_covers, ApplyTags, DbSeriesStore, RootFolderService,
    SeasonPassSeries, SeriesEditorChanges, SeriesError, SeriesService,
};
use sonarr_core::tv::commands::TvCommand;
use sonarr_core::tv::monitoring::MonitoringOptions;
use sonarr_core::tv::ports::SeriesStore;
use sonarr_core::Language;
use sonarr_db::repositories::media::{
    EpisodeRepository, EpisodeRow, SceneMappingRepository, SceneMappingRow,
};
use sonarr_db::repositories::profiles::ImportListExclusionRepository;
use sonarr_db::repositories::providers::CommandRepository;
use sonarr_db::{Database, DbKind};
use sonarr_metadata::CloudUrls;
use sqlx::Row;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SHOW_75978: &str = include_str!("../../sonarr-metadata/tests/fixtures/show_75978.json");
const SEARCH_SIMPSONS: &str =
    include_str!("../../sonarr-metadata/tests/fixtures/search_the_simpsons.json");

struct Env {
    ctx: AppContext,
    server: MockServer,
    _app_data: tempfile::TempDir,
    media: tempfile::TempDir,
}

async fn env() -> Env {
    let server = MockServer::start().await;
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, app_data.path(), reqwest::Client::new())
        .with_cloud_urls(CloudUrls::with_single_base(&server.uri()).unwrap());
    Env {
        ctx,
        server,
        _app_data: app_data,
        media,
    }
}

fn json(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

async fn insert_profile(ctx: &AppContext) -> i32 {
    sqlx::query(
        "INSERT INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") VALUES ('Any', 1, '[]', 1, '[]', 0, 0, 1)",
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap()
    .last_insert_rowid() as i32
}

fn series(tvdb_id: i32, title: &str, path: &str) -> Series {
    Series {
        tvdb_id,
        title: title.into(),
        clean_title: title.to_lowercase().replace(' ', ""),
        sort_title: title.to_lowercase(),
        title_slug: title.to_lowercase().replace(' ', "-"),
        path: path.into(),
        quality_profile_id: QualityProfileId::new(1),
        monitored: true,
        season_folder: true,
        added: Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap(),
        seasons: vec![
            Season {
                season_number: 0,
                monitored: false,
                ..Default::default()
            },
            Season {
                season_number: 1,
                monitored: true,
                ..Default::default()
            },
        ],
        images: vec![MediaCover {
            cover_type: MediaCoverType::Poster,
            url: None,
            remote_url: Some("https://example.com/poster.jpg".into()),
        }],
        tags: BTreeSet::from([TagId::new(2)]),
        ..Default::default()
    }
}

async fn insert_series(ctx: &AppContext, s: Series) -> Series {
    DbSeriesStore::new(ctx.main_db().pool())
        .insert(s)
        .await
        .unwrap()
}

fn episode(series_id: i32, season: i32, number: i32, file: i32, aired_days_ago: i64) -> EpisodeRow {
    EpisodeRow {
        series_id,
        season_number: season,
        episode_number: number,
        title: Some(format!("E{number}")),
        episode_file_id: file,
        monitored: true,
        air_date_utc: Some(Utc::now() - Duration::days(aired_days_ago)),
        air_date: Some(
            (Utc::now() - Duration::days(aired_days_ago))
                .format("%Y-%m-%d")
                .to_string(),
        ),
        ..Default::default()
    }
}

async fn queued_commands(ctx: &AppContext) -> Vec<TvCommand> {
    CommandRepository::new(ctx.main_db().pool())
        .queued()
        .await
        .unwrap()
        .iter()
        .filter_map(parse_command)
        .collect()
}

#[tokio::test]
async fn stored_rows_use_upstream_encodings_and_read_back() {
    let e = env().await;
    let mut s = series(75978, "Family Guy", "/tv/Family Guy");
    s.language = Language::FRENCH;
    s.add_options = Some(AddSeriesOptions {
        monitor: MonitorType::Future,
        search_for_missing_episodes: true,
        ..Default::default()
    });
    let stored = insert_series(&e.ctx, s.clone()).await;

    let row = sqlx::query("SELECT \"Images\", \"Seasons\", \"Tags\", \"AddOptions\", \"Language\", \"Added\" FROM \"Series\" WHERE \"Id\" = ?")
        .bind(stored.id.get())
        .fetch_one(e.ctx.main_db().pool())
        .await
        .unwrap();
    let images: String = row.get("Images");
    let images: serde_json::Value = serde_json::from_str(&images).unwrap();
    assert_eq!(
        images,
        serde_json::json!([{"coverType": "poster", "remoteUrl": "https://example.com/poster.jpg"}])
    );
    let seasons: String = row.get("Seasons");
    assert!(!seasons.contains("null"), "nulls are omitted: {seasons}");
    let tags: String = row.get("Tags");
    assert_eq!(serde_json::from_str::<Vec<i32>>(&tags).unwrap(), vec![2]);
    let add_options: String = row.get("AddOptions");
    assert!(
        add_options.contains("\"monitor\": \"future\""),
        "{add_options}"
    );
    assert_eq!(row.get::<i32, _>("Language"), 2);
    assert_eq!(row.get::<String, _>("Added"), "2024-01-02 03:04:05Z");

    let svc = SeriesService::new(&e.ctx);
    let back = svc.get(stored.id).await.unwrap();
    assert_eq!(back.images, s.images);
    assert_eq!(back.seasons, s.seasons);
    assert_eq!(back.language, Language::FRENCH);
    assert_eq!(back.add_options, s.add_options);
    assert!(matches!(
        svc.get(SeriesId::new(99)).await,
        Err(SeriesError::SeriesNotFound(99))
    ));
}

#[tokio::test]
async fn series_finder_matches_clean_titles() {
    let e = env().await;
    insert_series(&e.ctx, series(1, "The Office US", "/tv/a")).await;
    insert_series(&e.ctx, series(2, "Family Guy", "/tv/b")).await;
    let store = DbSeriesStore::new(e.ctx.main_db().pool());
    let found = store.find_all_by_title("Family.Guy").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].tvdb_id, 2);
    assert_eq!(
        store.find_by_tvdb_id(1).await.unwrap().map(|s| s.title),
        Some("The Office US".into())
    );
    assert!(store
        .find_by_title_inexact("Family Guy S01E01 720p")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn add_fetches_metadata_builds_path_and_queues_refresh() {
    let e = env().await;
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/eng/75978/official"))
        .respond_with(json(SHOW_75978))
        .mount(&e.server)
        .await;
    let root = e.media.path().to_string_lossy().to_string();
    RootFolderService::new(&e.ctx).add(&root).await.unwrap();
    let profile = insert_profile(&e.ctx).await;

    let svc = SeriesService::new(&e.ctx);
    let new = Series {
        tvdb_id: 75978,
        title: "Family Guy".into(),
        quality_profile_id: QualityProfileId::new(profile),
        root_folder_path: Some(root.clone()),
        monitored: true,
        season_folder: true,
        add_options: Some(AddSeriesOptions {
            monitor: MonitorType::All,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(svc.validate_new(&new).await.unwrap().is_empty());

    let added = svc.add(new.clone()).await.unwrap();
    assert!(added.id.get() > 0);
    assert_eq!(added.title, "Family Guy");
    assert_eq!(added.path, format!("{root}/Family Guy"));
    assert_eq!(added.clean_title, "familyguy");
    assert_eq!(added.language, Language::ENGLISH);
    assert!(!added.seasons.is_empty());
    assert!(added.add_options.is_some());

    let commands = queued_commands(&e.ctx).await;
    assert_eq!(commands.len(), 1);
    assert!(
        matches!(&commands[0], TvCommand::RefreshSeries(c) if c.is_new_series && c.series_ids == vec![added.id])
    );
    let body = &CommandRepository::new(e.ctx.main_db().pool())
        .queued()
        .await
        .unwrap()[0]
        .body;
    assert_eq!(body["name"], "RefreshSeries");
    assert_eq!(body["trigger"], "unspecified");

    // Adding again fails validation.
    let failures = svc.validate_new(&new).await.unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property, "TvdbId");
    assert_eq!(failures[0].message, "This series has already been added");
}

#[tokio::test]
async fn validate_new_reports_upstream_failures() {
    let e = env().await;
    let svc = SeriesService::new(&e.ctx);
    let failures = svc
        .validate_new(&Series {
            root_folder_path: Some("/does/not/exist".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let props: Vec<&str> = failures.iter().map(|f| f.property.as_str()).collect();
    assert_eq!(
        props,
        vec!["RootFolderPath", "QualityProfileId", "Title", "TvdbId"]
    );
    assert_eq!(
        failures[0].message,
        "Root folder '/does/not/exist' does not exist"
    );
}

#[tokio::test]
async fn update_applies_changes_and_monitors_seasons() {
    let e = env().await;
    let profile = insert_profile(&e.ctx).await;
    let mut s = series(10, "Show", "/tv/Show");
    s.quality_profile_id = QualityProfileId::new(profile);
    let stored = insert_series(&e.ctx, s).await;
    let episodes = EpisodeRepository::new(e.ctx.main_db().pool());
    episodes
        .insert_many(&[
            episode(stored.id.get(), 1, 1, 0, 10),
            episode(stored.id.get(), 1, 2, 0, 5),
        ])
        .await
        .unwrap();

    let svc = SeriesService::new(&e.ctx);
    let mut changes = stored.clone();
    changes.seasons[1].monitored = false;
    changes.series_type = SeriesType::Anime;
    changes.title = "Ignored".into();
    let updated = svc.update(changes, false).await.unwrap();
    assert_eq!(updated.series_type, SeriesType::Anime);
    assert_eq!(updated.title, "Show", "title is not user-editable");
    let rows = episodes.get_episodes(stored.id.get()).await.unwrap();
    assert!(rows.iter().all(|r| !r.monitored));
    // A series type change queues a refresh (`SeriesEditedService`).
    assert!(matches!(
        queued_commands(&e.ctx).await.as_slice(),
        [TvCommand::RefreshSeries(c)] if !c.is_new_series
    ));

    // Move: the path stays and the destination is pending until moved.
    let mut changes = updated.clone();
    changes.path = "/tv/Moved".into();
    let moved = svc.update(changes, true).await.unwrap();
    assert_eq!(moved.path, "/tv/Show");
    assert_eq!(moved.pending_path.as_deref(), Some("/tv/Moved"));
    assert!(queued_commands(&e.ctx)
        .await
        .iter()
        .any(|c| matches!(c, TvCommand::MoveSeries(m) if m.destination_path == "/tv/Moved")));
}

#[tokio::test]
async fn bulk_edit_applies_tags_and_flags() {
    let e = env().await;
    let profile = insert_profile(&e.ctx).await;
    let a = insert_series(&e.ctx, series(1, "A", "/tv/A")).await;
    let b = insert_series(&e.ctx, series(2, "B", "/tv/B")).await;
    let svc = SeriesService::new(&e.ctx);
    let updated = svc
        .bulk_edit(SeriesEditorChanges {
            series_ids: vec![a.id, b.id],
            monitored: Some(false),
            quality_profile_id: Some(QualityProfileId::new(profile)),
            tags: Some(vec![TagId::new(5)]),
            apply_tags: ApplyTags::Add,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(updated.len(), 2);
    let a = svc.get(a.id).await.unwrap();
    assert!(!a.monitored);
    assert_eq!(a.quality_profile_id.get(), profile);
    assert_eq!(a.tags, BTreeSet::from([TagId::new(2), TagId::new(5)]));

    svc.bulk_edit(SeriesEditorChanges {
        series_ids: vec![a.id],
        tags: Some(vec![TagId::new(2)]),
        apply_tags: ApplyTags::Remove,
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(
        svc.get(a.id).await.unwrap().tags,
        BTreeSet::from([TagId::new(5)])
    );
}

#[tokio::test]
async fn season_pass_sets_episode_monitoring() {
    let e = env().await;
    let stored = insert_series(&e.ctx, series(10, "Show", "/tv/Show")).await;
    let episodes = EpisodeRepository::new(e.ctx.main_db().pool());
    episodes
        .insert_many(&[episode(stored.id.get(), 1, 1, 0, 10)])
        .await
        .unwrap();
    let svc = SeriesService::new(&e.ctx);
    svc.season_pass(
        vec![SeasonPassSeries {
            id: stored.id,
            monitored: Some(true),
            seasons: vec![],
        }],
        Some(MonitoringOptions::new(MonitorType::None)),
    )
    .await
    .unwrap();
    let s = svc.get(stored.id).await.unwrap();
    assert!(!s.monitored);
    assert!(s.seasons.iter().all(|s| !s.monitored));
    assert!(episodes
        .get_episodes(stored.id.get())
        .await
        .unwrap()
        .iter()
        .all(|e| !e.monitored));
}

#[tokio::test]
async fn statistics_aggregate_episodes() {
    let e = env().await;
    let stored = insert_series(&e.ctx, series(10, "Show", "/tv/Show")).await;
    EpisodeRepository::new(e.ctx.main_db().pool())
        .insert_many(&[
            episode(stored.id.get(), 1, 1, 7, 10),
            episode(stored.id.get(), 1, 2, 0, 5),
            episode(stored.id.get(), 1, 3, 0, -5),
        ])
        .await
        .unwrap();
    let svc = SeriesService::new(&e.ctx);
    let stats = svc.statistics(stored.id).await.unwrap();
    assert_eq!(stats.total_episode_count, 3);
    assert_eq!(stats.episode_count, 2);
    assert_eq!(stats.episode_file_count, 1);
    assert!(stats.next_airing.is_some());
    assert!(stats.previous_airing.is_some());
    let all = svc.statistics_all().await.unwrap();
    assert_eq!(all[&stored.id].total_episode_count, 3);
}

#[tokio::test]
async fn lookup_maps_results_and_prefers_library_series() {
    let e = env().await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/"))
        .and(query_param("term", "the simpsons"))
        .respond_with(json(SEARCH_SIMPSONS))
        .mount(&e.server)
        .await;
    let existing = insert_series(&e.ctx, series(71663, "The Simpsons", "/tv/Simpsons")).await;
    let svc = SeriesService::new(&e.ctx);
    let results = svc.lookup("The Simpsons").await.unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].id, existing.id);
    assert_eq!(results[1].id.get(), 0);
    assert_eq!(results[1].tvdb_id, 470310);

    // `tvdb:` terms answer from the library without a request.
    let results = svc.lookup("tvdb:71663").await.unwrap();
    assert_eq!(results[0].id, existing.id);
    assert!(svc.lookup("tvdb:abc").await.unwrap().is_empty());
}

#[tokio::test]
async fn delete_removes_rows_covers_and_adds_exclusion() {
    let e = env().await;
    let folder = e.media.path().join("Show");
    std::fs::create_dir_all(&folder).unwrap();
    let stored = insert_series(&e.ctx, series(10, "Show", &folder.to_string_lossy())).await;
    EpisodeRepository::new(e.ctx.main_db().pool())
        .insert_many(&[episode(stored.id.get(), 1, 1, 0, 10)])
        .await
        .unwrap();
    let covers = media_covers::series_cover_folder(&e.ctx, stored.id.get());
    std::fs::create_dir_all(&covers).unwrap();
    std::fs::write(covers.join("poster.jpg"), b"x").unwrap();

    let svc = SeriesService::new(&e.ctx);
    let deleted = svc.delete(&[stored.id], true, true).await.unwrap();
    assert_eq!(deleted.len(), 1);
    assert!(svc.find(stored.id).await.unwrap().is_none());
    assert!(EpisodeRepository::new(e.ctx.main_db().pool())
        .get_episodes(stored.id.get())
        .await
        .unwrap()
        .is_empty());
    assert!(!covers.exists());
    assert!(!folder.exists());
    let exclusion = ImportListExclusionRepository::new(e.ctx.main_db().pool())
        .find_by_tvdb_id(10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exclusion.title, "Show");
}

#[tokio::test]
async fn root_folders_list_unmapped_folders_and_validate() {
    let e = env().await;
    let root = e.media.path().to_string_lossy().to_string();
    std::fs::create_dir_all(e.media.path().join("Mapped")).unwrap();
    std::fs::create_dir_all(e.media.path().join("Unmapped")).unwrap();
    std::fs::create_dir_all(e.media.path().join("lost+found")).unwrap();
    insert_series(&e.ctx, series(1, "Mapped", &format!("{root}/Mapped"))).await;

    let svc = RootFolderService::new(&e.ctx);
    let added = svc.add(&root).await.unwrap();
    assert!(added.accessible);
    assert!(added.free_space.is_some());
    let names: Vec<&str> = added
        .unmapped_folders
        .iter()
        .map(|u| u.name.as_str())
        .collect();
    assert_eq!(names, vec!["Unmapped"]);
    assert_eq!(added.unmapped_folders[0].relative_path, "Unmapped");

    // Duplicate and missing paths fail like upstream's validators.
    match svc.add(&root).await {
        Err(SeriesError::Validation(f)) => {
            assert_eq!(
                f[0].message,
                format!("Path '{root}' is already configured as a root folder")
            )
        }
        other => panic!("{other:?}"),
    }
    match svc.add("/definitely/missing").await {
        Err(SeriesError::Validation(f)) => {
            assert_eq!(f[0].message, "Path '/definitely/missing' does not exist")
        }
        other => panic!("{other:?}"),
    }

    let all = svc.all_with_unmapped_folders().await.unwrap();
    assert_eq!(all.len(), 1);
    svc.remove(added.id).await.unwrap();
    assert!(svc.all().await.unwrap().is_empty());
    assert!(matches!(
        svc.get(added.id, true).await,
        Err(SeriesError::RootFolderNotFound(_))
    ));
}

#[tokio::test]
async fn alternate_titles_come_from_scene_mappings() {
    let e = env().await;
    SceneMappingRepository::new(e.ctx.main_db().pool())
        .insert(&SceneMappingRow {
            tvdb_id: 10,
            search_term: "Show".into(),
            parse_term: "show".into(),
            title: Some("Show AKA".into()),
            season_number: Some(-1),
            filter_regex: Some("x".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let titles = SeriesService::new(&e.ctx).alternate_titles().await.unwrap();
    assert_eq!(titles[&10][0].title.as_deref(), Some("Show AKA"));
    assert_eq!(titles[&10][0].comment.as_deref(), Some("Limited matching"));
}

#[tokio::test]
async fn cover_urls_are_local_or_proxied() {
    let e = env().await;
    let mut covers = vec![MediaCover {
        cover_type: MediaCoverType::Poster,
        url: None,
        remote_url: Some("https://example.com/a/poster.jpg".into()),
    }];
    media_covers::convert_to_local_urls(&e.ctx, "", 3, &mut covers).await;
    assert_eq!(covers[0].url.as_deref(), Some("/MediaCover/3/poster.jpg"));

    let path = media_covers::cover_path(&e.ctx, 3, MediaCoverType::Poster, None);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"x").unwrap();
    media_covers::convert_to_local_urls(&e.ctx, "/sonarr", 3, &mut covers).await;
    assert!(covers[0]
        .url
        .as_deref()
        .unwrap()
        .starts_with("/sonarr/MediaCover/3/poster.jpg?lastWrite="));

    media_covers::convert_to_local_urls(&e.ctx, "", 0, &mut covers).await;
    let url = covers[0].url.clone().unwrap();
    assert!(
        url.starts_with("/MediaCoverProxy/") && url.ends_with("/poster.jpg"),
        "{url}"
    );
    let hash = url.split('/').nth(2).unwrap();
    assert_eq!(
        media_covers::proxied_url(&e.ctx, hash).as_deref(),
        Some("https://example.com/a/poster.jpg")
    );
}

#[tokio::test]
async fn startup_clears_stale_pending_paths() {
    let e = env().await;
    let mut s = series(1, "A", "/tv/A");
    s.pending_path = Some("/tv/B".into());
    let stored = insert_series(&e.ctx, s).await;
    sonarr_core::services::series::on_startup(&e.ctx)
        .await
        .unwrap();
    assert_eq!(
        SeriesService::new(&e.ctx)
            .get(stored.id)
            .await
            .unwrap()
            .pending_path,
        None
    );
}
