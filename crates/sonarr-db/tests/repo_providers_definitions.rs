//! Provider definition tables: `Indexers`, `DownloadClients`,
//! `Notifications`, `ImportLists`, `Metadata`. Ports upstream
//! `Indexers/IndexerRepositoryFixture.cs` and
//! `ThingiProviderTests/ProviderBaseFixture.cs` (`ProviderRepositoryFixture`).

mod repo_providers_common;

use std::collections::BTreeSet;

use repo_providers_common::*;
use serde_json::{json, Value};
use sonarr_db::repositories::providers::{
    to_upstream_json, DownloadClientRepository, DownloadClientRow, ImportListRepository,
    ImportListRow, IndexerRepository, IndexerRow, MetadataRepository, MetadataRow,
    NotificationRepository, NotificationRow,
};

/// A `NewznabSettings` document exactly as upstream's
/// `ProviderSettingConverter` writes it (System.Text.Json, indented,
/// camelCase, nulls omitted, default escaping of `&`).
const NEWZNAB_SETTINGS: &str = r#"{
  "baseUrl": "https://api.nzbgeek.info",
  "apiPath": "/api",
  "apiKey": "0123456789abcdef0123456789abcdef",
  "categories": [
    5030,
    5040
  ],
  "animeCategories": [],
  "animeStandardFormatSearch": false,
  "additionalParameters": "\u0026extended=1",
  "multiLanguages": [],
  "failDownloads": []
}"#;

fn newznab_indexer(name: &str) -> IndexerRow {
    IndexerRow {
        name: name.to_owned(),
        implementation: "Newznab".into(),
        settings: serde_json::from_str(NEWZNAB_SETTINGS).unwrap(),
        config_contract: Some("NewznabSettings".into()),
        enable_rss: true,
        enable_automatic_search: true,
        enable_interactive_search: false,
        priority: 25,
        tags: BTreeSet::from([1, 3]),
        download_client_id: 0,
        season_search_maximum_single_episode_age: 0,
        ..IndexerRow::default()
    }
}

#[tokio::test]
async fn indexer_round_trip() {
    let db = main_db().await;
    let repo = IndexerRepository::new(db.pool());
    let mut row = newznab_indexer("NZBgeek");
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);

    row.enable_rss = false;
    row.priority = 10;
    row.tags.insert(7);
    repo.update(&row).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), vec![row.clone()]);

    repo.delete(row.id).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 0);
}

// IndexerRepositoryFixture
#[tokio::test]
async fn should_find_indexer_with_name() {
    let db = main_db().await;
    let repo = IndexerRepository::new(db.pool());
    let mut rows = vec![
        newznab_indexer("MyIndexer (Prowlarr)"),
        newznab_indexer("My Second Indexer (Prowlarr)"),
    ];
    repo.insert_many(&mut rows).await.unwrap();
    let found = repo
        .find_by_name("MyIndexer (Prowlarr)")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.name, "MyIndexer (Prowlarr)");
    assert_eq!(found.id, 1);
}

#[tokio::test]
async fn should_not_find_indexer_with_incorrect_case_name() {
    let db = main_db().await;
    let repo = IndexerRepository::new(db.pool());
    let mut rows = vec![newznab_indexer("MyIndexer (Prowlarr)")];
    repo.insert_many(&mut rows).await.unwrap();
    assert!(repo
        .find_by_name("myindexer (prowlarr)")
        .await
        .unwrap()
        .is_none());
}

// ProviderRepositoryFixture.should_read_write_download_provider
#[tokio::test]
async fn should_read_write_provider_settings() {
    let db = main_db().await;
    let repo = IndexerRepository::new(db.pool());
    let mut row = newznab_indexer("Test");
    repo.insert(&mut row).await.unwrap();
    let stored = repo.single_or_default().await.unwrap().unwrap();
    assert_eq!(stored.config_contract.as_deref(), Some("NewznabSettings"));
    assert_eq!(stored.settings, row.settings);
}

