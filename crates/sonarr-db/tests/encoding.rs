//! Value helpers against literal values in upstream's stored formats.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sonarr_db::encoding::{
    format_db_datetime, format_json_datetime, format_timespan, json_utc, parse_datetime,
    parse_timespan, DbBool, DbDateTime, DbTimeSpan, Json, StringList,
};
use sonarr_db::{Database, DbKind};

fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, nanos: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap() + TimeDelta::nanoseconds(i64::from(nanos))
}

#[test]
fn parses_upstream_datetime_formats() {
    let cases = [
        // System.Data.SQLite ISO-8601 with DateTimeKind.Utc
        (
            "2023-05-14 20:18:35.4568952Z",
            utc(2023, 5, 14, 20, 18, 35, 456_895_200),
        ),
        (
            "2023-05-14 20:18:35.45Z",
            utc(2023, 5, 14, 20, 18, 35, 450_000_000),
        ),
        ("2023-05-14 20:18:35Z", utc(2023, 5, 14, 20, 18, 35, 0)),
        // migration 208 literal, older rows without an offset
        ("2026-01-01 00:00:00", utc(2026, 1, 1, 0, 0, 0, 0)),
        // FluentMigrator VersionInfo.AppliedOn
        ("2014-05-01T10:11:12", utc(2014, 5, 1, 10, 11, 12, 0)),
        // embedded JSON (STJUtcConverter)
        ("2024-02-29T23:59:59Z", utc(2024, 2, 29, 23, 59, 59, 0)),
        (
            "2024-02-29T23:59:59.123+02:00",
            utc(2024, 2, 29, 21, 59, 59, 123_000_000),
        ),
        ("2024-02-29 08:00:00-0500", utc(2024, 2, 29, 13, 0, 0, 0)),
        ("2024-02-29 08:00", utc(2024, 2, 29, 8, 0, 0, 0)),
        // Episodes.AirDate style plain dates
        ("2011-04-17", utc(2011, 4, 17, 0, 0, 0, 0)),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_datetime(text), Some(expected), "{text}");
    }
    assert_eq!(parse_datetime(""), None);
    assert_eq!(parse_datetime("not a date"), None);
}

#[test]
fn formats_datetimes_like_upstream() {
    assert_eq!(
        format_db_datetime(&utc(2023, 5, 14, 20, 18, 35, 456_895_200)),
        "2023-05-14 20:18:35.4568952Z"
    );
    assert_eq!(
        format_db_datetime(&utc(2023, 5, 14, 20, 18, 35, 450_000_000)),
        "2023-05-14 20:18:35.45Z"
    );
    assert_eq!(
        format_db_datetime(&utc(2023, 5, 14, 20, 18, 35, 0)),
        "2023-05-14 20:18:35Z"
    );
    // Sub-tick precision is dropped, as .NET cannot represent it.
    assert_eq!(
        format_db_datetime(&utc(2023, 5, 14, 20, 18, 35, 99)),
        "2023-05-14 20:18:35Z"
    );
    assert_eq!(
        format_json_datetime(&utc(2023, 5, 14, 20, 18, 35, 450_000_000)),
        "2023-05-14T20:18:35Z"
    );
    for text in ["2023-05-14 20:18:35.4568952Z", "2023-05-14 20:18:35Z"] {
        let parsed = parse_datetime(text).unwrap();
        assert_eq!(format_db_datetime(&parsed), text);
    }
}

