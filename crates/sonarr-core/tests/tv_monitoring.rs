//! Ports of upstream `TvTests/EpisodeMonitoredServiceTests/*`
//! (`SetEpisodeMontitoredFixture`, `LegacySetEpisodeMontitoredFixture`)
//! and `EpisodeRepositoryTests/SetEpisodeMonitoredBySeriesFixture` (whose
//! monitor-type rules live in core here).

mod tv_common;

use chrono::Duration;
use sonarr_core::ids::{EpisodeFileId, EpisodeId};
use sonarr_core::models::{Episode, MonitorType, Series, SeriesStatus};
use sonarr_core::tv::events::TvEvent;
use sonarr_core::tv::monitoring::{
    apply_monitor_type, first_and_last_season, legacy_set_episode_monitored,
    recalculate_season_monitoring, EpisodeMonitoredService, MonitoringOptions, MonitoringOutcome,
};
use std::collections::BTreeMap;
use tv_common::*;

// --- SetEpisodeMontitoredFixture -------------------------------------------

fn monitored_series() -> Series {
    Series {
        status: SeriesStatus::Continuing,
        seasons: vec![season(0, true), season(1, true), season(2, true)],
        ..series()
    }
}

fn season_monitored(series: &Series, number: i32) -> bool {
    series
        .season(number)
        .map(|s| s.monitored)
        .unwrap_or_default()
}

fn harness_with(series: Series) -> (Harness, EpisodeMonitoredService) {
    let h = Harness::new(vec![series], Vec::new());
    let svc = EpisodeMonitoredService::new(h.service.clone(), h.episodes.clone());
    (h, svc)
}

#[tokio::test]
async fn should_update_series_without_changing_episodes_when_options_are_null() {
    let mut s = monitored_series();
    let (h, svc) = harness_with(s.clone());

    let outcome = svc
        .set_episode_monitored_status(&mut s, None, now())
        .await
        .unwrap();

    assert_eq!(outcome, MonitoringOutcome::SeriesOnly);
    assert_eq!(h.series.updates().len(), 1);
    assert!(h.episodes.calls().is_empty());
}

#[tokio::test]
async fn should_do_nothing_when_skip() {
    let mut s = monitored_series();
    let (h, svc) = harness_with(s.clone());

    let outcome = svc
        .set_episode_monitored_status(
            &mut s,
            Some(MonitoringOptions::new(MonitorType::Skip)),
            now(),
        )
        .await
        .unwrap();

    assert_eq!(outcome, MonitoringOutcome::Skipped);
    assert!(h.series.updates().is_empty());
    assert!(h.episodes.calls().is_empty());
}

#[test]
fn should_apply_monitored_status_with_first_and_last_season() {
    assert_eq!(first_and_last_season(&monitored_series()), (1, 2));
}

#[test]
fn should_monitor_last_season_when_monitoring_all() {
    let mut s = monitored_series();
    recalculate_season_monitoring(&mut s, MonitorType::All, &[1, 2]);
    assert!(season_monitored(&s, 2));
}

#[test]
fn should_monitor_last_season_when_monitoring_future_and_series_continuing() {
    let mut s = monitored_series();
    s.status = SeriesStatus::Continuing;
    recalculate_season_monitoring(&mut s, MonitorType::Future, &[1, 2]);
    assert!(season_monitored(&s, 2));
}

#[test]
fn should_monitor_last_season_when_monitoring_future_and_series_upcoming() {
    let mut s = monitored_series();
    s.status = SeriesStatus::Upcoming;
    recalculate_season_monitoring(&mut s, MonitorType::Future, &[1, 2]);
    assert!(season_monitored(&s, 2));
}

#[test]
fn should_not_monitor_last_season_when_monitoring_future_and_series_ended() {
    let mut s = monitored_series();
    s.status = SeriesStatus::Ended;
    recalculate_season_monitoring(&mut s, MonitorType::Future, &[]);
    assert!(!season_monitored(&s, 2));
}

#[test]
fn should_not_monitor_first_season_when_monitoring_pilot() {
    let mut s = monitored_series();
    recalculate_season_monitoring(&mut s, MonitorType::Pilot, &[1]);
    assert!(!season_monitored(&s, 1));
}

#[test]
fn should_monitor_season_with_monitored_episodes() {
    let mut s = monitored_series();
    recalculate_season_monitoring(&mut s, MonitorType::Missing, &[1]);
    assert!(season_monitored(&s, 1));
    assert!(!season_monitored(&s, 2));
}