#[tokio::test]
async fn reads_upstream_indexer_row() {
    let db = main_db().await;
    let sql = format!(
        r#"INSERT INTO "Indexers" ("Name", "Implementation", "Settings", "ConfigContract", "EnableRss",
            "EnableAutomaticSearch", "EnableInteractiveSearch", "Priority", "Tags", "DownloadClientId",
            "SeasonSearchMaximumSingleEpisodeAge")
           VALUES ('NZBgeek', 'Newznab', '{NEWZNAB_SETTINGS}', 'NewznabSettings', 1, 0, 1, 25, '[
  2
]', 3, 7)"#
    );
    exec(&db, &sql).await;
    // An old row: NULL enable flags, tags, settings and contract.
    exec(
        &db,
        r#"INSERT INTO "Indexers" ("Name", "Implementation", "Settings", "ConfigContract", "EnableRss",
            "EnableAutomaticSearch", "EnableInteractiveSearch", "Priority", "Tags")
           VALUES ('Old', 'Omgwtfnzbs', NULL, NULL, NULL, NULL, 0, 25, NULL)"#,
    )
    .await;

    let repo = IndexerRepository::new(db.pool());
    let rows = repo.all().await.unwrap();
    let geek = &rows[0];
    assert_eq!(geek.name, "NZBgeek");
    assert_eq!(geek.implementation, "Newznab");
    assert_eq!(geek.settings["baseUrl"], "https://api.nzbgeek.info");
    assert_eq!(geek.settings["categories"], json!([5030, 5040]));
    assert_eq!(geek.settings["additionalParameters"], "&extended=1");
    assert!(geek.enable_rss);
    assert!(!geek.enable_automatic_search);
    assert!(geek.enable_interactive_search);
    assert_eq!(geek.tags, BTreeSet::from([2]));
    assert_eq!(geek.download_client_id, 3);
    assert_eq!(geek.season_search_maximum_single_episode_age, 7);

    let old = &rows[1];
    assert_eq!(old.settings, Value::Null);
    assert_eq!(old.config_contract, None);
    assert!(!old.enable_rss);
    assert!(old.tags.is_empty());
}

#[tokio::test]
async fn writes_indexer_columns_as_upstream() {
    let db = main_db().await;
    let repo = IndexerRepository::new(db.pool());
    let mut row = newznab_indexer("NZBgeek");
    row.settings = json!({
        "baseUrl": "https://example.org",
        "apiKey": "k",
        "categories": [5030],
    });
    repo.insert(&mut row).await.unwrap();
    assert_eq!(
        raw_text(&db, "Indexers", "Settings", 1).await.as_deref(),
        Some("{\n  \"apiKey\": \"k\",\n  \"baseUrl\": \"https://example.org\",\n  \"categories\": [\n    5030\n  ]\n}")
    );
    assert_eq!(
        raw_text(&db, "Indexers", "Tags", 1).await.as_deref(),
        Some("[\n  1,\n  3\n]")
    );
    assert_eq!(raw_type(&db, "Indexers", "EnableRss", 1).await, "integer");
    assert_eq!(raw_int(&db, "Indexers", "EnableRss", 1).await, Some(1));
    assert_eq!(
        raw_int(&db, "Indexers", "EnableInteractiveSearch", 1).await,
        Some(0)
    );

    // Null settings in a nullable column are written as NULL; empty tags as [].
    let mut bare = newznab_indexer("Bare");
    bare.settings = Value::Null;
    bare.tags.clear();
    repo.insert(&mut bare).await.unwrap();
    assert_eq!(raw_text(&db, "Indexers", "Settings", bare.id).await, None);
    assert_eq!(
        raw_text(&db, "Indexers", "Tags", bare.id).await.as_deref(),
        Some("[]")
    );
}

#[test]
fn json_is_written_with_system_text_json_escaping() {
    let value = json!({
        "url": "http://host/api?a=1&b=<2>",
        "name": "Caf\u{e9} \"q\" it's a+b `x` \\ \u{1F600}\n\t\u{1}\u{7f}",
        "path": "/a/b",
    });
    assert_eq!(
        to_upstream_json(&value),
        [
            "{",
            "  \"name\": \"Caf\\u00E9 \\u0022q\\u0022 it\\u0027s a\\u002Bb \\u0060x\\u0060 \\\\ \\uD83D\\uDE00\\n\\t\\u0001\\u007F\",",
            "  \"path\": \"/a/b\",",
            "  \"url\": \"http://host/api?a=1\\u0026b=\\u003C2\\u003E\"",
            "}",
        ]
        .join("\n")
    );
    // And it reads back to the same value.
    let back: Value = serde_json::from_str(&to_upstream_json(&value)).unwrap();
    assert_eq!(back, value);
    assert_eq!(to_upstream_json(&json!({})), "{}");
    assert_eq!(to_upstream_json(&json!([])), "[]");
    assert_eq!(
        to_upstream_json(&json!({"a": {"b": []}})),
        "{\n  \"a\": {\n    \"b\": []\n  }\n}"
    );
}

