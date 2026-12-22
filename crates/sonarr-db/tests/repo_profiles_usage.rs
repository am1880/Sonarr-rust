//! Tag usage (upstream `TagService.Details`) and the in-use checks for
//! quality profiles and custom formats.

use std::collections::BTreeSet;

use pretty_assertions::assert_eq;
use serde_json::json;
use sonarr_db::repositories::profiles::*;
use sonarr_db::{Database, DbKind};

async fn db() -> Database {
    Database::open_in_memory(DbKind::Main).await.unwrap()
}

async fn exec(db: &Database, sql: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(db.pool())
        .await
        .unwrap();
}

fn tag_set(ids: &[i32]) -> BTreeSet<i32> {
    ids.iter().copied().collect()
}

/// Rows in tables owned by other repositories, written as upstream does.
/// `tags` values are SQL literals (JSON text or NULL).
async fn insert_series(db: &Database, tvdb_id: i32, profile_id: i32, tags: &str) -> i32 {
    exec(
        db,
        &format!(
            "INSERT INTO \"Series\" (\"TvdbId\", \"TvRageId\", \"Title\", \"CleanTitle\", \"Status\", \
             \"Images\", \"Path\", \"Monitored\", \"SeasonFolder\", \"Runtime\", \"SeriesType\", \
             \"UseSceneNumbering\", \"QualityProfileId\", \"Tags\", \"TvMazeId\", \"OriginalLanguage\") \
             VALUES ({tvdb_id}, 0, 'Show {tvdb_id}', 'show{tvdb_id}', 0, '[]', '/tv/{tvdb_id}', 1, 1, \
             45, 0, 0, {profile_id}, {tags}, 0, 1)"
        ),
    )
    .await;
    last_id(db).await
}

async fn insert_import_list(db: &Database, name: &str, profile_id: i32, tags: &str) -> i32 {
    exec(
        db,
        &format!(
            "INSERT INTO \"ImportLists\" (\"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \
             \"EnableAutomaticAdd\", \"RootFolderPath\", \"ShouldMonitor\", \"QualityProfileId\", \"Tags\", \
             \"SeriesType\", \"SeasonFolder\", \"SearchForMissingEpisodes\", \"MonitorNewItems\", \"TagExisting\") \
             VALUES ('{name}', 'PlexImport', '{{}}', 'PlexListSettings', 1, '/tv', 1, {profile_id}, {tags}, \
             0, 1, 1, 0, 0)"
        ),
    )
    .await;
    last_id(db).await
}

async fn insert_notification(db: &Database, name: &str, tags: &str) -> i32 {
    exec(
        db,
        &format!(
            "INSERT INTO \"Notifications\" (\"Name\", \"OnGrab\", \"OnDownload\", \"Settings\", \
             \"Implementation\", \"ConfigContract\", \"OnUpgrade\", \"Tags\", \"OnRename\") \
             VALUES ('{name}', 1, 1, '{{}}', 'Discord', 'DiscordSettings', 1, {tags}, 0)"
        ),
    )
    .await;
    last_id(db).await
}

async fn insert_indexer(db: &Database, name: &str, tags: &str) -> i32 {
    exec(
        db,
        &format!(
            "INSERT INTO \"Indexers\" (\"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \
             \"EnableRss\", \"EnableAutomaticSearch\", \"EnableInteractiveSearch\", \"Priority\", \"Tags\", \
             \"DownloadClientId\", \"SeasonSearchMaximumSingleEpisodeAge\") \
             VALUES ('{name}', 'Newznab', '{{}}', 'NewznabSettings', 1, 1, 1, 25, {tags}, 0, 0)"
        ),
    )
    .await;
    last_id(db).await
}

async fn insert_download_client(db: &Database, name: &str, tags: &str) -> i32 {
    exec(
        db,
        &format!(
            "INSERT INTO \"DownloadClients\" (\"Enable\", \"Name\", \"Implementation\", \"Settings\", \
             \"ConfigContract\", \"Priority\", \"RemoveCompletedDownloads\", \"RemoveFailedDownloads\", \"Tags\") \
             VALUES (1, '{name}', 'Sabnzbd', '{{}}', 'SabnzbdSettings', 1, 1, 1, {tags})"
        ),
    )
    .await;
    last_id(db).await
}

async fn last_id(db: &Database) -> i32 {
    sqlx::query_scalar("SELECT last_insert_rowid()")
        .fetch_one(db.pool())
        .await
        .unwrap()
}

