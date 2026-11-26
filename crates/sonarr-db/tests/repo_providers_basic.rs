//! Port of upstream `Datastore/BasicRepositoryFixture.cs` (generic CRUD,
//! exercised on `ScheduledTasks`) plus `ScheduledTaskRepository`.

mod repo_providers_common;

use chrono::TimeDelta;
use repo_providers_common::*;
use sonarr_db::repositories::providers::{
    PagingSpec, ScheduledTaskRepository, ScheduledTaskRow, SortDirection,
};
use sonarr_db::DbError;

fn basic_list() -> Vec<ScheduledTaskRow> {
    (1..=5)
        .map(|i| ScheduledTaskRow {
            id: 0,
            type_name: format!("NzbDrone.Core.Fake.Task{i}Command"),
            interval: i,
            last_execution: utc(2024, 1, i as u32, 10, 0, 0),
            last_start_time: Some(utc(2024, 1, i as u32, 9, 59, 0)),
        })
        .collect()
}

async fn repo_with_list() -> (
    sonarr_db::Database,
    ScheduledTaskRepository,
    Vec<ScheduledTaskRow>,
) {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    let mut list = basic_list();
    repo.insert_many(&mut list).await.unwrap();
    (db, repo, list)
}

#[tokio::test]
async fn should_be_able_to_insert() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    let mut row = basic_list().remove(0);
    let id = repo.insert(&mut row).await.unwrap();
    assert_eq!(id, 1);
    assert_eq!(row.id, 1);
    assert_eq!(repo.all().await.unwrap(), vec![row]);
}

#[tokio::test]
async fn should_be_able_to_insert_many() {
    let (_db, repo, list) = repo_with_list().await;
    assert_eq!(repo.all().await.unwrap(), list);
    assert_eq!(
        list.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
}

#[tokio::test]
async fn insert_should_fail_if_id_not_zero() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    let mut row = basic_list().remove(0);
    row.id = 999;
    assert!(repo.insert(&mut row).await.is_err());
}

#[tokio::test]
async fn insert_many_should_fail_if_id_not_zero() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    let mut list = basic_list();
    list[1].id = 999;
    assert!(repo.insert_many(&mut list).await.is_err());
    assert_eq!(repo.count().await.unwrap(), 0);
}

#[tokio::test]
async fn should_be_able_to_get_count() {
    let (_db, repo, list) = repo_with_list().await;
    assert_eq!(repo.count().await.unwrap(), list.len() as i64);
}

#[tokio::test]
async fn should_be_able_to_find_by_id() {
    let (_db, repo, list) = repo_with_list().await;
    assert_eq!(repo.get(list[1].id).await.unwrap(), list[1]);
    assert_eq!(repo.find(list[1].id).await.unwrap(), Some(list[1].clone()));
    assert_eq!(repo.find(999).await.unwrap(), None);
}

#[tokio::test]
async fn should_be_able_to_update() {
    let (_db, repo, mut list) = repo_with_list().await;
    list[1].interval = 999;
    repo.update(&list[1]).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), list);
}

#[tokio::test]
async fn update_should_fail_if_id_zero() {
    let (_db, repo, mut list) = repo_with_list().await;
    list[1].id = 0;
    assert!(repo.update(&list[1]).await.is_err());
}

#[tokio::test]
async fn should_be_able_to_upsert_new() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    let mut row = basic_list().remove(0);
    repo.upsert(&mut row).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
    assert_eq!(row.id, 1);
}

#[tokio::test]
async fn should_be_able_to_upsert_existing() {
    let (_db, repo, mut list) = repo_with_list().await;
    list[1].interval = 999;
    repo.upsert(&mut list[1]).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), list);
}

#[tokio::test]
async fn should_be_able_to_update_single_field() {
    let (_db, repo, mut list) = repo_with_list().await;
    let backup = list[1].last_execution;
    list[1].interval = 999;
    list[1].last_execution = utc(2030, 1, 1, 0, 0, 0);
    repo.set_fields(&list[1], &["Interval"]).await.unwrap();
    list[1].last_execution = backup;
    assert_eq!(repo.all().await.unwrap(), list);
}

#[tokio::test]
async fn set_fields_should_fail_if_id_zero() {
    let (_db, repo, mut list) = repo_with_list().await;
    list[1].id = 0;
    assert!(repo.set_fields(&list[1], &["Interval"]).await.is_err());
}

#[tokio::test]
async fn set_fields_should_reject_unknown_column() {
    let (_db, repo, list) = repo_with_list().await;
    assert!(matches!(
        repo.set_fields(&list[1], &["NoSuchColumn"]).await,
        Err(DbError::InvalidValue { .. })
    ));
    assert!(repo.set_fields(&list[1], &["Id"]).await.is_err());
}

