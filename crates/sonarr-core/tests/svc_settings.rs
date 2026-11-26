//! Settings services over an in-memory upstream-schema database.

use std::collections::BTreeSet;

use pretty_assertions::assert_eq;
use sonarr_core::app::AppContext;
use sonarr_core::custom_formats::{RegexPattern, Specification, SpecificationKind};
use sonarr_core::decision::ports::{CustomFormatCalculator, QualityProfileLookup};
use sonarr_core::decision::{ProperDownloadTypes, SeasonPackUpgradeType};
use sonarr_core::ids::{CustomFormatId, DelayProfileId, QualityProfileId, TagId};
use sonarr_core::models::{CustomFormat, DelayProfile, ReleaseProfile, RemoteEpisode};
use sonarr_core::services::settings::*;
use sonarr_core::Quality;
use sonarr_db::{Database, DbKind};

async fn ctx() -> AppContext {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    AppContext::new(db, None, std::env::temp_dir(), reqwest::Client::new())
}

async fn started() -> AppContext {
    let ctx = ctx().await;
    on_startup(&ctx).await.unwrap();
    ctx
}

fn title_format(name: &str, pattern: &str) -> CustomFormat {
    CustomFormat {
        name: name.into(),
        specifications: vec![Specification::new(
            "title",
            SpecificationKind::ReleaseTitle {
                value: RegexPattern::new(pattern),
            },
        )],
        ..Default::default()
    }
}

#[tokio::test]
async fn startup_seeds_upstream_defaults() {
    let ctx = started().await;
    let profiles = QualityProfileService::new(&ctx).all().await.unwrap();
    let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Any",
            "SD",
            "HD-720p",
            "HD-1080p",
            "Ultra-HD",
            "HD - 720p/1080p"
        ]
    );
    // Every default definition grouped by weight: 18 items, groups from 1000.
    let hd = &profiles[3];
    assert_eq!(hd.items.len(), 18);
    assert_eq!(hd.cutoff, Quality::HDTV_1080P.id);
    assert_eq!(hd.min_upgrade_format_score, 1);
    let web1080 = hd.items.iter().find(|i| i.id == 1002).unwrap();
    assert_eq!(web1080.name.as_deref(), Some("WEB 1080p"));
    assert!(web1080.allowed);
    assert_eq!(web1080.items.len(), 2);
    assert_eq!(web1080.items[0].min_size, Some(4.0));
    assert_eq!(web1080.items[0].preferred_size, Some(95.0));
    assert!(!hd.items[0].allowed, "Unknown is not allowed");

    let defs = QualityDefinitionService::new(&ctx).all().await.unwrap();
    assert_eq!(defs.len(), 22);
    assert_eq!(defs[0].title, "Unknown");
    assert_eq!(defs.last().unwrap().title, "Bluray-2160p Remux");
    assert!(defs.windows(2).all(|w| w[0].weight <= w[1].weight));

    let delay = DelayProfileService::new(&ctx).all().await.unwrap();
    assert_eq!(delay.len(), 1);
    assert_eq!(delay[0].order, i32::MAX);

    let naming = NamingConfigService::new(&ctx).get().await.unwrap();
    assert_eq!(naming.series_folder_format, "{Series Title}");

    // Idempotent.
    on_startup(&ctx).await.unwrap();
    assert_eq!(
        QualityProfileService::new(&ctx).all().await.unwrap().len(),
        6
    );
    assert_eq!(
        QualityDefinitionService::new(&ctx)
            .all()
            .await
            .unwrap()
            .len(),
        22
    );
}

#[tokio::test]
async fn ranks_follow_item_positions() {
    let ctx = started().await;
    let p = QualityProfileService::new(&ctx)
        .get(QualityProfileId::new(1))
        .await
        .unwrap();
    let ranks = compute_ranks(&p);
    assert_eq!(ranks.len(), 22);
    assert_eq!(ranks[0].score, 0.0);
    assert_eq!(ranks.last().unwrap().score, 1.0);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM QualityProfileQualityRanks")
        .fetch_one(ctx.main_db().pool())
        .await
        .unwrap();
    assert_eq!(n, 22 * 6);
}

