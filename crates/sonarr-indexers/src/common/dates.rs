//! Date parsing: lenient feed dates (upstream `XElementExtensions.ParseDate`,
//! which relies on .NET's `DateTime.TryParse`) and the Newtonsoft-style
//! conversions of the JSON tracker APIs.

use std::sync::LazyLock;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use regex::Regex;

use crate::IndexerError;

/// Upstream `RemoveTimeZoneRegex`: a trailing named zone .NET can't parse.
static REMOVE_TIME_ZONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s[A-Z]{2,4}$").unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static NAMED_UTC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+(?:GMT|UTC|UT)$").unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static NUMERIC_OFFSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*(?:GMT|UTC)?([+-])(\d{2}):?(\d{2})$")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static WEEKDAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:mon|tue|wed|thu|fri|sat|sun)[a-z]*\.?,?\s*")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

const DATE_TIME_FORMATS: &[&str] = &[
    "%d %b %Y %H:%M:%S%.f",
    "%d %b %Y %H:%M:%S",
    "%d %b %Y %H:%M",
    "%d %B %Y %H:%M:%S",
    "%d %B %Y %H:%M",
    "%d-%b-%Y %H:%M:%S",
    "%b %d %Y %H:%M:%S",
    "%b %d, %Y %H:%M:%S",
    "%B %d, %Y %H:%M:%S",
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%dT%H:%M:%S%.f",
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%d %H:%M",
    "%Y-%m-%dT%H:%M",
    "%Y/%m/%d %H:%M:%S",
    "%Y/%m/%d %H:%M",
    "%m/%d/%Y %H:%M:%S",
    "%m/%d/%Y %I:%M:%S %p",
    "%m/%d/%Y %H:%M",
    "%m/%d/%Y %I:%M %p",
];

const DATE_FORMATS: &[&str] = &["%Y-%m-%d", "%Y/%m/%d", "%m/%d/%Y", "%d %b %Y", "%d %B %Y"];

fn parse_naive(s: &str) -> Option<NaiveDateTime> {
    DATE_TIME_FORMATS
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| {
            DATE_FORMATS
                .iter()
                .find_map(|f| NaiveDate::parse_from_str(s, f).ok())
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// Splits a trailing time zone off, returning the rest and the UTC offset
/// in seconds (0 when none is given: times are assumed to be UTC).
fn split_zone(s: &str) -> (&str, i64) {
    if let Some(m) = NAMED_UTC.find(s) {
        return (&s[..m.start()], 0);
    }
    if let Some(caps) = NUMERIC_OFFSET.captures(s) {
        let sign = if &caps[1] == "-" { -1 } else { 1 };
        let hours: i64 = caps[2].parse().unwrap_or(0);
        let minutes: i64 = caps[3].parse().unwrap_or(0);
        let start = caps.get(0).map_or(s.len(), |m| m.start());
        return (&s[..start], sign * (hours * 3600 + minutes * 60));
    }
    if let Some(rest) = s.strip_suffix(['Z', 'z']) {
        if rest.ends_with(|c: char| c.is_ascii_digit()) {
            return (rest, 0);
        }
    }
    (s, 0)
}

fn try_parse(s: &str) -> Option<DateTime<Utc>> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Some(d.with_timezone(&Utc));
    }
    let (rest, offset) = split_zone(t);
    let rest = WEEKDAY.replace(rest.trim(), "");
    let naive = parse_naive(rest.trim())?;
    let utc = naive.checked_sub_signed(Duration::seconds(offset))?;
    Some(Utc.from_utc_datetime(&utc))
}

/// Parses a feed date, converting it to UTC. Dates without a zone, or with a
/// named zone other than GMT/UTC, are taken as UTC (as upstream).
pub fn parse_date(date: &str) -> Result<DateTime<Utc>, IndexerError> {
    if let Some(d) = try_parse(date) {
        return Ok(d);
    }
    let stripped = REMOVE_TIME_ZONE.replace(date.trim(), "");
    try_parse(&stripped).ok_or_else(|| {
        tracing::warn!("Unable to parse date '{}'", date);
        IndexerError::Other(format!("Unable to parse date '{date}'"))
    })
}

