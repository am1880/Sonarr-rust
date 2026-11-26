//! Generic CRUD (`BasicRepositoryFixture`, `PagingSpec`) and the `Series` /
//! `SeriesTranslations` repositories (`SeriesRepositoryFixture`).

mod repo_media_support;

use std::collections::BTreeSet;

use repo_media_support::*;
use sonarr_db::encoding::Json;
use sonarr_db::repositories::media::{
    delete_series_cascade, BlocklistRepository, BlocklistRow, EpisodeFileRepository,
    EpisodeRepository, HistoryRepository, HistoryRow, PagingSpec, SeriesRepository,
    SeriesTranslationRepository, SeriesTranslationRow, SortDirection,
};
use sonarr_db::DbError;

// ---- BasicRepositoryFixture (on Series) ----------------------------------

#[tokio::test]
async fn insert_assigns_id_and_round_trips() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let mut s = series(1, "The Crown");
    s.last_info_sync = Some(utc(2024, 5, 6, 7, 8, 9));
    s.tags = Json(BTreeSet::from([3, 1]));
    s.mal_ids = Json(BTreeSet::from([42]));
    s.seasons = Some(serde_json::json!([{"seasonNumber": 1, "monitored": true, "images": []}]));
    let id = repo.insert(&s).await.unwrap();
    assert!(id > 0);
    s.id = id;
    assert_eq!(repo.get(id).await.unwrap(), s);
}

#[tokio::test]
async fn insert_many_and_count() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let ids = repo
        .insert_many(&[series(1, "A"), series(2, "B"), series(3, "C")])
        .await
        .unwrap();
    assert_eq!(ids.len(), 3);
    assert_eq!(repo.count().await.unwrap(), 3);
    assert!(repo.has_items().await.unwrap());
}

#[tokio::test]
async fn insert_should_reject_existing_id() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let mut s = series(1, "A");
    s.id = 5;
    assert!(repo.insert(&s).await.is_err());
    assert!(repo.insert_many(&[s]).await.is_err());
    assert_eq!(repo.count().await.unwrap(), 0);
}

#[tokio::test]
async fn update_upsert_and_set_fields() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let mut s = series(1, "A");
    s.id = repo.upsert(&s).await.unwrap();

    s.title = "Changed".into();
    s.monitored = false;
    assert_eq!(repo.upsert(&s).await.unwrap(), s.id);
    assert_eq!(repo.get(s.id).await.unwrap(), s);

    let mut partial = s.clone();
    partial.title = "Only title".into();
    partial.path = "/not/written".into();
    repo.set_fields(&partial, &["Title"]).await.unwrap();
    let stored = repo.get(s.id).await.unwrap();
    assert_eq!(stored.title, "Only title");
    assert_eq!(stored.path, s.path);

    assert!(repo.set_fields(&series(2, "x"), &["Title"]).await.is_err());
    assert!(repo.set_fields(&stored, &["NoSuchColumn"]).await.is_err());
    assert!(repo.update(&series(3, "y")).await.is_err());
}

#[tokio::test]
async fn update_many_and_set_fields_many() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    repo.insert_many(&[series(1, "A"), series(2, "B")])
        .await
        .unwrap();
    let mut all = repo.all().await.unwrap();
    for s in &mut all {
        s.monitored = false;
        s.network = Some("HBO".into());
    }
    repo.set_fields_many(&all, &["Monitored"]).await.unwrap();
    let stored = repo.all().await.unwrap();
    assert!(stored.iter().all(|s| !s.monitored && s.network.is_none()));

    repo.update_many(&all).await.unwrap();
    assert_eq!(repo.all().await.unwrap(), all);

    let mut with_new = all.clone();
    with_new.push(series(9, "New"));
    assert!(repo.update_many(&with_new).await.is_err());
}

#[tokio::test]
async fn delete_and_delete_many_and_purge() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let ids = repo
        .insert_many(&[
            series(1, "A"),
            series(2, "B"),
            series(3, "C"),
            series(4, "D"),
        ])
        .await
        .unwrap();
    repo.delete(ids[0]).await.unwrap();
    assert!(repo.find(ids[0]).await.unwrap().is_none());
    repo.delete_many(&ids[1..3]).await.unwrap();
    repo.delete_many(&[]).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
    repo.purge(true).await.unwrap();
    assert!(!repo.has_items().await.unwrap());
    assert!(repo.all().await.unwrap().is_empty());
}

#[tokio::test]
async fn get_and_get_many_errors() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    assert!(matches!(
        repo.get(12).await,
        Err(DbError::NotFound { id: 12, .. })
    ));
    assert!(repo.get_many(&[]).await.unwrap().is_empty());
    let ids = repo
        .insert_many(&[series(1, "A"), series(2, "B")])
        .await
        .unwrap();
    assert_eq!(repo.get_many(&ids).await.unwrap().len(), 2);
    assert!(repo.get_many(&[ids[0], 999]).await.is_err());
    assert_eq!(repo.find_many(&[ids[0], 999]).await.unwrap().len(), 1);
}