#[test]
fn should_unmonitor_seasons_without_monitored_episodes() {
    let mut s = monitored_series();
    recalculate_season_monitoring(&mut s, MonitorType::None, &[]);
    assert!(!season_monitored(&s, 0));
    assert!(!season_monitored(&s, 1));
    assert!(!season_monitored(&s, 2));
}

#[test]
fn should_monitor_specials_season_when_specials_have_monitored_episodes() {
    let mut s = monitored_series();
    recalculate_season_monitoring(&mut s, MonitorType::MonitorSpecials, &[0]);
    assert!(season_monitored(&s, 0));
}

#[tokio::test]
async fn applies_monitor_type_to_stored_episodes_and_seasons() {
    let mut s = monitored_series();
    let mut eps = vec![given_episode(1, 1, false, Some(-1), false)];
    eps.push(given_episode(2, 1, true, Some(-1), true));
    for e in &mut eps {
        e.series_id = s.id;
    }
    let h = Harness::new(vec![s.clone()], eps);
    let svc = EpisodeMonitoredService::new(h.service.clone(), h.episodes.clone());

    let outcome = svc
        .set_episode_monitored_status(
            &mut s,
            Some(MonitoringOptions::new(MonitorType::Missing)),
            now(),
        )
        .await
        .unwrap();

    assert_eq!(outcome, MonitoringOutcome::Applied);
    let stored: BTreeMap<i32, bool> = h
        .episodes
        .snapshot()
        .iter()
        .map(|e| (e.season_number, e.monitored))
        .collect();
    assert!(stored[&1]);
    assert!(!stored[&2]);
    assert!(season_monitored(&s, 1));
    assert!(!season_monitored(&s, 2));
    assert!(h
        .events
        .events()
        .iter()
        .any(|e| matches!(e, TvEvent::SeriesEdited { .. })));
}

// --- LegacySetEpisodeMontitoredFixture --------------------------------------

struct Legacy {
    series: Series,
    episodes: Vec<Episode>,
}

fn legacy_setup() -> Legacy {
    let series = Series {
        seasons: (1..=4).map(|n| season(n, true)).collect(),
        ..series()
    };

    let mut episodes = episodes(4);
    for e in &mut episodes {
        e.monitored = true;
        e.air_date_utc = Some(now() - Duration::days(7));
    }
    // Missing
    episodes[0].episode_file_id = EpisodeFileId::new(0);
    // Has file
    episodes[1].episode_file_id = EpisodeFileId::new(1);
    // Future
    episodes[2].episode_file_id = EpisodeFileId::new(0);
    episodes[2].air_date_utc = Some(now() + Duration::days(7));
    // Future/TBA
    episodes[3].episode_file_id = EpisodeFileId::new(0);
    episodes[3].air_date_utc = None;

    Legacy { series, episodes }
}

fn given_specials(l: &mut Legacy) {
    for e in &mut l.episodes {
        e.season_number = 0;
    }
    l.series.seasons = vec![season(0, false)];
}

fn run_legacy(l: &mut Legacy, options: MonitoringOptions) {
    legacy_set_episode_monitored(&mut l.series, &mut l.episodes, &options, now());
}

fn options(with_files: bool, without_files: bool) -> MonitoringOptions {
    MonitoringOptions {
        ignore_episodes_with_files: with_files,
        ignore_episodes_without_files: without_files,
        monitor: MonitorType::Unknown,
    }
}

#[tokio::test]
async fn should_be_able_to_monitor_series_without_changing_episodes() {
    let l = legacy_setup();
    let mut s = l.series.clone();
    let (h, svc) = harness_with(s.clone());

    svc.set_episode_monitored_status(&mut s, None, now())
        .await
        .unwrap();

    assert_eq!(h.series.updates().len(), 1);
    assert!(h.episodes.calls().is_empty());
}

#[tokio::test]
async fn should_be_able_to_monitor_all_episodes() {
    let l = legacy_setup();
    let mut s = l.series.clone();
    let h = Harness::new(vec![s.clone()], l.episodes.clone());
    let svc = EpisodeMonitoredService::new(h.service.clone(), h.episodes.clone());

    let outcome = svc
        .set_episode_monitored_status(&mut s, Some(MonitoringOptions::default()), now())
        .await
        .unwrap();

    assert_eq!(outcome, MonitoringOutcome::Legacy);
    assert!(h.episodes.snapshot().iter().all(|e| e.monitored));
}

