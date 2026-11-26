//! Upgrading upstream databases (stable v4 at schema 217, or develop at any
//! version up to 241) to the baseline: resulting schema and `VersionInfo`,
//! backups, rollback on failure and refused versions.

mod upgrade_support;

use sonarr_db::{
    Database, DbError, SchemaOrigin, UPSTREAM_MIN_SCHEMA_VERSION, UPSTREAM_SCHEMA_VERSION,
};
use sqlx::Connection;
use upgrade_support::*;

async fn conn_of(db: &Database) -> sqlx::pool::PoolConnection<sqlx::Sqlite> {
    db.pool().acquire().await.unwrap()
}

#[tokio::test]
async fn v4_main_database_is_upgraded_like_upstream_develop() {
    let dir = tempfile::tempdir().unwrap();
    write_db(&dir.path().join("sonarr.db"), MAIN_V217).await;

    let db = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Upgraded { from: 217 });
    assert_eq!(
        db.upstream_version().await.unwrap(),
        UPSTREAM_SCHEMA_VERSION
    );
    let mut conn = conn_of(&db).await;

    // Exactly what upstream develop's runner produces from a v4 database
    // (independently emulated by tools/emulate.py --start).
    assert_eq!(
        schema(&mut conn).await,
        schema_of(MAIN_UPGRADED_FROM_V217).await
    );
    // The same tables, columns, defaults and indexes as a fresh database;
    // only `Series`' column order differs (207/208 columns come after 217's,
    // as they do for every upstream user who upgrades).
    let fresh = &mut memory(MAIN_V241).await;
    assert_eq!(
        columns_by_table(&mut conn).await,
        columns_by_table(fresh).await
    );
    let indexes = |s: Vec<String>| -> Vec<String> {
        s.into_iter().filter(|l| l.starts_with("index ")).collect()
    };
    assert_eq!(
        indexes(schema(&mut conn).await),
        indexes(schema(fresh).await)
    );

    // VersionInfo: every upstream migration, the same as a fresh database.
    assert_eq!(versions(&mut conn).await, versions_of(MAIN_V241).await);
    // New rows carry FluentMigrator's AppliedOn format.
    let applied: Vec<String> = sqlx::query_scalar(
        r#"SELECT "AppliedOn" FROM "VersionInfo" WHERE "Version" IN (207, 208, 218, 241)"#,
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert_eq!(applied.len(), 4);
    for a in applied {
        assert_eq!(a.len(), 19, "{a}");
        assert!(
            chrono::NaiveDateTime::parse_from_str(&a, "%Y-%m-%dT%H:%M:%S").is_ok(),
            "{a}"
        );
    }
    // Upgrading does not create sqlx's bookkeeping table.
    let sqlx_table: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name = '_sqlx_migrations'")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
    assert_eq!(sqlx_table, 0);
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[tokio::test]
async fn series_is_the_only_table_whose_text_differs_from_a_fresh_database() {
    let upgraded = schema_of(MAIN_UPGRADED_FROM_V217).await;
    let fresh = schema_of(MAIN_V241).await;
    let only_upgraded: Vec<&String> = upgraded.iter().filter(|l| !fresh.contains(l)).collect();
    assert_eq!(only_upgraded.len(), 1, "{only_upgraded:#?}");
    assert!(only_upgraded[0].starts_with("table Series:"));
}

#[tokio::test]
async fn v4_log_database_is_upgraded_to_the_baseline() {
    let dir = tempfile::tempdir().unwrap();
    write_db(&dir.path().join("logs.db"), LOG_V217).await;

    let db = Database::open_log(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Upgraded { from: 217 });
    let mut conn = conn_of(&db).await;
    assert_eq!(schema(&mut conn).await, schema_of(LOG_V241).await);
    assert_eq!(versions(&mut conn).await, versions_of(LOG_V241).await);
    let backup = db.backup_written().unwrap();
    let name = backup.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("logs_pre_upgrade_from_v217_"), "{name}");
}