#[tokio::test]
async fn should_be_able_to_delete_model_by_id() {
    let (_db, repo, list) = repo_with_list().await;
    repo.delete(list[0].id).await.unwrap();
    let ids: Vec<i32> = repo.all().await.unwrap().iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![2, 3, 4, 5]);
}

#[tokio::test]
async fn get_many_should_return_empty_list_if_no_ids() {
    let (_db, repo, _list) = repo_with_list().await;
    assert!(repo.get_many(&[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn get_many_should_fail_if_not_all_found() {
    let (_db, repo, _list) = repo_with_list().await;
    assert!(matches!(
        repo.get_many(&[1, 999]).await,
        Err(DbError::NotFound { id: 999, .. })
    ));
}

#[tokio::test]
async fn should_be_able_to_find_by_multiple_id() {
    let (_db, repo, list) = repo_with_list().await;
    let found = repo.get_many(&[list[0].id, list[1].id]).await.unwrap();
    assert_eq!(found, list[..2].to_vec());
}

#[tokio::test]
async fn should_be_able_to_update_many() {
    let (_db, repo, mut list) = repo_with_list().await;
    for row in &mut list {
        row.interval = 999;
    }
    repo.update_many(&list).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), list);
}

#[tokio::test]
async fn update_many_should_fail_if_id_zero() {
    let (_db, repo, mut list) = repo_with_list().await;
    list[1].id = 0;
    assert!(repo.update_many(&list).await.is_err());
}

#[tokio::test]
async fn should_be_able_to_update_many_single_field() {
    let (_db, repo, mut list) = repo_with_list().await;
    let backup: Vec<_> = list.iter().map(|r| r.last_execution).collect();
    for row in &mut list {
        row.interval = 999;
        row.last_execution = utc(2030, 1, 1, 0, 0, 0);
    }
    repo.set_fields_many(&list, &["interval"]).await.unwrap();
    for (row, b) in list.iter_mut().zip(backup) {
        row.last_execution = b;
    }
    assert_eq!(repo.all().await.unwrap(), list);
}

#[tokio::test]
async fn set_fields_many_should_fail_if_any_id_zero() {
    let (_db, repo, mut list) = repo_with_list().await;
    list[1].id = 0;
    assert!(repo.set_fields_many(&list, &["Interval"]).await.is_err());
}

#[tokio::test]
async fn should_be_able_to_delete_many_by_id() {
    let (_db, repo, list) = repo_with_list().await;
    repo.delete_many(&[list[0].id, list[1].id]).await.unwrap();
    let ids: Vec<i32> = repo.all().await.unwrap().iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![3, 4, 5]);
}

#[tokio::test]
async fn purge_should_delete_all() {
    let (_db, repo, _list) = repo_with_list().await;
    repo.purge(false).await.unwrap();
    assert!(repo.all().await.unwrap().is_empty());
    repo.purge(true).await.unwrap();
}

#[tokio::test]
async fn has_items() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    assert!(!repo.has_items().await.unwrap());
    let mut row = basic_list().remove(0);
    repo.insert(&mut row).await.unwrap();
    assert!(repo.has_items().await.unwrap());
}

#[tokio::test]
async fn single_or_default() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    assert_eq!(repo.single_or_default().await.unwrap(), None);
    let mut list = basic_list();
    repo.insert(&mut list[0]).await.unwrap();
    assert_eq!(
        repo.single_or_default().await.unwrap(),
        Some(list[0].clone())
    );
    repo.insert(&mut list[1]).await.unwrap();
    assert!(repo.single_or_default().await.is_err());
}

#[tokio::test]
async fn getting_model_with_invalid_id_should_fail() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    assert!(matches!(
        repo.get(12).await,
        Err(DbError::NotFound { id: 12, .. })
    ));
}

#[tokio::test]
async fn get_all_with_empty_db_should_return_empty_list() {
    let db = main_db().await;
    let repo = ScheduledTaskRepository::new(db.pool());
    assert!(repo.all().await.unwrap().is_empty());
}

#[tokio::test]
async fn get_paged_should_work() {
    let (_db, repo, list) = repo_with_list().await;
    let mut expected = list.clone();
    expected.sort_by_key(|r| std::cmp::Reverse(r.last_execution));
    for (page, count) in [(1u32, 2usize), (2, 2), (3, 1)] {
        let spec = PagingSpec {
            page,
            page_size: 2,
            sort_key: Some("LastExecution".into()),
            sort_direction: SortDirection::Descending,
        };
        let data = repo.get_paged(&spec).await.unwrap();
        assert_eq!(data.page, page);
        assert_eq!(data.page_size, 2);
        assert_eq!(data.total_records, 5);
        assert_eq!(data.records.len(), count);
        let skip = (page as usize - 1) * 2;
        assert_eq!(data.records, expected[skip..skip + count].to_vec());
    }
}