#[test]
fn should_be_able_to_monitor_missing_episodes_only() {
    let mut l = legacy_setup();
    run_legacy(&mut l, options(true, false));

    assert!(l
        .episodes
        .iter()
        .filter(|e| !e.has_file())
        .all(|e| e.monitored));
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.has_file())
        .all(|e| !e.monitored));
}

#[test]
fn should_be_able_to_monitor_new_episodes_only() {
    let mut l = legacy_setup();
    run_legacy(&mut l, options(true, true));

    let now = now();
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.air_date_utc.is_some_and(|a| a > now))
        .all(|e| e.monitored));
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.air_date_utc.is_none())
        .all(|e| e.monitored));
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.air_date_utc.is_some_and(|a| a < now))
        .all(|e| !e.monitored));
}

#[test]
fn should_not_monitor_missing_specials() {
    let mut l = legacy_setup();
    given_specials(&mut l);
    run_legacy(&mut l, options(true, false));
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.season_number == 0)
        .all(|e| !e.monitored));
}

#[test]
fn should_not_monitor_new_specials() {
    let mut l = legacy_setup();
    given_specials(&mut l);
    run_legacy(&mut l, options(true, true));
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.season_number == 0)
        .all(|e| !e.monitored));
}

#[test]
fn should_not_monitor_season_when_all_episodes_are_monitored_except_latest_season() {
    let mut l = legacy_setup();
    l.series.seasons = vec![season(1, true), season(2, true)];
    l.episodes = episodes(5);
    for e in &mut l.episodes {
        e.season_number = 1;
        e.episode_file_id = EpisodeFileId::new(0);
        e.air_date_utc = Some(now() - Duration::days(5));
    }
    if let Some(last) = l.episodes.last_mut() {
        last.season_number = 2;
    }

    run_legacy(&mut l, options(false, true));

    assert!(season_monitored(&l.series, 2));
    assert!(!season_monitored(&l.series, 1));
}

#[test]
fn should_ignore_episodes_when_season_is_not_monitored() {
    let mut l = legacy_setup();
    for s in &mut l.series.seasons {
        s.monitored = false;
    }
    run_legacy(&mut l, MonitoringOptions::default());
    assert!(l.episodes.iter().all(|e| !e.monitored));
}

#[test]
fn should_should_not_monitor_episodes_if_season_is_not_monitored() {
    let mut l = legacy_setup();
    l.series = Series {
        seasons: vec![season(1, true), season(2, false)],
        ..series()
    };
    l.episodes = episodes(10);
    for (i, e) in l.episodes.iter_mut().enumerate() {
        e.monitored = true;
        e.episode_file_id = EpisodeFileId::new(0);
        e.air_date_utc = Some(now() - Duration::days(7));
        e.season_number = if i < 5 { 1 } else { 2 };
    }

    run_legacy(&mut l, options(true, false));

    assert!(l
        .episodes
        .iter()
        .filter(|e| e.season_number == 1)
        .all(|e| e.monitored));
    assert!(l
        .episodes
        .iter()
        .filter(|e| e.season_number == 2)
        .all(|e| !e.monitored));
    assert!(season_monitored(&l.series, 1));
    assert!(!season_monitored(&l.series, 2));
}

// --- SetEpisodeMonitoredBySeriesFixture ------------------------------------

fn given_episode(
    season_number: i32,
    episode_number: i32,
    has_file: bool,
    air_days: Option<i64>,
    monitored: bool,
) -> Episode {
    Episode {
        season_number,
        episode_number,
        episode_file_id: EpisodeFileId::new(i32::from(has_file)),
        air_date_utc: air_days.map(|d| now() + Duration::days(d)),
        monitored,
        ..Default::default()
    }
}

fn apply(episodes: &mut [Episode], monitor: MonitorType, first: i32, last: i32) -> Vec<i32> {
    for (i, e) in episodes.iter_mut().enumerate() {
        e.id = EpisodeId::new(i32::try_from(i).unwrap() + 1);
    }
    apply_monitor_type(episodes, monitor, first, last, now())
}

fn monitored(episodes: &[Episode]) -> Vec<bool> {
    episodes.iter().map(|e| e.monitored).collect()
}

