//! Upstream `SeriesStats/SeasonStatistics.cs`, `SeriesStatistics.cs` and
//! the aggregation in `SeriesStatisticsService.MapSeriesStatistics`. The
//! per-season rows come from the database crate (a SQL query); this module
//! holds the domain structs and the pure aggregation.

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use sonarr_parser::{Quality, ReleaseType};

use crate::ids::SeriesId;
use crate::models::QualityProfile;

/// One season's statistics, as the statistics query returns them (dates,
/// release groups, release types and qualities as raw strings).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeasonStatistics {
    pub series_id: SeriesId,
    pub season_number: i32,
    pub next_airing_string: Option<String>,
    pub previous_airing_string: Option<String>,
    pub last_aired_string: Option<String>,
    pub episode_file_count: i32,
    pub episode_count: i32,
    pub available_episode_count: i32,
    pub total_episode_count: i32,
    pub monitored_episode_count: i32,
    pub size_on_disk: i64,
    /// `|`-separated.
    pub release_groups_string: Option<String>,
    /// `|`-separated integers.
    pub release_types_string: Option<String>,
    /// `|`-separated quality ids.
    pub episode_file_qualities_string: Option<String>,
}

/// Parses a statistics date the way upstream's `DateTime.TryParse(..,
/// AssumeUniversal)` does for the formats SQLite produces.
pub fn parse_stats_date(value: Option<&str>) -> Option<DateTime<Utc>> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(value) {
        return Some(dt.with_timezone(&Utc));
    }

    const FORMATS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ];
    for format in FORMATS {
        if let Ok(dt) = NaiveDateTime::parse_from_str(value, format) {
            return Some(dt.and_utc());
        }
    }

    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc())
}

fn split_pipe(value: Option<&str>) -> impl Iterator<Item = &str> {
    value
        .unwrap_or_default()
        .split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

impl SeasonStatistics {
    pub fn next_airing(&self) -> Option<DateTime<Utc>> {
        parse_stats_date(self.next_airing_string.as_deref())
    }

    pub fn previous_airing(&self) -> Option<DateTime<Utc>> {
        parse_stats_date(self.previous_airing_string.as_deref())
    }

    pub fn last_aired(&self) -> Option<DateTime<Utc>> {
        parse_stats_date(self.last_aired_string.as_deref())
    }

    /// Distinct, non-blank release groups, sorted.
    pub fn release_groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = Vec::new();
        for g in self
            .release_groups_string
            .as_deref()
            .unwrap_or_default()
            .split('|')
            .filter(|g| !g.trim().is_empty())
        {
            if !groups.iter().any(|x| x == g) {
                groups.push(g.to_string());
            }
        }
        groups.sort();
        groups
    }

    /// Distinct known release types, in first-seen order.
    pub fn release_types(&self) -> Vec<ReleaseType> {
        let mut types = Vec::new();
        for t in split_pipe(self.release_types_string.as_deref())
            .filter_map(|s| s.parse::<i32>().ok())
            .filter_map(ReleaseType::from_i32)
        {
            if !types.contains(&t) {
                types.push(t);
            }
        }
        types
    }

    /// Distinct qualities, in first-seen order (unknown ids are skipped;
    /// upstream throws).
    pub fn episode_file_qualities(&self) -> Vec<Quality> {
        let mut qualities = Vec::new();
        for q in split_pipe(self.episode_file_qualities_string.as_deref())
            .filter_map(|s| s.parse::<i32>().ok())
            .filter_map(Quality::find_by_id)
        {
            if !qualities.contains(&q) {
                qualities.push(q);
            }
        }
        qualities
    }

    /// API `SeasonStatisticsResource.PercentOfEpisodes`.
    pub fn percent_of_episodes(&self) -> f64 {
        percent(self.episode_file_count, self.episode_count)
    }
}

