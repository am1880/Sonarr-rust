//! Scalar column encodings: booleans and .NET `TimeSpan`.

use chrono::TimeDelta;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{Sqlite, SqliteArgumentValue, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Type, TypeInfo, ValueRef};

/// A boolean column, decoded tolerantly.
///
/// Upstream writes `bool` as INTEGER 0/1, but some migrations wrote text: for
/// example migration 158 sets `DownloadClients.RemoveCompletedDownloads` to the
/// string `'false'` for rTorrent/Flood clients. This decodes integers and the
/// strings `true`/`false`/`1`/`0` (any case); it always encodes 0/1. Plain
/// `bool` is fine for columns that only ever held integers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DbBool(pub bool);

impl From<bool> for DbBool {
    fn from(value: bool) -> Self {
        DbBool(value)
    }
}

impl From<DbBool> for bool {
    fn from(value: DbBool) -> Self {
        value.0
    }
}

/// Parse a textual boolean as upstream data may contain it.
pub fn parse_bool_text(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

impl Type<Sqlite> for DbBool {
    fn type_info() -> SqliteTypeInfo {
        <bool as Type<Sqlite>>::type_info()
    }

    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <bool as Type<Sqlite>>::compatible(ty)
            || <i64 as Type<Sqlite>>::compatible(ty)
            || <String as Type<Sqlite>>::compatible(ty)
    }
}

impl<'q> Encode<'q, Sqlite> for DbBool {
    fn encode_by_ref(&self, buf: &mut Vec<SqliteArgumentValue<'q>>) -> Result<IsNull, BoxDynError> {
        <i64 as Encode<'q, Sqlite>>::encode(i64::from(self.0), buf)
    }
}

impl<'r> Decode<'r, Sqlite> for DbBool {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        if value.type_info().name() == "TEXT" {
            let text = <&str as Decode<'r, Sqlite>>::decode(value)?;
            return parse_bool_text(text)
                .map(DbBool)
                .ok_or_else(|| format!("invalid boolean {text:?}").into());
        }
        let n = <i64 as Decode<'r, Sqlite>>::decode(value)?;
        Ok(DbBool(n != 0))
    }
}

const TICKS_PER_SECOND: i64 = 10_000_000;

/// Format a duration as .NET `TimeSpan.ToString()` (the constant "c"
/// format): `[-][d.]hh:mm:ss[.fffffff]`, e.g. `00:00:01.5000000`,
/// `1.02:03:04`. Sub-tick precision (below 100 ns) is truncated.
pub fn format_timespan(value: TimeDelta) -> String {
    let negative = value < TimeDelta::zero();
    let abs = value.abs();
    let total_secs = abs.num_seconds();
    let ticks = i64::from(abs.subsec_nanos()) / 100;
    let days = total_secs / 86_400;
    let hours = (total_secs / 3_600) % 24;
    let minutes = (total_secs / 60) % 60;
    let seconds = total_secs % 60;

    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if days > 0 {
        out.push_str(&format!("{days}."));
    }
    out.push_str(&format!("{hours:02}:{minutes:02}:{seconds:02}"));
    if ticks > 0 {
        out.push_str(&format!(".{ticks:07}"));
    }
    out
}

/// Parse a .NET `TimeSpan` string: `[-][d.]hh:mm[:ss[.f…]]`, `[-]d:hh:mm:ss`
/// or a bare number of days.
pub fn parse_timespan(input: &str) -> Option<TimeDelta> {
    let s = input.trim();
    let (negative, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    if s.is_empty() {
        return None;
    }

    let parts: Vec<&str> = s.split(':').collect();
    let (days, hours, minutes, seconds_part) = match parts.as_slice() {
        [days] => (parse_u(days)?, 0, 0, None),
        [first, minutes] => {
            let (days, hours) = split_days(first)?;
            (days, hours, parse_u(minutes)?, None)
        }
        [first, minutes, seconds] => {
            let (days, hours) = split_days(first)?;
            (days, hours, parse_u(minutes)?, Some(*seconds))
        }
        [days, hours, minutes, seconds] => (
            parse_u(days)?,
            parse_u(hours)?,
            parse_u(minutes)?,
            Some(*seconds),
        ),
        _ => return None,
    };
    if hours > 23 || minutes > 59 {
        return None;
    }

    let (seconds, ticks) = match seconds_part {
        None => (0, 0),
        Some(sec) => match sec.split_once('.') {
            None => (parse_u(sec)?, 0),
            Some((whole, fraction)) => {
                if fraction.is_empty()
                    || fraction.len() > 7
                    || !fraction.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                let padded = format!("{fraction:0<7}");
                (parse_u(whole)?, padded.parse::<i64>().ok()?)
            }
        },
    };
    if seconds > 59 {
        return None;
    }

    let total_secs = days
        .checked_mul(86_400)?
        .checked_add(hours * 3_600 + minutes * 60 + seconds)?;
    let total_ticks = total_secs
        .checked_mul(TICKS_PER_SECOND)?
        .checked_add(ticks)?;
    let delta = TimeDelta::microseconds(total_ticks / 10)
        .checked_add(&TimeDelta::nanoseconds((total_ticks % 10) * 100))?;
    Some(if negative { -delta } else { delta })
}

fn parse_u(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn split_days(first: &str) -> Option<(i64, i64)> {
    match first.split_once('.') {
        Some((days, hours)) => Some((parse_u(days)?, parse_u(hours)?)),
        None => Some((0, parse_u(first)?)),
    }
}

/// A .NET `TimeSpan` stored as TEXT (e.g. `Commands.Duration`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DbTimeSpan(pub TimeDelta);

impl Type<Sqlite> for DbTimeSpan {
    fn type_info() -> SqliteTypeInfo {
        <String as Type<Sqlite>>::type_info()
    }

    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <String as Type<Sqlite>>::compatible(ty)
    }
}

impl<'q> Encode<'q, Sqlite> for DbTimeSpan {
    fn encode_by_ref(&self, buf: &mut Vec<SqliteArgumentValue<'q>>) -> Result<IsNull, BoxDynError> {
        <String as Encode<'q, Sqlite>>::encode(format_timespan(self.0), buf)
    }
}

impl<'r> Decode<'r, Sqlite> for DbTimeSpan {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        let text = <&str as Decode<'r, Sqlite>>::decode(value)?;
        parse_timespan(text)
            .map(DbTimeSpan)
            .ok_or_else(|| format!("invalid time span {text:?}").into())
    }
}
