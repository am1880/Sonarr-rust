//! `History`, `Blocklist`, `DownloadHistory`, `PendingReleases`,
//! `SceneMappings` and extra-file repositories (`HistoryRepositoryFixture`,
//! `BlocklistRepositoryFixture`, …).

mod repo_media_support;

use chrono::Duration;
use repo_media_support::*;
use serde_json::json;
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::media::{
    BlocklistFilter, BlocklistRepository, BlocklistRow, DownloadHistoryRepository,
    DownloadHistoryRow, EpisodeRepository, ExtraFileRepository, ExtraFileRow, HistoryFilter,
    HistoryRepository, HistoryRow, MetadataFileRepository, MetadataFileRow, PagingSpec,
    PendingReleaseRepository, PendingReleaseRow, QualityModel, SceneMappingRepository,
    SceneMappingRow, SeriesRepository, SortDirection, StringDictionary, SubtitleFileRepository,
    SubtitleFileRow,
};

const DVD: i32 = 2;
const BLURAY1080P: i32 = 7;
const BLURAY720P: i32 = 6;

fn history(series_id: i32, episode_id: i32, event_type: i32, quality: i32) -> HistoryRow {
    HistoryRow {
        episode_id,
        series_id,
        source_title: format!("Series.S01E{episode_id:02}"),
        date: utc(2024, 1, 1, 0, 0, 0),
        quality: Json(QualityModel::new(quality)),
        event_type,
        languages: Json(vec![1]),
        ..HistoryRow::default()
    }
}

// ---- HistoryRepositoryFixture ---------------------------------------------

#[tokio::test]
async fn should_read_write_dictionary() {
    let db = db().await;
    let repo = HistoryRepository::new(db.pool());
    let mut h = history(1, 1, 1, 0);
    h.data.0.insert("key1".into(), Some("value1".into()));
    h.data.0.insert("key2".into(), Some("value2".into()));
    h.data.0.insert("nothing".into(), None);
    h.download_id = Some("abc".into());
    h.id = repo.insert(&h).await.unwrap();
    let stored = repo.get(h.id).await.unwrap();
    assert_eq!(stored.data.0.len(), 3);
    assert_eq!(stored, h);
}

#[tokio::test]
async fn should_get_download_history() {
    let db = db().await;
    let repo = HistoryRepository::new(db.pool());
    repo.insert_many(&[
        history(12, 1, 1, BLURAY1080P),
        history(12, 1, 1, DVD),
        history(12, 1, 5, BLURAY1080P), // EpisodeFileDeleted: not a download event
        history(13, 1, 1, BLURAY1080P),
    ])
    .await
    .unwrap();
    let found = repo
        .find_download_history(12, &QualityModel::new(BLURAY1080P))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn should_delete_history_items_by_series_id() {
    let db = db().await;
    let repo = HistoryRepository::new(db.pool());
    let items: Vec<_> = (0..5)
        .map(|i| history(if i == 0 { 8 } else { 7 }, i, 1, BLURAY1080P))
        .collect();
    repo.insert_many(&items).await.unwrap();
    repo.delete_for_series(&[7]).await.unwrap();
    let rest = repo.all().await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].series_id, 8);
}