/// Series statistics (`SeriesStatistics.cs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SeriesStatistics {
    pub series_id: SeriesId,
    pub next_airing: Option<DateTime<Utc>>,
    pub previous_airing: Option<DateTime<Utc>>,
    pub last_aired: Option<DateTime<Utc>>,
    pub episode_file_count: i32,
    pub episode_count: i32,
    pub total_episode_count: i32,
    pub monitored_episode_count: i32,
    pub size_on_disk: i64,
    pub release_groups: Vec<String>,
    pub release_types: Vec<ReleaseType>,
    pub episode_file_qualities: Vec<Quality>,
    pub season_statistics: Vec<SeasonStatistics>,
}

impl SeriesStatistics {
    /// API `SeriesStatisticsResource.PercentOfEpisodes`: files over
    /// (monitored, aired) episodes, in percent; 0 without episodes.
    pub fn percent_of_episodes(&self) -> f64 {
        percent(self.episode_file_count, self.episode_count)
    }
}

fn percent(files: i32, episodes: i32) -> f64 {
    if episodes == 0 {
        0.0
    } else {
        // Upstream divides in `decimal`; one correctly rounded f64
        // division of the exact product gives the double clients read.
        f64::from(files) * 100.0 / f64::from(episodes)
    }
}

/// Upstream `MapSeriesStatistics`: aggregates one series' season rows.
/// Returns the default (empty) statistics when there are no rows.
pub fn map_series_statistics(
    seasons: Vec<SeasonStatistics>,
    profile: Option<&QualityProfile>,
) -> SeriesStatistics {
    let Some(first) = seasons.first() else {
        return SeriesStatistics::default();
    };

    let mut release_groups: Vec<String> = Vec::new();
    for g in seasons.iter().flat_map(SeasonStatistics::release_groups) {
        if !release_groups.contains(&g) {
            release_groups.push(g);
        }
    }

    let mut release_types: Vec<ReleaseType> = Vec::new();
    for t in seasons.iter().flat_map(SeasonStatistics::release_types) {
        if !release_types.contains(&t) {
            release_types.push(t);
        }
    }
    release_types.sort_by_key(|t| t.as_i32());

    let mut qualities: Vec<Quality> = Vec::new();
    for q in seasons
        .iter()
        .flat_map(SeasonStatistics::episode_file_qualities)
    {
        if !qualities.contains(&q) {
            qualities.push(q);
        }
    }
    if let Some(profile) = profile {
        qualities.sort_by_key(|q| profile.get_index(q.id, false).index);
    }

    let next_airing = seasons
        .iter()
        .filter_map(SeasonStatistics::next_airing)
        .min();
    let previous_airing = seasons
        .iter()
        .filter_map(SeasonStatistics::previous_airing)
        .max();
    let last_aired = seasons
        .iter()
        .filter(|s| s.season_number > 0)
        .filter_map(SeasonStatistics::last_aired)
        .max();

    SeriesStatistics {
        series_id: first.series_id,
        next_airing,
        previous_airing,
        last_aired,
        episode_file_count: seasons.iter().map(|s| s.episode_file_count).sum(),
        episode_count: seasons.iter().map(|s| s.episode_count).sum(),
        total_episode_count: seasons.iter().map(|s| s.total_episode_count).sum(),
        monitored_episode_count: seasons.iter().map(|s| s.monitored_episode_count).sum(),
        size_on_disk: seasons.iter().map(|s| s.size_on_disk).sum(),
        release_groups,
        release_types,
        episode_file_qualities: qualities,
        season_statistics: seasons,
    }
}

/// Upstream `SeriesStatisticsService.SeriesStatistics()`: groups rows by
/// series (in first-seen order) and aggregates each, using the series'
/// quality profile to order qualities.
pub fn map_all_series_statistics<'p>(
    seasons: Vec<SeasonStatistics>,
    profile_for: impl Fn(SeriesId) -> Option<&'p QualityProfile>,
) -> Vec<SeriesStatistics> {
    let mut groups: Vec<(SeriesId, Vec<SeasonStatistics>)> = Vec::new();
    for s in seasons {
        match groups.iter_mut().find(|(id, _)| *id == s.series_id) {
            Some((_, list)) => list.push(s),
            None => groups.push((s.series_id, vec![s])),
        }
    }

    groups
        .into_iter()
        .map(|(id, list)| map_series_statistics(list, profile_for(id)))
        .collect()
}