#[tokio::test]
async fn single_or_default() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    assert!(repo.single_or_default().await.unwrap().is_none());
    repo.insert(&series(1, "A")).await.unwrap();
    assert!(repo.single_or_default().await.unwrap().is_some());
    repo.insert(&series(2, "B")).await.unwrap();
    assert!(repo.single_or_default().await.is_err());
}

#[tokio::test]
async fn get_paged_should_work() {
    // BasicRepositoryFixture.get_paged_should_work(_with_null_sort_key): 5 rows, page size 2.
    for (page, count) in [(1, 2), (2, 2), (3, 1)] {
        let db = db().await;
        let repo = SeriesRepository::new(db.pool());
        let rows: Vec<_> = (1..=5).map(|i| series(i, &format!("S{i}"))).collect();
        repo.insert_many(&rows).await.unwrap();

        let spec = PagingSpec::new(page, 2, "Id", SortDirection::Descending);
        let result = repo.get_paged(&spec).await.unwrap();
        assert_eq!(result.records.len(), count);
        assert_eq!(result.total_records, 5);
        assert_eq!(result.sort_key, "Series.Id");

        let spec = PagingSpec {
            page,
            page_size: 2,
            sort_key: None,
            sort_direction: SortDirection::Default,
        };
        let result = repo.get_paged(&spec).await.unwrap();
        assert_eq!(result.records.len(), count);
        assert_eq!(result.sort_key, "Series.Id");
    }
}

#[tokio::test]
async fn paging_sort_key_is_case_insensitive_and_validated() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    repo.insert_many(&[series(1, "Bravo"), series(2, "Alpha"), series(3, "Charlie")])
        .await
        .unwrap();
    let spec = PagingSpec::new(1, 10, "series.sortTitle", SortDirection::Ascending);
    let page = repo.get_paged(&spec).await.unwrap();
    assert_eq!(page.sort_key, "Series.SortTitle");
    let titles: Vec<_> = page.records.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Alpha", "Bravo", "Charlie"]);

    for bad in ["Title\" ; DROP TABLE x", "nope", "Episodes.Title", "a.b.c"] {
        let spec = PagingSpec::new(1, 10, bad, SortDirection::Ascending);
        assert!(repo.get_paged(&spec).await.is_err(), "{bad}");
    }
    // page 0 behaves as page 1
    let spec = PagingSpec::new(0, 2, "title", SortDirection::Descending);
    let page = repo.get_paged(&spec).await.unwrap();
    assert_eq!(page.records[0].title, "Charlie");
}

// ---- SeriesRepositoryFixture ---------------------------------------------

async fn given_crown_series(repo: &SeriesRepository) {
    let mut a = series(1, "Crown");
    a.clean_title = "crown".into();
    let mut b = series(2, "Crown Extra Long");
    b.clean_title = "crownextralong".into();
    repo.insert_many(&[a, b]).await.unwrap();
}

#[tokio::test]
async fn should_find_no_inexact_matches() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    given_crown_series(&repo).await;
    for t in ["crow", "rownc"] {
        assert!(
            repo.find_by_title_inexact(t).await.unwrap().is_empty(),
            "{t}"
        );
    }
}

#[tokio::test]
async fn should_find_one_inexact_match() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    given_crown_series(&repo).await;
    for t in ["crowna", "acrown", "acrowna"] {
        let found = repo.find_by_title_inexact(t).await.unwrap();
        assert_eq!(found.len(), 1, "{t}");
        assert_eq!(found[0].clean_title, "crown");
    }
}

#[tokio::test]
async fn should_find_two_inexact_matches() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    given_crown_series(&repo).await;
    for t in [
        "crownextralong",
        "crownextralonga",
        "acrownextralong",
        "acrownextralonga",
    ] {
        let mut found: Vec<_> = repo
            .find_by_title_inexact(t)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.clean_title)
            .collect();
        found.sort();
        assert_eq!(found, ["crown", "crownextralong"], "{t}");
    }
}

#[tokio::test]
async fn should_find_all_series_with_an_ambiguous_title() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let mut a = series(1, "Breaking Bad");
    let mut b = series(2, "Breaking Bad");
    a.year = 2008;
    b.year = 2008;
    repo.insert_many(&[a, b]).await.unwrap();
    assert_eq!(
        repo.find_all_by_title("breakingbad").await.unwrap().len(),
        2
    );
    assert_eq!(
        repo.find_all_by_title("BreakingBad").await.unwrap().len(),
        2
    );
    assert_eq!(
        repo.find_all_by_title_and_year("breakingbad", 2008)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(repo
        .find_all_by_title_and_year("breakingbad", 2009)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn find_all_by_title_prefers_clean_title_matches() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let a = series(1, "Shogun");
    let mut b = series(2, "Other");
    b.clean_original_title = Some("shogun".into());
    repo.insert_many(&[a, b]).await.unwrap();
    let found = repo.find_all_by_title("shogun").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].tvdb_id, 1);
}