fn sabnzbd_client() -> DownloadClientRow {
    DownloadClientRow {
        enable: true,
        name: "SABnzbd".into(),
        implementation: "Sabnzbd".into(),
        settings: json!({
            "host": "localhost",
            "port": 8080,
            "useSsl": false,
            "apiKey": "secret",
            "tvCategory": "tv",
            "recentTvPriority": -100,
            "olderTvPriority": -100,
        }),
        config_contract: "SabnzbdSettings".into(),
        priority: 1,
        remove_completed_downloads: true,
        remove_failed_downloads: true,
        tags: BTreeSet::new(),
        ..DownloadClientRow::default()
    }
}

#[tokio::test]
async fn download_client_round_trip() {
    let db = main_db().await;
    let repo = DownloadClientRepository::new(db.pool());
    let mut row = sabnzbd_client();
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);
    row.remove_completed_downloads = false;
    row.priority = 5;
    repo.upsert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);
    assert_eq!(
        raw_int(&db, "DownloadClients", "RemoveCompletedDownloads", row.id).await,
        Some(0)
    );
}

#[tokio::test]
async fn download_client_null_settings_written_as_empty_object() {
    let db = main_db().await;
    let repo = DownloadClientRepository::new(db.pool());
    let mut row = sabnzbd_client();
    row.settings = Value::Null;
    repo.insert(&mut row).await.unwrap();
    assert_eq!(
        raw_text(&db, "DownloadClients", "Settings", row.id)
            .await
            .as_deref(),
        Some("{}")
    );
}

#[tokio::test]
async fn reads_download_client_with_text_boolean_from_migration_158() {
    let db = main_db().await;
    exec(
        &db,
        r#"INSERT INTO "DownloadClients" ("Enable", "Name", "Implementation", "Settings", "ConfigContract",
            "Priority", "RemoveCompletedDownloads", "RemoveFailedDownloads", "Tags")
           VALUES (1, 'rTorrent', 'RTorrent', '{
  "host": "localhost",
  "port": 8080,
  "urlBase": "RPC2",
  "tvCategory": "tv-sonarr"
}', 'RTorrentSettings', 1, 'false', 1, '[]')"#,
    )
    .await;
    let row = DownloadClientRepository::new(db.pool())
        .get(1)
        .await
        .unwrap();
    assert!(!row.remove_completed_downloads);
    assert!(row.remove_failed_downloads);
    assert_eq!(row.settings["urlBase"], "RPC2");
    assert_eq!(row.config_contract, "RTorrentSettings");
}

fn discord_notification() -> NotificationRow {
    NotificationRow {
        name: "Discord".into(),
        on_grab: true,
        on_download: true,
        settings: json!({"webHookUrl": "https://discord.com/api/webhooks/1/x", "grabFields": [0, 1]}),
        implementation: "Discord".into(),
        config_contract: Some("DiscordSettings".into()),
        on_upgrade: true,
        tags: BTreeSet::from([4]),
        on_rename: false,
        on_health_issue: true,
        include_health_warnings: false,
        on_series_delete: true,
        on_episode_file_delete: false,
        on_episode_file_delete_for_upgrade: true,
        on_application_update: true,
        on_manual_interaction_required: false,
        on_series_add: true,
        on_health_restored: true,
        on_import_complete: false,
        ..NotificationRow::default()
    }
}

#[tokio::test]
async fn notification_round_trip_and_update_settings() {
    let db = main_db().await;
    let repo = NotificationRepository::new(db.pool());
    let mut row = discord_notification();
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);

    let mut changed = row.clone();
    changed.settings = json!({"webHookUrl": "https://new"});
    changed.on_grab = false; // not written by update_settings
    repo.update_settings(&changed).await.unwrap();
    let stored = repo.get(row.id).await.unwrap();
    assert_eq!(stored.settings, json!({"webHookUrl": "https://new"}));
    assert!(stored.on_grab);
}

