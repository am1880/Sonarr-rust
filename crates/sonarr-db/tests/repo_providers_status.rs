//! Provider status tables and `ImportListItems`.

mod repo_providers_common;

use repo_providers_common::*;
use sonarr_db::repositories::providers::{
    DownloadClientStatusRepository, DownloadClientStatusRow, ImportListItemRepository,
    ImportListItemRow, ImportListStatusRepository, ImportListStatusRow, IndexerStatusRepository,
    IndexerStatusRow, NotificationStatusRepository, NotificationStatusRow,
};

/// `ReleaseInfo` as upstream's `EmbeddedDocumentConverter` stores it in
/// `IndexerStatus.LastRssSyncReleaseInfo`.
const RELEASE_INFO: &str = r#"{
  "guid": "https://api.nzbgeek.info/api?t=get\u0026id=abc",
  "title": "Series.Title.S01E05.1080p.WEB.h264-GROUP",
  "size": 1610612736,
  "downloadUrl": "https://api.nzbgeek.info/api?t=get\u0026id=abc\u0026apikey=(removed)",
  "infoUrl": "https://nzbgeek.info/geekseek.php?guid=abc",
  "indexerId": 1,
  "indexer": "NZBgeek",
  "indexerPriority": 25,
  "downloadProtocol": "usenet",
  "tvdbId": 0,
  "tvRageId": 0,
  "publishDate": "2024-05-01T12:00:00Z",
  "languages": [],
  "indexerFlags": "freeleech, scene"
}"#;

#[tokio::test]
async fn indexer_status_round_trip_and_provider_queries() {
    let db = main_db().await;
    let repo = IndexerStatusRepository::new(db.pool());
    let mut a = IndexerStatusRow {
        provider_id: 1,
        initial_failure: Some(utc(2024, 5, 1, 10, 0, 0)),
        most_recent_failure: Some(utc_nanos(2024, 5, 1, 11, 0, 0, 500_000_000)),
        escalation_level: 2,
        disabled_till: Some(utc(2024, 5, 1, 11, 15, 0)),
        last_rss_sync_release_info: Some(serde_json::from_str(RELEASE_INFO).unwrap()),
        ..IndexerStatusRow::default()
    };
    let mut b = IndexerStatusRow {
        provider_id: 2,
        ..IndexerStatusRow::default()
    };
    repo.insert(&mut a).await.unwrap();
    repo.insert(&mut b).await.unwrap();

    assert_eq!(repo.find_by_provider_id(1).await.unwrap(), Some(a.clone()));
    assert_eq!(repo.find_by_provider_id(2).await.unwrap(), Some(b.clone()));
    assert_eq!(repo.find_by_provider_id(3).await.unwrap(), None);

    assert_eq!(
        raw_text(&db, "IndexerStatus", "MostRecentFailure", a.id)
            .await
            .as_deref(),
        Some("2024-05-01 11:00:00.5Z")
    );
    assert_eq!(
        raw_text(&db, "IndexerStatus", "InitialFailure", b.id).await,
        None
    );
    assert_eq!(
        raw_text(&db, "IndexerStatus", "LastRssSyncReleaseInfo", b.id).await,
        None
    );
    // Our writer reproduces upstream's escaping; only key order differs
    // (serde_json::Value keeps keys sorted), which upstream ignores.
    let stored = raw_text(&db, "IndexerStatus", "LastRssSyncReleaseInfo", a.id)
        .await
        .unwrap();
    assert!(stored.contains(r#""guid": "https://api.nzbgeek.info/api?t=get\u0026id=abc","#));
    assert!(stored.contains("\n  \"indexerFlags\": \"freeleech, scene\",\n"));

    // upsert of an existing status
    a.escalation_level = 0;
    a.disabled_till = None;
    repo.upsert(&mut a).await.unwrap();
    assert_eq!(repo.find_by_provider_id(1).await.unwrap(), Some(a.clone()));

    repo.delete_by_provider_id(1).await.unwrap();
    assert_eq!(repo.find_by_provider_id(1).await.unwrap(), None);
    assert_eq!(repo.count().await.unwrap(), 1);
}

#[tokio::test]
async fn reads_upstream_indexer_status_row() {
    let db = main_db().await;
    let sql = format!(
        r#"INSERT INTO "IndexerStatus" ("ProviderId", "InitialFailure", "MostRecentFailure", "EscalationLevel",
            "DisabledTill", "LastRssSyncReleaseInfo")
           VALUES (4, '2024-05-01 10:00:00.1234567Z', '2024-05-01 10:05:00Z', 1, '2024-05-01 10:10:00Z', '{RELEASE_INFO}')"#
    );
    exec(&db, &sql).await;
    let row = IndexerStatusRepository::new(db.pool())
        .find_by_provider_id(4)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.initial_failure,
        Some(utc_nanos(2024, 5, 1, 10, 0, 0, 123_456_700))
    );
    assert_eq!(row.escalation_level, 1);
    let info = row.last_rss_sync_release_info.unwrap();
    assert_eq!(info["title"], "Series.Title.S01E05.1080p.WEB.h264-GROUP");
    assert_eq!(info["guid"], "https://api.nzbgeek.info/api?t=get&id=abc");
    assert_eq!(info["downloadProtocol"], "usenet");
}