#[test]
fn timespans_round_trip_dotnet_format() {
    let cases = [
        ("00:00:00", TimeDelta::zero()),
        ("00:00:01.5000000", TimeDelta::milliseconds(1500)),
        ("00:03:12.3456789", TimeDelta::nanoseconds(192_345_678_900)),
        (
            "1.02:03:04",
            TimeDelta::seconds(86_400 + 2 * 3600 + 3 * 60 + 4),
        ),
        ("-00:00:05", TimeDelta::seconds(-5)),
    ];
    for (text, expected) in cases {
        assert_eq!(parse_timespan(text), Some(expected), "{text}");
        assert_eq!(format_timespan(expected), text);
    }
    assert_eq!(
        parse_timespan("12:30"),
        Some(TimeDelta::minutes(12 * 60 + 30))
    );
    assert_eq!(parse_timespan("3"), Some(TimeDelta::days(3)));
    assert_eq!(parse_timespan("1:02:03:04"), parse_timespan("1.02:03:04"));
    assert_eq!(
        parse_timespan("00:00:00.1"),
        Some(TimeDelta::milliseconds(100))
    );
    for bad in ["", "abc", "25:00:00", "00:61:00", "00:00:00.12345678"] {
        assert_eq!(parse_timespan(bad), None, "{bad}");
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Revision {
    version: i32,
    real: i32,
    is_repack: bool,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QualityModel {
    quality: i32,
    revision: Revision,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Doc {
    #[serde(with = "json_utc")]
    added: DateTime<Utc>,
    #[serde(
        default,
        with = "json_utc::option",
        skip_serializing_if = "Option::is_none"
    )]
    ended: Option<DateTime<Utc>>,
}

#[test]
fn json_datetime_serde_helpers() {
    let doc: Doc = serde_json::from_str(r#"{"added": "2024-01-02T03:04:05Z"}"#).unwrap();
    assert_eq!(doc.added, utc(2024, 1, 2, 3, 4, 5, 0));
    assert_eq!(doc.ended, None);
    assert_eq!(
        serde_json::to_string(&doc).unwrap(),
        r#"{"added":"2024-01-02T03:04:05Z"}"#
    );
}

#[tokio::test]
async fn sql_round_trips_with_upstream_literals() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let pool = db.pool();

    // A History row exactly as upstream writes it (indented JSON, UTC text).
    sqlx::query(
        r#"INSERT INTO "History" ("EpisodeId", "SeriesId", "SourceTitle", "Date", "Quality", "Data", "EventType", "DownloadId", "Languages")
           VALUES (1, 2, 'Show.S01E01.720p.HDTV-GRP', '2023-05-14 20:18:35.4568952Z',
           '{
  "quality": 4,
  "revision": {
    "version": 1,
    "real": 0,
    "isRepack": false
  }
}', '{
  "indexer": "Example",
  "releaseGroup": "GRP"
}', 1, 'abc', '[
  1
]')"#,
    )
    .execute(pool)
    .await
    .unwrap();

    type HistoryRow = (
        DbDateTime,
        Json<QualityModel>,
        Json<BTreeMap<String, String>>,
        Json<Vec<i32>>,
    );
    let (date, quality, data, languages): HistoryRow =
        sqlx::query_as(r#"SELECT "Date", "Quality", "Data", "Languages" FROM "History""#)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(date.0, utc(2023, 5, 14, 20, 18, 35, 456_895_200));
    assert_eq!(
        quality.0,
        QualityModel {
            quality: 4,
            revision: Revision {
                version: 1,
                real: 0,
                is_repack: false
            }
        }
    );
    assert_eq!(data.get("releaseGroup").map(String::as_str), Some("GRP"));
    assert_eq!(languages.0, vec![1]);

    // Writing produces upstream's encodings.
    let tags: BTreeSet<i32> = [3, 1].into_iter().collect();
    sqlx::query(r#"UPDATE "History" SET "Date" = ?, "Quality" = ?, "Languages" = ?"#)
        .bind(DbDateTime(utc(2024, 1, 2, 3, 4, 5, 0)))
        .bind(Json(QualityModel {
            quality: 7,
            revision: Revision {
                version: 2,
                real: 0,
                is_repack: true,
            },
        }))
        .bind(Json(tags))
        .execute(pool)
        .await
        .unwrap();
    let (date, quality, languages): (String, String, String) =
        sqlx::query_as(r#"SELECT "Date", "Quality", "Languages" FROM "History""#)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(date, "2024-01-02 03:04:05Z");
    assert_eq!(
        quality,
        "{\n  \"quality\": 7,\n  \"revision\": {\n    \"version\": 2,\n    \"real\": 0,\n    \"isRepack\": true\n  }\n}"
    );
    assert_eq!(languages, "[\n  1,\n  3\n]");

    // Nullable DATETIME column.
    let ended: Option<DbDateTime> =
        sqlx::query_scalar(r#"SELECT "StartedAt" FROM (SELECT NULL AS "StartedAt")"#)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(ended, None);
}

#[tokio::test]
async fn tolerant_bool_and_string_list_and_timespan_columns() {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let pool = db.pool();

    // Migration 158 can leave the text 'false' in an INTEGER column.
    for (stored, expected) in [
        ("1", true),
        ("0", false),
        ("'false'", false),
        ("'True'", true),
    ] {
        let value: DbBool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {stored}")))
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(value, DbBool(expected), "{stored}");
    }
    let written: i64 = sqlx::query_scalar("SELECT ?")
        .bind(DbBool(true))
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(written, 1);

    for (stored, expected) in [
        ("'[\n  \"x264\",\n  \"HEVC\"\n]'", vec!["x264", "HEVC"]),
        ("'x264,HEVC'", vec!["x264", "HEVC"]),
        ("''", vec![]),
    ] {
        let value: StringList = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {stored}")))
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(value.0, expected, "{stored}");
    }

    let duration: DbTimeSpan = sqlx::query_scalar("SELECT '00:00:02.0150000'")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(duration.0, TimeDelta::milliseconds(2015));
    let text: String = sqlx::query_scalar("SELECT ?")
        .bind(duration)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(text, "00:00:02.0150000");
}
