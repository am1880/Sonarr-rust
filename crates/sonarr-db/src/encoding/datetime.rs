//! `DateTime` columns and JSON date-times.
//!
//! Upstream binds `DateTime` values through System.Data.SQLite with
//! `DateTimeKind=Utc` and the default ISO-8601 format, which stores TEXT like
//! `2024-01-15 12:34:56.1234567Z`: a space separator, up to seven fractional
//! digits (100 ns ticks, trailing zeros dropped, the dot omitted when zero) and
//! a `Z` suffix. Values written by migrations or older versions also appear
//! (`2026-01-01 00:00:00`, `2014-05-01T10:00:00`, `2014-05-01`), so reading is
//! tolerant. A value without an offset is UTC, as upstream assumes.
//!
//! Inside embedded JSON documents upstream's `STJUtcConverter` writes
//! `yyyy-MM-ddTHH:mm:ssZ` (no fraction); see [`json_utc`].

use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{Sqlite, SqliteArgumentValue, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Type};

/// Format a timestamp the way upstream stores `DateTime` columns.
pub fn format_db_datetime(value: &DateTime<Utc>) -> String {
    let base = value.format("%Y-%m-%d %H:%M:%S");
    // 100 ns ticks; leap-second nanos (>= 1e9) are clamped.
    let ticks = (value.timestamp_subsec_nanos() / 100).min(9_999_999);
    if ticks == 0 {
        format!("{base}Z")
    } else {
        let fraction = format!("{ticks:07}");
        format!("{base}.{}Z", fraction.trim_end_matches('0'))
    }
}

/// Format a timestamp the way upstream's embedded JSON stores `DateTime`.
pub fn format_json_datetime(value: &DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Parse any date-time representation found in upstream databases or
/// embedded documents. Returns `None` for unrecognised input.
pub fn parse_datetime(input: &str) -> Option<DateTime<Utc>> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    // Normalise an ISO `T` separator to the space upstream's columns use.
    let normalised = match s.char_indices().nth(10) {
        Some((i, 'T')) | Some((i, 't')) => {
            let mut owned = s.to_owned();
            owned.replace_range(i..=i, " ");
            owned
        }
        _ => s.to_owned(),
    };

    if let Some(naive) = normalised
        .strip_suffix('Z')
        .or_else(|| normalised.strip_suffix('z'))
    {
        return parse_naive(naive.trim_end()).map(|n| n.and_utc());
    }
    if let Ok(with_offset) = DateTime::parse_from_str(&normalised, "%Y-%m-%d %H:%M:%S%.f%#z") {
        return Some(with_offset.with_timezone(&Utc));
    }
    if let Ok(with_offset) = DateTime::parse_from_str(&normalised, "%Y-%m-%d %H:%M%#z") {
        return Some(with_offset.with_timezone(&Utc));
    }
    parse_naive(&normalised).map(|n| n.and_utc())
}

fn parse_naive(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M"))
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// A UTC timestamp stored in an upstream `DATETIME` column.
///
/// Encodes as `yyyy-MM-dd HH:mm:ss[.fffffff]Z`; decodes any format
/// [`parse_datetime`] accepts. Use `Option<DbDateTime>` for nullable columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DbDateTime(pub DateTime<Utc>);

impl From<DateTime<Utc>> for DbDateTime {
    fn from(value: DateTime<Utc>) -> Self {
        DbDateTime(value)
    }
}

impl From<DbDateTime> for DateTime<Utc> {
    fn from(value: DbDateTime) -> Self {
        value.0
    }
}

impl Type<Sqlite> for DbDateTime {
    fn type_info() -> SqliteTypeInfo {
        <String as Type<Sqlite>>::type_info()
    }

    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <String as Type<Sqlite>>::compatible(ty) || <DateTime<Utc> as Type<Sqlite>>::compatible(ty)
    }
}

impl<'q> Encode<'q, Sqlite> for DbDateTime {
    fn encode_by_ref(&self, buf: &mut Vec<SqliteArgumentValue<'q>>) -> Result<IsNull, BoxDynError> {
        <String as Encode<'q, Sqlite>>::encode(format_db_datetime(&self.0), buf)
    }
}

impl<'r> Decode<'r, Sqlite> for DbDateTime {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        let text = <&str as Decode<'r, Sqlite>>::decode(value)?;
        parse_datetime(text)
            .map(DbDateTime)
            .ok_or_else(|| format!("unrecognised date-time value {text:?}").into())
    }
}

/// `#[serde(with = "json_utc")]` for `DateTime<Utc>` fields of embedded JSON
/// documents (upstream `STJUtcConverter`): writes `yyyy-MM-ddTHH:mm:ssZ`,
/// reads anything [`parse_datetime`] accepts.
pub mod json_utc {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::format_json_datetime(value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let raw = String::deserialize(d)?;
        super::parse_datetime(&raw)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid date-time {raw:?}")))
    }

    /// The same for `Option<DateTime<Utc>>` (combine with
    /// `#[serde(default, skip_serializing_if = "Option::is_none")]`, since
    /// upstream omits nulls).
    pub mod option {
        use chrono::{DateTime, Utc};
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            value: &Option<DateTime<Utc>>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(v) => s.serialize_str(&super::super::format_json_datetime(v)),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            d: D,
        ) -> Result<Option<DateTime<Utc>>, D::Error> {
            match Option::<String>::deserialize(d)? {
                None => Ok(None),
                Some(raw) => super::super::parse_datetime(&raw)
                    .map(Some)
                    .ok_or_else(|| serde::de::Error::custom(format!("invalid date-time {raw:?}"))),
            }
        }
    }
}