#[tokio::test]
async fn provider_status_unique_index_rejects_second_row_for_provider() {
    let db = main_db().await;
    let repo = DownloadClientStatusRepository::new(db.pool());
    let mut a = DownloadClientStatusRow {
        provider_id: 1,
        escalation_level: 1,
        ..DownloadClientStatusRow::default()
    };
    repo.insert(&mut a).await.unwrap();
    let mut dup = DownloadClientStatusRow {
        provider_id: 1,
        ..DownloadClientStatusRow::default()
    };
    assert!(repo.insert(&mut dup).await.is_err());
}

#[tokio::test]
async fn download_client_and_notification_status_round_trip() {
    let db = main_db().await;
    let dc = DownloadClientStatusRepository::new(db.pool());
    let mut row = DownloadClientStatusRow {
        provider_id: 7,
        initial_failure: Some(utc(2024, 1, 1, 0, 0, 0)),
        most_recent_failure: Some(utc(2024, 1, 1, 0, 30, 0)),
        escalation_level: 3,
        disabled_till: Some(utc(2024, 1, 1, 1, 0, 0)),
        ..DownloadClientStatusRow::default()
    };
    dc.insert(&mut row).await.unwrap();
    assert_eq!(dc.find_by_provider_id(7).await.unwrap(), Some(row.clone()));
    dc.delete_by_provider_id(7).await.unwrap();
    assert!(!dc.has_items().await.unwrap());

    let notif = NotificationStatusRepository::new(db.pool());
    let mut row = NotificationStatusRow {
        provider_id: 9,
        escalation_level: 1,
        most_recent_failure: Some(utc(2024, 2, 2, 2, 2, 2)),
        ..NotificationStatusRow::default()
    };
    notif.insert(&mut row).await.unwrap();
    assert_eq!(notif.get(row.id).await.unwrap(), row);
    assert_eq!(
        raw_text(&db, "NotificationStatus", "MostRecentFailure", row.id)
            .await
            .as_deref(),
        Some("2024-02-02 02:02:02Z")
    );
}

#[tokio::test]
async fn import_list_status_round_trip() {
    let db = main_db().await;
    let repo = ImportListStatusRepository::new(db.pool());
    let mut row = ImportListStatusRow {
        provider_id: 3,
        escalation_level: 0,
        last_info_sync: Some(utc(2024, 4, 4, 4, 4, 4)),
        has_removed_item_since_last_clean: true,
        ..ImportListStatusRow::default()
    };
    repo.insert(&mut row).await.unwrap();
    assert_eq!(
        repo.find_by_provider_id(3).await.unwrap(),
        Some(row.clone())
    );
    assert_eq!(
        raw_int(
            &db,
            "ImportListStatus",
            "HasRemovedItemSinceLastClean",
            row.id
        )
        .await,
        Some(1)
    );
    row.has_removed_item_since_last_clean = false;
    repo.set_fields(&row, &["HasRemovedItemSinceLastClean"])
        .await
        .unwrap();
    assert!(
        !repo
            .find_by_provider_id(3)
            .await
            .unwrap()
            .unwrap()
            .has_removed_item_since_last_clean
    );
}

