//! Data conversions of the ported upstream migrations (207, 208, 218..241):
//! representative stable-v4 data upgraded as a whole, plus the cases of
//! upstream's own migration fixtures
//! (`src/NzbDrone.Core.Test/Datastore/Migration/*Fixture.cs`).

mod upgrade_support;

use sonarr_db::{Database, DbError, SchemaOrigin};
use sqlx::{Connection, Row, SqlitePool};
use tempfile::TempDir;
use upgrade_support::*;

/// A v4 (schema 217) `sonarr.db` with `seed` applied, opened (and so
/// upgraded) by us.
async fn upgraded(seed: &str) -> (TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    write_db(&path, MAIN_V217).await;
    exec(&path, seed).await;
    let db = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Upgraded { from: 217 });
    (dir, db)
}

async fn text(pool: &SqlitePool, sql: &str) -> Option<String> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn texts(pool: &SqlitePool, sql: &str) -> Vec<Option<String>> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_all(pool)
        .await
        .unwrap()
}

/// `IndexerIds`, `ExcludedTags`, `Tags`, `Required` and the three air-date columns.
type ReleaseProfileCols = (String, String, String, Option<String>, i64, i64, i64);

/// `\uXXXX`, built at run time.
fn u(hex: &str) -> String {
    format!("{}u{hex}", '\\')
}

const SEED: &str = r#"
INSERT INTO "Tags" ("Id", "Label") VALUES (1, 'hd');
INSERT INTO "Config" ("Key", "Value") VALUES ('rssSyncInterval', '30'), ('mediamanagementconfig.recyclebin', '/recycle');
INSERT INTO "Users" ("Identifier", "Username", "Password", "Salt", "Iterations")
  VALUES ('3f6b6a8e-0000-4000-8000-000000000001', 'admin', 'hash', 'salt', 10000);

INSERT INTO "Series" ("Id", "TvdbId", "TvRageId", "ImdbId", "Title", "TitleSlug", "CleanTitle", "Status", "Overview",
  "Images", "Path", "Monitored", "SeasonFolder", "LastInfoSync", "Runtime", "SeriesType", "UseSceneNumbering", "Year",
  "Seasons", "Ratings", "Genres", "SortTitle", "QualityProfileId", "Tags", "Added", "TvMazeId", "OriginalLanguage",
  "MonitorNewItems", "TmdbId", "MalIds", "AniListIds")
VALUES (1, 81189, 18164, 'tt0903747', 'Breaking Bad', 'breaking-bad', 'breakingbad', 1, 'Chemistry teacher.',
  '[]', '/tv/Breaking Bad', 1, 1, '2025-06-01 10:00:00Z', 47, 0, 0, 2008,
  '[{"seasonNumber": 1, "monitored": true}]', '{"votes": 10, "value": 9.5}', '["Drama"]', 'breaking bad', 1, '[1]',
  '2024-01-01 00:00:00Z', 169, 1, 0, 1396, '[]', '[]');

INSERT INTO "Episodes" ("Id", "SeriesId", "SeasonNumber", "EpisodeNumber", "Title", "EpisodeFileId", "Monitored",
  "AirDateUtc", "AirDate", "UnverifiedSceneNumbering", "Runtime", "TvdbId")
VALUES (1, 1, 1, 1, 'Pilot', 1, 1, '2008-01-20 03:00:00Z', '2008-01-20', 0, 58, 349232);

INSERT INTO "EpisodeFiles" ("Id", "SeriesId", "SeasonNumber", "RelativePath", "Size", "DateAdded", "ReleaseGroup",
  "Quality", "Languages", "MediaInfo")
VALUES
 (1, 1, 1, 'Season 01/S01E01.mkv', 1500000000, '2024-01-02 00:00:00Z', 'GRP',
  '{"quality": 4, "revision": {"version": 1, "real": 0, "isRepack": false}}', '[1]',
  '{
  "containerFormat": "Matroska",
  "videoFormat": "h264",
  "audioFormat": "eac3",
  "audioCodecID": "A_EAC3",
  "audioProfile": "Dolby Digital Plus + Dolby Atmos",
  "audioBitrate": 768000,
  "audioChannels": 6,
  "audioChannelPositions": "3/2/0.1",
  "audioLanguages": ["eng", "ger"],
  "subtitles": ["eng"],
  "videoFps": 23.976,
  "runTime": "00:47:00",
  "schemaRevision": 13
}'),
 (2, 1, 1, 'Season 01/S01E02.mkv', 1, '2024-01-02 00:00:00Z', NULL, '{"quality": 4}', '[1]', NULL),
 (3, 1, 1, 'Season 01/S01E03.mkv', 1, '2024-01-02 00:00:00Z', NULL, '{"quality": 4}', '[1]',
  '{"audioLanguages": "eng/ger", "subtitles": "eng", "schemaRevision": 13}');

INSERT INTO "QualityDefinitions" ("Quality", "Title", "MinSize", "MaxSize", "PreferredSize")
VALUES (1, 'SDTV', 2, 100, 95), (4, 'HDTV-720p', 17.1, NULL, NULL), (3, 'WEBDL-1080p', 15, 1000, 995);