#[tokio::test]
async fn history_lookups_most_recent_and_since() {
    let db = db().await;
    let pool = db.pool();
    let series_id = SeriesRepository::new(pool)
        .insert(&series(1, "S"))
        .await
        .unwrap();
    let episodes = EpisodeRepository::new(pool);
    let e1 = episodes.insert(&episode(series_id, 1, 1)).await.unwrap();
    let e2 = episodes.insert(&episode(series_id, 2, 1)).await.unwrap();

    let repo = HistoryRepository::new(pool);
    let at = |episode_id, days: i64, event, dl: &str| {
        let mut h = history(series_id, episode_id, event, DVD);
        h.date = utc(2024, 1, 1, 0, 0, 0) + Duration::days(days);
        h.download_id = Some(dl.to_owned());
        h
    };
    repo.insert_many(&[
        at(e1, 1, 1, "dl1"),
        at(e1, 3, 3, "dl1"),
        at(e1, 2, 4, "dl2"),
        at(e2, 5, 1, "dl3"),
        at(999, 6, 1, "dl4"), // orphan episode
    ])
    .await
    .unwrap();

    let recent = repo.most_recent_for_episode(e1).await.unwrap().unwrap();
    assert_eq!(recent.event_type, 3);
    assert!(repo.most_recent_for_episode(12345).await.unwrap().is_none());
    let by_episode = repo.find_by_episode_id(e1).await.unwrap();
    assert_eq!(
        by_episode.iter().map(|h| h.event_type).collect::<Vec<_>>(),
        [3, 4, 1]
    );
    assert_eq!(repo.find_by_download_id("dl1").await.unwrap().len(), 2);
    assert_eq!(
        repo.most_recent_for_download_id("dl1")
            .await
            .unwrap()
            .unwrap()
            .event_type,
        3
    );

    let by_series = repo.get_by_series(series_id, None).await.unwrap();
    assert_eq!(by_series.len(), 4, "orphan history excluded by the joins");
    assert_eq!(by_series[0].history.episode_id, e2);
    assert_eq!(
        repo.get_by_series(series_id, Some(1)).await.unwrap().len(),
        2
    );

    let season = repo.get_by_season(series_id, 1, None).await.unwrap();
    assert_eq!(season.len(), 3);
    assert!(season.iter().all(|h| h.episode.season_number == 1));
    assert_eq!(
        repo.get_by_season(series_id, 1, Some(4))
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(repo.get_by_episode(e2, None).await.unwrap().len(), 1);

    let since = repo.since(utc(2024, 1, 3, 0, 0, 0), None).await.unwrap();
    assert_eq!(since.len(), 3);
    assert!(since
        .windows(2)
        .all(|w| w[0].history.date <= w[1].history.date));
    assert_eq!(since[0].series.id, series_id);
    assert_eq!(
        repo.since(utc(2024, 1, 3, 0, 0, 0), Some(1))
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn history_paging_with_filters() {
    let db = db().await;
    let pool = db.pool();
    let s1 = SeriesRepository::new(pool)
        .insert(&series(1, "A"))
        .await
        .unwrap();
    let s2 = SeriesRepository::new(pool)
        .insert(&series(2, "B"))
        .await
        .unwrap();
    let episodes = EpisodeRepository::new(pool);
    let e1 = episodes.insert(&episode(s1, 1, 1)).await.unwrap();
    let e2 = episodes.insert(&episode(s2, 1, 1)).await.unwrap();
    let repo = HistoryRepository::new(pool);
    let mut rows = Vec::new();
    for i in 0..6 {
        let (s, e) = if i < 4 { (s1, e1) } else { (s2, e2) };
        let mut h = history(
            s,
            e,
            if i % 2 == 0 { 1 } else { 3 },
            if i < 3 { DVD } else { BLURAY720P },
        );
        h.date = utc(2024, 1, 1, 0, 0, 0) + Duration::hours(i64::from(i));
        h.download_id = Some(format!("dl{}", i / 2));
        h.languages = Json(match i {
            0 => vec![2],
            1 => vec![1, 2],
            2 => vec![2, 1],
            _ => vec![1],
        });
        rows.push(h);
    }
    repo.insert_many(&rows).await.unwrap();

    let spec = PagingSpec::new(1, 4, "date", SortDirection::Descending);
    let page = repo
        .get_paged_filtered(&spec, &HistoryFilter::default())
        .await
        .unwrap();
    assert_eq!(page.total_records, 6);
    assert_eq!(page.records.len(), 4);
    assert_eq!(page.sort_key, "History.Date");
    assert_eq!(page.records[0].history.date, rows[5].date);
    assert_eq!(page.records[0].series.id, s2);
    assert_eq!(page.records[0].episode.id, e2);

    let count = |f: HistoryFilter| {
        let repo = repo.clone();
        let spec = spec.clone();
        async move {
            repo.get_paged_filtered(&spec, &f)
                .await
                .unwrap()
                .total_records
        }
    };
    assert_eq!(
        count(HistoryFilter {
            event_types: vec![3],
            ..Default::default()
        })
        .await,
        3
    );
    assert_eq!(
        count(HistoryFilter {
            episode_id: Some(e2),
            ..Default::default()
        })
        .await,
        2
    );
    assert_eq!(
        count(HistoryFilter {
            download_id: Some("dl1".into()),
            ..Default::default()
        })
        .await,
        2
    );
    assert_eq!(
        count(HistoryFilter {
            series_ids: vec![s1],
            ..Default::default()
        })
        .await,
        4
    );
    assert_eq!(
        count(HistoryFilter {
            qualities: vec![DVD],
            ..Default::default()
        })
        .await,
        3
    );
    // language 2 occurs alone, first of two and last of two
    assert_eq!(
        count(HistoryFilter {
            languages: vec![2],
            ..Default::default()
        })
        .await,
        3
    );
    assert_eq!(
        count(HistoryFilter {
            languages: vec![1],
            ..Default::default()
        })
        .await,
        5
    );
    assert_eq!(
        count(HistoryFilter {
            event_types: vec![1],
            series_ids: vec![s1],
            qualities: vec![DVD],
            ..Default::default()
        })
        .await,
        2
    );

    let spec = PagingSpec::new(1, 10, "series.title", SortDirection::Descending);
    let page = repo
        .get_paged_filtered(&spec, &HistoryFilter::default())
        .await
        .unwrap();
    assert_eq!(page.records[0].series.title, "B");

    let spec = PagingSpec::new(1, 10, "quality", SortDirection::Ascending);
    let page = repo
        .get_paged_filtered(&spec, &HistoryFilter::default())
        .await
        .unwrap();
    assert_eq!(page.total_records, 6);
}

// ---- BlocklistRepositoryFixture -------------------------------------------

fn blocklist(series_id: i32) -> BlocklistRow {
    BlocklistRow {
        series_id,
        episode_ids: Json(vec![1]),
        source_title: "series.title.s01e01".into(),
        quality: Json(QualityModel::new(BLURAY720P)),
        date: utc(2024, 4, 1, 10, 0, 0),
        languages: Json(vec![1]),
        ..BlocklistRow::default()
    }
}

#[tokio::test]
async fn blocklist_round_trip_and_episode_ids() {
    let db = db().await;
    let repo = BlocklistRepository::new(db.pool());
    let mut b = blocklist(12345);
    b.published_date = Some(utc(2024, 3, 31, 0, 0, 0));
    b.size = Some(1_234_567_890);
    b.protocol = 2;
    b.indexer = Some("Indexer".into());
    b.message = Some("failed".into());
    b.torrent_info_hash = Some("ABCDEF0123".into());
    b.indexer_flags = 1 | 16;
    b.release_type = 1;
    b.source = Some("DownloadClient".into());
    b.id = repo.insert(&b).await.unwrap();
    let all = repo.all().await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0], b);
    assert_eq!(all[0].episode_ids.0, [1]);
}

#[tokio::test]
async fn should_check_for_blocklisted_title_case_insensitive() {
    let db = db().await;
    let repo = BlocklistRepository::new(db.pool());
    let mut b = blocklist(12345);
    b.torrent_info_hash = Some("abcdef".into());
    repo.insert(&b).await.unwrap();
    assert_eq!(
        repo.blocklisted_by_title(12345, "SERIES.TITLE.S01E01")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        repo.blocklisted_by_title(12345, "title")
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(repo
        .blocklisted_by_title(1, "title")
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        repo.blocklisted_by_torrent_info_hash(12345, "ABCDEF")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(repo.blocklisted_by_series(12345).await.unwrap().len(), 1);
}

#[tokio::test]
async fn should_delete_blocklists_by_series_id() {
    let db = db().await;
    let repo = BlocklistRepository::new(db.pool());
    let items: Vec<_> = (0..5)
        .map(|i| blocklist(if i == 0 { 8 } else { 7 }))
        .collect();
    repo.insert_many(&items).await.unwrap();
    repo.delete_for_series(&[7]).await.unwrap();
    let rest = repo.all().await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].series_id, 8);
}

#[tokio::test]
async fn blocklist_paging() {
    let db = db().await;
    let pool = db.pool();
    let s1 = SeriesRepository::new(pool)
        .insert(&series(1, "A"))
        .await
        .unwrap();
    let s2 = SeriesRepository::new(pool)
        .insert(&series(2, "B"))
        .await
        .unwrap();
    let repo = BlocklistRepository::new(pool);
    let mut rows = vec![blocklist(s1), blocklist(s1), blocklist(s2), blocklist(999)];
    rows[0].protocol = 1;
    rows[1].protocol = 2;
    rows[2].protocol = 2;
    repo.insert_many(&rows).await.unwrap();

    let spec = PagingSpec::new(1, 10, "date", SortDirection::Descending);
    let page = repo
        .get_paged_filtered(&spec, &BlocklistFilter::default())
        .await
        .unwrap();
    assert_eq!(page.total_records, 3, "orphans excluded by the series join");
    let page = repo
        .get_paged_filtered(
            &spec,
            &BlocklistFilter {
                series_ids: vec![s1],
                protocols: vec![2],
            },
        )
        .await
        .unwrap();
    assert_eq!(page.total_records, 1);
    assert_eq!(page.records[0].series.id, s1);
    let spec = PagingSpec::new(1, 10, "quality", SortDirection::Descending);
    assert_eq!(
        repo.get_paged_filtered(&spec, &BlocklistFilter::default())
            .await
            .unwrap()
            .records
            .len(),
        3
    );
}

// ---- DownloadHistory / PendingReleases ------------------------------------

#[tokio::test]
async fn download_history() {
    let db = db().await;
    let repo = DownloadHistoryRepository::new(db.pool());
    let mk = |series_id, dl: &str, hours| {
        let mut data = StringDictionary::new();
        data.insert("indexer".into(), Some("Nyaa".into()));
        DownloadHistoryRow {
            event_type: 1,
            series_id,
            download_id: dl.to_owned(),
            source_title: "Title".into(),
            date: utc(2024, 1, 1, 0, 0, 0) + Duration::hours(hours),
            protocol: 2,
            indexer_id: 3,
            download_client_id: 4,
            release: Some(json!({"title": "Title", "size": 100})),
            data: Json(data),
            ..DownloadHistoryRow::default()
        }
    };
    let ids = repo
        .insert_many(&[mk(1, "a", 1), mk(1, "a", 5), mk(2, "b", 2)])
        .await
        .unwrap();
    let mut expected = mk(1, "a", 1);
    expected.id = ids[0];
    assert_eq!(repo.get(ids[0]).await.unwrap(), expected);
    let found = repo.find_by_download_id("a").await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id, ids[1], "newest first");
    repo.delete_by_series_ids(&[1]).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
}

