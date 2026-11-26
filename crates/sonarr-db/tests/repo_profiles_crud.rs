//! Generic CRUD (port of upstream `BasicRepositoryFixture`) and round trips
//! for every table of `repositories::profiles`.

use std::collections::{BTreeMap, BTreeSet};

use pretty_assertions::assert_eq;
use serde_json::json;
use sonarr_db::repositories::profiles::*;
use sonarr_db::{Database, DbError, DbKind};

async fn db() -> Database {
    Database::open_in_memory(DbKind::Main).await.unwrap()
}

fn tags(ids: &[i32]) -> BTreeSet<i32> {
    ids.iter().copied().collect()
}

fn root_folders(n: usize) -> Vec<RootFolderRow> {
    (0..n)
        .map(|i| RootFolderRow {
            id: 0,
            path: format!("/tv/{i}"),
        })
        .collect()
}

// ---- BasicRepositoryFixture ---------------------------------------------

#[tokio::test]
async fn should_be_able_to_insert() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let row = repo.insert(root_folders(1).remove(0)).await.unwrap();
    assert!(row.id > 0);
    assert_eq!(repo.all().await.unwrap().len(), 1);
}

#[tokio::test]
async fn should_be_able_to_insert_many() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let rows = repo.insert_many(root_folders(5)).await.unwrap();
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|r| r.id > 0));
    assert_eq!(repo.all().await.unwrap(), rows);
}

#[tokio::test]
async fn insert_many_should_fail_if_id_not_zero() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let mut rows = root_folders(5);
    rows[1].id = 999;
    assert!(matches!(
        repo.insert_many(rows).await,
        Err(DbError::InvalidValue { column: "Id", .. })
    ));
    assert_eq!(repo.count().await.unwrap(), 0);
}

#[tokio::test]
async fn insert_should_fail_if_id_not_zero() {
    let db = db().await;
    let repo = TagRepository::new(db.pool());
    let mut tag = TagRow::new("x");
    tag.id = 7;
    assert!(repo.insert(tag).await.is_err());
}

#[tokio::test]
async fn should_be_able_to_get_count() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    assert!(!repo.has_items().await.unwrap());
    repo.insert_many(root_folders(5)).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 5);
    assert!(repo.has_items().await.unwrap());
}

#[tokio::test]
async fn should_be_able_to_find_by_id() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let rows = repo.insert_many(root_folders(5)).await.unwrap();
    assert_eq!(repo.get(rows[1].id).await.unwrap(), rows[1]);
    assert_eq!(repo.find(rows[1].id).await.unwrap(), Some(rows[1].clone()));
    assert_eq!(repo.find(9999).await.unwrap(), None);
    assert!(matches!(
        repo.get(9999).await,
        Err(DbError::NotFound {
            entity: "RootFolders",
            id: 9999
        })
    ));
}

#[tokio::test]
async fn should_be_able_to_update() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let mut rows = repo.insert_many(root_folders(5)).await.unwrap();
    rows[1].path = "/changed".into();
    repo.update(&rows[1]).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), rows);
}

#[tokio::test]
async fn update_should_fail_if_id_zero_or_missing() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let row = root_folders(1).remove(0);
    assert!(repo.update(&row).await.is_err());
    let missing = RootFolderRow {
        id: 42,
        path: "/x".into(),
    };
    assert!(matches!(
        repo.update(&missing).await,
        Err(DbError::NotFound { id: 42, .. })
    ));
}

#[tokio::test]
async fn should_be_able_to_upsert_new_and_existing() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let mut row = repo.upsert(root_folders(1).remove(0)).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
    row.path = "/other".into();
    let again = repo.upsert(row.clone()).await.unwrap();
    assert_eq!(again, row);
    assert_eq!(repo.all().await.unwrap(), vec![row]);
}

#[tokio::test]
async fn should_be_able_to_update_single_field() {
    let db = db().await;
    let repo = DelayProfileRepository::new(db.pool());
    let stored = repo.get(DEFAULT_DELAY_PROFILE_ID).await.unwrap();
    let mut changed = stored.clone();
    changed.usenet_delay = 999;
    changed.torrent_delay = 555;
    repo.set_fields(&changed, &["UsenetDelay"]).await.unwrap();

    let reread = repo.get(DEFAULT_DELAY_PROFILE_ID).await.unwrap();
    assert_eq!(reread.usenet_delay, 999);
    assert_eq!(reread.torrent_delay, stored.torrent_delay);
}