#[tokio::test]
async fn every_intermediate_develop_version_is_upgraded_to_the_baseline() {
    let fresh_schema = schema_of(MAIN_V241).await;
    let fresh_versions = versions_of(MAIN_V241).await;
    let fresh_log_schema = schema_of(LOG_V241).await;
    for (version, sql) in MAIN_DEVELOP {
        let dir = tempfile::tempdir().unwrap();
        write_db(&dir.path().join("sonarr.db"), sql).await;
        // The log database at the same version: the same tables, fewer rows.
        write_db(&dir.path().join("logs.db"), LOG_V241).await;
        exec(
            &dir.path().join("logs.db"),
            &format!(r#"DELETE FROM "VersionInfo" WHERE "Version" > {version}"#),
        )
        .await;

        let db = Database::open_main(dir.path()).await.unwrap();
        assert_eq!(
            db.origin(),
            SchemaOrigin::Upgraded { from: *version },
            "{version}"
        );
        let mut conn = conn_of(&db).await;
        assert_eq!(schema(&mut conn).await, fresh_schema, "from {version}");
        assert_eq!(versions(&mut conn).await, fresh_versions, "from {version}");
        drop(conn);
        db.close().await;

        let log = Database::open_log(dir.path()).await.unwrap();
        assert_eq!(log.origin(), SchemaOrigin::Upgraded { from: *version });
        let mut conn = conn_of(&log).await;
        assert_eq!(schema(&mut conn).await, fresh_log_schema, "from {version}");
        assert_eq!(versions(&mut conn).await, fresh_versions, "from {version}");
    }
}

#[tokio::test]
async fn backup_is_written_once_before_the_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    write_db(&path, MAIN_V217).await;
    exec(&path, r#"INSERT INTO "Tags" ("Label") VALUES ('kept')"#).await;

    let db = Database::open_main(dir.path()).await.unwrap();
    let backup = db.backup_written().unwrap().to_owned();
    db.close().await;
    assert_eq!(files(&dir.path().join("Backups")), vec![backup.clone()]);
    let name = backup.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("sonarr_pre_upgrade_from_v217_"), "{name}");
    assert!(name.ends_with(".db"), "{name}");

    // The backup is a valid v4 database holding the state before any change.
    let mut b = raw(&backup).await;
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut b)
        .await
        .unwrap();
    assert_eq!(integrity, "ok");
    assert_eq!(schema(&mut b).await, schema_of(MAIN_V217).await);
    assert_eq!(versions(&mut b).await, versions_of(MAIN_V217).await);
    let label: String = sqlx::query_scalar(r#"SELECT "Label" FROM "Tags""#)
        .fetch_one(&mut b)
        .await
        .unwrap();
    assert_eq!(label, "kept");
    b.close().await.unwrap();

    // Reopening: already at 241, adopted as-is, no further backup.
    let again = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(again.origin(), SchemaOrigin::Adopted);
    assert!(again.backup_written().is_none());
    again.close().await;
    assert_eq!(files(&dir.path().join("Backups")), vec![backup]);
}