#[tokio::test]
async fn get_paged_should_work_with_null_sort_key() {
    let (_db, repo, list) = repo_with_list().await;
    let mut expected = list.clone();
    expected.reverse();
    for (page, count) in [(1u32, 2usize), (2, 2), (3, 1)] {
        let spec = PagingSpec {
            page,
            page_size: 2,
            sort_key: None,
            sort_direction: SortDirection::Descending,
        };
        let data = repo.get_paged(&spec).await.unwrap();
        assert_eq!(data.sort_key, "Id");
        assert_eq!(data.total_records, 5);
        let skip = (page as usize - 1) * 2;
        assert_eq!(data.records, expected[skip..skip + count].to_vec());
    }
}

#[tokio::test]
async fn get_paged_accepts_table_qualified_and_lowercase_sort_keys() {
    let (_db, repo, _list) = repo_with_list().await;
    for key in [
        "ScheduledTasks.Interval",
        "interval",
        "\"ScheduledTasks\".\"Interval\"",
    ] {
        let spec = PagingSpec {
            sort_key: Some(key.into()),
            ..PagingSpec::default()
        };
        let data = repo.get_paged(&spec).await.unwrap();
        assert_eq!(data.sort_key, "Interval");
        assert_eq!(data.records[0].interval, 1);
    }
    let bad = PagingSpec {
        sort_key: Some("Interval; DROP TABLE x".into()),
        ..PagingSpec::default()
    };
    assert!(repo.get_paged(&bad).await.is_err());
    let other_table = PagingSpec {
        sort_key: Some("Series.Title".into()),
        ..PagingSpec::default()
    };
    assert!(repo.get_paged(&other_table).await.is_err());
}

// --- ScheduledTaskRepository -------------------------------------------

#[tokio::test]
async fn get_definition_by_type_name() {
    let (_db, repo, list) = repo_with_list().await;
    let found = repo
        .get_definition("NzbDrone.Core.Fake.Task3Command")
        .await
        .unwrap();
    assert_eq!(found, list[2]);
    assert!(repo
        .find_definition("NzbDrone.Core.Fake.Missing")
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        repo.get_definition("NzbDrone.Core.Fake.Missing").await,
        Err(DbError::Sqlx(sqlx::Error::RowNotFound))
    ));
}

#[tokio::test]
async fn set_last_execution_time_only_touches_those_columns() {
    let (db, repo, mut list) = repo_with_list().await;
    let exec = utc_nanos(2024, 6, 1, 12, 0, 5, 123_456_700);
    let start = utc(2024, 6, 1, 12, 0, 0);
    repo.set_last_execution_time(list[0].id, exec, start)
        .await
        .unwrap();
    list[0].last_execution = exec;
    list[0].last_start_time = Some(start);
    assert_eq!(repo.all().await.unwrap(), list);
    assert_eq!(
        raw_text(&db, "ScheduledTasks", "LastExecution", 1)
            .await
            .as_deref(),
        Some("2024-06-01 12:00:05.1234567Z")
    );
    assert_eq!(
        raw_text(&db, "ScheduledTasks", "LastStartTime", 1)
            .await
            .as_deref(),
        Some("2024-06-01 12:00:00Z")
    );
}

#[tokio::test]
async fn reads_upstream_scheduled_task_rows() {
    let db = main_db().await;
    // As upstream's TaskManager writes them, plus an older row without
    // LastStartTime and a pre-ISO timestamp.
    exec(
        &db,
        r#"INSERT INTO "ScheduledTasks" ("TypeName", "Interval", "LastExecution", "LastStartTime") VALUES
        ('NzbDrone.Core.Indexers.RssSyncCommand', 15, '2024-03-10 08:15:02.4512345Z', '2024-03-10 08:15:00.0012Z'),
        ('NzbDrone.Core.Backup.BackupCommand', 10080, '2024-03-04 00:00:00', NULL)"#,
    )
    .await;
    let repo = ScheduledTaskRepository::new(db.pool());
    let rss = repo
        .get_definition("NzbDrone.Core.Indexers.RssSyncCommand")
        .await
        .unwrap();
    assert_eq!(rss.interval, 15);
    assert_eq!(
        rss.last_execution,
        utc_nanos(2024, 3, 10, 8, 15, 2, 451_234_500)
    );
    assert_eq!(
        rss.last_start_time,
        Some(utc(2024, 3, 10, 8, 15, 0) + TimeDelta::microseconds(1200))
    );
    let backup = repo
        .get_definition("NzbDrone.Core.Backup.BackupCommand")
        .await
        .unwrap();
    assert_eq!(backup.last_execution, utc(2024, 3, 4, 0, 0, 0));
    assert_eq!(backup.last_start_time, None);
}