#[tokio::test]
async fn set_fields_should_fail_if_id_zero_or_unknown_column() {
    let db = db().await;
    let repo = DelayProfileRepository::new(db.pool());
    let mut row = repo.get(DEFAULT_DELAY_PROFILE_ID).await.unwrap();
    assert!(repo.set_fields(&row, &["NoSuchColumn"]).await.is_err());
    row.id = 0;
    assert!(repo.set_fields(&row, &["UsenetDelay"]).await.is_err());
}

#[tokio::test]
async fn should_be_able_to_delete_model_by_id() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let rows = repo.insert_many(root_folders(5)).await.unwrap();
    repo.delete(rows[0].id).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), rows[1..].to_vec());
    // Deleting a missing row is not an error.
    repo.delete(rows[0].id).await.unwrap();
}

#[tokio::test]
async fn should_be_able_to_delete_many() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let rows = repo.insert_many(root_folders(5)).await.unwrap();
    repo.delete_many(&[rows[0].id, rows[2].id]).await.unwrap();
    repo.delete_many(&[]).await.unwrap();
    let left: Vec<i32> = repo.all().await.unwrap().iter().map(|r| r.id).collect();
    assert_eq!(left, vec![rows[1].id, rows[3].id, rows[4].id]);
}

#[tokio::test]
async fn get_many_should_return_empty_list_if_no_ids() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    assert_eq!(repo.get_many(&[]).await.unwrap(), Vec::new());
}

#[tokio::test]
async fn get_many_should_fail_if_not_all_found() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let rows = repo.insert_many(root_folders(2)).await.unwrap();
    assert!(matches!(
        repo.get_many(&[rows[0].id, 999]).await,
        Err(DbError::NotFound { id: 999, .. })
    ));
}

#[tokio::test]
async fn should_be_able_to_find_by_multiple_id() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let rows = repo.insert_many(root_folders(5)).await.unwrap();
    let got = repo.get_many(&[rows[1].id, rows[0].id]).await.unwrap();
    assert_eq!(got, rows[..2].to_vec());
}

#[tokio::test]
async fn should_be_able_to_update_many() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let mut rows = repo.insert_many(root_folders(5)).await.unwrap();
    for (i, row) in rows.iter_mut().enumerate() {
        row.path = format!("/changed/{i}");
    }
    repo.update_many(&rows).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), rows);
}

#[tokio::test]
async fn update_many_should_fail_if_id_zero() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let mut rows = repo.insert_many(root_folders(5)).await.unwrap();
    rows[1].id = 0;
    assert!(repo.update_many(&rows).await.is_err());
}

#[tokio::test]
async fn purge_deletes_everything() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    repo.insert_many(root_folders(3)).await.unwrap();
    repo.purge().await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 0);
}

#[tokio::test]
async fn insert_many_if_empty_seeds_only_once() {
    let db = db().await;
    let repo = QualityDefinitionRepository::new(db.pool());
    let defaults = vec![
        QualityDefinitionRow {
            id: 0,
            quality: 1,
            title: "SDTV".into(),
        },
        QualityDefinitionRow {
            id: 0,
            quality: 4,
            title: "HDTV-720p".into(),
        },
    ];
    let seeded = repo.insert_many_if_empty(defaults.clone()).await.unwrap();
    assert_eq!(seeded.len(), 2);
    let again = repo.insert_many_if_empty(defaults).await.unwrap();
    assert!(again.is_empty());
    assert_eq!(repo.count().await.unwrap(), 2);
}

// ---- seeded baseline rows -----------------------------------------------

#[tokio::test]
async fn baseline_config_row_is_readable() {
    let db = db().await;
    let repo = ConfigRepository::new(db.pool());
    let row = repo
        .get_by_key("EnableCompletedDownloadHandling")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.key, "enablecompleteddownloadhandling");
    assert_eq!(row.value, "True");
}