#[tokio::test]
async fn pending_releases() {
    let db = db().await;
    let pool = db.pool();
    let s = SeriesRepository::new(pool)
        .insert(&series(1, "S"))
        .await
        .unwrap();
    let repo = PendingReleaseRepository::new(pool);
    let mk = |series_id, reason| PendingReleaseRow {
        series_id,
        title: "Series.S01E01".into(),
        added: utc(2024, 1, 1, 0, 0, 0),
        parsed_episode_info: json!({"seriesTitle": "Series", "quality": {"quality": 4}}),
        release: json!({"title": "Series.S01E01", "downloadProtocol": "torrent"}),
        reason,
        additional_info: Some(json!({"seriesMatchType": "id", "releaseSource": "rss"})),
        ..PendingReleaseRow::default()
    };
    let ids = repo
        .insert_many(&[mk(s, 0), mk(s, 2), mk(999, 0)])
        .await
        .unwrap();
    let mut expected = mk(s, 0);
    expected.id = ids[0];
    assert_eq!(repo.get(ids[0]).await.unwrap(), expected);
    assert_eq!(repo.all_by_series_id(s).await.unwrap().len(), 2);
    let without = repo.without_fallback().await.unwrap();
    assert_eq!(without.len(), 1);
    assert_eq!(without[0].id, ids[0]);
    repo.delete_by_series_ids(&[s]).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
}