#[tokio::test]
async fn config_defaults_and_encoding() {
    let ctx = ctx().await;
    let svc = ConfigService::new(&ctx);
    let mut c = svc.load().await.unwrap();
    assert_eq!(c.rss_sync_interval, 15);
    assert_eq!(c.chmod_folder, "755");
    assert_eq!(c.download_client_working_folders, "_UNPACK_|_FAILED_");
    assert!(c.enable_completed_download_handling);
    assert_eq!(c.minimum_free_space_when_importing, 100);
    assert_eq!(c.season_pack_upgrade_threshold, 100.0);

    assert!(!svc.save(&c).await.unwrap(), "nothing changed");
    c.download_propers_and_repacks = 2;
    c.retention = 30;
    c.season_pack_upgrade = 1;
    assert!(svc.save(&c).await.unwrap());
    let repo = sonarr_db::repositories::profiles::ConfigRepository::new(ctx.main_db().pool());
    assert_eq!(
        repo.get_value("downloadpropersandrepacks")
            .await
            .unwrap()
            .as_deref(),
        Some("donotprefer")
    );
    assert_eq!(
        repo.get_value("retention").await.unwrap().as_deref(),
        Some("30")
    );
    // Unchanged settings are not written.
    assert_eq!(repo.get_value("rsssyncinterval").await.unwrap(), None);

    let decision = svc.decision_config().await.unwrap();
    assert_eq!(
        decision.download_propers_and_repacks,
        ProperDownloadTypes::DoNotPrefer
    );
    assert_eq!(
        decision.season_pack_upgrade,
        SeasonPackUpgradeType::Threshold
    );
    assert_eq!(decision.retention, 30);

    // Upstream reads enum names case-insensitively, or numbers; blanks are defaults.
    repo.upsert_value("FileDate", "UtcAirDate").await.unwrap();
    repo.upsert_value("ListSyncLevel", "2").await.unwrap();
    repo.upsert_value("ChmodFolder", "").await.unwrap();
    let c = svc.load().await.unwrap();
    assert_eq!(c.file_date, 2);
    assert_eq!(c.list_sync_level, 2);
    assert_eq!(c.chmod_folder, "755");
}

#[tokio::test]
async fn custom_formats_sync_into_profiles() {
    let ctx = started().await;
    let formats = CustomFormatService::new(&ctx);
    let a = formats.insert(&title_format("A", "x264")).await.unwrap();
    let b = formats.insert(&title_format("B", "x265")).await.unwrap();
    let profiles = QualityProfileService::new(&ctx);
    for p in profiles.all().await.unwrap() {
        let ids: Vec<CustomFormatId> = p.format_items.iter().map(|f| f.format).collect();
        assert_eq!(ids, [b.id, a.id], "newest first");
    }
    let stored = formats.get(a.id).await.unwrap();
    assert_eq!(stored.specifications, a.specifications);

    // Give A a score, then delete both: scores reset when no format remains.
    let mut p = profiles.get(QualityProfileId::new(1)).await.unwrap();
    p.format_items[1].score = 10;
    p.min_format_score = 5;
    profiles.update(&p).await.unwrap();
    formats.delete(a.id).await.unwrap();
    let p = profiles.get(QualityProfileId::new(1)).await.unwrap();
    assert_eq!(p.format_items.len(), 1);
    assert_eq!(p.min_format_score, 5);
    formats.delete_many(&[b.id]).await.unwrap();
    let p = profiles.get(QualityProfileId::new(1)).await.unwrap();
    assert!(p.format_items.is_empty());
    assert_eq!((p.min_format_score, p.min_upgrade_format_score), (0, 1));
    assert!(formats.get(a.id).await.is_err());
}

