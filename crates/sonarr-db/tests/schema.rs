//! Baseline schema, upstream adoption, version checks and backups.

use std::path::{Path, PathBuf};

use sonarr_db::{
    Database, DbError, DbKind, SchemaOrigin, UPSTREAM_MIGRATION_COUNT, UPSTREAM_MIN_SCHEMA_VERSION,
    UPSTREAM_SCHEMA_VERSION,
};
use sqlx::migrate::Migrator;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, Row};

async fn schema_dump(db: &Database) -> String {
    let rows = sqlx::query(
        "SELECT type, name, sql FROM sqlite_master \
         WHERE name NOT LIKE 'sqlite_%' ORDER BY tbl_name, type DESC, name",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    rows.iter()
        .map(|r| format!("{};", r.get::<String, _>("sql")))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn table_names(db: &Database) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(db.pool())
    .await
    .unwrap()
}

fn backups(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

/// Run `sql` directly against a database file, outside our open logic.
async fn exec_raw(path: &Path, sql: &str) {
    let mut conn = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .connect()
        .await
        .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

async fn migrator_with(dir: &Path, files: &[(&str, &str)]) -> Migrator {
    std::fs::create_dir_all(dir).unwrap();
    for (name, sql) in files {
        std::fs::write(dir.join(name), sql).unwrap();
    }
    Migrator::new(dir.to_path_buf()).await.unwrap()
}

#[tokio::test]
async fn fresh_main_schema_matches_snapshot() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Created);
    insta::assert_snapshot!("main_schema", schema_dump(&db).await);
}

#[tokio::test]
async fn fresh_log_schema_matches_snapshot() {
    let db = Database::open_in_memory(DbKind::Log).await.unwrap();
    assert_eq!(
        table_names(&db).await,
        vec!["Logs", "UpdateHistory", "VersionInfo"]
    );
    insta::assert_snapshot!("log_schema", schema_dump(&db).await);
}

#[tokio::test]
async fn fresh_main_has_expected_tables() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let expected = [
        "AutoTagging",
        "Blocklist",
        "Commands",
        "Config",
        "CustomFilters",
        "CustomFormats",
        "DelayProfiles",
        "DownloadClientStatus",
        "DownloadClients",
        "DownloadHistory",
        "EpisodeFiles",
        "Episodes",
        "ExtraFiles",
        "History",
        "ImportListExclusions",
        "ImportListItems",
        "ImportListStatus",
        "ImportLists",
        "IndexerStatus",
        "Indexers",
        "Metadata",
        "MetadataFiles",
        "NamingConfig",
        "NotificationStatus",
        "Notifications",
        "OidcLogouts",
        "PendingReleases",
        "QualityDefinitions",
        "QualityProfileQualityRanks",
        "QualityProfiles",
        "ReleaseProfiles",
        "RemotePathMappings",
        "RootFolders",
        "SceneMappings",
        "ScheduledTasks",
        "Series",
        "SeriesTranslations",
        "SubtitleFiles",
        "Tags",
        "Users",
        "VersionInfo",
    ];
    assert_eq!(table_names(&db).await, expected);

    // Spot-check a few columns that later migrations added or changed.
    let series_cols: Vec<(String, String, i64)> =
        sqlx::query_as(r#"SELECT name, type, "notnull" FROM pragma_table_info('Series')"#)
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert!(series_cols.contains(&("TmdbId".into(), "INTEGER".into(), 1)));
    assert!(series_cols.contains(&("PendingPath".into(), "TEXT".into(), 0)));
    assert!(series_cols.contains(&("LastInfoSync".into(), "DATETIME".into(), 0)));
}

#[tokio::test]
async fn version_info_matches_upstream() {
    for kind in [DbKind::Main, DbKind::Log] {
        let db = Database::open_in_memory(kind).await.unwrap();
        let rows: Vec<(i64, Option<String>, Option<String>)> = sqlx::query_as(
            r#"SELECT "Version", "AppliedOn", "Description" FROM "VersionInfo" ORDER BY "Version""#,
        )
        .fetch_all(db.pool())
        .await
        .unwrap();
        assert_eq!(rows.len(), UPSTREAM_MIGRATION_COUNT);
        assert_eq!(rows[0].0, 1);
        assert_eq!(rows[0].2.as_deref(), Some("InitialSetup"));
        let last = rows.last().unwrap();
        assert_eq!(last.0, UPSTREAM_SCHEMA_VERSION);
        assert_eq!(last.2.as_deref(), Some("add_oidc_logouts"));
        // FluentMigrator writes AppliedOn as yyyy-MM-ddTHH:mm:ss.
        let applied = rows[0].1.as_deref().unwrap();
        assert_eq!(applied.len(), 19, "{applied}");
        assert_eq!(&applied[10..11], "T");
        assert!(sonarr_db::encoding::parse_datetime(applied).is_some());
        // Gaps in upstream's numbering are preserved.
        assert!(!rows.iter().any(|r| r.0 == 213));
        assert_eq!(
            db.upstream_version().await.unwrap(),
            UPSTREAM_SCHEMA_VERSION
        );
    }
}

#[tokio::test]
async fn fresh_main_has_migration_seed_rows() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let config: Vec<(String, String)> = sqlx::query_as(r#"SELECT "Key", "Value" FROM "Config""#)
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(
        config,
        vec![("enablecompleteddownloadhandling".into(), "True".into())]
    );

    let delay = sqlx::query(r#"SELECT * FROM "DelayProfiles""#)
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(delay.len(), 1);
    let row = &delay[0];
    assert_eq!(row.get::<i64, _>("Id"), 1);
    assert!(row.get::<bool, _>("EnableUsenet"));
    assert!(row.get::<bool, _>("EnableTorrent"));
    assert_eq!(row.get::<i64, _>("PreferredProtocol"), 1);
    assert_eq!(row.get::<i64, _>("Order"), i64::from(i32::MAX));
    assert_eq!(row.get::<String, _>("Tags"), "[]");
    assert!(row.get::<bool, _>("BypassIfHighestQuality"));

    for empty in [
        "QualityDefinitions",
        "QualityProfiles",
        "ScheduledTasks",
        "NamingConfig",
    ] {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            r#"SELECT COUNT(*) FROM "{empty}""#
        )))
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(n, 0, "{empty} is seeded at app start-up, not by migrations");
    }
}