#[tokio::test]
async fn baseline_delay_profile_is_readable() {
    let db = db().await;
    let repo = DelayProfileRepository::new(db.pool());
    let all = repo.all().await.unwrap();
    assert_eq!(
        all,
        vec![DelayProfileRow {
            id: 1,
            enable_usenet: true,
            enable_torrent: true,
            preferred_protocol: 1,
            usenet_delay: 0,
            torrent_delay: 0,
            order: i32::MAX,
            bypass_if_highest_quality: true,
            bypass_if_above_custom_format_score: false,
            minimum_custom_format_score: 0,
            tags: BTreeSet::new(),
        }]
    );
}

// ---- Config -------------------------------------------------------------

#[tokio::test]
async fn config_upsert_lower_cases_keys_and_updates_in_place() {
    let db = db().await;
    let repo = ConfigRepository::new(db.pool());
    let first = repo.upsert_value("RssSyncInterval", "15").await.unwrap();
    assert_eq!(first.key, "rsssyncinterval");
    let second = repo.upsert_value("rsssyncinterval", "30").await.unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(
        repo.get_value("RSSSYNCINTERVAL").await.unwrap(),
        Some("30".to_owned())
    );
    assert_eq!(repo.get_value("missing").await.unwrap(), None);

    // Generic insert lower-cases too (upstream's Config.Key setter).
    repo.insert(ConfigRow::new("CleanupMetadataImages", "False"))
        .await
        .unwrap();
    let map = repo.all_as_map().await.unwrap();
    assert_eq!(
        map,
        BTreeMap::from([
            ("cleanupmetadataimages".to_owned(), "False".to_owned()),
            (
                "enablecompleteddownloadhandling".to_owned(),
                "True".to_owned()
            ),
            ("rsssyncinterval".to_owned(), "30".to_owned()),
        ])
    );

    repo.upsert_values(&BTreeMap::from([
        ("RssSyncInterval".to_owned(), "60".to_owned()),
        ("NewKey".to_owned(), "x".to_owned()),
    ]))
    .await
    .unwrap();
    assert_eq!(
        repo.get_value("rsssyncinterval").await.unwrap().as_deref(),
        Some("60")
    );
    assert_eq!(
        repo.get_value("newkey").await.unwrap().as_deref(),
        Some("x")
    );

    repo.delete_key("NEWKEY").await.unwrap();
    assert_eq!(repo.get_value("newkey").await.unwrap(), None);
}

// ---- round trips per table -----------------------------------------------

#[tokio::test]
async fn quality_profile_round_trip() {
    let db = db().await;
    let repo = QualityProfileRepository::new(db.pool());
    let items: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/profiles/quality_profile_items.json")).unwrap();
    let profile = QualityProfileRow {
        id: 0,
        name: "HD-1080p".into(),
        upgrade_allowed: true,
        cutoff: 1000,
        min_format_score: -100,
        cutoff_format_score: 500,
        min_upgrade_format_score: 1,
        format_items: vec![ProfileFormatItemRow {
            format: 3,
            score: 50,
        }],
        items,
    };
    let stored = repo.insert(profile.clone()).await.unwrap();
    let mut expected = profile;
    expected.id = stored.id;
    assert_eq!(repo.get(stored.id).await.unwrap(), expected);
    assert_eq!(
        repo.find_by_name("HD-1080p").await.unwrap(),
        Some(expected.clone())
    );
    assert!(repo.exists(stored.id).await.unwrap());
    assert!(!repo.exists(stored.id + 1).await.unwrap());
}

