//! Compatibility with upstream's stored formats: rows inserted with literal
//! SQL exactly as upstream Sonarr writes them are readable through the
//! repositories, and rows written by the repositories are stored the way
//! upstream writes them.

use std::collections::BTreeSet;

use pretty_assertions::assert_eq;
use serde_json::json;
use sonarr_db::repositories::profiles::*;
use sonarr_db::{Database, DbKind};
use sqlx::Row;

async fn db() -> Database {
    Database::open_in_memory(DbKind::Main).await.unwrap()
}

async fn exec(db: &Database, sql: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(db.pool())
        .await
        .unwrap();
}

async fn raw_text(db: &Database, table: &str, column: &str, id: i32) -> String {
    let sql = format!("SELECT \"{column}\" FROM \"{table}\" WHERE \"Id\" = ?");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn raw_type(db: &Database, table: &str, column: &str, id: i32) -> String {
    let sql = format!("SELECT typeof(\"{column}\") FROM \"{table}\" WHERE \"Id\" = ?");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn sql_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

const ITEMS: &str = include_str!("fixtures/profiles/quality_profile_items.json");
const CF_SPECS: &str = include_str!("fixtures/profiles/custom_format_specifications.json");
const AUTO_TAG_SPECS: &str = include_str!("fixtures/profiles/auto_tagging_specifications.json");

// ---- upstream -> us -------------------------------------------------------

#[tokio::test]
async fn reads_upstream_quality_profile() {
    let db = db().await;
    let format_items = "[\n  {\n    \"format\": 1,\n    \"score\": 100\n  },\n  {\n    \"format\": 2,\n    \"score\": -10000\n  }\n]";
    exec(
        &db,
        &format!(
            "INSERT INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \
             \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") \
             VALUES ('HD-1080p', 1000, {}, 1, {}, 0, 10000, 1), \
                    ('Legacy', 4, '[]', NULL, '[]', 0, 0, 1)",
            sql_quote(ITEMS),
            sql_quote(format_items)
        ),
    )
    .await;

    let repo = QualityProfileRepository::new(db.pool());
    let all = repo.all().await.unwrap();
    assert_eq!(all.len(), 2);
    let hd = &all[0];
    assert_eq!(hd.name, "HD-1080p");
    assert!(hd.upgrade_allowed);
    assert_eq!(hd.cutoff, 1000);
    assert_eq!(hd.cutoff_format_score, 10000);
    assert_eq!(
        hd.format_items,
        vec![
            ProfileFormatItemRow {
                format: 1,
                score: 100
            },
            ProfileFormatItemRow {
                format: 2,
                score: -10000
            },
        ]
    );
    assert_eq!(hd.items.len(), 6);
    assert_eq!(hd.items[3]["id"], json!(1000));
    assert_eq!(hd.items[3]["name"], json!("WEB 1080p"));
    assert_eq!(hd.items[3]["items"][1]["quality"], json!(3));
    assert_eq!(hd.items[0]["maxSize"], json!(199.9));

    // NULL UpgradeAllowed reads as false.
    assert!(!all[1].upgrade_allowed);
}

#[tokio::test]
async fn reads_pascal_case_format_items() {
    // Upstream reads documents case-insensitively.
    let db = db().await;
    exec(
        &db,
        "INSERT INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \
         \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") \
         VALUES ('P', 1, '[]', 0, '[{\"Format\": 5, \"Score\": 7}]', 0, 0, 1)",
    )
    .await;
    let repo = QualityProfileRepository::new(db.pool());
    let p = repo.all().await.unwrap().remove(0);
    assert_eq!(
        p.format_items,
        vec![ProfileFormatItemRow {
            format: 5,
            score: 7
        }]
    );
}