struct Fixture {
    db: Database,
    anime: TagRow,
    hd: TagRow,
    unused: TagRow,
}

async fn fixture() -> Fixture {
    let db = db().await;
    let tags = TagRepository::new(db.pool());
    let anime = tags.insert(TagRow::new("anime")).await.unwrap();
    let hd = tags.insert(TagRow::new("hd")).await.unwrap();
    let unused = tags.insert(TagRow::new("aaa-unused")).await.unwrap();
    Fixture {
        db,
        anime,
        hd,
        unused,
    }
}

#[tokio::test]
async fn usage_finds_every_table_referencing_a_tag() {
    let Fixture {
        db,
        anime,
        hd,
        unused,
    } = fixture().await;
    let a = anime.id;
    let h = hd.id;

    let s1 = insert_series(&db, 1, 1, &format!("'[\n  {a},\n  {h}\n]'")).await;
    let _s2 = insert_series(&db, 2, 1, &format!("'[\n  {h}\n]'")).await;
    let _s3 = insert_series(&db, 3, 1, "NULL").await;
    let _s4 = insert_series(&db, 4, 1, "'not json'").await;
    let n1 = insert_notification(&db, "discord", &format!("'[{a}]'")).await;
    let _n2 = insert_notification(&db, "other", "NULL").await;
    let i1 = insert_indexer(&db, "nzbgeek", &format!("'[{a}]'")).await;
    let d1 = insert_download_client(&db, "sab", &format!("'[{a}]'")).await;
    let l1 = insert_import_list(&db, "plex", 1, &format!("'[{a}]'")).await;

    let delay = DelayProfileRepository::new(db.pool())
        .insert(DelayProfileRow {
            order: 1,
            tags: tag_set(&[a]),
            ..Default::default()
        })
        .await
        .unwrap();
    let releases = ReleaseProfileRepository::new(db.pool());
    let r1 = releases
        .insert(ReleaseProfileRow {
            tags: tag_set(&[a]),
            ..Default::default()
        })
        .await
        .unwrap();
    let r2 = releases
        .insert(ReleaseProfileRow {
            excluded_tags: tag_set(&[a, h]),
            ..Default::default()
        })
        .await
        .unwrap();
    let auto = AutoTaggingRepository::new(db.pool());
    let at1 = auto
        .insert(AutoTagRow {
            name: "applies anime".into(),
            tags: tag_set(&[a]),
            ..Default::default()
        })
        .await
        .unwrap();
    // Only references `hd` through a TagSpecification.
    let at2 = auto
        .insert(AutoTagRow {
            name: "tests hd".into(),
            specifications: vec![
                SpecificationRow {
                    type_name: "GenreSpecification".into(),
                    body: json!({"value": ["Animation"], "negate": false, "required": false}),
                },
                SpecificationRow {
                    type_name: "TagSpecification".into(),
                    body: json!({"value": h, "name": "hd", "negate": false, "required": true}),
                },
            ],
            tags: tag_set(&[a]),
            ..Default::default()
        })
        .await
        .unwrap();

    let repo = TagRepository::new(db.pool());
    let usage = repo.usage(a).await.unwrap();
    assert_eq!(
        usage,
        TagUsage {
            series_ids: vec![s1],
            notification_ids: vec![n1],
            restriction_ids: vec![r1.id],
            excluded_release_profile_ids: vec![r2.id],
            delay_profile_ids: vec![delay.id],
            import_list_ids: vec![l1],
            indexer_ids: vec![i1],
            auto_tag_ids: vec![at1.id, at2.id],
            download_client_ids: vec![d1],
        }
    );
    assert!(usage.in_use());

    // Single-tag details count auto tags only through their own Tags, as
    // upstream's `Details(int)`.
    let hd_usage = repo.usage(h).await.unwrap();
    assert!(hd_usage.auto_tag_ids.is_empty());
    assert_eq!(hd_usage.series_ids.len(), 2);
    assert_eq!(hd_usage.excluded_release_profile_ids, vec![r2.id]);
    assert_eq!(
        repo.auto_tag_ids_referencing(h).await.unwrap(),
        vec![at2.id]
    );
    assert_eq!(
        repo.auto_tag_ids_referencing(a).await.unwrap(),
        vec![at1.id, at2.id]
    );

    let none = repo.usage(unused.id).await.unwrap();
    assert_eq!(none, TagUsage::default());
    assert!(!none.in_use());

    // Single-table helpers.
    assert_eq!(repo.series_ids_with_tag(h).await.unwrap().len(), 2);
    assert_eq!(
        repo.delay_profile_ids_with_tag(a).await.unwrap(),
        vec![delay.id]
    );
    assert_eq!(
        repo.release_profile_ids_with_tag(a).await.unwrap(),
        vec![r1.id]
    );
    assert_eq!(
        repo.release_profile_ids_excluding_tag(h).await.unwrap(),
        vec![r2.id]
    );
    assert_eq!(repo.import_list_ids_with_tag(a).await.unwrap(), vec![l1]);
    assert_eq!(repo.notification_ids_with_tag(a).await.unwrap(), vec![n1]);
    assert_eq!(repo.indexer_ids_with_tag(a).await.unwrap(), vec![i1]);
    assert_eq!(
        repo.download_client_ids_with_tag(a).await.unwrap(),
        vec![d1]
    );
    assert_eq!(
        repo.auto_tag_ids_with_tag(a).await.unwrap(),
        vec![at1.id, at2.id]
    );

    // All details: ordered by label; includes TagSpecification references.
    let details = repo.all_details().await.unwrap();
    let labels: Vec<&str> = details.iter().map(|d| d.tag.label.as_str()).collect();
    assert_eq!(labels, vec!["aaa-unused", "anime", "hd"]);
    assert_eq!(details[0].usage, TagUsage::default());
    assert_eq!(details[1].usage, usage);
    assert_eq!(details[2].usage.auto_tag_ids, vec![at2.id]);
    assert_eq!(details[2].usage.series_ids, hd_usage.series_ids);
}

