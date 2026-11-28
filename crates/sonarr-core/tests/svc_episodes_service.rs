//! `services::episodes` over an in-memory upstream schema.

use chrono::{Duration, TimeZone, Utc};
use serde_json::json;
use sonarr_core::app::AppContext;
use sonarr_core::decision::ports::{EpisodeFileLookup, EpisodeLookup};
use sonarr_core::ids::{EpisodeFileId, EpisodeId, SeriesId};
use sonarr_core::models::{Episode, EpisodeFile, Language, Quality, QualityModel, Revision};
use sonarr_core::parsing::ports::EpisodeFinder;
use sonarr_core::services::episodes::{
    qualities_below_cutoff, DbEpisodes, EpisodeError, EpisodeFileCalculator, EpisodeFileService,
    EpisodeService, MonitoredFilter, PagingSpec, SortDirection,
};
use sonarr_core::tv::ports::EpisodeStore;
use sonarr_db::repositories::media::SeriesRow;
use sonarr_db::repositories::profiles::{
    ConfigRepository, CustomFormatRepository, CustomFormatRow, ProfileFormatItemRow,
    QualityProfileRepository, QualityProfileRow, RootFolderRepository, RootFolderRow,
    SpecificationRow,
};
use sonarr_db::{Database, DbKind};

async fn context() -> AppContext {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    AppContext::new(db, None, "/config", reqwest::Client::new())
}

fn quality_item(id: i32, allowed: bool) -> serde_json::Value {
    json!({"quality": id, "items": [], "allowed": allowed})
}

/// Profile: SDTV < HDTV-720p (cutoff) < Bluray-1080p, plus a custom
/// format scored 10.
async fn add_profile(ctx: &AppContext, format_id: i32) -> i32 {
    QualityProfileRepository::new(ctx.main_db().pool())
        .insert(QualityProfileRow {
            id: 0,
            name: "HD".into(),
            upgrade_allowed: true,
            cutoff: Quality::HDTV_720P.id,
            min_format_score: 0,
            cutoff_format_score: 0,
            min_upgrade_format_score: 1,
            format_items: vec![ProfileFormatItemRow {
                format: format_id,
                score: 10,
            }],
            items: vec![
                quality_item(Quality::SDTV.id, true),
                quality_item(Quality::HDTV_720P.id, true),
                quality_item(Quality::BLURAY_1080P.id, true),
            ],
        })
        .await
        .unwrap()
        .id
}

async fn add_x264_format(ctx: &AppContext) -> i32 {
    CustomFormatRepository::new(ctx.main_db().pool())
        .insert(CustomFormatRow {
            id: 0,
            name: "x264".into(),
            include_custom_format_when_renaming: false,
            specifications: vec![SpecificationRow {
                type_name: "ReleaseTitleSpecification".into(),
                body: json!({"name": "x264", "value": "x264", "negate": false, "required": true}),
            }],
        })
        .await
        .unwrap()
        .id
}

async fn add_series(ctx: &AppContext, title: &str, path: &str, profile_id: i32) -> SeriesId {
    let id = sonarr_db::repositories::media::SeriesRepository::new(ctx.main_db().pool())
        .insert(&SeriesRow {
            title: title.into(),
            clean_title: title.to_lowercase(),
            sort_title: Some(title.to_lowercase()),
            path: path.into(),
            monitored: true,
            runtime: 30,
            quality_profile_id: profile_id,
            images: json!([]),
            added: Utc::now(),
            ..Default::default()
        })
        .await
        .unwrap();
    SeriesId::new(id)
}

fn episode(series_id: SeriesId, season: i32, number: i32, title: &str, days_ago: i64) -> Episode {
    let air = Utc.with_ymd_and_hms(2024, 1, 1, 20, 0, 0).unwrap() - Duration::days(days_ago);
    Episode {
        series_id,
        season_number: season,
        episode_number: number,
        title: title.into(),
        monitored: true,
        air_date: Some(air.format("%Y-%m-%d").to_string()),
        air_date_utc: Some(air),
        runtime: 30,
        ..Default::default()
    }
}

fn file(series_id: SeriesId, relative_path: &str, quality: Quality, scene: &str) -> EpisodeFile {
    EpisodeFile {
        series_id,
        season_number: 1,
        relative_path: relative_path.into(),
        size: 1000,
        date_added: Utc.with_ymd_and_hms(2024, 2, 3, 4, 5, 6).unwrap(),
        scene_name: Some(scene.into()),
        quality: QualityModel::new(quality, Revision::default()),
        languages: vec![Language::ENGLISH],
        ..Default::default()
    }
}