#[tokio::test]
async fn reads_upstream_custom_format() {
    let db = db().await;
    exec(
        &db,
        &format!(
            "INSERT INTO \"CustomFormats\" (\"Name\", \"Specifications\", \"IncludeCustomFormatWhenRenaming\") \
             VALUES ('x265', {}, 0)",
            sql_quote(CF_SPECS)
        ),
    )
    .await;
    let repo = CustomFormatRepository::new(db.pool());
    let cf = repo.all().await.unwrap().remove(0);
    assert_eq!(cf.name, "x265");
    assert!(!cf.include_custom_format_when_renaming);
    assert_eq!(cf.specifications.len(), 2);
    assert_eq!(cf.specifications[0].type_name, "ReleaseTitleSpecification");
    assert_eq!(
        cf.specifications[0].body["value"],
        json!("\\b(x265|HEVC)\\b")
    );
    assert_eq!(cf.specifications[1].type_name, "SourceSpecification");
    assert_eq!(cf.specifications[1].body["value"], json!(6));
    assert_eq!(cf.specifications[1].body["negate"], json!(true));
}

#[tokio::test]
async fn reads_upstream_release_profiles_including_legacy_comma_lists() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO \"ReleaseProfiles\" (\"Required\", \"Ignored\", \"Tags\", \"Enabled\", \"Name\", \
         \"ExcludedTags\", \"IndexerIds\", \"AirDateRestriction\", \"AirDateGracePeriod\", \
         \"AllowSeasonPackWithoutAllEpisodesAired\") VALUES \
         ('[\n  \"1080p\",\n  \"/x26[45]/i\"\n]', '[\n  \"CAM\"\n]', '[\n  1,\n  2\n]', 1, 'Profile', \
          '[]', '[\n  3\n]', 1, 2, 0), \
         ('HDTV,WEB-DL', '', '[]', 0, NULL, '[\n  4\n]', '[]', 0, 0, 1), \
         (NULL, NULL, '[]', 1, NULL, '[]', '[]', 0, 0, 0)",
    )
    .await;

    let repo = ReleaseProfileRepository::new(db.pool());
    let all = repo.all().await.unwrap();
    assert_eq!(
        all[0],
        ReleaseProfileRow {
            id: all[0].id,
            name: Some("Profile".into()),
            enabled: true,
            required: vec!["1080p".into(), "/x26[45]/i".into()],
            ignored: vec!["CAM".into()],
            air_date_restriction: true,
            air_date_grace_period: 2,
            allow_season_pack_without_all_episodes_aired: false,
            indexer_ids: vec![3],
            tags: BTreeSet::from([1, 2]),
            excluded_tags: BTreeSet::new(),
        }
    );
    // Comma-separated text left behind by downgrades; blank = empty.
    assert_eq!(
        all[1].required,
        vec!["HDTV".to_owned(), "WEB-DL".to_owned()]
    );
    assert!(all[1].ignored.is_empty());
    assert!(!all[1].enabled);
    assert_eq!(all[1].excluded_tags, BTreeSet::from([4]));
    assert!(all[1].allow_season_pack_without_all_episodes_aired);
    // NULL lists read as empty.
    assert!(all[2].required.is_empty() && all[2].ignored.is_empty());
}

#[tokio::test]
async fn reads_upstream_naming_config() {
    let db = db().await;
    // As upstream's NamingConfigService inserts NamingConfig.Default.
    exec(
        &db,
        "INSERT INTO \"NamingConfig\" (\"MultiEpisodeStyle\", \"RenameEpisodes\", \"StandardEpisodeFormat\", \
         \"DailyEpisodeFormat\", \"SeasonFolderFormat\", \"SeriesFolderFormat\", \"AnimeEpisodeFormat\", \
         \"ReplaceIllegalCharacters\", \"SpecialsFolderFormat\", \"ColonReplacementFormat\", \
         \"CustomColonReplacementFormat\") VALUES (5, 0, \
         '{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}', \
         '{Series Title} - {Air-Date} - {Episode Title} {Quality Full}', 'Season {season}', \
         '{Series Title}', '{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}', \
         1, 'Specials', 4, '')",
    )
    .await;
    let repo = NamingConfigRepository::new(db.pool());
    let row = repo.single_or_default().await.unwrap().unwrap();
    assert_eq!(row.multi_episode_style, 5);
    assert!(!row.rename_episodes);
    assert!(row.replace_illegal_characters);
    assert_eq!(row.colon_replacement_format, 4);
    assert_eq!(row.season_folder_format.as_deref(), Some("Season {season}"));
    assert_eq!(row.series_folder_format.as_deref(), Some("{Series Title}"));
    assert_eq!(row.specials_folder_format.as_deref(), Some("Specials"));
    assert_eq!(row.custom_colon_replacement_format, "");
}