#[tokio::test]
async fn reads_upstream_notification_row() {
    let db = main_db().await;
    exec(
        &db,
        r#"INSERT INTO "Notifications" ("Name", "OnGrab", "OnDownload", "Settings", "Implementation",
            "ConfigContract", "OnUpgrade", "Tags", "OnRename", "OnHealthIssue", "IncludeHealthWarnings",
            "OnSeriesDelete", "OnEpisodeFileDelete", "OnEpisodeFileDeleteForUpgrade", "OnApplicationUpdate",
            "OnManualInteractionRequired", "OnSeriesAdd", "OnHealthRestored", "OnImportComplete")
           VALUES ('Email', 0, 1, '{
  "server": "smtp.gmail.com",
  "port": 587,
  "useEncryption": 1,
  "from": "sonarr@example.com",
  "to": [
    "me@example.com"
  ],
  "cc": [],
  "bcc": []
}', 'Email', 'EmailSettings', NULL, NULL, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)"#,
    )
    .await;
    let row = NotificationRepository::new(db.pool()).get(1).await.unwrap();
    assert_eq!(row.name, "Email");
    assert!(!row.on_grab);
    assert!(row.on_download);
    assert!(!row.on_upgrade);
    assert!(row.tags.is_empty());
    assert!(row.on_rename);
    assert!(row.on_episode_file_delete_for_upgrade);
    assert!(row.on_import_complete);
    assert!(!row.on_series_add);
    assert_eq!(row.settings["to"], json!(["me@example.com"]));
}

fn sonarr_import_list() -> ImportListRow {
    ImportListRow {
        name: "Other Sonarr".into(),
        implementation: "SonarrImport".into(),
        settings: json!({"baseUrl": "http://other:8989", "apiKey": "abc", "profileIds": [1]}),
        config_contract: Some("SonarrSettings".into()),
        enable_automatic_add: true,
        root_folder_path: "/tv".into(),
        should_monitor: 1,
        quality_profile_id: 1,
        tags: BTreeSet::new(),
        series_type: 2,
        season_folder: true,
        search_for_missing_episodes: true,
        monitor_new_items: 0,
        language: 1,
        tag_existing: 2,
        ..ImportListRow::default()
    }
}

#[tokio::test]
async fn import_list_round_trip_and_update_settings() {
    let db = main_db().await;
    let repo = ImportListRepository::new(db.pool());
    let mut row = sonarr_import_list();
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);

    let mut changed = row.clone();
    changed.settings = json!({"baseUrl": "http://other:8989", "apiKey": "abc", "profileIds": [2]});
    changed.root_folder_path = "/elsewhere".into();
    repo.update_settings(&changed).await.unwrap();
    let stored = repo.get(row.id).await.unwrap();
    assert_eq!(stored.settings["profileIds"], json!([2]));
    assert_eq!(stored.root_folder_path, "/tv");
}

#[tokio::test]
async fn reads_import_list_with_null_language_as_unknown() {
    let db = main_db().await;
    exec(
        &db,
        r#"INSERT INTO "ImportLists" ("Name", "Implementation", "Settings", "ConfigContract",
            "EnableAutomaticAdd", "RootFolderPath", "ShouldMonitor", "QualityProfileId", "Tags",
            "SeriesType", "SeasonFolder", "SearchForMissingEpisodes", "MonitorNewItems", "Language", "TagExisting")
           VALUES ('Plex', 'PlexImport', '{
  "accessToken": "tok"
}', 'PlexListSettings', 1, '/media/tv', 4, 2, '[
  5
]', 0, 1, 0, 1, NULL, 0)"#,
    )
    .await;
    let row = ImportListRepository::new(db.pool()).get(1).await.unwrap();
    assert_eq!(row.language, 0);
    assert_eq!(row.should_monitor, 4);
    assert_eq!(row.monitor_new_items, 1);
    assert_eq!(row.tags, BTreeSet::from([5]));
    assert!(!row.search_for_missing_episodes);
}

#[tokio::test]
async fn metadata_round_trip() {
    let db = main_db().await;
    let repo = MetadataRepository::new(db.pool());
    let mut row = MetadataRow {
        enable: false,
        name: "Kodi (XBMC) / Emby".into(),
        implementation: "XbmcMetadata".into(),
        settings: json!({
            "seriesMetadata": true,
            "seriesMetadataEpisodeGuide": false,
            "seriesMetadataUrl": false,
            "episodeMetadata": true,
            "episodeImageThumb": false,
            "seriesImages": true,
            "seasonImages": true,
            "episodeImages": true,
        }),
        config_contract: "XbmcMetadataSettings".into(),
        ..MetadataRow::default()
    };
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), vec![row.clone()]);
    row.enable = true;
    repo.set_fields(&row, &["Enable"]).await.unwrap();
    assert!(repo.get(row.id).await.unwrap().enable);
    repo.delete_many(&[row.id]).await.unwrap();
    assert!(!repo.has_items().await.unwrap());
}
