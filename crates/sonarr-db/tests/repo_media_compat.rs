//! Compatibility with rows as upstream Sonarr stores them: literal SQL in
//! upstream's formats read through the repositories, and rows written by the
//! repositories checked as raw stored text.

mod repo_media_support;

use std::collections::BTreeSet;

use chrono::Duration;
use repo_media_support::*;
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::media::{
    BlocklistRepository, CutoffUnmetFilter, DownloadHistoryRepository, EpisodeFileRepository,
    EpisodeRepository, ExtraFileRepository, HistoryFilter, HistoryRepository,
    MetadataFileRepository, PagingSpec, PendingReleaseRepository, QualitiesBelowCutoff,
    QualityModel, SceneMappingRepository, SeriesRepository, SeriesTranslationRepository,
    SortDirection, SubtitleFileRepository,
};

/// `QualityModel` exactly as upstream's `EmbeddedDocumentConverter` writes it.
const QUALITY_HDTV720: &str = "{\n  \"quality\": 4,\n  \"revision\": {\n    \"version\": 1,\n    \"real\": 0,\n    \"isRepack\": false\n  }\n}";

const UPSTREAM_SERIES: &str = r#"INSERT INTO "Series" ("Id", "TvdbId", "TvRageId", "ImdbId", "Title", "TitleSlug", "CleanTitle", "Status", "Overview", "AirTime", "Images", "Path", "Monitored", "SeasonFolder", "LastInfoSync", "LastDiskSync", "Runtime", "SeriesType", "Network", "UseSceneNumbering", "FirstAired", "NextAiring", "Year", "Seasons", "Actors", "Ratings", "Genres", "Certification", "SortTitle", "QualityProfileId", "Tags", "Added", "AddOptions", "TvMazeId", "OriginalLanguage", "LastAired", "MonitorNewItems", "TmdbId", "Language", "OriginalTitle", "CleanOriginalTitle", "SeasonType", "SeasonTypes", "MalIds", "AniListIds", "OriginalCountry", "PendingPath") VALUES (
 7, 81189, 18164, 'tt0903747', 'Breaking Bad', 'breaking-bad', 'breakingbad', 1, 'A chemistry teacher...', '21:00',
 '[
  {
    "coverType": "poster",
    "url": "/MediaCover/7/poster.jpg?lastWrite=638000000000000000",
    "remoteUrl": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg"
  }
]',
 '/tv/Breaking Bad', 1, 1, '2024-05-14 20:18:35.4568952Z', NULL, 47, 0, 'AMC', 0, '2008-01-20 02:00:00Z', NULL, 2008,
 '[
  {
    "seasonNumber": 0,
    "monitored": false,
    "images": []
  },
  {
    "seasonNumber": 1,
    "monitored": true,
    "images": []
  }
]',
 '[]', '{
  "votes": 31714,
  "value": 9.4
}', '[
  "Crime",
  "Drama"
]', 'TV-MA', 'breaking bad', 1, '[
  1,
  4
]', '2019-05-14 20:18:35Z', NULL, 169, 1, '2013-09-30 01:00:00Z', 0, 1396, NULL, 'Breaking Bad', 'breakingbad', 'official', '[]', '[]', '[
  321
]', 'us', NULL)"#;