// ---- SceneMappings ---------------------------------------------------------

#[tokio::test]
async fn scene_mappings() {
    let db = db().await;
    let repo = SceneMappingRepository::new(db.pool());
    let mk = |tvdb_id, t: &str| SceneMappingRow {
        tvdb_id,
        season_number: Some(-1),
        search_term: "Show".into(),
        parse_term: "show".into(),
        title: Some("Show".into()),
        mapping_type: Some(t.to_owned()),
        scene_season_number: None,
        filter_regex: None,
        scene_origin: Some("tvdb".into()),
        search_mode: Some(1),
        comment: Some("c".into()),
        mapping_id: Some("1".into()),
        ..SceneMappingRow::default()
    };
    let ids = repo
        .insert_many(&[
            mk(1, "ServicesProvider"),
            mk(1, "XemService"),
            mk(2, "XemService"),
        ])
        .await
        .unwrap();
    let mut expected = mk(1, "ServicesProvider");
    expected.id = ids[0];
    assert_eq!(repo.get(ids[0]).await.unwrap(), expected);
    assert_eq!(repo.find_by_tvdb_id(1).await.unwrap().len(), 2);
    assert_eq!(repo.get_all_by_type("XemService").await.unwrap().len(), 2);
    assert_eq!(repo.delete_by_type("XemService").await.unwrap(), 2);
    assert_eq!(repo.count().await.unwrap(), 1);
}