#[tokio::test]
async fn open_main_creates_file_in_wal_mode_and_reopens_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Created);
    assert_eq!(db.path(), Some(dir.path().join("sonarr.db").as_path()));
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(mode, "wal");
    let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(fk, 0);
    let before = schema_dump(&db).await;
    db.close().await;

    // Simulate an upstream database at the latest version: adopted as-is.
    let db = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Adopted);
    assert_eq!(schema_dump(&db).await, before);
    assert!(!table_names(&db)
        .await
        .contains(&"_sqlx_migrations".to_owned()));
    assert!(db.backup_written().is_none());
    assert!(backups(&dir.path().join("Backups")).is_empty());

    let log = Database::open_log(dir.path()).await.unwrap();
    assert_eq!(log.path(), Some(dir.path().join("logs.db").as_path()));
    assert_eq!(
        log.upstream_version().await.unwrap(),
        UPSTREAM_SCHEMA_VERSION
    );
}

#[tokio::test]
async fn older_upstream_version_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    Database::open_main(dir.path()).await.unwrap().close().await;
    let path = dir.path().join("sonarr.db");
    exec_raw(&path, r#"DELETE FROM "VersionInfo" WHERE "Version" > 200"#).await;

    let err = Database::open_main(dir.path()).await.unwrap_err();
    match &err {
        DbError::UpstreamSchemaTooOld {
            database,
            found,
            required,
        } => {
            assert_eq!(*database, "sonarr.db");
            assert_eq!(*found, 200);
            // Anything from stable v4's schema on is upgraded (see
            // tests/upgrade_*.rs); only older databases are refused.
            assert_eq!(*required, UPSTREAM_MIN_SCHEMA_VERSION);
        }
        other => panic!("unexpected error {other:?}"),
    }
    let message = err.to_string();
    assert!(message.contains("upstream Sonarr"), "{message}");
    assert!(message.contains("217"), "{message}");
    assert!(message.contains("latest v4 release"), "{message}");
    assert!(backups(&dir.path().join("Backups")).is_empty());
}

