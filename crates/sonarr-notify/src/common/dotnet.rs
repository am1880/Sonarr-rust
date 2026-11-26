//! Helpers that reproduce how upstream (.NET / Newtonsoft.Json) formats
//! values: dates, HTML encoding, enum names, paths, season lists and
//! indexer flags.

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};
use serde::Serializer;

/// Newtonsoft.Json's ISO format for a UTC `DateTime`
/// (`yyyy-MM-ddTHH:mm:ss.FFFFFFFZ`: up to 7 fraction digits, trailing zeros
/// trimmed, no fraction when it is zero).
pub(crate) fn newtonsoft_date(dt: &DateTime<Utc>) -> String {
    let mut out = dt.format("%Y-%m-%dT%H:%M:%S").to_string();
    let ticks = dt.nanosecond() % 1_000_000_000 / 100;
    if ticks > 0 {
        let frac = format!("{ticks:07}");
        out.push('.');
        out.push_str(frac.trim_end_matches('0'));
    }
    out.push('Z');
    out
}

/// .NET round-trip format (`DateTime.UtcNow.ToString("O")`): always seven
/// fraction digits.
pub(crate) fn round_trip_date(dt: &DateTime<Utc>) -> String {
    let ticks = dt.nanosecond() % 1_000_000_000 / 100;
    format!("{}.{ticks:07}Z", dt.format("%Y-%m-%dT%H:%M:%S"))
}