#[tokio::test]
async fn reads_upstream_series_row() {
    let db = db().await;
    sqlx::query(UPSTREAM_SERIES)
        .execute(db.pool())
        .await
        .unwrap();
    let repo = SeriesRepository::new(db.pool());
    let s = repo.find_by_tvdb_id(81189).await.unwrap().unwrap();
    assert_eq!(s.id, 7);
    assert_eq!(s.title, "Breaking Bad");
    assert_eq!(s.status, 1);
    assert!(s.monitored && s.season_folder && !s.use_scene_numbering);
    assert_eq!(
        s.last_info_sync,
        Some(utc(2024, 5, 14, 20, 18, 35) + Duration::nanoseconds(456_895_200))
    );
    assert_eq!(s.first_aired, Some(utc(2008, 1, 20, 2, 0, 0)));
    assert_eq!(s.added, utc(2019, 5, 14, 20, 18, 35));
    assert_eq!(s.images[0]["coverType"], "poster");
    assert_eq!(s.seasons.as_ref().unwrap()[1]["seasonNumber"], 1);
    assert_eq!(s.ratings.as_ref().unwrap()["value"], 9.4);
    assert_eq!(s.genres, StringList(vec!["Crime".into(), "Drama".into()]));
    assert_eq!(s.tags, Json(BTreeSet::from([1, 4])));
    assert_eq!(s.ani_list_ids, Json(BTreeSet::from([321])));
    assert!(s.add_options.is_none());
    assert_eq!(s.language, 0, "NULL Language reads as Unknown");
    assert_eq!(s.original_language, 1);
    assert_eq!(s.tmdb_id, 1396);
    assert_eq!(s.title_slug.as_deref(), Some("breaking-bad"));

    // Writing it back through the repository keeps upstream's encodings.
    repo.update(&s).await.unwrap();
    let (sync, added, monitored, tags, genres, legacy): (String, String, i64, String, String, Option<String>) =
        sqlx::query_as(
            "SELECT \"LastInfoSync\", \"Added\", \"Monitored\", \"Tags\", \"Genres\", \"LastDiskSync\" FROM \"Series\" WHERE \"Id\" = 7",
        )
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(sync, "2024-05-14 20:18:35.4568952Z");
    assert_eq!(added, "2019-05-14 20:18:35Z");
    assert_eq!(monitored, 1);
    assert_eq!(tags, "[\n  1,\n  4\n]");
    assert_eq!(genres, "[\n  \"Crime\",\n  \"Drama\"\n]");
    assert_eq!(legacy, None, "legacy columns untouched");
}