#[tokio::test]
async fn reads_upstream_import_list_status_row() {
    let db = main_db().await;
    exec(
        &db,
        r#"INSERT INTO "ImportListStatus" ("ProviderId", "EscalationLevel", "LastInfoSync", "HasRemovedItemSinceLastClean")
           VALUES (5, 0, '2024-04-04 04:04:04.0000001Z', 0)"#,
    )
    .await;
    let row = ImportListStatusRepository::new(db.pool())
        .find_by_provider_id(5)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.last_info_sync,
        Some(utc_nanos(2024, 4, 4, 4, 4, 4, 100))
    );
    assert!(!row.has_removed_item_since_last_clean);
    assert_eq!(row.initial_failure, None);
}

fn item(list: i32, tvdb: i32) -> ImportListItemRow {
    ImportListItemRow {
        import_list_id: list,
        title: format!("Series {tvdb}"),
        tvdb_id: tvdb,
        year: 2020,
        tmdb_id: tvdb + 1000,
        imdb_id: Some(format!("tt{tvdb:07}")),
        mal_id: 0,
        ani_list_id: 0,
        release_date: Some(utc(2020, 1, 1, 0, 0, 0)),
        ..ImportListItemRow::default()
    }
}

#[tokio::test]
async fn import_list_items_for_lists() {
    let db = main_db().await;
    let repo = ImportListItemRepository::new(db.pool());
    let mut rows = vec![item(1, 100), item(2, 200), item(1, 101), item(3, 300)];
    repo.insert_many(&mut rows).await.unwrap();

    let for_one = repo.get_all_for_lists(&[1]).await.unwrap();
    assert_eq!(for_one, vec![rows[0].clone(), rows[2].clone()]);
    let for_two = repo.get_all_for_lists(&[2, 3]).await.unwrap();
    assert_eq!(for_two, vec![rows[1].clone(), rows[3].clone()]);
    assert!(repo.get_all_for_lists(&[]).await.unwrap().is_empty());

    assert_eq!(repo.delete_for_lists(&[1]).await.unwrap(), 2);
    assert_eq!(repo.count().await.unwrap(), 2);
}

#[tokio::test]
async fn get_all_for_many_lists_chunks_the_in_clause() {
    let db = main_db().await;
    let repo = ImportListItemRepository::new(db.pool());
    let mut rows: Vec<_> = (1..=3).map(|i| item(i * 400, i)).collect();
    repo.insert_many(&mut rows).await.unwrap();
    let ids: Vec<i32> = (1..=1500).collect();
    let found = repo.get_all_for_lists(&ids).await.unwrap();
    assert_eq!(found, rows);
}

#[tokio::test]
async fn reads_upstream_import_list_item_rows() {
    let db = main_db().await;
    exec(
        &db,
        r#"INSERT INTO "ImportListItems" ("ImportListId", "Title", "TvdbId", "Year", "TmdbId", "ImdbId", "MalId", "AniListId", "ReleaseDate")
           VALUES (1, 'The Series', 81189, 2008, 1396, 'tt0903747', 0, 0, '2008-01-20 00:00:00Z'),
                  (1, 'No Date', 1, NULL, NULL, NULL, NULL, NULL, '0001-01-01 00:00:00Z')"#,
    )
    .await;
    let rows = ImportListItemRepository::new(db.pool())
        .all()
        .await
        .unwrap();
    assert_eq!(rows[0].tvdb_id, 81189);
    assert_eq!(rows[0].imdb_id.as_deref(), Some("tt0903747"));
    assert_eq!(rows[0].release_date, Some(utc(2008, 1, 20, 0, 0, 0)));
    assert_eq!(rows[1].year, 0);
    assert_eq!(rows[1].tmdb_id, 0);
    assert_eq!(rows[1].imdb_id, None);
    assert_eq!(rows[1].release_date, Some(utc(1, 1, 1, 0, 0, 0)));
}