#[tokio::test]
async fn newer_upstream_version_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    Database::open_log(dir.path()).await.unwrap().close().await;
    let path = dir.path().join("logs.db");
    exec_raw(
        &path,
        r#"INSERT INTO "VersionInfo" ("Version", "AppliedOn", "Description") VALUES (250, '2027-01-01T00:00:00', 'future')"#,
    )
    .await;

    let err = Database::open_log(dir.path()).await.unwrap_err();
    assert!(
        matches!(
            err,
            DbError::UpstreamSchemaTooNew {
                database: "logs.db",
                found: 250,
                supported: UPSTREAM_SCHEMA_VERSION,
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn foreign_database_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    exec_raw(&path, "CREATE TABLE something (id INTEGER)").await;
    let err = Database::open_main(dir.path()).await.unwrap_err();
    assert!(matches!(err, DbError::NotSonarrDatabase { .. }), "{err:?}");
}

#[tokio::test]
async fn forward_migration_backs_up_adopted_database_exactly_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    let backup_dir = dir.path().join("Backups");

    // An "upstream" database with some user data.
    Database::open_main(dir.path()).await.unwrap().close().await;
    exec_raw(&path, r#"INSERT INTO "Tags" ("Label") VALUES ('kept')"#).await;

    let migrator = migrator_with(
        &dir.path().join("mig"),
        &[(
            "1_add_extra.sql",
            "CREATE TABLE \"RustExtra\" (\"Id\" INTEGER PRIMARY KEY);",
        )],
    )
    .await;

    let db = Database::open_file(&path, DbKind::Main, &backup_dir, &migrator)
        .await
        .unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Adopted);
    let written = db.backup_written().unwrap().to_owned();
    assert!(table_names(&db).await.contains(&"RustExtra".to_owned()));
    // Upstream bookkeeping is untouched by our migrations.
    assert_eq!(
        db.upstream_version().await.unwrap(),
        UPSTREAM_SCHEMA_VERSION
    );
    db.close().await;

    let again = Database::open_file(&path, DbKind::Main, &backup_dir, &migrator)
        .await
        .unwrap();
    assert!(again.backup_written().is_none());
    again.close().await;

    let files = backups(&backup_dir);
    assert_eq!(files, vec![written.clone()]);
    let name = written.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("sonarr_pre_migration_m1_"), "{name}");
    assert!(name.ends_with(".db"), "{name}");

    // The backup is a valid SQLite database holding the pre-migration state.
    let mut conn = SqliteConnectOptions::new()
        .filename(&written)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
    let label: String = sqlx::query_scalar(r#"SELECT "Label" FROM "Tags""#)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(label, "kept");
    let extra: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('RustExtra', '_sqlx_migrations')",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(extra, 0);
    conn.close().await.unwrap();
}

#[tokio::test]
async fn failed_forward_migration_does_not_repeat_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    let backup_dir = dir.path().join("Backups");
    Database::open_main(dir.path()).await.unwrap().close().await;

    let migrator = migrator_with(
        &dir.path().join("mig"),
        &[(
            "1_broken.sql",
            "ALTER TABLE \"Nope\" ADD COLUMN \"X\" TEXT;",
        )],
    )
    .await;
    for _ in 0..2 {
        let err = Database::open_file(&path, DbKind::Main, &backup_dir, &migrator)
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::Migrate(_)), "{err:?}");
    }
    assert_eq!(backups(&backup_dir).len(), 1);
}

#[tokio::test]
async fn fresh_database_is_not_backed_up() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    let backup_dir = dir.path().join("Backups");
    let migrator = migrator_with(
        &dir.path().join("mig"),
        &[(
            "1_add_extra.sql",
            "CREATE TABLE \"RustExtra\" (\"Id\" INTEGER PRIMARY KEY);",
        )],
    )
    .await;
    let db = Database::open_file(&path, DbKind::Main, &backup_dir, &migrator)
        .await
        .unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Created);
    assert!(db.backup_written().is_none());
    assert!(table_names(&db).await.contains(&"RustExtra".to_owned()));
    assert!(backups(&backup_dir).is_empty());
}