/// Port of upstream `ProfileRepositoryFixture.should_be_able_to_read_and_write`.
#[tokio::test]
async fn profile_repository_should_be_able_to_read_and_write() {
    let db = db().await;
    let repo = QualityProfileRepository::new(db.pool());
    let items = vec![
        json!({"quality": 7, "items": [], "allowed": true}),
        json!({"quality": 2, "items": [], "allowed": true}),
        json!({"quality": 4, "items": [], "allowed": true}),
    ];
    let stored = repo
        .insert(QualityProfileRow {
            name: "TestProfile".into(),
            cutoff: 7,
            items: items.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    let reread = repo.get(stored.id).await.unwrap();
    assert_eq!(reread.name, "TestProfile");
    assert_eq!(reread.cutoff, 7);
    assert_eq!(reread.items, items);
}

#[tokio::test]
async fn quality_profile_retain_known_formats_drops_deleted_formats() {
    let mut profile = QualityProfileRow {
        format_items: vec![
            ProfileFormatItemRow {
                format: 1,
                score: 10,
            },
            ProfileFormatItemRow {
                format: 2,
                score: 20,
            },
        ],
        ..Default::default()
    };
    profile.retain_known_formats(&tags(&[2]));
    assert_eq!(
        profile.format_items,
        vec![ProfileFormatItemRow {
            format: 2,
            score: 20
        }]
    );
}

#[tokio::test]
async fn quality_profile_rank_replace_and_delete_for_profile() {
    let db = db().await;
    let repo = QualityProfileRankRepository::new(db.pool());
    let rank = |quality_id, score| QualityProfileQualityRankRow {
        id: 0,
        profile_id: 0,
        quality_id,
        score,
    };
    repo.replace_for_profile(1, vec![rank(1, 0.0), rank(4, 0.5), rank(7, 1.0)])
        .await
        .unwrap();
    repo.replace_for_profile(2, vec![rank(1, 1.0)])
        .await
        .unwrap();
    // Replacing deletes the old ranks of that profile only.
    let replaced = repo
        .replace_for_profile(1, vec![rank(4, 0.0), rank(7, 1.0)])
        .await
        .unwrap();
    assert!(replaced.iter().all(|r| r.profile_id == 1 && r.id > 0));

    let ranks = repo.for_profile(1).await.unwrap();
    let pairs: Vec<(i32, f64)> = ranks.iter().map(|r| (r.quality_id, r.score)).collect();
    assert_eq!(pairs, vec![(4, 0.0), (7, 1.0)]);
    assert_eq!(repo.profile_ids_with_ranks().await.unwrap(), tags(&[1, 2]));

    repo.delete_for_profile(1).await.unwrap();
    assert!(repo.for_profile(1).await.unwrap().is_empty());
    assert_eq!(repo.count().await.unwrap(), 1);

    repo.replace_for_profile(3, vec![rank(2, 0.25)])
        .await
        .unwrap();
    repo.delete_except_profiles(&[3]).await.unwrap();
    assert_eq!(repo.profile_ids_with_ranks().await.unwrap(), tags(&[3]));
    let only = repo.all().await.unwrap();
    assert_eq!(only[0].score, 0.25);
}

#[tokio::test]
async fn quality_definition_round_trip_and_insert_missing() {
    let db = db().await;
    let repo = QualityDefinitionRepository::new(db.pool());
    let def = |quality: i32, title: &str| QualityDefinitionRow {
        id: 0,
        quality,
        title: title.into(),
    };
    let stale = repo.insert(def(99, "Gone")).await.unwrap();
    let mut custom = repo.insert(def(1, "SDTV")).await.unwrap();
    custom.title = "My SD".into();
    repo.update(&custom).await.unwrap();

    let sync = repo
        .insert_missing(vec![def(0, "Unknown"), def(1, "SDTV"), def(4, "HDTV-720p")])
        .await
        .unwrap();
    assert_eq!(
        sync.inserted.iter().map(|d| d.quality).collect::<Vec<_>>(),
        vec![0, 4]
    );
    assert_eq!(sync.deleted_ids, vec![stale.id]);

    let all = repo.all().await.unwrap();
    let qualities: Vec<(i32, String)> = all.iter().map(|d| (d.quality, d.title.clone())).collect();
    assert_eq!(
        qualities,
        vec![
            (1, "My SD".to_owned()),
            (0, "Unknown".to_owned()),
            (4, "HDTV-720p".to_owned())
        ]
    );
    assert_eq!(
        repo.find_by_quality(4).await.unwrap().map(|d| d.title),
        Some("HDTV-720p".to_owned())
    );
}

#[tokio::test]
async fn custom_format_round_trip() {
    let db = db().await;
    let repo = CustomFormatRepository::new(db.pool());
    let specifications: Vec<SpecificationRow> = serde_json::from_str(include_str!(
        "fixtures/profiles/custom_format_specifications.json"
    ))
    .unwrap();
    let row = CustomFormatRow {
        id: 0,
        name: "x265".into(),
        include_custom_format_when_renaming: true,
        specifications,
    };
    let stored = repo.insert(row.clone()).await.unwrap();
    assert_eq!(repo.get(stored.id).await.unwrap(), stored);
    assert_eq!(stored.specifications[1].type_name, "SourceSpecification");
    assert_eq!(
        repo.find_by_name("x265").await.unwrap(),
        Some(stored.clone())
    );
    assert_eq!(repo.all_ids().await.unwrap(), vec![stored.id]);
}

#[tokio::test]
async fn delay_profile_round_trip_and_ordering() {
    let db = db().await;
    let repo = DelayProfileRepository::new(db.pool());
    let row = DelayProfileRow {
        id: 0,
        enable_usenet: false,
        enable_torrent: true,
        preferred_protocol: 2,
        usenet_delay: 60,
        torrent_delay: 120,
        order: 1,
        bypass_if_highest_quality: false,
        bypass_if_above_custom_format_score: true,
        minimum_custom_format_score: 250,
        tags: tags(&[2, 1]),
    };
    let stored = repo.insert(row).await.unwrap();
    assert_eq!(repo.get(stored.id).await.unwrap(), stored);
    let ordered: Vec<i32> = repo
        .all_ordered()
        .await
        .unwrap()
        .iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ordered, vec![stored.id, DEFAULT_DELAY_PROFILE_ID]);
}

#[tokio::test]
async fn release_profile_round_trip() {
    let db = db().await;
    let repo = ReleaseProfileRepository::new(db.pool());
    let row = ReleaseProfileRow {
        name: Some("No CAMs".into()),
        required: vec!["1080p".into(), "/x26[45]/i".into()],
        ignored: vec!["CAM".into(), "TS".into()],
        air_date_restriction: true,
        air_date_grace_period: 3,
        allow_season_pack_without_all_episodes_aired: true,
        indexer_ids: vec![4, 2],
        tags: tags(&[1]),
        excluded_tags: tags(&[5, 6]),
        ..Default::default()
    };
    let stored = repo.insert(row).await.unwrap();
    assert_eq!(repo.get(stored.id).await.unwrap(), stored);
    assert!(stored.enabled);
}

#[tokio::test]
async fn naming_config_get_or_insert_and_update() {
    let db = db().await;
    let repo = NamingConfigRepository::new(db.pool());
    assert_eq!(repo.single_or_default().await.unwrap(), None);
    let default = NamingConfigRow {
        id: 0,
        rename_episodes: false,
        replace_illegal_characters: true,
        colon_replacement_format: 4,
        custom_colon_replacement_format: String::new(),
        multi_episode_style: 5,
        standard_episode_format: Some(
            "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}".into(),
        ),
        daily_episode_format: Some(
            "{Series Title} - {Air-Date} - {Episode Title} {Quality Full}".into(),
        ),
        anime_episode_format: Some(
            "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}".into(),
        ),
        series_folder_format: Some("{Series Title}".into()),
        season_folder_format: Some("Season {season}".into()),
        specials_folder_format: Some("Specials".into()),
    };
    let first = repo.get_or_insert(default.clone()).await.unwrap();
    assert!(first.id > 0);
    let mut changed = first.clone();
    changed.rename_episodes = true;
    changed.colon_replacement_format = 5;
    changed.custom_colon_replacement_format = " -".into();
    repo.update(&changed).await.unwrap();

    // A second call returns the stored row, not the default.
    assert_eq!(repo.get_or_insert(default).await.unwrap(), changed);
    assert_eq!(repo.count().await.unwrap(), 1);
}

#[tokio::test]
async fn naming_config_single_or_default_fails_with_two_rows() {
    let db = db().await;
    let repo = NamingConfigRepository::new(db.pool());
    repo.insert(NamingConfigRow::default()).await.unwrap();
    repo.insert(NamingConfigRow::default()).await.unwrap();
    assert!(repo.single_or_default().await.is_err());
}

#[tokio::test]
async fn tag_round_trip_and_label_lookup() {
    let db = db().await;
    let repo = TagRepository::new(db.pool());
    let b = repo.insert(TagRow::new("bravo")).await.unwrap();
    let a = repo.insert(TagRow::new("alpha")).await.unwrap();
    assert_eq!(repo.find_by_label("alpha").await.unwrap(), Some(a.clone()));
    // Exact comparison, as upstream: labels are lower-cased by the service.
    assert_eq!(repo.find_by_label("Alpha").await.unwrap(), None);
    assert_eq!(repo.get_by_label("bravo").await.unwrap(), b);
    assert!(repo.get_by_label("charlie").await.is_err());
    assert_eq!(
        repo.all_ordered_by_label().await.unwrap(),
        vec![a.clone(), b.clone()]
    );
    // GetTags skips unknown ids.
    assert_eq!(
        repo.get_tags(&tags(&[a.id, 999])).await.unwrap(),
        vec![a.clone()]
    );
    assert!(repo.get_tags(&BTreeSet::new()).await.unwrap().is_empty());
    // The label is unique.
    assert!(repo.insert(TagRow::new("alpha")).await.is_err());
}

#[tokio::test]
async fn remote_path_mapping_round_trip() {
    let db = db().await;
    let repo = RemotePathMappingRepository::new(db.pool());
    let row = repo
        .insert(RemotePathMappingRow {
            id: 0,
            host: "nas".into(),
            remote_path: "/downloads/".into(),
            local_path: "/data/downloads/".into(),
        })
        .await
        .unwrap();
    assert_eq!(repo.all().await.unwrap(), vec![row]);
}

#[tokio::test]
async fn root_folder_round_trip() {
    let db = db().await;
    let repo = RootFolderRepository::new(db.pool());
    let row = repo
        .insert(RootFolderRow {
            id: 0,
            path: "/tv".into(),
        })
        .await
        .unwrap();
    assert_eq!(repo.find_by_path("/tv").await.unwrap(), Some(row.clone()));
    assert_eq!(repo.find_by_path("/TV").await.unwrap(), None);
    assert!(repo
        .insert(RootFolderRow {
            id: 0,
            path: "/tv".into()
        })
        .await
        .is_err());
}

#[tokio::test]
async fn auto_tagging_round_trip() {
    let db = db().await;
    let repo = AutoTaggingRepository::new(db.pool());
    let specifications: Vec<SpecificationRow> = serde_json::from_str(include_str!(
        "fixtures/profiles/auto_tagging_specifications.json"
    ))
    .unwrap();
    let row = repo
        .insert(AutoTagRow {
            id: 0,
            name: "Anime".into(),
            specifications,
            remove_tags_automatically: true,
            tags: tags(&[3, 4]),
        })
        .await
        .unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);
    assert_eq!(repo.find_by_name("Anime").await.unwrap(), Some(row));
}

