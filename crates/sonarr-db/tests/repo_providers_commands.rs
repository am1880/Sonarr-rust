//! `Commands` (upstream `CommandRepository`).

mod repo_providers_common;

use chrono::{TimeDelta, Utc};
use repo_providers_common::*;
use serde_json::{json, Value};
use sonarr_db::repositories::providers::{
    command_priority, command_result, command_status, command_trigger, CommandRepository,
    CommandRow,
};

/// A `RefreshSeriesCommand` as upstream's `CommandConverter` serialises it
/// (every public property, computed ones included; `seriesId` is omitted
/// because of `JsonIgnoreCondition.WhenWritingDefault`).
const REFRESH_SERIES_BODY: &str = r#"{
  "seriesIds": [
    12
  ],
  "isNewSeries": false,
  "sendUpdatesToClient": true,
  "updateScheduledTask": false,
  "completionMessage": "Completed",
  "requiresDiskAccess": false,
  "isExclusive": false,
  "isLongRunning": true,
  "name": "RefreshSeries",
  "lastExecutionTime": "2024-05-01T03:00:00Z",
  "lastStartTime": "2024-05-01T03:00:00Z",
  "trigger": "manual",
  "suppressMessages": false,
  "clientUserAgent": "Mozilla/5.0"
}"#;

fn command(name: &str, status: i32) -> CommandRow {
    CommandRow {
        name: name.to_owned(),
        body: json!({
            "sendUpdatesToClient": false,
            "updateScheduledTask": true,
            "requiresDiskAccess": false,
            "isExclusive": false,
            "isLongRunning": false,
            "name": name,
            "trigger": "scheduled",
            "suppressMessages": false,
        }),
        priority: command_priority::NORMAL,
        status,
        result: command_result::UNKNOWN,
        queued_at: utc(2024, 5, 1, 12, 0, 0),
        started_at: None,
        ended_at: None,
        duration: None,
        exception: None,
        trigger: command_trigger::SCHEDULED,
        ..CommandRow::default()
    }
}

#[tokio::test]
async fn command_round_trip() {
    let db = main_db().await;
    let repo = CommandRepository::new(db.pool());
    let mut row = command("RssSync", command_status::COMPLETED);
    row.started_at = Some(utc(2024, 5, 1, 12, 0, 1));
    row.ended_at = Some(utc_nanos(2024, 5, 1, 12, 0, 3, 250_000_000));
    row.duration = Some(TimeDelta::milliseconds(2250));
    row.result = command_result::SUCCESSFUL;
    row.exception = Some("System.Exception: boom".into());
    row.priority = command_priority::HIGH;
    repo.insert(&mut row).await.unwrap();
    assert_eq!(repo.get(row.id).await.unwrap(), row);

    assert_eq!(
        raw_text(&db, "Commands", "Duration", row.id)
            .await
            .as_deref(),
        Some("00:00:02.2500000")
    );
    assert_eq!(
        raw_text(&db, "Commands", "QueuedAt", row.id)
            .await
            .as_deref(),
        Some("2024-05-01 12:00:00Z")
    );
    assert_eq!(raw_int(&db, "Commands", "Priority", row.id).await, Some(1));
    assert_eq!(raw_int(&db, "Commands", "Trigger", row.id).await, Some(2));
    let body = raw_text(&db, "Commands", "Body", row.id).await.unwrap();
    assert!(body.starts_with("{\n  \"isExclusive\": false,\n"));
}

#[tokio::test]
async fn reads_upstream_command_row() {
    let db = main_db().await;
    let sql = format!(
        r#"INSERT INTO "Commands" ("Name", "Body", "Priority", "Status", "QueuedAt", "StartedAt", "EndedAt",
            "Duration", "Exception", "Trigger", "Result")
           VALUES ('RefreshSeries', '{REFRESH_SERIES_BODY}', 0, 2, '2024-05-01 03:00:00.1234567Z',
                   '2024-05-01 03:00:00.2Z', '2024-05-01 03:01:05.7Z', '00:01:05.5000000', NULL, 1, 1)"#
    );
    exec(&db, &sql).await;
    let row = CommandRepository::new(db.pool()).get(1).await.unwrap();
    assert_eq!(row.name, "RefreshSeries");
    assert_eq!(row.body["name"], "RefreshSeries");
    assert_eq!(row.body["seriesIds"], json!([12]));
    assert_eq!(row.body["trigger"], "manual");
    assert_eq!(row.status, command_status::COMPLETED);
    assert_eq!(row.trigger, command_trigger::MANUAL);
    assert_eq!(row.result, command_result::SUCCESSFUL);
    assert_eq!(row.queued_at, utc_nanos(2024, 5, 1, 3, 0, 0, 123_456_700));
    assert_eq!(row.duration, Some(TimeDelta::milliseconds(65_500)));
    assert_eq!(row.exception, None);
}