#[tokio::test]
async fn reads_legacy_formats_and_nulls() {
    let db = db().await;
    let pool = db.pool();
    // Episode written by an older version: no offset, NULL Monitored / EpisodeFileId.
    sqlx::query(
        r#"INSERT INTO "Episodes" ("SeriesId", "SeasonNumber", "EpisodeNumber", "Title", "Overview", "EpisodeFileId", "AbsoluteEpisodeNumber", "SceneAbsoluteEpisodeNumber", "SceneSeasonNumber", "SceneEpisodeNumber", "Monitored", "AirDateUtc", "AirDate", "Ratings", "Images", "UnverifiedSceneNumbering", "LastSearchTime", "AiredAfterSeasonNumber", "AiredBeforeSeasonNumber", "AiredBeforeEpisodeNumber", "TvdbId", "Runtime", "FinaleType")
           VALUES (7, 1, 1, 'Pilot', NULL, NULL, 1, NULL, NULL, NULL, NULL, '2008-01-20T02:00:00', '2008-01-20', NULL, NULL, 0, '2014-05-01 10:00:00', NULL, NULL, NULL, 349232, 58, 'series')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let e = EpisodeRepository::new(pool)
        .get_episodes(7)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(e.episode_file_id, 0);
    assert!(!e.monitored);
    assert_eq!(e.air_date_utc, Some(utc(2008, 1, 20, 2, 0, 0)));
    assert_eq!(e.last_search_time, Some(utc(2014, 5, 1, 10, 0, 0)));
    assert_eq!(e.absolute_episode_number, Some(1));
    assert!(e.ratings.is_none());
    assert_eq!(e.finale_type.as_deref(), Some("series"));
}

#[tokio::test]
async fn reads_upstream_episode_file_history_and_blocklist() {
    let db = db().await;
    let pool = db.pool();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "EpisodeFiles" ("Id", "SeriesId", "Quality", "Size", "DateAdded", "SeasonNumber", "SceneName", "ReleaseGroup", "MediaInfo", "RelativePath", "OriginalFilePath", "Languages", "IndexerFlags", "ReleaseType", "ReleaseHash")
           VALUES (3, 7, '{QUALITY_HDTV720}', 1534523454, '2023-05-14 20:18:35.4568952Z', 1, 'Breaking.Bad.S01E01.720p.HDTV.x264-CTU', 'CTU', '{{
  "rawStreamData": "...",
  "schemaRevision": 12,
  "videoFormat": "h264",
  "audioLanguages": [
    "eng"
  ]
}}', 'Season 01/Breaking Bad - S01E01 - Pilot HDTV-720p.mkv', 'Breaking.Bad.S01E01.720p.HDTV.x264-CTU/b.mkv', '[
  1
]', 16, 1, NULL)"#
    )))
    .execute(pool)
    .await
    .unwrap();
    let f = EpisodeFileRepository::new(pool).get(3).await.unwrap();
    assert_eq!(f.quality.0, QualityModel::new(4));
    assert_eq!(f.languages.0, [1]);
    assert_eq!(f.media_info.as_ref().unwrap()["schemaRevision"], 12);
    assert_eq!(f.indexer_flags, 16);
    assert_eq!(f.release_type, 1);

    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "History" ("EpisodeId", "SeriesId", "SourceTitle", "Date", "Quality", "Data", "EventType", "DownloadId", "Languages")
           VALUES (1, 7, 'Breaking.Bad.S01E01.720p.HDTV.x264-CTU', '2023-05-14 20:18:35.4568952Z', '{QUALITY_HDTV720}', '{{
  "indexer": "NZBgeek",
  "nzbInfoUrl": "https://nzbgeek.info/x",
  "releaseGroup": "CTU",
  "age": "0",
  "publishedDate": "2023-05-14T20:00:00Z",
  "downloadClient": "SABnzbd",
  "size": "1534523454",
  "guid": null
}}', 1, 'SABnzbd_nzo_abc123', '[
  1,
  2
]')"#
    )))
    .execute(pool)
    .await
    .unwrap();
    let h = HistoryRepository::new(pool)
        .find_by_download_id("SABnzbd_nzo_abc123")
        .await
        .unwrap()
        .remove(0);
    assert_eq!(h.event_type, 1);
    assert_eq!(h.data.0["indexer"].as_deref(), Some("NZBgeek"));
    assert_eq!(h.data.0["guid"], None);
    assert_eq!(h.languages.0, [1, 2]);
    // upstream's LIKE-based quality / language filters match its layout
    let page = HistoryRepository::new(pool)
        .get_paged_filtered(
            &PagingSpec::default(),
            &HistoryFilter {
                qualities: vec![4],
                languages: vec![2],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(page.total_records, 0, "joined: series 7 does not exist yet");
    sqlx::query(UPSTREAM_SERIES).execute(pool).await.unwrap();
    sqlx::query(
        r#"INSERT INTO "Episodes" ("Id", "SeriesId", "SeasonNumber", "EpisodeNumber", "UnverifiedSceneNumbering", "Runtime") VALUES (1, 7, 1, 1, 0, 47)"#,
    )
    .execute(pool)
    .await
    .unwrap();
    for (qualities, languages, expected) in [
        (vec![4], vec![2], 1),
        (vec![4], vec![1], 1),
        (vec![7], vec![], 0),
        (vec![], vec![3], 0),
    ] {
        let page = HistoryRepository::new(pool)
            .get_paged_filtered(
                &PagingSpec::default(),
                &HistoryFilter {
                    qualities,
                    languages,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(page.total_records, expected);
    }

    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "Blocklist" ("SeriesId", "EpisodeIds", "SourceTitle", "Quality", "Date", "PublishedDate", "Size", "Protocol", "Indexer", "Message", "TorrentInfoHash", "Languages", "IndexerFlags", "ReleaseType", "Source")
           VALUES (7, '[
  1,
  2
]', 'Breaking.Bad.S01E01.720p.HDTV.x264-CTU', '{QUALITY_HDTV720}', '2023-05-14 20:18:35.4568952Z', '2023-05-14 20:00:00Z', 1534523454, 1, 'NZBgeek (Prowlarr)', 'Unpack failed', NULL, '[
  1
]', 0, 1, 'DownloadClient')"#
    )))
    .execute(pool)
    .await
    .unwrap();
    let b = BlocklistRepository::new(pool)
        .blocklisted_by_title(7, "breaking.bad.s01e01")
        .await
        .unwrap()
        .remove(0);
    assert_eq!(b.episode_ids.0, [1, 2]);
    assert_eq!(b.protocol, 1);
    assert_eq!(b.published_date, Some(utc(2023, 5, 14, 20, 0, 0)));
}

#[tokio::test]
async fn cutoff_query_matches_upstream_quality_layout() {
    let db = db().await;
    let pool = db.pool();
    sqlx::query(UPSTREAM_SERIES).execute(pool).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "EpisodeFiles" ("Id", "SeriesId", "Quality", "Size", "DateAdded", "SeasonNumber", "Languages", "IndexerFlags", "ReleaseType")
           VALUES (3, 7, '{QUALITY_HDTV720}', 1, '2023-05-14 20:18:35Z', 1, '[]', 0, 0)"#
    )))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "Episodes" ("SeriesId", "SeasonNumber", "EpisodeNumber", "EpisodeFileId", "Monitored", "AirDateUtc", "UnverifiedSceneNumbering", "Runtime")
           VALUES (7, 1, 1, 3, 1, '2008-01-20 02:00:00Z', 0, 47)"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let page = EpisodeRepository::new(pool)
        .episodes_where_cutoff_unmet(
            &PagingSpec::new(1, 10, "episodes.airDateUtc", SortDirection::Ascending),
            &[QualitiesBelowCutoff {
                profile_id: 1,
                quality_ids: vec![1, 4],
            }],
            &CutoffUnmetFilter::default(),
        )
        .await
        .unwrap();
    assert_eq!(page.total_records, 1);
    assert_eq!(page.sort_key, "Episodes.AirDateUtc");
    assert_eq!(page.records[0].series.id, 7);
}

