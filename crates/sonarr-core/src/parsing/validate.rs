//! Upstream `Parser/ValidateParsedEpisodeInfo.cs`.

use tracing::{debug, warn};

use crate::models::{ParsedEpisodeInfo, Series, SeriesType};

/// Upstream `ValidateForSeriesType`: a daily-style parse result is invalid
/// for a standard series. Logs a warning (or a debug message when
/// `warn_if_invalid` is `false`) when invalid.
pub fn validate_for_series_type(
    parsed_episode_info: &ParsedEpisodeInfo,
    series: &Series,
    warn_if_invalid: bool,
) -> bool {
    if parsed_episode_info.is_daily() && series.series_type == SeriesType::Standard {
        if warn_if_invalid {
            warn!("Found daily-style episode for non-daily series: {}", series);
        } else {
            debug!("Found daily-style episode for non-daily series: {}", series);
        }
        return false;
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_parse_is_invalid_for_standard_series_only() {
        let daily = ParsedEpisodeInfo {
            air_date: Some("2024-01-01".to_string()),
            ..Default::default()
        };
        let standard = Series::default();
        let daily_series = Series {
            series_type: SeriesType::Daily,
            ..Default::default()
        };
        let anime = Series {
            series_type: SeriesType::Anime,
            ..Default::default()
        };

        assert!(!validate_for_series_type(&daily, &standard, true));
        assert!(validate_for_series_type(&daily, &daily_series, true));
        assert!(validate_for_series_type(&daily, &anime, false));
        assert!(validate_for_series_type(
            &ParsedEpisodeInfo::default(),
            &standard,
            true
        ));
    }
}