INSERT INTO "QualityProfiles" ("Id", "Name", "Cutoff", "Items", "UpgradeAllowed", "FormatItems", "MinFormatScore")
VALUES (1, 'HD', 1000,
 '[{"quality": 1, "items": [], "allowed": true}, {"id": 1000, "name": "WEB 720p", "items": [{"quality": 4, "items": [], "allowed": true}, {"quality": 99, "items": [], "allowed": false}], "allowed": true}, {"quality": 3, "items": [], "allowed": false}]',
 1, '[{"format": 1, "score": 10}]', 5);

INSERT INTO "CustomFormats" ("Id", "Name", "Specifications", "IncludeCustomFormatWhenRenaming")
VALUES (1, 'x265', '[{"type": "ReleaseTitleSpecification", "body": {"name": "x265", "negate": false, "required": true, "value": "x265"}}]', 0);

INSERT INTO "Indexers" ("Id", "Name", "Implementation", "Settings", "ConfigContract", "EnableRss", "EnableAutomaticSearch",
  "EnableInteractiveSearch", "Priority", "Tags")
VALUES
 (1, 'Nzb.su', 'Newznab', '{
  "baseUrl": "https://api.nzb.su",
  "apiPath": "/api",
  "apiKey": "secret"
}', 'NewznabSettings', 1, 1, 1, 25, '[]'),
 (2, 'Torrents', 'Torznab', '{"baseUrl": "http://torznab", "seedCriteria": {"seedRatio": 1.5, "seedTime": 60, "seasonPackSeedTime": 120}}',
  'TorznabSettings', 1, 1, 1, 25, '[]'),
 (3, 'Torrents without pack seed time', 'Torznab', '{"baseUrl": "http://other", "seedCriteria": {"seedRatio": 2.0}}',
  'TorznabSettings', 1, 1, 1, 25, '[]');

INSERT INTO "DownloadClients" ("Id", "Enable", "Name", "Implementation", "Settings", "ConfigContract", "Priority", "Tags")
VALUES (1, 1, 'SAB', 'Sabnzbd', '{"host": "sab", "port": 8080, "apiKey": "k", "tvCategory": "tv"}', 'SabnzbdSettings', 1, '[]');

INSERT INTO "Notifications" ("Id", "Name", "OnGrab", "OnDownload", "Settings", "Implementation", "ConfigContract",
  "OnUpgrade", "Tags", "OnRename")
VALUES
 (1, 'Telegram', 1, 1, '{"botToken": "secret", "chatId": "12345", "metadataLinks": [1, 2], "sendSilently": false}',
  'Telegram', 'TelegramSettings', 1, '[]', 1),
 (2, 'Discord', 1, 1, '{"webHookUrl": "https://discord"}', 'Discord', 'DiscordSettings', 1, '[]', 1);

INSERT INTO "History" ("Id", "EpisodeId", "SeriesId", "SourceTitle", "Date", "Quality", "Data", "EventType", "DownloadId", "Languages")
VALUES (1, 1, 1, 'Breaking.Bad.S01E01.720p', '2024-01-02 00:00:00Z', '{"quality": 4}', '{"indexer": "Nzb.su"}', 1, 'SABnzbd_1', '[1]');

INSERT INTO "Blocklist" ("Id", "SeriesId", "EpisodeIds", "SourceTitle", "Quality", "Date", "Protocol", "Indexer", "Message", "Languages")
VALUES (1, 1, '[1]', 'Breaking.Bad.S01E01.Bad', '{"quality": 4}', '2024-01-03 00:00:00Z', 1, 'Nzb.su', 'failed', '[1]');

INSERT INTO "ReleaseProfiles" ("Id", "Name", "Enabled", "Required", "Ignored", "IndexerId", "Tags")
VALUES (1, 'Any indexer', 1, '["x265"]', '[]', 0, '[]'), (2, 'One indexer', 0, '[]', '["cam"]', 3, '[1]');

INSERT INTO "ImportLists" ("Id", "Name", "Implementation", "Settings", "ConfigContract", "EnableAutomaticAdd",
  "RootFolderPath", "ShouldMonitor", "QualityProfileId", "Tags", "SeriesType", "SeasonFolder", "SearchForMissingEpisodes", "MonitorNewItems")
VALUES (1, 'Plex', 'PlexImport', '{}', 'PlexListSettings', 1, '/tv', 0, 1, '[]', 0, 1, 1, 0);

INSERT INTO "PendingReleases" ("Id", "SeriesId", "Title", "Added", "ParsedEpisodeInfo", "Release", "Reason")
VALUES (1, 1, 'Series.Title.S01-S03.1080p.BluRay.x264-RlsGrp', '2024-01-04 00:00:00Z',
  '{"seriesTitle": "Series Title", "seasonNumber": 1, "fullSeason": true}', '{}', 0);
"#;