#[tokio::test]
async fn custom_format_calculator_matches_stored_formats() {
    let ctx = ctx().await;
    CustomFormatService::new(&ctx)
        .insert(&title_format("x264", r"x264"))
        .await
        .unwrap();
    let calc = DbCustomFormatCalculator::load(&ctx).await.unwrap();
    let mut remote = RemoteEpisode::default();
    remote.release.title = "Show.S01E01.720p.HDTV.x264-GRP".into();
    remote.parsed_episode_info.release_title = remote.release.title.clone();
    let matched = calc.for_remote_episode(&remote, 0);
    assert_eq!(matched.len(), 1);
    remote.release.title = "Show.S01E01.720p.HDTV.x265-GRP".into();
    remote.parsed_episode_info.release_title = remote.release.title.clone();
    assert!(calc.for_remote_episode(&remote, 0).is_empty());
}

#[tokio::test]
async fn quality_definition_sizes_live_in_profiles() {
    let ctx = started().await;
    let svc = QualityDefinitionService::new(&ctx);
    let mut def = svc.get_for_quality(Quality::HDTV_720P).await.unwrap();
    assert_eq!((def.min_size, def.max_size), (Some(3.0), Some(125.0)));
    def.title = "HD TV".into();
    def.min_size = Some(10.0);
    def.preferred_size = Some(50.0);
    def.max_size = None;
    svc.update(&def).await.unwrap();

    let again = svc.get(def.id).await.unwrap();
    assert_eq!(again.title, "HD TV");
    assert_eq!(
        (again.min_size, again.preferred_size, again.max_size),
        (Some(10.0), Some(50.0), None)
    );
    for mut p in QualityProfileService::new(&ctx).all().await.unwrap() {
        let item = p
            .items
            .iter_mut()
            .find(|i| i.quality == Some(Quality::HDTV_720P))
            .unwrap();
        assert_eq!(item.min_size, Some(10.0));
    }

    // A profile saved without sizes (v4 clients) gets the definition's.
    let profiles = QualityProfileService::new(&ctx);
    let mut p = profiles.get(QualityProfileId::new(2)).await.unwrap();
    for i in &mut p.items {
        i.min_size = None;
        i.max_size = None;
        i.preferred_size = None;
    }
    profiles.update(&p).await.unwrap();
    let p = profiles.get(QualityProfileId::new(2)).await.unwrap();
    let item = p
        .items
        .iter()
        .find(|i| i.quality == Some(Quality::HDTV_720P))
        .unwrap();
    assert_eq!(item.min_size, Some(10.0));
}