async fn link(ctx: &AppContext, episode: &Episode, file_id: EpisodeFileId) -> Episode {
    let mut e = episode.clone();
    e.episode_file_id = file_id;
    EpisodeService::new(ctx)
        .update_many(std::slice::from_ref(&e))
        .await
        .unwrap();
    e
}

#[tokio::test]
async fn episodes_round_trip_and_queries() {
    let ctx = context().await;
    let series = add_series(&ctx, "Show", "/tv/Show", 1).await;
    let service = EpisodeService::new(&ctx);
    let mut e1 = episode(series, 1, 1, "Pilot", 10);
    e1.overview = Some("First".into());
    e1.images = vec![sonarr_core::models::MediaCover {
        cover_type: sonarr_core::models::MediaCoverType::Screenshot,
        url: None,
        remote_url: Some("http://img/1.jpg".into()),
    }];
    let inserted = service
        .insert_many(&[
            e1,
            episode(series, 1, 2, "Second", 3),
            episode(series, 2, 1, "Next", 1),
        ])
        .await
        .unwrap();
    assert!(inserted.iter().all(|e| e.id.get() > 0));

    let got = service.get(inserted[0].id).await.unwrap();
    assert_eq!(got, inserted[0]);
    assert_eq!(service.by_series(series).await.unwrap().len(), 3);
    assert_eq!(service.by_season(series, 1).await.unwrap().len(), 2);

    let missing = service.get(EpisodeId::new(999)).await.unwrap_err();
    assert!(matches!(
        missing,
        EpisodeError::NotFound {
            entity: "Episode",
            id: 999
        }
    ));
    assert_eq!(missing.to_string(), "Episode with ID 999 does not exist");

    let unmonitored = service
        .set_episode_monitored(inserted[0].id, false)
        .await
        .unwrap();
    assert!(!unmonitored.monitored);
    assert!(!service.get(inserted[0].id).await.unwrap().monitored);

    let ids: Vec<_> = inserted.iter().map(|e| e.id).collect();
    service.set_monitored(&ids, false).await.unwrap();
    assert!(service
        .get_many(&ids)
        .await
        .unwrap()
        .iter()
        .all(|e| !e.monitored));
}