#[tokio::test]
async fn reads_old_naming_config_with_null_rename_and_formats() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO \"NamingConfig\" (\"MultiEpisodeStyle\", \"RenameEpisodes\", \"ReplaceIllegalCharacters\", \
         \"ColonReplacementFormat\", \"CustomColonReplacementFormat\") VALUES (0, NULL, 1, 4, '')",
    )
    .await;
    let row = NamingConfigRepository::new(db.pool())
        .single_or_default()
        .await
        .unwrap()
        .unwrap();
    assert!(!row.rename_episodes);
    assert_eq!(row.standard_episode_format, None);
}

#[tokio::test]
async fn reads_upstream_auto_tagging_and_delay_profiles() {
    let db = db().await;
    exec(
        &db,
        &format!(
            "INSERT INTO \"AutoTagging\" (\"Name\", \"Specifications\", \"RemoveTagsAutomatically\", \"Tags\") \
             VALUES ('Anime', {}, 1, '[\n  7\n]'); \
             INSERT INTO \"DelayProfiles\" (\"EnableUsenet\", \"EnableTorrent\", \"PreferredProtocol\", \
             \"UsenetDelay\", \"TorrentDelay\", \"Order\", \"Tags\", \"BypassIfHighestQuality\", \
             \"BypassIfAboveCustomFormatScore\", \"MinimumCustomFormatScore\") \
             VALUES (1, 0, 2, 30, 0, 1, '[\n  7,\n  8\n]', 0, 1, 1500)",
            sql_quote(AUTO_TAG_SPECS)
        ),
    )
    .await;

    let auto = AutoTaggingRepository::new(db.pool()).all().await.unwrap();
    assert_eq!(auto[0].name, "Anime");
    assert!(auto[0].remove_tags_automatically);
    assert_eq!(auto[0].tags, BTreeSet::from([7]));
    assert_eq!(auto[0].specifications[1].type_name, "TagSpecification");
    assert_eq!(auto[0].specifications[1].body["value"], json!(3));

    let delays = DelayProfileRepository::new(db.pool())
        .all_ordered()
        .await
        .unwrap();
    assert_eq!(delays[0].preferred_protocol, 2);
    assert_eq!(delays[0].usenet_delay, 30);
    assert_eq!(delays[0].minimum_custom_format_score, 1500);
    assert_eq!(delays[0].tags, BTreeSet::from([7, 8]));
    assert!(delays[0].bypass_if_above_custom_format_score);
}

#[tokio::test]
async fn reads_rank_scores_stored_as_integer_or_real() {
    // `Score` is NUMERIC: SQLite stores 0.0 and 1.0 as integers.
    let db = db().await;
    exec(
        &db,
        "INSERT INTO \"QualityProfileQualityRanks\" (\"ProfileId\", \"QualityId\", \"Score\") \
         VALUES (1, 1, 0), (1, 4, 0.5), (1, 7, 1.0)",
    )
    .await;
    let ranks = QualityProfileRankRepository::new(db.pool())
        .for_profile(1)
        .await
        .unwrap();
    let scores: Vec<f64> = ranks.iter().map(|r| r.score).collect();
    assert_eq!(scores, vec![0.0, 0.5, 1.0]);
}