#[tokio::test]
async fn representative_v4_data_survives_with_upstreams_conversions() {
    let (dir, db) = upgraded(SEED).await;
    let pool = db.pool();

    // Untouched tables keep their rows byte for byte.
    let backup = db.backup_written().unwrap().to_owned();
    let mut before = raw(&backup).await;
    for (table, sql) in [
        ("Tags", r#"SELECT json_array("Id", "Label") FROM "Tags""#),
        (
            "Config",
            r#"SELECT json_array("Key", "Value") FROM "Config" ORDER BY "Id""#,
        ),
        (
            "Users",
            r#"SELECT json_array("Identifier", "Username", "Password", "Salt", "Iterations") FROM "Users""#,
        ),
        (
            "Episodes",
            r#"SELECT json_array("Id", "SeriesId", "SeasonNumber", "EpisodeNumber", "Title", "EpisodeFileId", "AirDateUtc", "TvdbId") FROM "Episodes""#,
        ),
        (
            "EpisodeFiles",
            r#"SELECT json_array("Id", "RelativePath", "Size", "Quality", "Languages", "ReleaseGroup") FROM "EpisodeFiles" ORDER BY "Id""#,
        ),
        (
            "CustomFormats",
            r#"SELECT json_array("Name", "Specifications") FROM "CustomFormats""#,
        ),
        (
            "DownloadClients",
            r#"SELECT json_array("Name", "Settings", "Priority") FROM "DownloadClients""#,
        ),
        (
            "History",
            r#"SELECT json_array("SourceTitle", "Date", "Quality", "Data", "DownloadId") FROM "History""#,
        ),
        (
            "QualityProfiles",
            r#"SELECT json_array("Name", "Cutoff", "FormatItems", "MinFormatScore", "UpgradeAllowed") FROM "QualityProfiles""#,
        ),
        (
            "Notifications (not Telegram)",
            r#"SELECT "Settings" FROM "Notifications" WHERE "Id" = 2"#,
        ),
        (
            "Indexers (no season pack seed time)",
            r#"SELECT "Settings" FROM "Indexers" WHERE "Id" = 3"#,
        ),
        (
            "ImportLists",
            r#"SELECT json_array("Name", "Settings", "SearchForMissingEpisodes", "MonitorNewItems") FROM "ImportLists""#,
        ),
    ] {
        let old: Vec<Option<String>> = sqlx::query_scalar(sql)
            .fetch_all(&mut before)
            .await
            .unwrap();
        assert!(!old.is_empty(), "{table}");
        assert_eq!(texts(pool, sql).await, old, "{table}");
    }

    // 207: sizes move from QualityDefinitions into the profile items.
    assert_eq!(
        text(pool, r#"SELECT "Items" FROM "QualityProfiles""#)
            .await
            .unwrap(),
        r#"[
  {
    "quality": 1,
    "items": [],
    "allowed": true,
    "minSize": 2.0,
    "maxSize": 100.0,
    "preferredSize": 95.0
  },
  {
    "id": 1000,
    "name": "WEB 720p",
    "items": [
      {
        "quality": 4,
        "items": [],
        "allowed": true,
        "minSize": 17.1
      },
      {
        "quality": 99,
        "items": [],
        "allowed": false
      }
    ],
    "allowed": true
  },
  {
    "quality": 3,
    "items": [],
    "allowed": false,
    "minSize": 15.0,
    "maxSize": 1000.0,
    "preferredSize": 995.0
  }
]"#
    );
    let defs: Vec<(i64, String)> =
        sqlx::query_as(r#"SELECT "Quality", "Title" FROM "QualityDefinitions" ORDER BY "Id""#)
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        defs,
        vec![
            (1, "SDTV".to_owned()),
            (4, "HDTV-720p".to_owned()),
            (3, "WEBDL-1080p".to_owned())
        ]
    );

    // 208: new series columns with their defaults, forced metadata refresh.
    let series = sqlx::query(r#"SELECT * FROM "Series""#)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(series.get::<String, _>("Title"), "Breaking Bad");
    assert_eq!(series.get::<i64, _>("TmdbId"), 1396);
    assert_eq!(
        series.get::<String, _>("Seasons"),
        r#"[{"seasonNumber": 1, "monitored": true}]"#
    );
    assert_eq!(series.get::<Option<i64>, _>("Language"), Some(1));
    assert_eq!(series.get::<Option<String>, _>("OriginalTitle"), None);
    assert_eq!(
        series.get::<Option<String>, _>("SeasonType").as_deref(),
        Some("official")
    );
    assert_eq!(
        series.get::<Option<String>, _>("SeasonTypes").as_deref(),
        Some("[]")
    );
    assert_eq!(
        series.get::<String, _>("LastInfoSync"),
        "2026-01-01 00:00:00"
    );
    assert_eq!(series.get::<Option<String>, _>("OriginalCountry"), None);
    assert_eq!(series.get::<Option<String>, _>("PendingPath"), None);
    let translations: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "SeriesTranslations""#)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(translations, 0);

    // 218: Telegram link preview = first metadata link that is not TheTVDB.
    assert_eq!(
        text(pool, r#"SELECT "Settings" FROM "Notifications" WHERE "Id" = 1"#)
            .await
            .unwrap(),
        "{\n  \"botToken\": \"secret\",\n  \"chatId\": \"12345\",\n  \"metadataLinks\": [\n    1,\n    2\n  ],\n  \"sendSilently\": false,\n  \"linkPreview\": 2\n}"
    );

    // 219: nzb.su -> nzb.life, the rest of the document untouched.
    assert_eq!(
        text(pool, r#"SELECT "Settings" FROM "Indexers" WHERE "Id" = 1"#)
            .await
            .unwrap(),
        "{\n  \"baseUrl\": \"https://api.nzb.life\",\n  \"apiPath\": \"/api\",\n  \"apiKey\": \"secret\"\n}"
    );
    // 220: season pack seeding goal for indexers with a season pack seed time.
    assert_eq!(
        text(pool, r#"SELECT "Settings" FROM "Indexers" WHERE "Id" = 2"#)
            .await
            .unwrap(),
        "{\n  \"baseUrl\": \"http://torznab\",\n  \"seedCriteria\": {\n    \"seedRatio\": 1.5,\n    \"seedTime\": 60,\n    \"seasonPackSeedTime\": 120,\n    \"seasonPackSeedGoal\": 1,\n    \"seasonPackSeedRatio\": 1.5\n  }\n}"
    );

    // 221, 224, 226, 232: release profiles.
    let profiles: Vec<ReleaseProfileCols> = sqlx::query_as(
        r#"SELECT "IndexerIds", "ExcludedTags", "Tags", "Required", "AirDateRestriction", "AirDateGracePeriod",
                  "AllowSeasonPackWithoutAllEpisodesAired" FROM "ReleaseProfiles" ORDER BY "Id""#,
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        profiles,
        vec![
            (
                "[]".into(),
                "[]".into(),
                "[]".into(),
                Some(r#"["x265"]"#.into()),
                0,
                0,
                0
            ),
            (
                "[\n  3\n]".into(),
                "[]".into(),
                "[1]".into(),
                Some("[]".into()),
                0,
                0,
                0
            ),
        ]
    );

    // 223: blocklist source (unknown for old rows).
    let source: Option<String> = text(pool, r#"SELECT "Source" FROM "Blocklist""#).await;
    assert_eq!(source, None);
    assert_eq!(
        text(pool, r#"SELECT "Message" FROM "Blocklist""#)
            .await
            .as_deref(),
        Some("failed")
    );

    // 225: media info streams (System.Text.Json, compact, default escaping).
    let media = texts(
        pool,
        r#"SELECT "MediaInfo" FROM "EpisodeFiles" ORDER BY "Id""#,
    )
    .await;
    let expected = format!(
        "{{\"containerFormat\":\"Matroska\",\"videoFormat\":\"h264\",\"videoFps\":23.976,\"runTime\":\"00:47:00\",\"schemaRevision\":13,\"audioStreams\":[{{\"language\":\"eng\",\"format\":\"eac3\",\"codecId\":\"A_EAC3\",\"profile\":\"Dolby Digital Plus {} Dolby Atmos\",\"bitrate\":768000,\"channels\":6,\"channelPositions\":\"3/2/0.1\"}},{{\"language\":\"ger\"}}],\"subtitleStreams\":[{{\"language\":\"eng\"}}]}}",
        u("002B")
    );
    assert_eq!(media, vec![Some(expected), None, None]);

    // 230, 231, 236: scene mappings / import lists.
    let list: (Option<i64>, i64) =
        sqlx::query_as(r#"SELECT "Language", "TagExisting" FROM "ImportLists""#)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(list, (Some(1), 0));

    // 237: pending release season numbers, re-parsed from the title.
    assert_eq!(
        text(pool, r#"SELECT "ParsedEpisodeInfo" FROM "PendingReleases""#)
            .await
            .unwrap(),
        "{\n  \"seriesTitle\": \"Series Title\",\n  \"fullSeason\": true,\n  \"seasonNumbers\": [\n    1,\n    2,\n    3\n  ]\n}"
    );

    // 240: two series may now share a title slug.
    sqlx::query(
        r#"INSERT INTO "Series" ("TvdbId", "TvRageId", "Title", "TitleSlug", "CleanTitle", "Status", "Images", "Path",
             "Monitored", "SeasonFolder", "Runtime", "SeriesType", "UseSceneNumbering", "TvMazeId", "OriginalLanguage")
           VALUES (2, 0, 'Breaking Bad (2)', 'breaking-bad', 'breakingbad2', 1, '[]', '/tv/x', 1, 1, 0, 0, 0, 0, 1)"#,
    )
    .execute(pool)
    .await
    .unwrap();

    before.close().await.unwrap();
    drop(dir);
}

#[tokio::test]
async fn upgraded_data_reads_through_the_repositories() {
    use sonarr_db::repositories::{media, profiles, providers};

    let (_dir, db) = upgraded(SEED).await;
    let pool = db.pool();
    let series = media::SeriesRepository::new(pool).all().await.unwrap();
    assert_eq!(series.len(), 1);
    assert_eq!(
        media::EpisodeFileRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        media::EpisodeRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        media::PendingReleaseRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        media::BlocklistRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        media::HistoryRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        profiles::QualityProfileRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        profiles::ReleaseProfileRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        profiles::CustomFormatRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        providers::IndexerRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        providers::NotificationRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        providers::DownloadClientRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        providers::ImportListRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        providers::UserRepository::new(pool)
            .all()
            .await
            .unwrap()
            .len(),
        1
    );
}

// ------------------------------------------------ 207_add_size_to_quality_profilesFixture

async fn profile_items_after_207(min: &str, max: &str, preferred: &str) -> String {
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "QualityDefinitions" ("Quality", "Title", "MinSize", "MaxSize", "PreferredSize") VALUES (9, 'HDTV-1080p', {min}, {max}, {preferred});
           INSERT INTO "QualityProfiles" ("Name", "Cutoff", "Items") VALUES ('HD-1080p', 9, '[{{ "quality": 9, "items": [], "allowed": true }}]');"#
    ))
    .await;
    text(
        db.pool(),
        r#"SELECT "Items" FROM "QualityProfiles" LIMIT 1"#,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn m207_should_copy_sizes_from_definition() {
    assert_eq!(
        profile_items_after_207("4.0", "125.0", "120.0").await,
        "[\n  {\n    \"quality\": 9,\n    \"items\": [],\n    \"allowed\": true,\n    \"minSize\": 4.0,\n    \"maxSize\": 125.0,\n    \"preferredSize\": 120.0\n  }\n]"
    );
}

#[tokio::test]
async fn m207_should_leave_null_max_and_preferred_size_as_null() {
    assert_eq!(
        profile_items_after_207("4.0", "NULL", "NULL").await,
        "[\n  {\n    \"quality\": 9,\n    \"items\": [],\n    \"allowed\": true,\n    \"minSize\": 4.0\n  }\n]"
    );
}

#[tokio::test]
async fn m207_should_leave_null_min_size_as_null() {
    assert_eq!(
        profile_items_after_207("NULL", "125.0", "120.0").await,
        "[\n  {\n    \"quality\": 9,\n    \"items\": [],\n    \"allowed\": true,\n    \"maxSize\": 125.0,\n    \"preferredSize\": 120.0\n  }\n]"
    );
}

// ------------------------------------------------ 218_telegram_link_previewFixture

async fn link_preview_after_218(metadata_links: &str) -> serde_json::Value {
    let settings = format!(
        r#"{{"botToken": "secret", "chatId": "12345", "sendSilently": false, "includeAppNameInTitle": false, "includeInstanceNameInTitle": false, "metadataLinks": {metadata_links}}}"#
    );
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "Notifications" ("OnGrab", "OnDownload", "OnUpgrade", "OnHealthIssue", "IncludeHealthWarnings", "OnRename",
             "Name", "Implementation", "Tags", "Settings", "ConfigContract")
           VALUES (1, 1, 1, 1, 1, 1, 'Telegram Sonarr', 'Telegram', '[]', '{settings}', 'TelegramSettings');"#
    ))
    .await;
    let row = sqlx::query(
        r#"SELECT "Implementation", "ConfigContract", "Settings" FROM "Notifications""#,
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].get::<String, _>(0), "Telegram");
    assert_eq!(row[0].get::<String, _>(1), "TelegramSettings");
    let settings: serde_json::Value = serde_json::from_str(&row[0].get::<String, _>(2)).unwrap();
    settings["linkPreview"].clone()
}

#[tokio::test]
async fn m218_should_set_link_preview_to_none_when_no_metadata_links() {
    assert_eq!(link_preview_after_218("[]").await, -1);
}

#[tokio::test]
async fn m218_should_set_link_preview_to_first_metadata_link_when_not_tvdb() {
    assert_eq!(link_preview_after_218("[0, 1]").await, 0); // Imdb
}

#[tokio::test]
async fn m218_should_set_link_preview_to_first_metadata_link_that_is_not_tvdb() {
    assert_eq!(link_preview_after_218("[1, 2]").await, 2); // Tvmaze
}

#[tokio::test]
async fn m218_should_set_link_preview_to_none_when_only_metadata_link_is_tvdb() {
    assert_eq!(link_preview_after_218("[1]").await, -1);
}

#[tokio::test]
async fn m218_without_metadata_links_property() {
    let (_dir, db) = upgraded(
        r#"INSERT INTO "Notifications" ("OnGrab", "OnDownload", "OnRename", "Name", "Implementation", "Tags", "Settings", "ConfigContract")
           VALUES (1, 1, 1, 'Telegram', 'Telegram', '[]', '{"botToken": "secret"}', 'TelegramSettings');"#,
    )
    .await;
    assert_eq!(
        text(db.pool(), r#"SELECT "Settings" FROM "Notifications""#)
            .await
            .unwrap(),
        "{\n  \"botToken\": \"secret\",\n  \"linkPreview\": -1\n}"
    );
}

// ------------------------------------------------ 219_nzb_su_url_to_nzb_lifeFixture

async fn base_url_after_219(implementation: &str, base_url: &str) -> String {
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "Indexers" ("Name", "Implementation", "Settings", "ConfigContract", "EnableInteractiveSearch")
           VALUES ('Nzb.su', '{implementation}', '{{"baseUrl": "{base_url}", "apiPath": "/api"}}', '{implementation}Settings', 0);"#
    ))
    .await;
    let settings = text(db.pool(), r#"SELECT "Settings" FROM "Indexers""#)
        .await
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&settings).unwrap();
    v["baseUrl"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn m219_should_replace_old_url() {
    for url in ["https://api.nzb.su", "http://api.nzb.su"] {
        assert_eq!(
            base_url_after_219("Newznab", url).await,
            url.replace("su", "life")
        );
    }
}

#[tokio::test]
async fn m219_should_not_replace_different_url() {
    assert_eq!(
        base_url_after_219("Newznab", "https://api.indexer.com").await,
        "https://api.indexer.com"
    );
}

#[tokio::test]
async fn m219_only_touches_newznab() {
    assert_eq!(
        base_url_after_219("Torznab", "https://api.nzb.su").await,
        "https://api.nzb.su"
    );
}

// ------------------------------------------------ 220 (no upstream fixture)

#[tokio::test]
async fn m220_camel_cases_top_level_keys_and_keeps_nulls() {
    let (_dir, db) = upgraded(
        r#"INSERT INTO "Indexers" ("Name", "Implementation", "Settings", "ConfigContract", "EnableInteractiveSearch")
           VALUES ('T', 'Torznab', '{"BaseUrl": "http://t", "minimumSeeders": null, "seedCriteria": {"SeedRatio": null, "seasonPackSeedTime": null}}', 'TorznabSettings', 1);"#,
    )
    .await;
    // `seedCriteria["seasonPackSeedTime"] != null` holds for a JSON null in
    // Newtonsoft; nested keys keep their spelling, top-level ones are
    // camel-cased by the contract resolver.
    assert_eq!(
        text(db.pool(), r#"SELECT "Settings" FROM "Indexers""#)
            .await
            .unwrap(),
        "{\n  \"baseUrl\": \"http://t\",\n  \"minimumSeeders\": null,\n  \"seedCriteria\": {\n    \"SeedRatio\": null,\n    \"seasonPackSeedTime\": null,\n    \"seasonPackSeedGoal\": 1\n  }\n}"
    );
}

// ------------------------------------------------ 224_release_profile_indexer_idsFixture

async fn indexer_ids_after_224(indexer_id: i64) -> Vec<i64> {
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "ReleaseProfiles" ("Name", "Enabled", "Required", "Ignored", "IndexerId", "Tags")
           VALUES ('Profile', 1, '[]', '[]', {indexer_id}, '[]');"#
    ))
    .await;
    let rows: Vec<(String, String)> =
        sqlx::query_as(r#"SELECT "Name", "IndexerIds" FROM "ReleaseProfiles""#)
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "Profile");
    serde_json::from_str(&rows[0].1).unwrap()
}

#[tokio::test]
async fn m224_should_convert_default_value_for_indexer_id_to_list() {
    assert!(indexer_ids_after_224(0).await.is_empty());
}

#[tokio::test]
async fn m224_should_convert_single_value_for_indexer_id_to_list() {
    assert_eq!(indexer_ids_after_224(42).await, vec![42]);
}

// ------------------------------------------------ 225_mediainfo_multiple_streamsFixture

async fn media_info_after_225(media_info: Option<&str>) -> Option<serde_json::Value> {
    let value = media_info.map_or("NULL".to_owned(), |m| format!("'{m}'"));
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "EpisodeFiles" ("SeriesId", "SeasonNumber", "RelativePath", "Size", "DateAdded", "OriginalFilePath",
             "ReleaseGroup", "Quality", "Languages", "MediaInfo")
           VALUES (1, 1, 'Season 01/S01E05.mkv', 131072000, '2024-01-01 00:00:00Z', 'Series.Title.S01E05.720p.HDTV.x265-Sonarr.mkv',
             'Sonarr', '{{"quality": 4}}', '[1]', {value});"#
    ))
    .await;
    text(db.pool(), r#"SELECT "MediaInfo" FROM "EpisodeFiles""#)
        .await
        .map(|s| serde_json::from_str(&s).unwrap())
}

#[tokio::test]
async fn m225_should_convert_empty_media_info() {
    assert_eq!(media_info_after_225(None).await, None);
}

fn languages(streams: &serde_json::Value) -> Vec<&str> {
    let mut v: Vec<&str> = streams
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["language"].as_str().unwrap())
        .collect();
    v.sort_unstable();
    v
}

#[tokio::test]
async fn m225_should_convert_non_empty_media_info() {
    let m = media_info_after_225(Some(
        r#"{"audioFormat": "truehd", "audioCodecID": "[0][0][0][0]", "audioProfile": "Dolby TrueHD + Dolby Atmos", "audioBitrate": 224000, "audioChannels": 2, "audioChannelPositions": "stereo", "audioLanguages": ["eng", "rum"], "subtitles": ["ger", "eng", "rum"], "scanType": "Progressive", "schemaRevision": 13}"#,
    ))
    .await
    .unwrap();
    for gone in [
        "audioFormat",
        "audioCodecID",
        "audioProfile",
        "audioBitrate",
        "audioChannels",
        "audioChannelPositions",
        "audioLanguages",
        "subtitles",
    ] {
        assert!(m.get(gone).is_none(), "{gone}");
    }
    let first = &m["audioStreams"][0];
    assert_eq!(first["format"], "truehd");
    assert_eq!(first["codecId"], "[0][0][0][0]");
    assert_eq!(first["profile"], "Dolby TrueHD + Dolby Atmos");
    assert_eq!(first["bitrate"], 224000);
    assert_eq!(first["channels"], 2);
    assert_eq!(first["channelPositions"], "stereo");
    assert_eq!(first["language"], "eng");
    assert_eq!(languages(&m["audioStreams"]), vec!["eng", "rum"]);
    assert_eq!(languages(&m["subtitleStreams"]), vec!["eng", "ger", "rum"]);
    assert_eq!(m["scanType"], "Progressive");
    assert_eq!(m["schemaRevision"], 13);
}

#[tokio::test]
async fn m225_should_convert_non_empty_media_info_with_empty_audio_languages() {
    let m = media_info_after_225(Some(
        r#"{"audioFormat": "truehd", "audioCodecID": "[0][0][0][0]", "audioProfile": "Dolby TrueHD + Dolby Atmos", "audioBitrate": 224000, "audioChannels": 2, "audioChannelPositions": "stereo", "audioLanguages": [], "subtitles": ["ger", "eng", "rum"], "scanType": "Progressive", "schemaRevision": 13}"#,
    ))
    .await
    .unwrap();
    let first = &m["audioStreams"][0];
    assert_eq!(first["format"], "truehd");
    assert_eq!(first["bitrate"], 224000);
    assert_eq!(first["language"], "und");
    assert_eq!(languages(&m["audioStreams"]), vec!["und"]);
    assert_eq!(languages(&m["subtitleStreams"]), vec!["eng", "ger", "rum"]);
}

#[tokio::test]
async fn m225_should_convert_to_null_on_invalid_media_info() {
    assert_eq!(
        media_info_after_225(Some(
            r#"{"audioLanguages": "eng/rum", "subtitles": "ger/eng/rum", "schemaRevision": 13}"#
        ))
        .await,
        None
    );
    assert_eq!(media_info_after_225(Some("{not json")).await, None);
}

#[tokio::test]
async fn m225_skips_migrated_or_unrelated_media_info() {
    let migrated = r#"{"audioStreams": [], "subtitleStreams": [], "schemaRevision": 13}"#;
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "EpisodeFiles" ("SeriesId", "SeasonNumber", "RelativePath", "Size", "DateAdded", "Quality", "Languages", "MediaInfo")
           VALUES (1, 1, 'a.mkv', 1, '2024-01-01 00:00:00Z', '{{"quality": 4}}', '[1]', '{migrated}'),
                  (1, 1, 'b.mkv', 1, '2024-01-01 00:00:00Z', '{{"quality": 4}}', '[1]', '{{"schemaRevision": 13}}'),
                  (1, 1, 'c.mkv', 1, '2024-01-01 00:00:00Z', '{{"quality": 4}}', '[1]', '   ');"#
    ))
    .await;
    assert_eq!(
        texts(
            db.pool(),
            r#"SELECT "MediaInfo" FROM "EpisodeFiles" ORDER BY "Id""#
        )
        .await,
        vec![
            Some(migrated.to_owned()),
            Some(r#"{"schemaRevision": 13}"#.to_owned()),
            Some("   ".to_owned())
        ]
    );
}

#[tokio::test]
async fn m225_audio_languages_are_matched_case_insensitively() {
    let m = media_info_after_225(Some(
        r#"{"AudioLanguages": ["fre"], "Subtitles": [], "AudioChannels": 6}"#,
    ))
    .await
    .unwrap();
    assert_eq!(
        m,
        serde_json::json!({
            "audioStreams": [{"language": "fre", "format": null, "codecId": null, "profile": null,
                              "bitrate": null, "channels": 6, "channelPositions": null}],
            "subtitleStreams": []
        })
    );
}

// ------------------------------------------------ 236_import_list_tag_existing_typeFixture

#[tokio::test]
async fn m236_should_convert_tag_existing_to_type() {
    // At v217 the column does not exist yet; 231 adds it (default 0). Rows
    // that a develop build at 231..235 tagged keep their value.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sonarr.db");
    let v234 = MAIN_DEVELOP
        .iter()
        .find(|(v, _)| *v == 234)
        .map(|(_, sql)| *sql)
        .unwrap();
    write_db(&path, v234).await;
    let insert = |name: &str, tag: bool| {
        format!(
            r#"INSERT INTO "ImportLists" ("Name", "Implementation", "Settings", "ConfigContract", "EnableAutomaticAdd",
                 "RootFolderPath", "ShouldMonitor", "QualityProfileId", "Tags", "SeriesType", "SeasonFolder", "MonitorNewItems",
                 "SearchForMissingEpisodes", "TagExisting")
               VALUES ('{name}', 'PlexImport', '{{}}', 'PlexListSettings', 1, '/tv', 0, 1, '[1]', 0, 1, 0, 1, {});"#,
            i32::from(tag)
        )
    };
    exec(
        &path,
        &(insert("Enabled", true) + &insert("Disabled", false)),
    )
    .await;
    let db = Database::open_main(dir.path()).await.unwrap();
    assert_eq!(db.origin(), SchemaOrigin::Upgraded { from: 234 });
    let rows: Vec<(String, i64)> =
        sqlx::query_as(r#"SELECT "Name", "TagExisting" FROM "ImportLists" ORDER BY "Name""#)
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![("Disabled".to_owned(), 0), ("Enabled".to_owned(), 1)]
    );
}

// ------------------------------------------------ 237_pending_releases_season_numbersFixture

async fn pending_after_237(info: &str, title: &str) -> serde_json::Value {
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "PendingReleases" ("SeriesId", "Title", "Added", "ParsedEpisodeInfo", "Release", "Reason")
           VALUES (1, '{title}', '2024-01-01 00:00:00Z', '{info}', '{{}}', 0);"#
    ))
    .await;
    let s = text(
        db.pool(),
        r#"SELECT "ParsedEpisodeInfo" FROM "PendingReleases""#,
    )
    .await
    .unwrap();
    serde_json::from_str(&s).unwrap()
}

