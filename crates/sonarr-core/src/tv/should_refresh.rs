//! Upstream `Tv/ShouldRefreshSeries.cs`: whether a scheduled refresh should
//! fetch a series' metadata again.

use chrono::{DateTime, Duration, Utc};

use crate::models::{Episode, Series, SeriesStatus};

/// Upstream `ShouldRefresh`, given the series' episodes.
pub fn should_refresh_series(series: &Series, episodes: &[Episode], now: DateTime<Utc>) -> bool {
    // C# `null < x` and `null >= x` are both false.
    if series
        .last_info_sync
        .is_some_and(|sync| sync < now - Duration::days(30))
    {
        tracing::trace!(
            "Series {} last updated more than 30 days ago, should refresh.",
            series.title
        );
        return true;
    }

    let aired_without_title = episodes.iter().any(|e| {
        e.season_number > 0 && e.air_date_utc.is_some_and(|a| a < now) && e.title == "TBA"
    });

    if aired_without_title {
        tracing::trace!(
            "Series {} with at least one aired episode with TBA title, should refresh.",
            series.title
        );
        return true;
    }

    if series
        .last_info_sync
        .is_some_and(|sync| sync >= now - Duration::hours(6))
    {
        tracing::trace!(
            "Series {} last updated less than 6 hours ago, should not be refreshed.",
            series.title
        );
        return false;
    }

    if series.status != SeriesStatus::Ended {
        tracing::trace!("Series {} is not ended, should refresh.", series.title);
        return true;
    }

    let last_air = episodes.iter().filter_map(|e| e.air_date_utc).max();

    if last_air.is_some_and(|a| a > now - Duration::days(30)) {
        tracing::trace!(
            "Last episode in {} aired less than 30 days ago, should refresh.",
            series.title
        );
        return true;
    }

    tracing::trace!(
        "Series {} ended long ago, should not be refreshed.",
        series.title
    );
    false
}