/// Parses a JSON API date the way Newtonsoft + `ToUniversalTime()` would:
/// explicit offsets are honoured, offset-less times are taken as host local
/// time.
pub fn parse_json_date(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(value) {
        return Some(d.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(d) = DateTime::parse_from_str(value, fmt) {
            return Some(d.with_timezone(&Utc));
        }
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(value, fmt) {
            return Some(local_to_utc(naive));
        }
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(local_to_utc)
}

/// .NET `DateTime.ToUniversalTime()` on an unspecified-kind value: the time
/// is taken as host local time.
pub fn local_to_utc(naive: NaiveDateTime) -> DateTime<Utc> {
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&naive))
}

/// Unix seconds to UTC (the epoch when out of range).
pub fn from_unix(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Timelike};

    fn utc(s: &str) -> DateTime<Utc> {
        parse_date(s).unwrap()
    }

    // Upstream XElementExtensionsFixture.should_parse_date
    #[test]
    fn should_parse_date() {
        for s in [
            "Wed, 07 Aug 2013 20:37:48 +0000",
            "Wed, 07 Aug 2013 18:08:46 MST",
        ] {
            assert_eq!(utc(s).year(), 2013, "{s}");
        }
        assert_eq!(utc("Wed, 07 Aug 2013 18:08:46 MST").hour(), 18);
    }

    #[test]
    fn parses_common_feed_formats() {
        let expected = Utc.with_ymd_and_hms(2014, 9, 15, 18, 39, 0).unwrap();
        assert_eq!(utc("Mon, 15 Sep 2014 13:39:00 -0500"), expected);
        assert_eq!(utc("15 Sep 2014 21:39:00 +0300"), expected);
        assert_eq!(utc("Mon, 15 Sep 2014 18:39:00 GMT"), expected);
        assert_eq!(utc("Mon, 15 Sep 2014 18:39:00 UT"), expected);
        assert_eq!(utc("2014-09-15 18:39:00"), expected);
        assert_eq!(utc("2014-09-15T18:39:00Z"), expected);
        assert_eq!(utc("2014-09-15T20:39:00+02:00"), expected);
        assert_eq!(utc("Mon, 15 Sep 2014 18:39 -0000"), expected);
        assert_eq!(utc("Mon, 5 Jan 2015 10:00:00 +0000").day(), 5);
        assert_eq!(utc("Monday, 15 September 2014 18:39:00"), expected);
        assert_eq!(utc("Mon, 15 Sep 2014 18:39:00 EST"), expected);
        assert!(parse_date("not a date").is_err());
        assert!(parse_date("").is_err());
    }

    // Cases from the former Newznab-private date parser.
    #[test]
    fn parses_newznab_dates() {
        let at = |y, mo, d, h, mi, s| Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap();
        assert_eq!(
            utc("Mon, 27 Feb 2012 11:09:39 -0500"),
            at(2012, 2, 27, 16, 9, 39)
        );
        assert_eq!(
            utc("Sat, 31 Aug 2024 12:28:40 +0300"),
            at(2024, 8, 31, 9, 28, 40)
        );
        assert_eq!(
            utc("Mon, 27 Feb 2012 11:09:39 GMT"),
            at(2012, 2, 27, 11, 9, 39)
        );
        assert_eq!(
            utc("Mon, 27 Feb 2012 11:09:39 EST"),
            at(2012, 2, 27, 11, 9, 39)
        );
        assert_eq!(utc("2012-02-27 11:09:39"), at(2012, 2, 27, 11, 9, 39));
        assert_eq!(utc("2012-02-27T11:09:39+01:00"), at(2012, 2, 27, 10, 9, 39));
        assert!(parse_date("garbage").is_err());
    }

    #[test]
    fn parses_json_dates() {
        let d = parse_json_date("2015-04-04T20:30:46+0000").unwrap();
        assert_eq!(d.to_rfc3339(), "2015-04-04T20:30:46+00:00");
        assert!(parse_json_date("2015-04-04 20:30:46").is_some());
        assert!(parse_json_date("x").is_none());
        assert_eq!(from_unix(0).timestamp(), 0);
    }
}