#[tokio::test]
async fn m237_should_move_season_number_to_season_numbers() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":2,"episodeNumbers":[10]}"#,
        "Series Title",
    )
    .await;
    assert!(r.get("seasonNumber").is_none());
    assert_eq!(r["seasonNumbers"], serde_json::json!([2]));
    assert_eq!(r["episodeNumbers"], serde_json::json!([10]));
}

#[tokio::test]
async fn m237_should_use_season_numbers_parsed_from_title() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":1,"fullSeason":true}"#,
        "Series.Title.S01-S03.1080p.BluRay.x264-RlsGrp",
    )
    .await;
    assert!(r.get("seasonNumber").is_none());
    assert_eq!(r["seasonNumbers"], serde_json::json!([1, 2, 3]));
}

#[tokio::test]
async fn m237_should_use_season_number_parsed_from_title_for_single_season() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":2,"episodeNumbers":[10]}"#,
        "Series.Title.S02E10.1080p.WEB-DL.x264-RlsGrp",
    )
    .await;
    assert_eq!(r["seasonNumbers"], serde_json::json!([2]));
}

#[tokio::test]
async fn m237_should_fall_back_to_season_number_when_title_cannot_be_parsed() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":4,"fullSeason":true}"#,
        "Not a parseable release",
    )
    .await;
    assert_eq!(r["seasonNumbers"], serde_json::json!([4]));
}