#[tokio::test]
async fn queued_returns_only_queued_commands() {
    let db = main_db().await;
    let repo = CommandRepository::new(db.pool());
    let mut rows = vec![
        command("RssSync", command_status::QUEUED),
        command("RefreshSeries", command_status::STARTED),
        command("Housekeeping", command_status::QUEUED),
        command("Backup", command_status::COMPLETED),
    ];
    repo.insert_many(&mut rows).await.unwrap();
    let queued: Vec<String> = repo
        .queued()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(queued, vec!["RssSync", "Housekeeping"]);
    assert_eq!(
        repo.find_by_status(command_status::COMPLETED)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        repo.find_by_name("RefreshSeries").await.unwrap(),
        vec![rows[1].clone()]
    );
}

#[tokio::test]
async fn orphan_started_marks_started_commands_orphaned() {
    let db = main_db().await;
    let repo = CommandRepository::new(db.pool());
    let mut rows = vec![
        command("RssSync", command_status::STARTED),
        command("RefreshSeries", command_status::QUEUED),
        command("Backup", command_status::STARTED),
    ];
    repo.insert_many(&mut rows).await.unwrap();
    let before = Utc::now() - TimeDelta::seconds(1);
    assert_eq!(repo.orphan_started().await.unwrap(), 2);
    let all = repo.all().await.unwrap();
    assert_eq!(all[0].status, command_status::ORPHANED);
    assert!(all[0].ended_at.unwrap() >= before);
    assert_eq!(all[1].status, command_status::QUEUED);
    assert_eq!(all[1].ended_at, None);
    assert_eq!(all[2].status, command_status::ORPHANED);
}

#[tokio::test]
async fn trim_deletes_commands_ended_more_than_a_day_ago() {
    let db = main_db().await;
    let repo = CommandRepository::new(db.pool());
    let now = Utc::now();
    let mut old = command("Old", command_status::COMPLETED);
    old.ended_at = Some(now - TimeDelta::days(2));
    let mut recent = command("Recent", command_status::COMPLETED);
    recent.ended_at = Some(now - TimeDelta::hours(2));
    let mut running = command("Running", command_status::STARTED);
    running.ended_at = None;
    let mut rows = vec![old, recent, running];
    repo.insert_many(&mut rows).await.unwrap();
    assert_eq!(repo.trim().await.unwrap(), 1);
    let names: Vec<String> = repo
        .all()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, vec!["Recent", "Running"]);
}

#[tokio::test]
async fn start_and_end_write_only_their_fields() {
    let db = main_db().await;
    let repo = CommandRepository::new(db.pool());
    let mut row = command("RssSync", command_status::QUEUED);
    repo.insert(&mut row).await.unwrap();

    let mut started = row.clone();
    started.status = command_status::STARTED;
    started.started_at = Some(utc(2024, 5, 1, 12, 0, 1));
    started.name = "NotWritten".into();
    repo.start(&started).await.unwrap();
    let stored = repo.get(row.id).await.unwrap();
    assert_eq!(stored.status, command_status::STARTED);
    assert_eq!(stored.started_at, started.started_at);
    assert_eq!(stored.name, "RssSync");

    let mut ended = stored.clone();
    ended.status = command_status::FAILED;
    ended.ended_at = Some(utc(2024, 5, 1, 12, 0, 4));
    ended.duration = Some(TimeDelta::seconds(3));
    ended.exception = Some("boom".into());
    ended.result = command_result::UNSUCCESSFUL; // not part of End
    repo.end(&ended).await.unwrap();
    let stored = repo.get(row.id).await.unwrap();
    assert_eq!(stored.status, command_status::FAILED);
    assert_eq!(stored.duration, Some(TimeDelta::seconds(3)));
    assert_eq!(stored.exception.as_deref(), Some("boom"));
    assert_eq!(stored.result, command_result::UNKNOWN);
    assert_eq!(
        raw_text(&db, "Commands", "Duration", row.id)
            .await
            .as_deref(),
        Some("00:00:03")
    );
}

#[tokio::test]
async fn null_body_is_written_as_empty_object() {
    let db = main_db().await;
    let repo = CommandRepository::new(db.pool());
    let mut row = command("Unknown", command_status::QUEUED);
    row.body = Value::Null;
    repo.insert(&mut row).await.unwrap();
    assert_eq!(
        raw_text(&db, "Commands", "Body", row.id).await.as_deref(),
        Some("{}")
    );
}
