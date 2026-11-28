//! Pure parts of upstream `SeriesStatsTests/SeriesStatisticsFixture`
//! (the SQL query itself belongs to the database crate): season-statistic
//! parsing and `SeriesStatisticsService.MapSeriesStatistics` aggregation,
//! plus the API's `PercentOfEpisodes`.

use chrono::{TimeZone, Utc};
use sonarr_core::ids::SeriesId;
use sonarr_core::models::{QualityProfile, QualityProfileQualityItem};
use sonarr_core::tv::stats::{
    map_all_series_statistics, map_series_statistics, parse_stats_date, SeasonStatistics,
};
use sonarr_parser::{Quality, ReleaseType};

fn season(series: i32, number: i32) -> SeasonStatistics {
    SeasonStatistics {
        series_id: SeriesId::new(series),
        season_number: number,
        ..Default::default()
    }
}

#[test]
fn should_get_stats_for_series() {
    let mut s1 = season(1, 1);
    s1.next_airing_string = Some("2024-06-20 01:00:00".into());
    s1.episode_count = 2;
    s1.episode_file_count = 1;
    s1.total_episode_count = 3;
    s1.monitored_episode_count = 2;
    s1.size_on_disk = 100;
    let mut s2 = season(1, 2);
    s2.next_airing_string = Some("2024-06-18T01:00:00Z".into());
    s2.episode_count = 2;
    s2.episode_file_count = 2;
    s2.size_on_disk = 50;

    let stats = map_series_statistics(vec![s1, s2], None);

    assert_eq!(stats.series_id, SeriesId::new(1));
    assert_eq!(
        stats.next_airing,
        Utc.with_ymd_and_hms(2024, 6, 18, 1, 0, 0).single()
    );
    assert_eq!(stats.previous_airing, None);
    assert_eq!(stats.episode_count, 4);
    assert_eq!(stats.episode_file_count, 3);
    assert_eq!(stats.total_episode_count, 3);
    assert_eq!(stats.monitored_episode_count, 2);
    assert_eq!(stats.size_on_disk, 150);
    assert!((stats.percent_of_episodes() - 75.0).abs() < f64::EPSILON);
    assert_eq!(stats.season_statistics.len(), 2);
}

#[test]
fn previous_airing_and_last_aired_ignore_specials_for_last_aired() {
    let mut special = season(1, 0);
    special.previous_airing_string = Some("2024-05-01".into());
    special.last_aired_string = Some("2024-05-01".into());
    let mut regular = season(1, 1);
    regular.previous_airing_string = Some("2024-04-01".into());
    regular.last_aired_string = Some("2024-04-01".into());

    let stats = map_series_statistics(vec![special, regular], None);

    assert_eq!(
        stats.previous_airing,
        Utc.with_ymd_and_hms(2024, 5, 1, 0, 0, 0).single()
    );
    assert_eq!(
        stats.last_aired,
        Utc.with_ymd_and_hms(2024, 4, 1, 0, 0, 0).single()
    );
}

#[test]
fn should_return_empty_statistics_without_rows() {
    let stats = map_series_statistics(Vec::new(), None);
    assert_eq!(stats.series_id, SeriesId::default());
    assert!((stats.percent_of_episodes()).abs() < f64::EPSILON);
}

#[test]
fn release_groups_types_and_qualities_are_distinct() {
    let mut s1 = season(1, 1);
    s1.release_groups_string = Some("B|A||B".into());
    s1.release_types_string = Some("3|1|9".into());
    s1.episode_file_qualities_string =
        Some(format!("{}|{}", Quality::HDTV_720P.id, Quality::SDTV.id));
    let mut s2 = season(1, 2);
    s2.release_groups_string = Some("A|C".into());
    s2.release_types_string = Some("1".into());
    s2.episode_file_qualities_string = Some(format!("{}", Quality::SDTV.id));

    assert_eq!(s1.release_groups(), vec!["A".to_string(), "B".to_string()]);
    assert_eq!(
        s1.release_types(),
        vec![ReleaseType::SeasonPack, ReleaseType::SingleEpisode]
    );

    let profile = QualityProfile {
        items: vec![
            QualityProfileQualityItem {
                quality: Some(Quality::SDTV),
                ..Default::default()
            },
            QualityProfileQualityItem {
                quality: Some(Quality::HDTV_720P),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let stats = map_series_statistics(vec![s1, s2], Some(&profile));

    assert_eq!(
        stats.release_groups,
        vec!["A".to_string(), "B".to_string(), "C".to_string()]
    );
    assert_eq!(
        stats.release_types,
        vec![ReleaseType::SingleEpisode, ReleaseType::SeasonPack]
    );
    assert_eq!(
        stats.episode_file_qualities,
        vec![Quality::SDTV, Quality::HDTV_720P]
    );
}

#[test]
fn groups_rows_by_series() {
    let all = map_all_series_statistics(vec![season(2, 1), season(1, 1), season(2, 2)], |_| None);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].series_id, SeriesId::new(2));
    assert_eq!(all[0].season_statistics.len(), 2);
}

#[test]
fn parses_sqlite_dates_as_utc() {
    assert_eq!(
        parse_stats_date(Some("2024-01-02 03:04:05.123")),
        Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5)
            .single()
            .map(|d| d + chrono::Duration::milliseconds(123))
    );
    assert_eq!(parse_stats_date(Some("")), None);
    assert_eq!(parse_stats_date(Some("garbage")), None);
    assert_eq!(parse_stats_date(None), None);
}

#[test]
fn season_percent_of_episodes() {
    let mut s = season(1, 1);
    assert!((s.percent_of_episodes()).abs() < f64::EPSILON);
    s.episode_count = 4;
    s.episode_file_count = 1;
    assert!((s.percent_of_episodes() - 25.0).abs() < f64::EPSILON);
    // Real Sonarr 4.0.20 (decimal arithmetic) reads back as
    // 7.142857142857143 and 33.333333333333336; `1/14*100` in f64 is one
    // ulp below.
    s.episode_count = 14;
    assert_eq!(s.percent_of_episodes().to_string(), "7.142857142857143");
    s.episode_count = 3;
    assert_eq!(s.percent_of_episodes().to_string(), "33.333333333333336");
}
