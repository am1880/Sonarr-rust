//! The bulk (single JSON value) read path of the media repositories must
//! decode rows exactly as the per-row decoder does, including the lenient
//! readings of upstream data, and keep the query's order.

mod repo_media_support;

use repo_media_support::*;
use sonarr_db::repositories::media::{EpisodeRepository, MediaRow, SeriesRepository};
use sqlx::SqlitePool;

/// Every row of `Episodes` through the classic per-row decoder.
async fn per_row_episodes(pool: &SqlitePool) -> Vec<sonarr_db::repositories::media::EpisodeRow> {
    let cols: Vec<String> = std::iter::once("Id")
        .chain(
            sonarr_db::repositories::media::EpisodeRow::COLUMNS
                .iter()
                .copied(),
        )
        .map(|c| format!("\"{c}\""))
        .collect();
    let sql = format!(
        "SELECT {} FROM \"Episodes\" ORDER BY \"Id\"",
        cols.join(", ")
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|r| sonarr_db::repositories::media::EpisodeRow::from_row(r).unwrap())
        .collect()
}

#[tokio::test]
async fn bulk_read_matches_per_row_decoding() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let mut e = episode(1, 1, 1);
    e.air_date_utc = Some(utc(2024, 3, 4, 1, 0, 0));
    e.ratings = Some(serde_json::json!({"votes": 12, "value": 8.5}));
    e.images = Some(serde_json::json!([{"coverType": "screenshot", "url": "a\"b\\c"}]));
    e.overview = Some("Line one\nline \"two\" \u{e9}".into());
    repo.insert(&e).await.unwrap();
    repo.insert(&episode(1, 1, 2)).await.unwrap();
    repo.insert(&episode(1, 2, 1)).await.unwrap();

    // Upstream-style oddities written behind the repository's back: text
    // booleans, blank and non-JSON documents, a number in a TEXT column, a
    // date in ISO form, NULL in a non-nullable integer column.
    sqlx::query(
        "INSERT INTO \"Episodes\" (\"SeriesId\", \"SeasonNumber\", \"EpisodeNumber\", \"Title\", \
         \"EpisodeFileId\", \"Monitored\", \"UnverifiedSceneNumbering\", \"Ratings\", \"Images\", \
         \"AirDateUtc\", \"TvdbId\", \"Runtime\", \"AirDate\") \
         VALUES (1, 3, 1, 42, NULL, 'true', 'False', '', '   ', '2024-05-06T07:08:09Z', 0, 0, '2024-05-06')",
    )
    .execute(db.pool())
    .await
    .unwrap();

    let expected = per_row_episodes(db.pool()).await;
    assert_eq!(expected.len(), 4);
    let bulk = repo.get_episodes(1).await.unwrap();
    let mut sorted = bulk.clone();
    sorted.sort_by_key(|r| r.id);
    assert_eq!(sorted, expected);

    let odd = &expected[3];
    assert!(odd.monitored);
    assert!(!odd.unverified_scene_numbering);
    assert_eq!(odd.title.as_deref(), Some("42"));
    assert_eq!(odd.episode_file_id, 0);
    assert_eq!(odd.ratings, None);
    assert_eq!(odd.images, None);
    assert_eq!(odd.air_date_utc, Some(utc(2024, 5, 6, 7, 8, 9)));
}

#[tokio::test]
async fn bulk_read_of_series_and_empty_results() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let mut inserted = Vec::new();
    for (tvdb, title) in [(3, "Gamma"), (1, "Alpha"), (2, "Beta")] {
        let mut s = series(tvdb, title);
        s.seasons = Some(serde_json::json!([{"seasonNumber": 1, "monitored": true}]));
        s.id = repo.insert(&s).await.unwrap();
        inserted.push(s);
    }
    let mut all = repo.all().await.unwrap();
    all.sort_by_key(|s| s.id);
    assert_eq!(all, inserted);
    assert!(repo.find_many(&[]).await.unwrap().is_empty());
    assert!(repo.find_many(&[999]).await.unwrap().is_empty());
    assert!(repo.find_by_path("/tv/none").await.unwrap().is_none());
    assert_eq!(
        repo.find_by_tvdb_id(1).await.unwrap().map(|s| s.title),
        Some("Alpha".to_owned())
    );
}