#[tokio::test]
async fn series_lookups() {
    let db = db().await;
    let repo = SeriesRepository::new(db.pool());
    let mut a = series(100, "Alpha Show");
    a.imdb_id = Some("tt001".into());
    a.tv_rage_id = 7;
    a.tv_maze_id = 8;
    a.tmdb_id = 9;
    a.status = 1;
    a.tags = Json(BTreeSet::from([1, 2]));
    a.quality_profile_id = 4;
    let b = series(200, "Beta Show");
    let ids = repo.insert_many(&[a, b]).await.unwrap();

    assert_eq!(repo.find_by_tvdb_id(100).await.unwrap().unwrap().id, ids[0]);
    assert!(repo.find_by_tvdb_id(5).await.unwrap().is_none());
    assert_eq!(repo.find_by_tv_rage_id(7).await.unwrap().len(), 1);
    assert_eq!(repo.find_by_tv_maze_id(8).await.unwrap().len(), 1);
    assert_eq!(repo.find_by_tmdb_id(9).await.unwrap().len(), 1);
    assert_eq!(repo.find_by_imdb_id("tt001").await.unwrap().len(), 1);
    assert_eq!(
        repo.find_by_title_slug("beta-show")
            .await
            .unwrap()
            .unwrap()
            .id,
        ids[1]
    );
    assert_eq!(repo.find_by_clean_title("betashow").await.unwrap().len(), 1);
    assert_eq!(
        repo.find_by_path("/tv/Alpha Show")
            .await
            .unwrap()
            .unwrap()
            .id,
        ids[0]
    );
    assert!(repo.series_path_exists("/tv/Beta Show").await.unwrap());
    assert!(!repo.series_path_exists("/tv/beta show").await.unwrap());
    assert_eq!(repo.find_by_ids(&ids).await.unwrap().len(), 2);
    assert_eq!(repo.find_by_status(1).await.unwrap().len(), 1);

    let tvdb = repo.all_series_tvdb_ids().await.unwrap();
    assert_eq!(tvdb[&ids[0]], 100);
    let paths = repo.all_series_paths().await.unwrap();
    assert_eq!(paths[&ids[1]], "/tv/Beta Show");
    let tags = repo.all_series_tags().await.unwrap();
    assert_eq!(tags[&ids[0]], vec![1, 2]);
    assert!(tags[&ids[1]].is_empty());
    let profiles = repo.all_series_quality_profiles().await.unwrap();
    assert_eq!(profiles[&ids[0]], 4);
}

#[tokio::test]
async fn series_translations() {
    let db = db().await;
    let repo = SeriesTranslationRepository::new(db.pool());
    let t = |series_id, language| SeriesTranslationRow {
        series_id,
        title: Some("Titel".into()),
        clean_title: Some("titel".into()),
        overview: None,
        language,
        ..Default::default()
    };
    let ids = repo
        .insert_many(&[t(1, 4), t(1, 2), t(2, 4)])
        .await
        .unwrap();
    let mut got = repo.get(ids[0]).await.unwrap();
    assert_eq!(got.language, 4);
    got.overview = Some("Überblick".into());
    repo.update(&got).await.unwrap();
    assert_eq!(repo.get(ids[0]).await.unwrap(), got);

    assert_eq!(repo.get_translations(1).await.unwrap().len(), 2);
    assert_eq!(
        repo.get_translations_for_series(&[1, 2])
            .await
            .unwrap()
            .len(),
        3
    );
    repo.delete_translations(&[1]).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
}

#[tokio::test]
async fn delete_series_cascade_removes_children() {
    let db = db().await;
    let pool = db.pool();
    let series_repo = SeriesRepository::new(pool);
    let keep = series_repo.insert(&series(1, "Keep")).await.unwrap();
    let gone = series_repo.insert(&series(2, "Gone")).await.unwrap();

    let episodes = EpisodeRepository::new(pool);
    episodes
        .insert_many(&[
            episode(keep, 1, 1),
            episode(gone, 1, 1),
            episode(gone, 1, 2),
        ])
        .await
        .unwrap();
    let files = EpisodeFileRepository::new(pool);
    files
        .insert_many(&[episode_file(keep, 1, 1, "a"), episode_file(gone, 1, 1, "b")])
        .await
        .unwrap();
    let history = HistoryRepository::new(pool);
    history
        .insert(&HistoryRow {
            series_id: gone,
            episode_id: 2,
            source_title: "x".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let blocklist = BlocklistRepository::new(pool);
    blocklist
        .insert(&BlocklistRow {
            series_id: gone,
            source_title: "x".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    delete_series_cascade(pool, &[gone]).await.unwrap();
    delete_series_cascade(pool, &[]).await.unwrap();

    assert_eq!(series_repo.all().await.unwrap().len(), 1);
    assert!(episodes
        .all()
        .await
        .unwrap()
        .iter()
        .all(|e| e.series_id == keep));
    assert_eq!(episodes.count().await.unwrap(), 1);
    assert_eq!(files.count().await.unwrap(), 1);
    assert_eq!(history.count().await.unwrap(), 0);
    assert_eq!(blocklist.count().await.unwrap(), 0);
}