#[tokio::test]
async fn reads_upstream_simple_tables() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO \"Tags\" (\"Label\") VALUES ('anime'); \
         INSERT INTO \"RootFolders\" (\"Path\") VALUES ('/tv/'); \
         INSERT INTO \"RemotePathMappings\" (\"Host\", \"RemotePath\", \"LocalPath\") \
             VALUES ('sabnzbd', 'C:\\Downloads\\', '/downloads/'); \
         INSERT INTO \"ImportListExclusions\" (\"TvdbId\", \"Title\") VALUES (81189, 'Breaking Bad'); \
         INSERT INTO \"CustomFilters\" (\"Type\", \"Label\", \"Filters\") \
             VALUES ('series', 'Anime', '[{\"key\":\"seriesType\",\"value\":\"anime\",\"type\":\"equal\"}]'); \
         INSERT INTO \"QualityDefinitions\" (\"Quality\", \"Title\") VALUES (19, 'Bluray-2160p');",
    )
    .await;
    assert_eq!(
        TagRepository::new(db.pool())
            .find_by_label("anime")
            .await
            .unwrap()
            .map(|t| t.label),
        Some("anime".to_owned())
    );
    assert_eq!(
        RootFolderRepository::new(db.pool()).all().await.unwrap()[0].path,
        "/tv/"
    );
    assert_eq!(
        RemotePathMappingRepository::new(db.pool())
            .all()
            .await
            .unwrap()[0]
            .remote_path,
        "C:\\Downloads\\"
    );
    assert_eq!(
        ImportListExclusionRepository::new(db.pool())
            .find_by_tvdb_id(81189)
            .await
            .unwrap()
            .map(|e| e.title),
        Some("Breaking Bad".to_owned())
    );
    let filter = CustomFilterRepository::new(db.pool())
        .all()
        .await
        .unwrap()
        .remove(0);
    assert_eq!(filter.filter_type, "series");
    assert!(filter.filters.contains("seriesType"));
    assert_eq!(
        QualityDefinitionRepository::new(db.pool())
            .find_by_quality(19)
            .await
            .unwrap()
            .map(|d| d.title),
        Some("Bluray-2160p".to_owned())
    );
}

// ---- us -> upstream -------------------------------------------------------

