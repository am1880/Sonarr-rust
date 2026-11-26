//! `logs.db`: `Logs` (upstream `LogRepository`, `DatabaseTarget`, the
//! logs API's level filter) and `UpdateHistory`.

mod repo_providers_common;

use chrono::{TimeDelta, Utc};
use repo_providers_common::*;
use sonarr_db::repositories::providers::{
    levels_for_filter, update_history_event_type, LogRepository, LogRow, PagingSpec, SortDirection,
    UpdateHistoryRepository, UpdateHistoryRow,
};

fn log(level: &str, minute: u32) -> LogRow {
    LogRow {
        message: format!("{level} message {minute}"),
        time: utc(2024, 5, 1, 12, minute, 0),
        logger: "RssSyncService".into(),
        exception: None,
        exception_type: None,
        level: level.into(),
        ..LogRow::default()
    }
}

#[tokio::test]
async fn log_round_trip() {
    let db = log_db().await;
    let repo = LogRepository::new(db.pool());
    let mut row = LogRow {
        message: "Unique message: fail: Fake Exception".into(),
        time: utc_nanos(2024, 5, 1, 12, 0, 0, 987_654_300),
        logger: "Test".into(),
        exception: Some("System.InvalidOperationException: Fake Exception".into()),
        exception_type: Some("System.InvalidOperationException".into()),
        level: "Error".into(),
        ..LogRow::default()
    };
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);
    assert_eq!(
        raw_text(&db, "Logs", "Time", row.id).await.as_deref(),
        Some("2024-05-01 12:00:00.9876543Z")
    );
}

#[tokio::test]
async fn reads_rows_written_by_upstream_database_target() {
    let db = log_db().await;
    exec(
        &db,
        r#"INSERT INTO "Logs" ("Message","Time","Logger","Exception","ExceptionType","Level")
           VALUES ('Starting Sonarr - /app/sonarr/bin/Sonarr - Version 4.0.9.2244', '2024-09-01 10:00:00.5512345Z',
                   'Bootstrap', NULL, NULL, 'Info'),
                  ('Error while reading', '2024-09-01 10:00:01Z', 'Indexers.RssSyncService',
                   'System.Net.WebException: timeout', 'System.Net.WebException', 'Warn')"#,
    )
    .await;
    let rows = LogRepository::new(db.pool()).all().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].time, utc_nanos(2024, 9, 1, 10, 0, 0, 551_234_500));
    assert_eq!(rows[0].exception, None);
    assert_eq!(rows[1].level, "Warn");
    assert_eq!(
        rows[1].exception_type.as_deref(),
        Some("System.Net.WebException")
    );
}

#[test]
fn level_filter_matches_upstream_log_controller() {
    assert_eq!(levels_for_filter("fatal"), Some(&["Fatal"][..]));
    assert_eq!(
        levels_for_filter("warn"),
        Some(&["Fatal", "Error", "Warn"][..])
    );
    assert_eq!(levels_for_filter("trace").map(<[_]>::len), Some(6));
    assert_eq!(levels_for_filter("all"), None);
    assert_eq!(levels_for_filter("Warn"), None);
}