#[tokio::test]
async fn failing_step_rolls_back_and_leaves_the_file_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    write_db(&path, MAIN_V217).await;
    // Upstream's migration 218 would throw on this row too: the settings of a
    // Telegram connection are not JSON. 207 and 208 run (and are rolled back)
    // before 218 fails.
    exec(
        &path,
        r#"INSERT INTO "Notifications" ("Name", "OnGrab", "OnDownload", "Settings", "Implementation", "ConfigContract", "OnRename", "Tags")
           VALUES ('Telegram', 1, 1, 'not json', 'Telegram', 'TelegramSettings', 1, '[]');
           INSERT INTO "QualityDefinitions" ("Quality", "Title", "MinSize", "MaxSize", "PreferredSize") VALUES (1, 'SDTV', 2, 100, 95);"#,
    )
    .await;
    let before = std::fs::read(&path).unwrap();
    assert!(!dir.path().join("sonarr.db-wal").exists());

    for attempt in 0..2 {
        let err = Database::open_main(dir.path()).await.unwrap_err();
        match &err {
            DbError::UpstreamUpgradeFailed {
                database,
                from,
                version,
                migration,
                ..
            } => {
                assert_eq!(*database, "sonarr.db");
                assert_eq!(*from, 217);
                assert_eq!(*version, 218);
                assert_eq!(*migration, "telegram_link_preview");
            }
            other => panic!("unexpected error {other:?}"),
        }
        let message = err.to_string();
        assert!(message.contains("rolled back"), "{message}");
        assert!(message.contains("Notifications.Settings"), "{message}");

        assert_eq!(std::fs::read(&path).unwrap(), before, "attempt {attempt}");
        // One backup, refreshed by each attempt.
        let backups = files(&dir.path().join("Backups"));
        assert_eq!(backups.len(), 1, "{backups:?}");
    }

    let mut conn = raw(&path).await;
    assert_eq!(versions(&mut conn).await, versions_of(MAIN_V217).await);
    // NUMERIC affinity stores 2 as an integer.
    let min: i64 = sqlx::query_scalar(r#"SELECT "MinSize" FROM "QualityDefinitions""#)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(min, 2);
    conn.close().await.unwrap();
}

#[tokio::test]
async fn schema_older_than_v4_is_rejected_untouched() {
    for (sql, found) in [
        // 216 does not exist upstream, but a database claiming it is still
        // older than the oldest version we upgrade.
        (
            r#"UPDATE "VersionInfo" SET "Version" = 216 WHERE "Version" = 217"#,
            216,
        ),
        (r#"DELETE FROM "VersionInfo" WHERE "Version" = 217"#, 215),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sonarr.db");
        write_db(&path, MAIN_V217).await;
        exec(&path, sql).await;
        let before = std::fs::read(&path).unwrap();

        let err = Database::open_main(dir.path()).await.unwrap_err();
        match &err {
            DbError::UpstreamSchemaTooOld {
                database,
                found: f,
                required,
            } => {
                assert_eq!(*database, "sonarr.db");
                assert_eq!(*f, found);
                assert_eq!(*required, UPSTREAM_MIN_SCHEMA_VERSION);
            }
            other => panic!("unexpected error {other:?}"),
        }
        assert!(err.to_string().contains("latest v4 release"), "{err}");
        assert!(files(&dir.path().join("Backups")).is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[tokio::test]
async fn incomplete_history_is_rejected_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    write_db(&path, MAIN_V217).await;
    exec(&path, r#"DELETE FROM "VersionInfo" WHERE "Version" = 150"#).await;
    let err = Database::open_main(dir.path()).await.unwrap_err();
    assert!(
        matches!(&err, DbError::UpstreamHistoryIncomplete { database: "sonarr.db", missing } if missing == &vec![150]),
        "{err:?}"
    );
    assert!(files(&dir.path().join("Backups")).is_empty());
}

#[tokio::test]
async fn fresh_database_is_still_created_at_241() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Created);
    assert_eq!(
        db.upstream_version().await.unwrap(),
        UPSTREAM_SCHEMA_VERSION
    );
    assert!(db.backup_written().is_none());
    let mut conn = conn_of(&db).await;
    assert_eq!(schema(&mut conn).await, schema_of(MAIN_V241).await);
    drop(conn);
    db.close().await;
    assert!(files(&dir.path().join("Backups")).is_empty());
}

#[tokio::test]
async fn backup_uses_the_file_stem_and_given_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom.db");
    write_db(&path, MAIN_V217).await;
    let db = Database::open_file(
        &path,
        sonarr_db::DbKind::Main,
        &dir.path().join("elsewhere"),
        sonarr_db::DbKind::Main.migrator(),
    )
    .await
    .unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Upgraded { from: 217 });
    let backup = db.backup_written().unwrap();
    assert!(backup.starts_with(dir.path().join("elsewhere")));
    assert!(backup
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("custom_pre_upgrade_from_v217_"));
}
