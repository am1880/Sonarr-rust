//! Shared helpers for the upstream-upgrade tests.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection};

/// Stable upstream v4's schema (test fixture source).
pub const MAIN_V217: &str = include_str!("../../../../migrations/main/baseline/upstream_v217.sql");
pub const LOG_V217: &str = include_str!("../../../../migrations/log/baseline/upstream_v217.sql");
/// The baseline a fresh database gets.
pub const MAIN_V241: &str = include_str!("../../../../migrations/main/baseline/upstream_v241.sql");
pub const LOG_V241: &str = include_str!("../../../../migrations/log/baseline/upstream_v241.sql");
/// What upstream develop makes of a v4 database (emulated independently).
pub const MAIN_UPGRADED_FROM_V217: &str =
    include_str!("../fixtures/upgrade/main/upgraded_from_v217.sql");

/// Databases upstream develop left at an intermediate version.
pub const MAIN_DEVELOP: &[(i64, &str)] = &[
    (
        218,
        include_str!("../fixtures/upgrade/main/develop_v218.sql"),
    ),
    (
        219,
        include_str!("../fixtures/upgrade/main/develop_v219.sql"),
    ),
    (
        220,
        include_str!("../fixtures/upgrade/main/develop_v220.sql"),
    ),
    (
        221,
        include_str!("../fixtures/upgrade/main/develop_v221.sql"),
    ),
    (
        223,
        include_str!("../fixtures/upgrade/main/develop_v223.sql"),
    ),
    (
        224,
        include_str!("../fixtures/upgrade/main/develop_v224.sql"),
    ),
    (
        225,
        include_str!("../fixtures/upgrade/main/develop_v225.sql"),
    ),
    (
        226,
        include_str!("../fixtures/upgrade/main/develop_v226.sql"),
    ),
    (
        227,
        include_str!("../fixtures/upgrade/main/develop_v227.sql"),
    ),
    (
        230,
        include_str!("../fixtures/upgrade/main/develop_v230.sql"),
    ),
    (
        231,
        include_str!("../fixtures/upgrade/main/develop_v231.sql"),
    ),
    (
        232,
        include_str!("../fixtures/upgrade/main/develop_v232.sql"),
    ),
    (
        233,
        include_str!("../fixtures/upgrade/main/develop_v233.sql"),
    ),
    (
        234,
        include_str!("../fixtures/upgrade/main/develop_v234.sql"),
    ),
    (
        236,
        include_str!("../fixtures/upgrade/main/develop_v236.sql"),
    ),
    (
        237,
        include_str!("../fixtures/upgrade/main/develop_v237.sql"),
    ),
    (
        240,
        include_str!("../fixtures/upgrade/main/develop_v240.sql"),
    ),
];

/// Open a raw connection (none of our opening logic).
pub async fn raw(path: &Path) -> SqliteConnection {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .connect()
        .await
        .unwrap()
}

/// Create a database file the way upstream would leave it: WAL mode, then
/// the given SQL.
pub async fn write_db(path: &Path, sql: &str) {
    let mut conn = raw(path).await;
    sqlx::query("PRAGMA journal_mode = WAL")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

/// Run SQL against an existing file.
pub async fn exec(path: &Path, sql: &str) {
    let mut conn = raw(path).await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}

/// An in-memory database built from `sql`.
pub async fn memory(sql: &str) -> SqliteConnection {
    let mut conn = SqliteConnectOptions::new()
        .filename(":memory:")
        .connect()
        .await
        .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut conn)
        .await
        .unwrap();
    conn
}

fn normalize(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `sqlite_master` (whitespace-normalised), ignoring SQLite's and sqlx's own
/// tables.
pub async fn schema(conn: &mut SqliteConnection) -> Vec<String> {
    let rows = sqlx::query(
        "SELECT type, name, sql FROM sqlite_master \
         WHERE name NOT LIKE 'sqlite_%' AND tbl_name != '_sqlx_migrations' \
         ORDER BY type, name",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    rows.iter()
        .map(|r| {
            format!(
                "{} {}: {}",
                r.get::<String, _>(0),
                r.get::<String, _>(1),
                normalize(&r.get::<String, _>(2))
            )
        })
        .collect()
}

pub async fn schema_of(sql: &str) -> Vec<String> {
    schema(&mut memory(sql).await).await
}

/// `(Version, Description)` rows of `VersionInfo`, in version order.
pub async fn versions(conn: &mut SqliteConnection) -> Vec<(i64, String)> {
    sqlx::query_as(r#"SELECT "Version", "Description" FROM "VersionInfo" ORDER BY "Version""#)
        .fetch_all(&mut *conn)
        .await
        .unwrap()
}

pub async fn versions_of(sql: &str) -> Vec<(i64, String)> {
    versions(&mut memory(sql).await).await
}

/// Per table: its columns (`name type notnull default pk`) sorted by name,
/// so schemas that differ only in column order compare equal.
pub async fn columns_by_table(conn: &mut SqliteConnection) -> Vec<(String, Vec<String>)> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    let mut out = Vec::new();
    for table in tables {
        let rows = sqlx::query(
            r#"SELECT name, type, "notnull", dflt_value, pk FROM pragma_table_info(?)"#,
        )
        .bind(&table)
        .fetch_all(&mut *conn)
        .await
        .unwrap();
        let mut cols: Vec<String> = rows
            .iter()
            .map(|r| {
                format!(
                    "{} {} {} {:?} {}",
                    r.get::<String, _>(0),
                    r.get::<String, _>(1),
                    r.get::<i64, _>(2),
                    r.get::<Option<String>, _>(3),
                    r.get::<i64, _>(4)
                )
            })
            .collect();
        cols.sort();
        out.push((table, cols));
    }
    out
}

/// Files in `dir` (empty when it does not exist).
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}