#[tokio::test]
async fn paged_with_level_filter_and_sort() {
    let db = log_db().await;
    let repo = LogRepository::new(db.pool());
    let mut rows = vec![
        log("Info", 0),
        log("Warn", 1),
        log("Debug", 2),
        log("Error", 3),
        log("Info", 4),
        log("Fatal", 5),
    ];
    repo.insert_many(&mut rows).await.unwrap();

    let spec = PagingSpec {
        page: 1,
        page_size: 2,
        sort_key: Some("time".into()),
        sort_direction: SortDirection::Descending,
    };
    let page = repo.paged_with_level(&spec, Some("warn")).await.unwrap();
    assert_eq!(page.total_records, 3);
    assert_eq!(page.sort_key, "Time");
    let levels: Vec<&str> = page.records.iter().map(|r| r.level.as_str()).collect();
    assert_eq!(levels, vec!["Fatal", "Error"]);

    let page2 = repo
        .paged_with_level(
            &PagingSpec {
                page: 2,
                ..spec.clone()
            },
            Some("warn"),
        )
        .await
        .unwrap();
    let levels: Vec<&str> = page2.records.iter().map(|r| r.level.as_str()).collect();
    assert_eq!(levels, vec!["Warn"]);

    let info = repo.paged_with_level(&spec, Some("info")).await.unwrap();
    assert_eq!(info.total_records, 5);

    let all = repo
        .paged_with_level(
            &PagingSpec {
                page_size: 50,
                sort_key: None,
                ..spec
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(all.total_records, 6);
    assert_eq!(all.records[0].id, 6);
}

#[tokio::test]
async fn trim_deletes_rows_older_than_seven_days() {
    let db = log_db().await;
    let repo = LogRepository::new(db.pool());
    let now = Utc::now();
    let mut old = log("Info", 0);
    old.time = now - TimeDelta::days(9);
    let mut recent = log("Info", 1);
    recent.time = now - TimeDelta::days(2);
    let mut rows = vec![old, recent.clone()];
    repo.insert_many(&mut rows).await.unwrap();
    assert_eq!(repo.trim().await.unwrap(), 1);
    let left = repo.all().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].message, recent.message);

    assert_eq!(repo.trim_older_than_days(1).await.unwrap(), 1);
    assert!(!repo.has_items().await.unwrap());
}

#[tokio::test]
async fn delete_up_to_and_clear() {
    let db = log_db().await;
    let repo = LogRepository::new(db.pool());
    let mut rows = vec![log("Info", 0), log("Info", 1), log("Info", 2)];
    repo.insert_many(&mut rows).await.unwrap();
    assert_eq!(
        repo.delete_up_to(utc(2024, 5, 1, 12, 1, 0)).await.unwrap(),
        2
    );
    repo.clear().await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 0);
}

fn history(day: u32, version: &str, event: i32) -> UpdateHistoryRow {
    UpdateHistoryRow {
        date: utc(2024, 6, day, 10, 0, 0),
        version: version.into(),
        event_type: event,
        ..UpdateHistoryRow::default()
    }
}

#[tokio::test]
async fn update_history_queries() {
    let db = log_db().await;
    let repo = UpdateHistoryRepository::new(db.pool());
    assert_eq!(repo.last_installed().await.unwrap(), None);
    let mut rows = vec![
        history(1, "4.0.0.1", update_history_event_type::INSTALLED),
        history(2, "4.0.1.0", update_history_event_type::INITIATED),
        history(3, "4.0.1.0", update_history_event_type::INSTALLED),
        history(5, "4.0.2.0", update_history_event_type::INSTALLED),
        history(6, "4.0.3.0", update_history_event_type::INITIATED),
    ];
    repo.insert_many(&mut rows).await.unwrap();

    assert_eq!(repo.last_installed().await.unwrap(), Some(rows[3].clone()));
    assert_eq!(
        repo.previously_installed().await.unwrap(),
        Some(rows[2].clone())
    );
    assert_eq!(
        repo.installed_since(utc(2024, 6, 3, 10, 0, 0))
            .await
            .unwrap(),
        vec![rows[2].clone(), rows[3].clone()]
    );
    assert_eq!(raw_int(&db, "UpdateHistory", "EventType", 1).await, Some(2));
    assert_eq!(
        raw_text(&db, "UpdateHistory", "Version", 1)
            .await
            .as_deref(),
        Some("4.0.0.1")
    );
}

#[tokio::test]
async fn update_history_orders_on_parsed_dates() {
    let db = log_db().await;
    // Same second, different fraction lengths: text order would put
    // `.5Z` before `Z`.
    exec(
        &db,
        r#"INSERT INTO "UpdateHistory" ("Date", "Version", "EventType") VALUES
           ('2024-06-01 10:00:00.5Z', '4.0.1.0', 2),
           ('2024-06-01 10:00:00Z', '4.0.0.0', 2)"#,
    )
    .await;
    let repo = UpdateHistoryRepository::new(db.pool());
    assert_eq!(
        repo.last_installed().await.unwrap().unwrap().version,
        "4.0.1.0"
    );
    assert_eq!(
        repo.previously_installed().await.unwrap().unwrap().version,
        "4.0.0.0"
    );
}