#[tokio::test]
async fn m237_should_keep_season_number_of_special_episode_remapped_from_title() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":0,"episodeNumbers":[3]}"#,
        "Series.Title.S02E00.Special.Episode.1080p.WEB-DL.x264-RlsGrp",
    )
    .await;
    assert_eq!(r["seasonNumbers"], serde_json::json!([0]));
    assert_eq!(r["episodeNumbers"], serde_json::json!([3]));
}

#[tokio::test]
async fn m237_should_set_empty_season_numbers_when_season_number_is_null() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":null,"airDate":"2026-01-01"}"#,
        "Series Title",
    )
    .await;
    assert!(r.get("seasonNumber").is_none());
    assert_eq!(r["seasonNumbers"], serde_json::json!([]));
}

#[tokio::test]
async fn m237_should_keep_existing_season_numbers() {
    let r = pending_after_237(
        r#"{"seriesTitle":"Series Title","seasonNumber":1,"seasonNumbers":[1,2,3],"fullSeason":true}"#,
        "Series Title",
    )
    .await;
    assert!(r.get("seasonNumber").is_none());
    assert_eq!(r["seasonNumbers"], serde_json::json!([1, 2, 3]));
}

#[tokio::test]
async fn m237_should_not_change_rows_without_season_number() {
    let info = r#"{"seriesTitle":"Series Title","seasonNumbers":[4],"episodeNumbers":[2]}"#;
    let (_dir, db) = upgraded(&format!(
        r#"INSERT INTO "PendingReleases" ("SeriesId", "Title", "Added", "ParsedEpisodeInfo", "Release", "Reason")
           VALUES (1, 'Series Title', '2024-01-01 00:00:00Z', '{info}', '{{}}', 0);"#
    ))
    .await;
    // Not rewritten at all (not even re-serialised).
    assert_eq!(
        text(
            db.pool(),
            r#"SELECT "ParsedEpisodeInfo" FROM "PendingReleases""#
        )
        .await
        .as_deref(),
        Some(info)
    );
}

