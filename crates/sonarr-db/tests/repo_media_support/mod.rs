//! Shared builders for the `repo_media_*` tests.
#![allow(dead_code)]

use std::collections::BTreeSet;

use chrono::{DateTime, TimeZone, Utc};
use serde_json::json;
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::media::{EpisodeFileRow, EpisodeRow, QualityModel, SeriesRow};
use sonarr_db::{Database, DbKind};
use sqlx::SqlitePool;

pub async fn db() -> Database {
    Database::open_in_memory(DbKind::Main).await.unwrap()
}

pub fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
}

pub fn series(tvdb_id: i32, title: &str) -> SeriesRow {
    let clean = title.to_lowercase().replace(' ', "");
    SeriesRow {
        tvdb_id,
        title: title.to_owned(),
        title_slug: Some(title.to_lowercase().replace(' ', "-")),
        clean_title: clean.clone(),
        sort_title: Some(title.to_lowercase()),
        path: format!("/tv/{title}"),
        monitored: true,
        season_folder: true,
        runtime: 30,
        images: json!([]),
        genres: StringList(vec!["Drama".into()]),
        quality_profile_id: 1,
        tags: Json(BTreeSet::new()),
        added: utc(2024, 1, 2, 3, 4, 5),
        original_language: 1,
        language: 1,
        year: 2010,
        ..SeriesRow::default()
    }
}

pub fn episode(series_id: i32, season: i32, number: i32) -> EpisodeRow {
    EpisodeRow {
        series_id,
        season_number: season,
        episode_number: number,
        title: Some(format!("Episode {season}x{number}")),
        monitored: true,
        runtime: 30,
        ..EpisodeRow::default()
    }
}

pub fn episode_file(series_id: i32, season: i32, quality: i32, path: &str) -> EpisodeFileRow {
    EpisodeFileRow {
        series_id,
        season_number: season,
        quality: Json(QualityModel::new(quality)),
        size: 1_000,
        date_added: utc(2024, 2, 1, 0, 0, 0),
        relative_path: Some(path.to_owned()),
        languages: Json(vec![1]),
        ..EpisodeFileRow::default()
    }
}

pub async fn raw_text(pool: &SqlitePool, sql: &str) -> String {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(pool)
        .await
        .unwrap()
}