#[tokio::test]
async fn import_list_exclusion_round_trip_and_paging() {
    let db = db().await;
    let repo = ImportListExclusionRepository::new(db.pool());
    let rows = repo
        .insert_many(
            (1..=5)
                .map(|i| ImportListExclusionRow {
                    id: 0,
                    tvdb_id: 1000 + i,
                    title: format!("Show {i}"),
                })
                .collect(),
        )
        .await
        .unwrap();
    assert_eq!(
        repo.find_by_tvdb_id(1003).await.unwrap(),
        Some(rows[2].clone())
    );
    assert_eq!(repo.find_by_tvdb_id(1).await.unwrap(), None);
    let (page, total) = repo.page(2, 2).await.unwrap();
    assert_eq!(total, 5);
    assert_eq!(page, rows[2..4].to_vec());
    // TvdbId is unique.
    assert!(repo
        .insert(ImportListExclusionRow {
            id: 0,
            tvdb_id: 1001,
            title: "dup".into()
        })
        .await
        .is_err());
}

#[tokio::test]
async fn custom_filter_round_trip() {
    let db = db().await;
    let repo = CustomFilterRepository::new(db.pool());
    let row = repo
        .insert(CustomFilterRow {
            id: 0,
            filter_type: "series".into(),
            label: "Ended".into(),
            filters: r#"[{"key":"status","value":["ended"],"type":"equal"}]"#.into(),
        })
        .await
        .unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);
}