#[tokio::test]
async fn writes_tag_sets_and_bools_like_upstream() {
    let db = db().await;
    let repo = DelayProfileRepository::new(db.pool());
    let row = repo
        .insert(DelayProfileRow {
            enable_usenet: true,
            order: 1,
            tags: BTreeSet::from([2, 1]),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        raw_text(&db, "DelayProfiles", "Tags", row.id).await,
        "[\n  1,\n  2\n]"
    );
    assert_eq!(
        raw_type(&db, "DelayProfiles", "EnableUsenet", row.id).await,
        "integer"
    );
    let n: i64 =
        sqlx::query_scalar("SELECT \"EnableUsenet\" FROM \"DelayProfiles\" WHERE \"Id\" = ?")
            .bind(row.id)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(n, 1);
    // We write a number where upstream's seeded row holds NULL.
    assert_eq!(
        raw_type(&db, "DelayProfiles", "MinimumCustomFormatScore", row.id).await,
        "integer"
    );

    let empty = repo
        .insert(DelayProfileRow {
            order: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(raw_text(&db, "DelayProfiles", "Tags", empty.id).await, "[]");
}

#[tokio::test]
async fn writes_quality_profile_documents_like_upstream() {
    let db = db().await;
    let repo = QualityProfileRepository::new(db.pool());
    let items: Vec<serde_json::Value> = serde_json::from_str(ITEMS).unwrap();
    let row = repo
        .insert(QualityProfileRow {
            name: "HD".into(),
            cutoff: 1000,
            min_upgrade_format_score: 1,
            format_items: vec![ProfileFormatItemRow {
                format: 3,
                score: 50,
            }],
            items: items.clone(),
            ..Default::default()
        })
        .await
        .unwrap();

    assert_eq!(
        raw_text(&db, "QualityProfiles", "FormatItems", row.id).await,
        "[\n  {\n    \"format\": 3,\n    \"score\": 50\n  }\n]"
    );
    let stored_items = raw_text(&db, "QualityProfiles", "Items", row.id).await;
    // Indented with two spaces, same document.
    assert!(stored_items.starts_with("[\n  {\n    \""));
    let reparsed: Vec<serde_json::Value> = serde_json::from_str(&stored_items).unwrap();
    assert_eq!(reparsed, items);
    // Integral sizes stay integers, fractions stay doubles.
    assert!(stored_items.contains("\"maxSize\": 199.9"));
    assert!(stored_items.contains("\"minSize\": 0,"));
    assert_eq!(
        raw_type(&db, "QualityProfiles", "UpgradeAllowed", row.id).await,
        "integer"
    );
}

#[tokio::test]
async fn writes_specifications_with_type_before_body() {
    let db = db().await;
    let repo = CustomFormatRepository::new(db.pool());
    let row = repo
        .insert(CustomFormatRow {
            name: "HDR".into(),
            specifications: vec![SpecificationRow {
                type_name: "ReleaseTitleSpecification".into(),
                body: json!({"name": "HDR", "negate": false, "required": true, "value": "\\bHDR\\b"}),
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    let stored = raw_text(&db, "CustomFormats", "Specifications", row.id).await;
    assert_eq!(
        stored,
        "[\n  {\n    \"type\": \"ReleaseTitleSpecification\",\n    \"body\": {\n      \
         \"name\": \"HDR\",\n      \"negate\": false,\n      \"required\": true,\n      \
         \"value\": \"\\\\bHDR\\\\b\"\n    }\n  }\n]"
    );
}

#[tokio::test]
async fn writes_release_profile_lists_like_upstream() {
    let db = db().await;
    let repo = ReleaseProfileRepository::new(db.pool());
    let row = repo
        .insert(ReleaseProfileRow {
            required: vec!["1080p".into(), "x265".into()],
            indexer_ids: vec![3],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        raw_text(&db, "ReleaseProfiles", "Required", row.id).await,
        "[\n  \"1080p\",\n  \"x265\"\n]"
    );
    assert_eq!(
        raw_text(&db, "ReleaseProfiles", "Ignored", row.id).await,
        "[]"
    );
    assert_eq!(
        raw_text(&db, "ReleaseProfiles", "IndexerIds", row.id).await,
        "[\n  3\n]"
    );
    assert_eq!(
        raw_type(&db, "ReleaseProfiles", "Name", row.id).await,
        "null"
    );
}

#[tokio::test]
async fn writes_config_keys_lower_case_and_rank_scores_as_numbers() {
    let db = db().await;
    let config = ConfigRepository::new(db.pool());
    let row = config.upsert_value("ApiKeyRotation", "True").await.unwrap();
    assert_eq!(
        raw_text(&db, "Config", "Key", row.id).await,
        "apikeyrotation"
    );

    let ranks = QualityProfileRankRepository::new(db.pool());
    let stored = ranks
        .replace_for_profile(
            1,
            vec![QualityProfileQualityRankRow {
                quality_id: 4,
                score: 0.5,
                ..Default::default()
            }],
        )
        .await
        .unwrap();
    let row = sqlx::query("SELECT typeof(\"Score\") AS t, \"Score\" AS s FROM \"QualityProfileQualityRanks\" WHERE \"Id\" = ?")
        .bind(stored[0].id)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("t"), "real");
    assert_eq!(row.get::<f64, _>("s"), 0.5);
}

#[tokio::test]
async fn writes_naming_config_nulls_and_enums() {
    let db = db().await;
    let repo = NamingConfigRepository::new(db.pool());
    let row = repo
        .insert(NamingConfigRow {
            multi_episode_style: 5,
            colon_replacement_format: 4,
            replace_illegal_characters: true,
            series_folder_format: Some("{Series Title}".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        raw_type(&db, "NamingConfig", "StandardEpisodeFormat", row.id).await,
        "null"
    );
    assert_eq!(
        raw_text(&db, "NamingConfig", "SeriesFolderFormat", row.id).await,
        "{Series Title}"
    );
    assert_eq!(
        raw_text(&db, "NamingConfig", "CustomColonReplacementFormat", row.id).await,
        ""
    );
    let style: i64 =
        sqlx::query_scalar("SELECT \"MultiEpisodeStyle\" FROM \"NamingConfig\" WHERE \"Id\" = ?")
            .bind(row.id)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(style, 5);
}
