//! Small numeric and text helpers ported from upstream `NzbDrone.Common`
//! (`NumberExtensions.SizeSuffix`, `Megabytes`), `NzbDrone.Core/Fluent.cs`
//! (`Round`) and the `ToString` overloads rejection messages rely on.

use chrono::{DateTime, Utc};

use crate::models::{CustomFormat, QualityProfile, QualityProfileQualityItem};

const SIZE_SUFFIXES: [&str; 9] = ["B", "KB", "MB", "GB", "TB", "PB", "EB", "ZB", "YB"];

/// Upstream `int.Megabytes()`.
pub fn megabytes(mb: i64) -> i64 {
    mb.saturating_mul(1024 * 1024)
}

/// Upstream `double.Megabytes()` (`Convert.ToInt64` rounds half to even).
pub fn megabytes_f64(mb: f64) -> i64 {
    (mb * 1024.0 * 1024.0).round_ties_even() as i64
}

/// Upstream `long.Round(level)`: rounds towards zero to a multiple of
/// `level`.
pub fn round_to(number: i64, level: i64) -> i64 {
    if level == 0 {
        return number;
    }
    (number / level) * level
}

/// Upstream `long.SizeSuffix()`, e.g. `"1.5 GB"` (one decimal, invariant
/// culture with thousands separators).
pub fn size_suffix(bytes: i64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    if bytes == i64::MIN {
        return format!("-{}", size_suffix(i64::MAX));
    }
    if bytes < 0 {
        return format!("-{}", size_suffix(bytes.abs()));
    }

    let value = bytes as f64;
    let mag = (value.ln() / 1024f64.ln()) as usize;
    let mag = mag.min(SIZE_SUFFIXES.len() - 1);
    let adjusted = value / 1024f64.powi(mag as i32);

    format!("{} {}", format_n1(adjusted), SIZE_SUFFIXES[mag])
}

/// .NET `"{0:n1}"`: one decimal (midpoint away from zero) with `,` group
/// separators.
fn format_n1(value: f64) -> String {
    let tenths = (value * 10.0).round() as i128;
    let negative = tenths < 0;
    let tenths = tenths.abs();
    let int_part = (tenths / 10).to_string();
    let frac = tenths % 10;

    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (i, c) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }

    format!("{}{grouped}.{frac}", if negative { "-" } else { "" })
}

/// Upstream `IEnumerable<CustomFormat>.ConcatToString()`: names joined by
/// `", "`.
pub fn concat_formats(formats: &[CustomFormat]) -> String {
    formats
        .iter()
        .map(|f| f.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Upstream `QualityProfile.CalculateCustomFormatScore(List<CustomFormat>)`.
pub fn custom_format_score(profile: &QualityProfile, formats: &[CustomFormat]) -> i32 {
    let ids: Vec<_> = formats.iter().map(|f| f.id).collect();
    profile.calculate_custom_format_score(&ids)
}

/// Upstream `QualityProfileQualityItem.ToString()`: `"Name (q1, q2)"` for a
/// group, the quality name otherwise.
pub fn quality_item_display(item: &QualityProfileQualityItem) -> String {
    let qualities = item
        .qualities()
        .iter()
        .map(|q| q.name)
        .collect::<Vec<_>>()
        .join(", ");

    match item.name.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(name) => format!("{name} ({qualities})"),
        None => qualities,
    }
}

/// Upstream `qualityProfile.Items[qualityProfile.GetIndex(id).Index]`
/// rendered for a message (empty when the profile has no items).
pub fn profile_item_display(profile: &QualityProfile, id: i32) -> String {
    profile
        .items
        .get(profile.get_index(id, false).index)
        .map(quality_item_display)
        .unwrap_or_default()
}

/// A date as .NET's invariant culture prints a `DateTime`
/// (`MM/dd/yyyy HH:mm:ss`).
pub fn format_date_time(value: DateTime<Utc>) -> String {
    value.format("%m/%d/%Y %H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_suffix_matches_upstream() {
        assert_eq!(size_suffix(0), "0 B");
        assert_eq!(size_suffix(1023), "1,023.0 B");
        assert_eq!(size_suffix(megabytes(1500)), "1.5 GB");
        assert_eq!(size_suffix(-megabytes(100)), "-100.0 MB");
    }

    #[test]
    fn round_to_truncates_towards_zero() {
        assert_eq!(round_to(megabytes(250), megabytes(200)), megabytes(200));
        assert_eq!(round_to(-megabytes(250), megabytes(200)), -megabytes(200));
    }
}