#[tokio::test]
async fn finder_by_title_and_air_date_part() {
    let ctx = context().await;
    let series = add_series(&ctx, "Daily", "/tv/Daily", 1).await;
    let service = EpisodeService::new(&ctx);
    let mut a = episode(series, 1, 1, "The Big Fight", 0);
    let mut b = episode(series, 1, 2, "Aftermath", 0);
    a.air_date = Some("2024-01-01".into());
    b.air_date = Some("2024-01-01".into());
    service.insert_many(&[a, b]).await.unwrap();

    let ports = DbEpisodes::new(&ctx);
    let found = ports
        .find_episode_by_title(series, 1, "Daily.S01.The.Big.Fight.720p.HDTV-GRP")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.episode_number, 1);

    assert!(ports
        .find_episode_by_air_date(series, "2024-01-01", None)
        .await
        .is_err());
    let part2 = ports
        .find_episode_by_air_date(series, "2024-01-01", Some(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(part2.episode_number, 2);
    assert_eq!(
        ports
            .find_episode(series, 1, 2)
            .await
            .unwrap()
            .unwrap()
            .title,
        "Aftermath"
    );
    assert_eq!(
        EpisodeStore::by_series(&ports, series).await.unwrap().len(),
        2
    );
}

#[tokio::test]
async fn calendar_range_respects_monitoring() {
    let ctx = context().await;
    let series = add_series(&ctx, "Show", "/tv/Show", 1).await;
    let service = EpisodeService::new(&ctx);
    let mut unmonitored = episode(series, 1, 2, "B", 1);
    unmonitored.monitored = false;
    service
        .insert_many(&[
            episode(series, 1, 1, "A", 2),
            unmonitored,
            episode(series, 0, 1, "Special", 1),
        ])
        .await
        .unwrap();
    let start = Utc.with_ymd_and_hms(2023, 12, 25, 0, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap();
    let monitored = service.between_dates(start, end, false).await.unwrap();
    assert_eq!(
        monitored
            .iter()
            .map(|e| e.title.as_str())
            .collect::<Vec<_>>(),
        vec!["A", "Special"]
    );
    assert_eq!(
        service.between_dates(start, end, true).await.unwrap().len(),
        3
    );
}

#[tokio::test]
async fn wanted_missing_and_cutoff_unmet() {
    let ctx = context().await;
    let format = add_x264_format(&ctx).await;
    let profile = add_profile(&ctx, format).await;
    let series = add_series(&ctx, "Show", "/tv/Show", profile).await;
    let service = EpisodeService::new(&ctx);
    let episodes = service
        .insert_many(&[
            episode(series, 1, 1, "Low", 30),
            episode(series, 1, 2, "High", 20),
            episode(series, 1, 3, "Missing", 10),
        ])
        .await
        .unwrap();
    let files = EpisodeFileService::new(&ctx);
    let low = files
        .add(&file(
            series,
            "Season 1/low.mkv",
            Quality::SDTV,
            "Show.S01E01.SDTV.x264-GRP",
        ))
        .await
        .unwrap();
    let high = files
        .add(&file(
            series,
            "Season 1/high.mkv",
            Quality::BLURAY_1080P,
            "Show.S01E02.1080p.BluRay.x265-GRP",
        ))
        .await
        .unwrap();
    link(&ctx, &episodes[0], low.id).await;
    link(&ctx, &episodes[1], high.id).await;

    let spec = PagingSpec::new(1, 10, "episodes.airDateUtc", SortDirection::Ascending);
    let page = service
        .missing(&spec, MonitoredFilter::Monitored)
        .await
        .unwrap();
    assert_eq!(page.total_records, 1);
    assert_eq!(page.records[0].episode.title, "Missing");
    assert_eq!(page.records[0].series.title, "Show");
    assert_eq!(
        service
            .missing(&spec, MonitoredFilter::Unmonitored)
            .await
            .unwrap()
            .total_records,
        0
    );

    let cutoff = service
        .cutoff_unmet(&spec, MonitoredFilter::Monitored)
        .await
        .unwrap();
    assert_eq!(cutoff.total_records, 1);
    assert_eq!(cutoff.records[0].episode.title, "Low");
    assert_eq!(
        cutoff.records[0].episode_file.as_ref().map(|f| f.id),
        Some(low.id)
    );

    // Custom formats and cutoff state of the files.
    let calc = EpisodeFileCalculator::load(&ctx).await.unwrap();
    let show = files.series(series).await.unwrap();
    let low_details = calc.details(&low, &show);
    assert!(low_details.quality_cutoff_not_met);
    assert_eq!(low_details.custom_formats.len(), 1);
    assert_eq!(low_details.custom_format_score, 10);
    let high_details = calc.details(&high, &show);
    assert!(!high_details.quality_cutoff_not_met);
    assert!(high_details.custom_formats.is_empty());
}

#[tokio::test]
async fn qualities_below_cutoff_uses_effective_cutoff() {
    let ctx = context().await;
    add_profile(&ctx, 0).await;
    let calc = EpisodeFileCalculator::load(&ctx).await.unwrap();
    assert!(calc.formats().is_empty());
    let profile = calc
        .profile(sonarr_core::ids::QualityProfileId::new(1))
        .unwrap()
        .clone();
    // The unknown format id 0 is dropped.
    assert!(profile.format_items.is_empty());
    let below = qualities_below_cutoff(std::slice::from_ref(&profile));
    assert_eq!(below[0].quality_ids, vec![Quality::SDTV.id]);

    let mut no_upgrades = profile;
    no_upgrades.upgrade_allowed = false;
    assert!(qualities_below_cutoff(&[no_upgrades]).is_empty());
}

#[tokio::test]
async fn file_queries_updates_and_ports() {
    let ctx = context().await;
    let series = add_series(&ctx, "Show", "/tv/Show", 1).await;
    let files = EpisodeFileService::new(&ctx);
    let mut f = files
        .add(&file(series, "Season 1/a.mkv", Quality::HDTV_720P, "a"))
        .await
        .unwrap();
    assert_eq!(files.by_series(series).await.unwrap(), vec![f.clone()]);
    f.release_group = Some("GRP".into());
    f.languages = vec![Language::FRENCH, Language::ENGLISH];
    files.update(&f).await.unwrap();
    assert_eq!(files.get(f.id).await.unwrap(), f);
    assert_eq!(
        files
            .get_many(&[f.id, EpisodeFileId::new(77)])
            .await
            .unwrap(),
        vec![f.clone()]
    );

    let ports = DbEpisodes::new(&ctx);
    assert_eq!(ports.episode_file(f.id).await.unwrap(), Some(f.clone()));
    assert!(ports.episodes_by_file_id(f.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn delete_moves_to_recycle_bin_and_detaches_episodes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tv");
    let series_path = root.join("Show");
    std::fs::create_dir_all(series_path.join("Season 1")).unwrap();
    let file_path = series_path.join("Season 1/a.mkv");
    std::fs::write(&file_path, b"video").unwrap();
    let bin = dir.path().join("bin");

    let ctx = context().await;
    let pool = ctx.main_db().pool();
    RootFolderRepository::new(pool)
        .insert(RootFolderRow {
            id: 0,
            path: root.to_string_lossy().into_owned(),
        })
        .await
        .unwrap();
    let config = ConfigRepository::new(pool);
    config
        .upsert_value("recyclebin", &bin.to_string_lossy())
        .await
        .unwrap();
    config
        .upsert_value("autounmonitorpreviouslydownloadedepisodes", "True")
        .await
        .unwrap();

    let series = add_series(&ctx, "Show", &series_path.to_string_lossy(), 1).await;
    let service = EpisodeService::new(&ctx);
    let ep = service
        .insert_many(&[episode(series, 1, 1, "Pilot", 1)])
        .await
        .unwrap()
        .remove(0);
    let files = EpisodeFileService::new(&ctx);
    let f = files
        .add(&file(series, "Season 1/a.mkv", Quality::HDTV_720P, "a"))
        .await
        .unwrap();
    link(&ctx, &ep, f.id).await;

    let show = files.series(series).await.unwrap();
    let detached = files.delete(&show, &f).await.unwrap();
    assert_eq!(detached, vec![ep.id]);
    assert!(!file_path.exists());
    assert!(bin.join("Show/Season 1/a.mkv").exists());
    assert!(files.find(f.id).await.unwrap().is_none());
    let after = service.get(ep.id).await.unwrap();
    assert!(!after.has_file());
    assert!(!after.monitored, "manual delete unmonitors when configured");
}

/// Upstream's `MediaFileDeletionService.Handle(EpisodeFileDeletedEvent)`
/// removes the folders a manual delete leaves empty when
/// `DeleteEmptyFolders` is on (4.0.20 removed "Season 2" after its last
/// file was deleted through `DELETE /episodefile/bulk`; we kept it).
#[tokio::test]
async fn manual_delete_removes_emptied_folders_when_configured() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tv");
    let series_path = root.join("Show");
    std::fs::create_dir_all(series_path.join("Season 1")).unwrap();
    std::fs::create_dir_all(series_path.join("Season 2")).unwrap();
    std::fs::write(series_path.join("Season 1/a.mkv"), b"video").unwrap();
    std::fs::write(series_path.join("Season 2/b.mkv"), b"video").unwrap();

    let ctx = context().await;
    let pool = ctx.main_db().pool();
    RootFolderRepository::new(pool)
        .insert(RootFolderRow {
            id: 0,
            path: root.to_string_lossy().into_owned(),
        })
        .await
        .unwrap();
    let series = add_series(&ctx, "Show", &series_path.to_string_lossy(), 1).await;
    let files = EpisodeFileService::new(&ctx);
    let a = files
        .add(&file(series, "Season 1/a.mkv", Quality::HDTV_720P, "a"))
        .await
        .unwrap();
    let b = files
        .add(&file(series, "Season 2/b.mkv", Quality::HDTV_720P, "b"))
        .await
        .unwrap();
    let show = files.series(series).await.unwrap();

    // Off (the default): the folder stays.
    files.delete(&show, &a).await.unwrap();
    assert!(series_path.join("Season 1").is_dir());

    ConfigRepository::new(pool)
        .upsert_value("deleteemptyfolders", "True")
        .await
        .unwrap();
    files.delete(&show, &b).await.unwrap();
    assert!(!series_path.join("Season 2").exists());
    // Season 1 was empty too, and then the series folder itself.
    assert!(!series_path.exists());
    assert!(root.is_dir());
}

#[tokio::test]
async fn delete_refuses_when_root_folder_is_missing() {
    let ctx = context().await;
    let series = add_series(&ctx, "Show", "/nonexistent-root/Show", 1).await;
    let files = EpisodeFileService::new(&ctx);
    let f = files
        .add(&file(series, "Season 1/a.mkv", Quality::HDTV_720P, "a"))
        .await
        .unwrap();
    let show = files.series(series).await.unwrap();
    let err = files.delete(&show, &f).await.unwrap_err();
    assert!(matches!(err, EpisodeError::Conflict(ref m) if m.contains("doesn't exist")));
    assert!(files.find(f.id).await.unwrap().is_some());

    // Upstream still removes the record of a file missing from disk.
    files
        .delete_record(
            &f,
            sonarr_core::services::episodes::DeleteMediaFileReason::MissingFromDisk,
        )
        .await
        .unwrap();
    assert!(files.find(f.id).await.unwrap().is_none());
}