// ------------------------------------------------ 240_series_title_slug_not_uniqueFixture

#[tokio::test]
async fn m240_should_allow_series_to_share_a_title_slug() {
    let (_dir, db) = upgraded("").await;
    for tvdb in [1, 2] {
        sqlx::query(
            r#"INSERT INTO "Series" ("TvdbId", "TmdbId", "Title", "CleanTitle", "TitleSlug", "Status", "Images", "Path", "Monitored",
                 "SeasonFolder", "Runtime", "SeriesType", "UseSceneNumbering", "TvRageId", "TvMazeId",
                 "OriginalLanguage", "MonitorNewItems", "MalIds", "AniListIds")
               VALUES (?, 0, 'Title', 'title', 'breaking-bad', 1, '[]', ?, 1, 1, 0, 0, 0, 0, 0, 1, 0, '[]', '[]')"#,
        )
        .bind(tvdb)
        .bind(format!("/series/{tvdb}"))
        .execute(db.pool())
        .await
        .unwrap();
    }
    let n: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Series" WHERE "TitleSlug" = 'breaking-bad'"#)
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(n, 2);
}

// ------------------------------------------------ malformed rows abort the upgrade

#[tokio::test]
async fn malformed_rows_upstream_would_choke_on_abort_the_upgrade() {
    for (seed, version) in [
        (
            r#"INSERT INTO "QualityProfiles" ("Name", "Cutoff", "Items") VALUES ('x', 1, 'not json');"#,
            207,
        ),
        (
            r#"INSERT INTO "Indexers" ("Name", "Implementation", "Settings", "EnableInteractiveSearch") VALUES ('x', 'Torznab', '[1]', 1);"#,
            220,
        ),
        (
            r#"INSERT INTO "EpisodeFiles" ("SeriesId", "SeasonNumber", "Size", "DateAdded", "Quality", "Languages", "MediaInfo")
               VALUES (1, 1, 1, '2024-01-01', '{}', '[]', '{"audioLanguages": [1], "subtitles": []}');"#,
            225,
        ),
        (
            r#"INSERT INTO "PendingReleases" ("SeriesId", "Title", "Added", "ParsedEpisodeInfo", "Release", "Reason")
               VALUES (1, 't', '2024-01-01', 'x', '{}', 0);"#,
            237,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sonarr.db");
        write_db(&path, MAIN_V217).await;
        exec(&path, seed).await;
        let before = std::fs::read(&path).unwrap();
        let err = Database::open_main(dir.path()).await.unwrap_err();
        assert!(
            matches!(&err, DbError::UpstreamUpgradeFailed { version: v, .. } if *v == version),
            "{err:?}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "{version}");
    }
}
