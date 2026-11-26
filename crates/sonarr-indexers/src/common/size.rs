//! Release size parsing (upstream `RssParser.ParseSize`).

use std::sync::LazyLock;

use regex::Regex;

use crate::IndexerError;

/// Upstream `ParseSizeRegex` without its look-around assertions, which are
/// checked by hand: `(?<!\.\d*)` before the value and `(?![\w/])` after the
/// unit.
static SIZE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^((?:\d+,)*\d+(?:\.\d{1,3})?)\W?([KMG]i?B)")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

fn preceded_by_decimal_point(s: &str, start: usize) -> bool {
    s[..start]
        .trim_end_matches(|c: char| c.is_numeric())
        .ends_with('.')
}

fn followed_by_word_or_slash(s: &str, end: usize) -> bool {
    s[end..]
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '/')
}

fn convert_to_bytes(value: f64, power: i32, binary_prefix: bool) -> i64 {
    let prefix: f64 = if binary_prefix { 1024.0 } else { 1000.0 };
    (value * prefix.powi(power)).round_ties_even() as i64
}

/// Parses a size like `"1.3 GB"`, `"398.62 MiB"`, `"7,162.1MB"` or a plain
/// byte count anywhere in `size` (first match wins). `KB`/`MB`/`GB` are
/// binary when `default_to_binary_prefix` is set. Returns 0 when no size is
/// found; errors only when a plain number does not fit in an `i64`.
pub fn parse_size(size: &str, default_to_binary_prefix: bool) -> Result<i64, IndexerError> {
    if size.trim().is_empty() {
        return Ok(0);
    }

    if size.chars().all(|c| c.is_ascii_digit()) {
        return size
            .parse::<i64>()
            .map_err(|e| IndexerError::Other(format!("Unable to parse size '{size}': {e}")));
    }

    for (start, _) in size.char_indices() {
        let Some(caps) = SIZE.captures(&size[start..]) else {
            continue;
        };
        let end = start + caps.get(0).map_or(0, |m| m.end());
        if preceded_by_decimal_point(size, start) || followed_by_word_or_slash(size, end) {
            continue;
        }

        let value: f64 = caps[1].replace(',', "").parse().unwrap_or(0.0);
        let result = match caps[2].to_ascii_lowercase().as_str() {
            "kb" => convert_to_bytes(value, 1, default_to_binary_prefix),
            "mb" => convert_to_bytes(value, 2, default_to_binary_prefix),
            "gb" => convert_to_bytes(value, 3, default_to_binary_prefix),
            "kib" => convert_to_bytes(value, 1, true),
            "mib" => convert_to_bytes(value, 2, true),
            "gib" => convert_to_bytes(value, 3, true),
            _ => value as i64,
        };
        return Ok(result);
    }

    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Upstream BasicRssParserFixture.should_parse_size
    #[test]
    fn should_parse_size() {
        for (s, expected) in [
            ("5.64 GB", 6055903887),
            ("5.54 GiB", 5948529705),
            ("398.62 MiB", 417983365),
            ("7,162.1MB", 7510006170),
            ("162.1MB", 169974170),
            ("398.62 MB", 417983365),
            ("845 MB", 886046720),
            ("7,162,100.0KB", 7333990400),
            ("12341234", 12341234),
        ] {
            assert_eq!(parse_size(s, true).unwrap(), expected, "{s}");
        }
    }

    // Upstream BasicRssParserFixture.should_not_parse_size
    #[test]
    fn should_not_parse_size() {
        for s in ["100 Kbps", "100 Kb/s", " 12341234", "12341234 other", ""] {
            assert_eq!(parse_size(s, true).unwrap(), 0, "{s:?}");
        }
    }

    #[test]
    fn finds_size_in_description() {
        assert_eq!(
            parse_size("Category: TV  Size: 1.37 GB Seeders: 3", true).unwrap(),
            1471026299
        );
        assert_eq!(parse_size("1.5 GB", false).unwrap(), 1_500_000_000);
        assert_eq!(parse_size("v1.2345 GB", true).unwrap(), 0);
    }
}