// ---- Extra files ------------------------------------------------------------

#[tokio::test]
async fn extra_subtitle_and_metadata_files() {
    let db = db().await;
    let pool = db.pool();
    let extras = ExtraFileRepository::new(pool);
    let mk = |series_id, season, file, path: &str| ExtraFileRow {
        series_id,
        season_number: season,
        episode_file_id: file,
        relative_path: path.to_owned(),
        extension: ".nfo".into(),
        added: utc(2024, 1, 1, 0, 0, 0),
        last_updated: utc(2024, 1, 2, 0, 0, 0),
        ..ExtraFileRow::default()
    };
    let ids = extras
        .insert_many(&[
            mk(1, 1, 10, "S01/a.nfo"),
            mk(1, 1, 11, "S01/b.nfo"),
            mk(1, 2, 12, "S02/c.nfo"),
            mk(2, 1, 13, "d.nfo"),
        ])
        .await
        .unwrap();
    let mut expected = mk(1, 1, 10, "S01/a.nfo");
    expected.id = ids[0];
    assert_eq!(extras.get(ids[0]).await.unwrap(), expected);
    assert_eq!(extras.get_files_by_series(1).await.unwrap().len(), 3);
    assert_eq!(extras.get_files_by_season(1, 1).await.unwrap().len(), 2);
    assert_eq!(extras.get_files_by_episode_file(12).await.unwrap().len(), 1);
    assert_eq!(
        extras
            .find_by_path(1, "S02/c.nfo")
            .await
            .unwrap()
            .unwrap()
            .id,
        ids[2]
    );
    assert!(extras.find_by_path(2, "S02/c.nfo").await.unwrap().is_none());
    extras.delete_for_episode_file(10).await.unwrap();
    extras.delete_for_season(1, 2).await.unwrap();
    assert_eq!(extras.count().await.unwrap(), 2);
    extras.delete_for_series(&[1, 2]).await.unwrap();
    assert_eq!(extras.count().await.unwrap(), 0);

    let subs = SubtitleFileRepository::new(pool);
    let sub = SubtitleFileRow {
        series_id: 1,
        season_number: 1,
        episode_file_id: 10,
        relative_path: "S01/a.en.forced.srt".into(),
        extension: ".srt".into(),
        added: utc(2024, 1, 1, 0, 0, 0),
        last_updated: utc(2024, 1, 1, 0, 0, 0),
        language: 1,
        language_tags: StringList(vec!["forced".into()]),
        title: Some("Signs".into()),
        copy: 1,
        ..SubtitleFileRow::default()
    };
    let id = subs.insert(&sub).await.unwrap();
    assert_eq!(subs.get(id).await.unwrap(), SubtitleFileRow { id, ..sub });
    assert_eq!(subs.get_files_by_episode_file(10).await.unwrap().len(), 1);
    subs.delete_for_series(&[1]).await.unwrap();
    assert!(!subs.has_items().await.unwrap());

    let meta = MetadataFileRepository::new(pool);
    let series_nfo = MetadataFileRow {
        series_id: 1,
        consumer: "XbmcMetadata".into(),
        metadata_type: 1,
        relative_path: "tvshow.nfo".into(),
        last_updated: utc(2024, 1, 1, 0, 0, 0),
        season_number: None,
        episode_file_id: None,
        hash: Some("abc".into()),
        added: utc(2024, 1, 1, 0, 0, 0),
        extension: ".nfo".into(),
        ..MetadataFileRow::default()
    };
    let id = meta.insert(&series_nfo).await.unwrap();
    assert_eq!(
        meta.find_by_path(1, "tvshow.nfo").await.unwrap(),
        Some(MetadataFileRow { id, ..series_nfo })
    );
    assert!(meta.get_files_by_season(1, 1).await.unwrap().is_empty());
}
