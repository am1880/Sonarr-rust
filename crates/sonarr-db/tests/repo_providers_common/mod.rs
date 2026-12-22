//! Helpers shared by the `repo_providers_*` integration tests.
#![allow(dead_code)]

use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use sonarr_db::{Database, DbKind};

pub async fn main_db() -> Database {
    Database::open_in_memory(DbKind::Main).await.unwrap()
}

pub async fn log_db() -> Database {
    Database::open_in_memory(DbKind::Log).await.unwrap()
}

pub fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
}

pub fn utc_nanos(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, nanos: i64) -> DateTime<Utc> {
    utc(y, mo, d, h, mi, s) + TimeDelta::nanoseconds(nanos)
}

/// The stored text (or NULL) of one column of one row.
pub async fn raw_text(db: &Database, table: &str, column: &str, id: i32) -> Option<String> {
    let sql = format!("SELECT \"{column}\" FROM \"{table}\" WHERE \"Id\" = ?");
    sqlx::query_scalar::<_, Option<String>>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

/// The stored integer of one column of one row.
pub async fn raw_int(db: &Database, table: &str, column: &str, id: i32) -> Option<i64> {
    let sql = format!("SELECT \"{column}\" FROM \"{table}\" WHERE \"Id\" = ?");
    sqlx::query_scalar::<_, Option<i64>>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

/// SQLite's storage class of one column of one row (`integer`, `text`, `null`).
pub async fn raw_type(db: &Database, table: &str, column: &str, id: i32) -> String {
    let sql = format!("SELECT typeof(\"{column}\") FROM \"{table}\" WHERE \"Id\" = ?");
    sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

pub async fn exec(db: &Database, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(db.pool())
        .await
        .unwrap();
}