#[tokio::test]
async fn reads_upstream_misc_tables() {
    let db = db().await;
    let pool = db.pool();
    sqlx::query(
        r#"INSERT INTO "DownloadHistory" ("EventType", "SeriesId", "DownloadId", "SourceTitle", "Date", "Protocol", "IndexerId", "DownloadClientId", "Release", "Data")
           VALUES (1, 7, 'abc', 'Title', '2023-05-14 20:18:35.4568952Z', 2, NULL, 1, '{
  "guid": "x",
  "title": "Title",
  "size": 100,
  "downloadProtocol": "torrent",
  "indexerFlags": "freeleech, scene"
}', '{
  "indexer": "Nyaa"
}')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let d = DownloadHistoryRepository::new(pool)
        .find_by_download_id("abc")
        .await
        .unwrap()
        .remove(0);
    assert_eq!(d.indexer_id, 0, "NULL int reads as 0");
    assert_eq!(
        d.release.as_ref().unwrap()["indexerFlags"],
        "freeleech, scene"
    );

    sqlx::query(
        r#"INSERT INTO "PendingReleases" ("SeriesId", "Title", "Added", "ParsedEpisodeInfo", "Release", "Reason", "AdditionalInfo")
           VALUES (8, 'Title', '2023-05-14 20:18:35Z', '{"languages": [1]}', '{"title": "Title"}', 1, '{
  "seriesMatchType": "id",
  "releaseSource": "rss"
}')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let p = PendingReleaseRepository::new(pool)
        .all_by_series_id(8)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(p.reason, 1);
    assert_eq!(p.additional_info.as_ref().unwrap()["releaseSource"], "rss");

    sqlx::query(
        r#"INSERT INTO "SceneMappings" ("TvdbId", "SeasonNumber", "SearchTerm", "ParseTerm", "Title", "Type", "SceneSeasonNumber", "FilterRegex", "SceneOrigin", "SearchMode", "Comment", "MappingId")
           VALUES (81189, -1, 'Breaking Bad', 'breakingbad', 'Breaking Bad', 'ServicesProvider', NULL, NULL, 'tvdb', NULL, NULL, '123')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let m = SceneMappingRepository::new(pool)
        .find_by_tvdb_id(81189)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(m.season_number, Some(-1));
    assert_eq!(m.search_mode, None);

    sqlx::query(
        r#"INSERT INTO "SubtitleFiles" ("SeriesId", "SeasonNumber", "EpisodeFileId", "RelativePath", "Extension", "Added", "LastUpdated", "Language", "LanguageTags", "Title", "Copy")
           VALUES (7, 1, 3, 'a.en.forced.srt', '.srt', NULL, '2023-05-14 20:18:35Z', 1, 'forced,sdh', NULL, 0)"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let s = SubtitleFileRepository::new(pool)
        .get_files_by_series(7)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        s.language_tags,
        StringList(vec!["forced".into(), "sdh".into()]),
        "comma-separated LanguageTags tolerated"
    );

    sqlx::query(
        r#"INSERT INTO "MetadataFiles" ("SeriesId", "Consumer", "Type", "RelativePath", "LastUpdated", "SeasonNumber", "EpisodeFileId", "Hash", "Added", "Extension")
           VALUES (7, 'XbmcMetadata', 1, 'tvshow.nfo', '2023-05-14 20:18:35Z', NULL, NULL, 'abcd', '2023-05-14 20:18:35Z', '.nfo')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let mf = MetadataFileRepository::new(pool)
        .find_by_path(7, "tvshow.nfo")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(mf.season_number, None);
    assert_eq!(mf.metadata_type, 1);

    sqlx::query(
        r#"INSERT INTO "SeriesTranslations" ("SeriesId", "Title", "CleanTitle", "Overview", "Language") VALUES (7, 'Breaking Bad', 'breakingbad', 'Walter White...', 4)"#,
    )
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(
        SeriesTranslationRepository::new(pool)
            .get_translations(7)
            .await
            .unwrap()[0]
            .language,
        4
    );
}

#[tokio::test]
async fn writes_upstream_encodings() {
    let db = db().await;
    let pool = db.pool();

    let mut f = episode_file(7, 1, 4, "a.mkv");
    f.date_added = utc(2023, 5, 14, 20, 18, 35) + Duration::nanoseconds(456_895_200);
    f.languages = Json(vec![1, 2]);
    let id = EpisodeFileRepository::new(pool).insert(&f).await.unwrap();
    let (quality, date, languages, media_info): (String, String, String, Option<String>) =
        sqlx::query_as(
            "SELECT \"Quality\", \"DateAdded\", \"Languages\", \"MediaInfo\" FROM \"EpisodeFiles\" WHERE \"Id\" = ?",
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(quality, QUALITY_HDTV720);
    assert_eq!(date, "2023-05-14 20:18:35.4568952Z");
    assert_eq!(languages, "[\n  1,\n  2\n]");
    assert_eq!(media_info, None);

    let mut e = episode(7, 1, 1);
    e.air_date_utc = Some(utc(2024, 1, 1, 2, 0, 0));
    e.ratings = Some(serde_json::json!({"votes": 3, "value": 7.5}));
    e.unverified_scene_numbering = false;
    let id = EpisodeRepository::new(pool).insert(&e).await.unwrap();
    let row: (i64, i64, String, String, i64, Option<String>) = sqlx::query_as(
        "SELECT \"Monitored\", \"EpisodeFileId\", \"AirDateUtc\", \"Ratings\", \"UnverifiedSceneNumbering\", \"Images\" FROM \"Episodes\" WHERE \"Id\" = ?",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(row.0, 1);
    assert_eq!(row.1, 0);
    assert_eq!(row.2, "2024-01-01 02:00:00Z");
    assert_eq!(row.3, "{\n  \"value\": 7.5,\n  \"votes\": 3\n}");
    assert_eq!(row.4, 0);
    assert_eq!(row.5, None);
    assert_eq!(
        raw_text(pool, "SELECT typeof(\"Monitored\") FROM \"Episodes\"").await,
        "integer"
    );

    let mut h = sonarr_db::repositories::media::HistoryRow {
        series_id: 7,
        episode_id: 1,
        source_title: "t".into(),
        date: utc(2024, 1, 1, 0, 0, 0),
        quality: Json(QualityModel::new(4)),
        event_type: 3,
        languages: Json(vec![]),
        ..Default::default()
    };
    h.data
        .0
        .insert("importedPath".into(), Some("/tv/a.mkv".into()));
    h.data
        .0
        .insert("droppedPath".into(), Some("/dl/a.mkv".into()));
    HistoryRepository::new(pool).insert(&h).await.unwrap();
    assert_eq!(
        raw_text(pool, "SELECT \"Data\" FROM \"History\"").await,
        "{\n  \"droppedPath\": \"/dl/a.mkv\",\n  \"importedPath\": \"/tv/a.mkv\"\n}"
    );
    assert_eq!(
        raw_text(pool, "SELECT \"Languages\" FROM \"History\"").await,
        "[]"
    );
    assert_eq!(
        raw_text(pool, "SELECT \"Date\" FROM \"History\"").await,
        "2024-01-01 00:00:00Z"
    );

    let x = sonarr_db::repositories::media::ExtraFileRow {
        series_id: 7,
        season_number: 1,
        episode_file_id: 3,
        relative_path: "a.nfo".into(),
        extension: ".nfo".into(),
        added: utc(2024, 1, 1, 0, 0, 0) + Duration::milliseconds(500),
        last_updated: utc(2024, 1, 1, 0, 0, 0),
        ..Default::default()
    };
    ExtraFileRepository::new(pool).insert(&x).await.unwrap();
    assert_eq!(
        raw_text(pool, "SELECT \"Added\" FROM \"ExtraFiles\"").await,
        "2024-01-01 00:00:00.5Z"
    );

    let s = series(1, "New Show");
    SeriesRepository::new(pool).insert(&s).await.unwrap();
    let row: (String, String, String, String) =
        sqlx::query_as("SELECT \"Images\", \"Tags\", \"MalIds\", \"Added\" FROM \"Series\"")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        (
            "[]".into(),
            "[]".into(),
            "[]".into(),
            "2024-01-02 03:04:05Z".into()
        )
    );
}