#[test]
fn should_monitor_all_regular_episodes_and_unmonitor_specials_for_all() {
    let mut e = vec![
        given_episode(0, 1, false, Some(-1), true),
        given_episode(1, 1, false, Some(-1), false),
        given_episode(2, 1, true, Some(-1), false),
    ];
    apply(&mut e, MonitorType::All, 1, 2);
    assert_eq!(monitored(&e), vec![false, true, true]);
}

#[test]
fn should_unmonitor_everything_for_none() {
    let mut e = vec![
        given_episode(0, 1, false, Some(-1), true),
        given_episode(1, 1, true, Some(-1), true),
    ];
    let seasons = apply(&mut e, MonitorType::None, 1, 2);
    assert_eq!(monitored(&e), vec![false, false]);
    assert!(seasons.is_empty());
}

#[test]
fn should_monitor_only_episodes_without_files_for_missing() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), false),
        given_episode(1, 2, true, Some(-1), true),
    ];
    apply(&mut e, MonitorType::Missing, 1, 1);
    assert_eq!(monitored(&e), vec![true, false]);
}

#[test]
fn should_monitor_only_episodes_with_files_for_existing() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), true),
        given_episode(1, 2, true, Some(-1), false),
    ];
    apply(&mut e, MonitorType::Existing, 1, 1);
    assert_eq!(monitored(&e), vec![false, true]);
}

#[test]
fn should_monitor_future_and_tba_episodes_for_future() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), true),
        given_episode(1, 2, false, Some(7), false),
        given_episode(1, 3, false, None, false),
    ];
    apply(&mut e, MonitorType::Future, 1, 1);
    assert_eq!(monitored(&e), vec![false, true, true]);
}

#[test]
fn should_monitor_episodes_within_90_days_and_future_for_recent() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-200), true),
        given_episode(1, 2, false, Some(-5), false),
        given_episode(1, 3, false, Some(30), false),
        given_episode(1, 4, false, None, false),
    ];
    apply(&mut e, MonitorType::Recent, 1, 1);
    assert_eq!(monitored(&e), vec![false, true, true, true]);
}

#[test]
fn should_monitor_only_pilot_for_pilot() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), false),
        given_episode(1, 2, false, Some(-1), true),
        given_episode(2, 1, false, Some(-1), true),
    ];
    apply(&mut e, MonitorType::Pilot, 1, 2);
    assert_eq!(monitored(&e), vec![true, false, false]);
}

#[test]
fn should_monitor_only_first_season_for_first_season() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), false),
        given_episode(2, 1, false, Some(-1), true),
    ];
    apply(&mut e, MonitorType::FirstSeason, 1, 2);
    assert_eq!(monitored(&e), vec![true, false]);
}

#[test]
fn should_monitor_only_last_season_for_last_season() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), true),
        given_episode(2, 1, false, Some(-1), false),
    ];
    apply(&mut e, MonitorType::LastSeason, 1, 2);
    assert_eq!(monitored(&e), vec![false, true]);

    let mut e = vec![
        given_episode(1, 1, false, Some(-1), true),
        given_episode(2, 1, false, Some(-1), false),
    ];
    apply(&mut e, MonitorType::LatestSeason, 1, 2);
    assert_eq!(monitored(&e), vec![false, true]);
}

#[test]
fn should_only_change_specials_for_monitor_specials() {
    let mut e = vec![
        given_episode(0, 1, false, Some(-1), false),
        given_episode(1, 1, false, Some(-1), true),
        given_episode(1, 2, false, Some(-1), false),
    ];
    apply(&mut e, MonitorType::MonitorSpecials, 1, 1);
    assert_eq!(monitored(&e), vec![true, true, false]);
}

#[test]
fn should_only_change_specials_for_unmonitor_specials() {
    let mut e = vec![
        given_episode(0, 1, false, Some(-1), true),
        given_episode(1, 1, false, Some(-1), true),
        given_episode(1, 2, false, Some(-1), false),
    ];
    apply(&mut e, MonitorType::UnmonitorSpecials, 1, 1);
    assert_eq!(monitored(&e), vec![false, true, false]);
}

#[test]
fn should_return_distinct_season_numbers_with_monitored_episodes() {
    let mut e = vec![
        given_episode(1, 1, false, Some(-1), false),
        given_episode(1, 2, true, Some(-1), false),
        given_episode(2, 1, false, Some(-1), false),
        given_episode(3, 1, true, Some(-1), false),
    ];
    let seasons = apply(&mut e, MonitorType::Missing, 1, 3);
    assert_eq!(seasons, vec![1, 2]);
}