#[tokio::test]
async fn quality_profile_in_use_by_series_or_import_list() {
    let db = db().await;
    let profiles = QualityProfileRepository::new(db.pool());
    let p1 = profiles
        .insert(QualityProfileRow {
            name: "One".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let p2 = profiles
        .insert(QualityProfileRow {
            name: "Two".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let p3 = profiles
        .insert(QualityProfileRow {
            name: "Three".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    let s = insert_series(&db, 10, p1.id, "'[]'").await;
    let l = insert_import_list(&db, "list", p2.id, "NULL").await;

    assert_eq!(profiles.series_ids_using(p1.id).await.unwrap(), vec![s]);
    assert!(profiles
        .import_list_ids_using(p1.id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        profiles.import_list_ids_using(p2.id).await.unwrap(),
        vec![l]
    );
    assert!(profiles.is_in_use(p1.id).await.unwrap());
    assert!(profiles.is_in_use(p2.id).await.unwrap());
    assert!(!profiles.is_in_use(p3.id).await.unwrap());
}

#[tokio::test]
async fn custom_format_in_use_by_quality_profiles() {
    let db = db().await;
    let formats = CustomFormatRepository::new(db.pool());
    let cf1 = formats
        .insert(CustomFormatRow {
            name: "x265".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let cf2 = formats
        .insert(CustomFormatRow {
            name: "HDR".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let cf3 = formats
        .insert(CustomFormatRow {
            name: "unused".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    let profiles = QualityProfileRepository::new(db.pool());
    let p1 = profiles
        .insert(QualityProfileRow {
            name: "One".into(),
            format_items: vec![
                ProfileFormatItemRow {
                    format: cf1.id,
                    score: 0,
                },
                ProfileFormatItemRow {
                    format: cf2.id,
                    score: 100,
                },
            ],
            ..Default::default()
        })
        .await
        .unwrap();
    let p2 = profiles
        .insert(QualityProfileRow {
            name: "Two".into(),
            format_items: vec![ProfileFormatItemRow {
                format: cf2.id,
                score: -50,
            }],
            ..Default::default()
        })
        .await
        .unwrap();

    assert_eq!(
        formats.quality_profile_ids_using(cf1.id).await.unwrap(),
        vec![p1.id]
    );
    assert_eq!(
        formats.quality_profile_ids_using(cf2.id).await.unwrap(),
        vec![p1.id, p2.id]
    );
    assert!(formats
        .quality_profile_ids_scoring(cf1.id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        formats.quality_profile_ids_scoring(cf2.id).await.unwrap(),
        vec![p1.id, p2.id]
    );
    assert!(formats.is_in_use(cf1.id).await.unwrap());
    assert!(!formats.is_in_use(cf3.id).await.unwrap());
}