#[tokio::test]
async fn quality_profile_lookup_port() {
    let ctx = started().await;
    let svc = QualityProfileService::new(&ctx);
    assert!(svc
        .quality_profile(QualityProfileId::new(1))
        .await
        .unwrap()
        .is_some());
    assert!(svc
        .quality_profile(QualityProfileId::new(99))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn quality_profile_in_use_cannot_be_deleted() {
    let ctx = started().await;
    sqlx::query(
        "INSERT INTO ImportLists (Name, Implementation, ConfigContract, Settings, EnableAutomaticAdd, \
         RootFolderPath, ShouldMonitor, QualityProfileId, SeriesType, SeasonFolder, Tags, SearchForMissingEpisodes, MonitorNewItems) \
         VALUES ('l', 'X', 'XSettings', '{}', 0, '/tv', 0, 2, 0, 1, '[]', 0, 0)",
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap();
    let svc = QualityProfileService::new(&ctx);
    let err = svc.delete(QualityProfileId::new(2)).await.unwrap_err();
    assert_eq!(err.to_string(), "QualityProfile [SD] is in use.");
    svc.delete(QualityProfileId::new(3)).await.unwrap();
    assert_eq!(svc.all().await.unwrap().len(), 5);
}

fn tagged(tag: i32) -> DelayProfile {
    DelayProfile {
        enable_usenet: true,
        tags: BTreeSet::from([TagId::new(tag)]),
        ..Default::default()
    }
}

#[tokio::test]
async fn delay_profile_order_and_reorder() {
    let ctx = started().await;
    let svc = DelayProfileService::new(&ctx);
    let a = svc.add(&tagged(1)).await.unwrap();
    let b = svc.add(&tagged(2)).await.unwrap();
    let c = svc.add(&tagged(3)).await.unwrap();
    assert_eq!((a.order, b.order, c.order), (1, 2, 3));

    // Move c to the front.
    let all = svc.reorder(c.id, None).await.unwrap();
    let order = |id: DelayProfileId| all.iter().find(|p| p.id == id).unwrap().order;
    assert_eq!((order(c.id), order(a.id), order(b.id)), (1, 2, 3));
    assert_eq!(order(DelayProfileService::DEFAULT_ID), i32::MAX);

    // Move c after b.
    let all = svc.reorder(c.id, Some(b.id)).await.unwrap();
    let order = |id: DelayProfileId| all.iter().find(|p| p.id == id).unwrap().order;
    assert_eq!((order(a.id), order(b.id), order(c.id)), (1, 2, 3));

    svc.delete(a.id).await.unwrap();
    let all = svc.all().await.unwrap();
    let order = |id: DelayProfileId| all.iter().find(|p| p.id == id).unwrap().order;
    assert_eq!((order(b.id), order(c.id)), (1, 2));
    assert_eq!(
        svc.best_for_tags(&BTreeSet::from([TagId::new(3)]))
            .await
            .unwrap()
            .id,
        c.id
    );
}

#[tokio::test]
async fn tags_lower_case_dedupe_and_in_use() {
    let ctx = ctx().await;
    let svc = TagService::new(&ctx);
    let hd = svc.add("HD").await.unwrap();
    assert_eq!(hd.label, "hd");
    assert_eq!(svc.add("hd").await.unwrap().id, hd.id);
    let other = svc.add("anime").await.unwrap();
    let labels: Vec<String> = svc
        .all()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.label)
        .collect();
    assert_eq!(labels, ["anime", "hd"]);

    DelayProfileService::new(&ctx)
        .add(&tagged(hd.id.get()))
        .await
        .unwrap();
    let details = svc.details(hd.id).await.unwrap();
    assert_eq!(details.usage.delay_profile_ids, [2]);
    let err = svc.delete(hd.id).await.unwrap_err();
    assert!(matches!(err, SettingsError::Conflict(_)));
    assert_eq!(
        err.to_string(),
        "Tag with ID 1 'hd' cannot be deleted since it's still in use"
    );
    svc.delete(other.id).await.unwrap();
    assert_eq!(svc.all_details().await.unwrap().len(), 1);
}

#[tokio::test]
async fn release_profiles_and_decision_settings() {
    let ctx = started().await;
    let svc = ReleaseProfileService::new(&ctx);
    let saved = svc
        .add(&ReleaseProfile {
            name: Some("p".into()),
            required: vec!["proper".into()],
            indexer_ids: vec![sonarr_core::ids::IndexerId::new(0)],
            ..Default::default()
        })
        .await
        .unwrap();
    // Indexer 0 ("any") is stored as "all indexers".
    assert!(svc.get(saved.id).await.unwrap().indexer_ids.is_empty());
    let settings = decision_settings(&ctx).await.unwrap();
    assert_eq!(settings.release_profiles.len(), 1);
    assert_eq!(settings.delay_profiles.len(), 1);
    assert_eq!(settings.config.minimum_free_space_when_importing, 100);
}

#[tokio::test]
async fn import_list_exclusions_page_and_sort() {
    let ctx = ctx().await;
    let svc = ImportListExclusionService::new(&ctx);
    for (tvdb, title) in [(3, "b"), (1, "c"), (2, "a")] {
        svc.add(&ImportListExclusion {
            tvdb_id: tvdb,
            title: title.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    let (rows, total) = svc
        .paged(ExclusionSortKey::Title, true, 1, 2)
        .await
        .unwrap();
    assert_eq!(total, 3);
    let titles: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["a", "b"]);
    let (rows, _) = svc
        .paged(ExclusionSortKey::TvdbId, false, 2, 2)
        .await
        .unwrap();
    assert_eq!(rows[0].tvdb_id, 1);
    assert!(svc.find_by_tvdb_id(2).await.unwrap().is_some());
    let ids: Vec<_> = svc.all().await.unwrap().iter().map(|e| e.id).collect();
    svc.delete_many(&ids).await.unwrap();
    assert!(svc.all().await.unwrap().is_empty());
}

#[tokio::test]
async fn auto_tagging_round_trip() {
    let ctx = ctx().await;
    let svc = AutoTaggingService::new(&ctx);
    let tag = AutoTag {
        name: "anime".into(),
        tags: BTreeSet::from([TagId::new(1)]),
        specifications: vec![
            AutoTagSpecification {
                name: "type".into(),
                negate: false,
                required: true,
                kind: AutoTaggingSpecificationKind::SeriesType { value: 2 },
            },
            AutoTagSpecification {
                name: "genres".into(),
                negate: true,
                required: false,
                kind: AutoTaggingSpecificationKind::Genre {
                    value: vec!["Drama".into()],
                },
            },
        ],
        ..Default::default()
    };
    let saved = svc.insert(&tag).await.unwrap();
    let loaded = svc.get(saved.id).await.unwrap();
    assert_eq!(loaded.specifications, tag.specifications);
    let raw: String = sqlx::query_scalar("SELECT Specifications FROM AutoTagging")
        .fetch_one(ctx.main_db().pool())
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json[0]["type"], "SeriesTypeSpecification");
    assert_eq!(json[0]["body"]["value"], 2);
    assert_eq!(json[0]["body"]["required"], true);

    // The stored TagSpecification is seen by tag usage.
    let spec = AutoTagSpecification {
        name: "t".into(),
        negate: false,
        required: false,
        kind: AutoTaggingSpecificationKind::Tag { value: 7 },
    };
    assert_eq!(spec.fields()[0].field_type, "seriesTag");
    assert!(AutoTagSpecification {
        kind: AutoTaggingSpecificationKind::Year { min: 0, max: 0 },
        ..spec
    }
    .validate()
    .iter()
    .any(|f| f.error_message == "'Min' must not be empty."));
}

#[tokio::test]
async fn remote_path_mappings_validate() {
    let ctx = ctx().await;
    let svc = RemotePathMappingService::new(&ctx);
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().to_string_lossy().to_string();
    let mapping = sonarr_core::disk::RemotePathMapping {
        host: "nas".into(),
        remote_path: "/downloads".into(),
        local_path: local.clone(),
        ..Default::default()
    };
    let saved = svc.add(&mapping).await.unwrap();
    assert_eq!(saved.remote_path, "/downloads/");
    assert!(saved.local_path.ends_with('/'));
    let err = svc.add(&mapping).await.unwrap_err();
    assert_eq!(err.to_string(), "RemotePath already configured.");
    let missing = sonarr_core::disk::RemotePathMapping {
        local_path: "/does/not/exist".into(),
        remote_path: "/other".into(),
        ..mapping
    };
    assert!(svc.add(&missing).await.is_err());
}

#[tokio::test]
async fn custom_filters_keep_frontend_json() {
    let ctx = ctx().await;
    let svc = CustomFilterService::new(&ctx);
    let filters: Vec<serde_json::Map<String, serde_json::Value>> =
        serde_json::from_str(r#"[{"key":"monitored","value":true,"type":"equal"}]"#).unwrap();
    let saved = svc
        .add(&CustomFilter {
            filter_type: "series".into(),
            label: "Mine".into(),
            filters: filters.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(svc.get(saved.id).await.unwrap().filters, filters);
}