/// `DateTime.ToString()` under the invariant culture
/// (`MM/dd/yyyy HH:mm:ss`).
pub(crate) fn invariant_date<Tz: TimeZone>(dt: &DateTime<Tz>) -> String {
    format!(
        "{:02}/{:02}/{:04} {:02}:{:02}:{:02}",
        dt.month(),
        dt.day(),
        dt.year(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// `DateTime.Now` formatted as [`invariant_date`].
pub(crate) fn invariant_now() -> String {
    invariant_date(&Local::now())
}

/// Serde helper: `Option<DateTime<Utc>>` as [`newtonsoft_date`].
pub(crate) fn serialize_opt_date<S: Serializer>(
    value: &Option<DateTime<Utc>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(dt) => serializer.serialize_str(&newtonsoft_date(dt)),
        None => serializer.serialize_none(),
    }
}

/// Serde helper: non-nullable `DateTime` (`None` serialises as
/// `DateTime.MinValue`, like upstream's default).
pub(crate) fn serialize_date_or_min<S: Serializer>(
    value: &Option<DateTime<Utc>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(dt) => serializer.serialize_str(&newtonsoft_date(dt)),
        None => serializer.serialize_str("0001-01-01T00:00:00Z"),
    }
}

/// `System.Web.HttpUtility.HtmlEncode`: escapes `<`, `>`, `&`, `"`, `'` and
/// encodes U+00A0..=U+00FF as numeric entities.
pub(crate) fn html_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{a0}'..='\u{ff}' => {
                out.push_str("&#");
                out.push_str(&(c as u32).to_string());
                out.push(';');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Upper-cases the first character (camelCase enum name -> .NET
/// `Enum.ToString()`).
pub(crate) fn pascal_case(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// .NET `Path.Combine` for the simple case of a root and a relative path.
pub(crate) fn path_combine(root: &str, relative: &str) -> String {
    if root.is_empty() {
        return relative.to_string();
    }
    if relative.is_empty() {
        return root.to_string();
    }
    if relative.starts_with('/') || relative.starts_with('\\') {
        return relative.to_string();
    }
    if root.ends_with('/') || root.ends_with('\\') {
        format!("{root}{relative}")
    } else {
        format!("{root}/{relative}")
    }
}

/// .NET `Path.GetDirectoryName`.
pub(crate) fn directory_name(path: &str) -> Option<String> {
    let trimmed = path;
    let idx = trimmed.rfind(['/', '\\'])?;
    if idx == 0 {
        return Some(trimmed[..1].to_string());
    }
    Some(trimmed[..idx].to_string())
}

/// Season numbers as upstream's `SeasonNumbersFormatter.Format`.
pub(crate) fn format_season_numbers(seasons: &[i32]) -> String {
    let mut seasons = seasons.to_vec();
    seasons.sort_unstable();
    seasons.dedup();
    match seasons.as_slice() {
        [] => String::new(),
        [one] => format!("Season {one}"),
        [first, .., last] if (last - first + 1) as usize == seasons.len() => {
            format!("Seasons {first}-{last}")
        }
        _ => format!(
            "Seasons {}",
            seasons
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Formats an `f64` the way .NET formats a `decimal` with
/// `ToString()` (no exponent, shortest form).
pub(crate) fn decimal_string(value: f64) -> String {
    let s = format!("{value}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// Upstream `IndexerFlags` enum value names in declaration order, with
/// their bit values.
pub(crate) const INDEXER_FLAGS: &[(&str, u32)] = &[
    ("Freeleech", 1),
    ("Halfleech", 2),
    ("DoubleUpload", 4),
    ("Internal", 8),
    ("Scene", 16),
    ("Freeleech75", 32),
    ("Freeleech25", 64),
    ("Nuked", 128),
    ("Subtitles", 256),
];

/// `IndexerFlags.ToString()` for a set of flag names: `"0"` when empty,
/// otherwise the names joined with `", "` in declaration order.
pub(crate) fn indexer_flags_string(flags: &[String]) -> String {
    if flags.is_empty() {
        return "0".to_string();
    }
    let mut known: Vec<&str> = INDEXER_FLAGS
        .iter()
        .filter(|(name, _)| flags.iter().any(|f| f.eq_ignore_ascii_case(name)))
        .map(|(name, _)| *name)
        .collect();
    // Keep unknown names rather than dropping them.
    for f in flags {
        if !INDEXER_FLAGS
            .iter()
            .any(|(name, _)| f.eq_ignore_ascii_case(name))
        {
            known.push(f.as_str());
        }
    }
    known.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn newtonsoft_dates() {
        let dt = Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap();
        assert_eq!(newtonsoft_date(&dt), "2024-01-02T03:04:05Z");
        let dt = dt + chrono::Duration::milliseconds(120);
        assert_eq!(newtonsoft_date(&dt), "2024-01-02T03:04:05.12Z");
        assert_eq!(round_trip_date(&dt), "2024-01-02T03:04:05.1200000Z");
        assert_eq!(invariant_date(&dt), "01/02/2024 03:04:05");
    }

    #[test]
    fn html_encoding() {
        assert_eq!(
            html_encode("<b>Tom & 'Jerry'</b> \"é\""),
            "&lt;b&gt;Tom &amp; &#39;Jerry&#39;&lt;/b&gt; &quot;&#233;&quot;"
        );
        assert_eq!(html_encode("日本"), "日本");
    }

    #[test]
    fn season_numbers() {
        assert_eq!(format_season_numbers(&[1]), "Season 1");
        assert_eq!(format_season_numbers(&[2, 1, 3]), "Seasons 1-3");
        assert_eq!(format_season_numbers(&[1, 3]), "Seasons 1, 3");
    }

    #[test]
    fn paths() {
        assert_eq!(path_combine("/tv/Show", "S01/e.mkv"), "/tv/Show/S01/e.mkv");
        assert_eq!(path_combine("/tv/Show/", "e.mkv"), "/tv/Show/e.mkv");
        assert_eq!(
            directory_name("/downloads/x/file.mkv").as_deref(),
            Some("/downloads/x")
        );
        assert_eq!(directory_name("file.mkv"), None);
    }

    #[test]
    fn flags_and_decimals() {
        assert_eq!(indexer_flags_string(&[]), "0");
        assert_eq!(
            indexer_flags_string(&["Halfleech".into(), "Freeleech".into()]),
            "Freeleech, Halfleech"
        );
        assert_eq!(decimal_string(5.1), "5.1");
        assert_eq!(decimal_string(2.0), "2");
    }
}
