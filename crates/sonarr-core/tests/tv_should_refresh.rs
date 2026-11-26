//! Port of upstream `TvTests/ShouldRefreshSeriesFixture`.

mod tv_common;

use chrono::{Duration, Utc};
use sonarr_core::models::{Episode, Series, SeriesStatus};
use sonarr_core::tv::should_refresh::should_refresh_series;
use tv_common::*;

fn today() -> chrono::DateTime<Utc> {
    now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
}

fn setup() -> (Series, Vec<Episode>) {
    let series = Series {
        status: SeriesStatus::Continuing,
        ..series()
    };
    let mut episodes = episodes(2);
    for e in &mut episodes {
        e.air_date_utc = Some(today() - Duration::days(100));
    }
    (series, episodes)
}

fn recently_aired() -> Vec<Episode> {
    let mut episodes = episodes(2);
    episodes[0].air_date_utc = Some(today() - Duration::days(7));
    episodes[1].air_date_utc = Some(today() - Duration::days(100));
    episodes
}

fn months_ago(s: &mut Series) {
    s.last_info_sync = Some(now() - Duration::days(90));
}
fn yesterday(s: &mut Series) {
    s.last_info_sync = Some(now() - Duration::days(1));
}
fn half_a_day_ago(s: &mut Series) {
    s.last_info_sync = Some(now() - Duration::hours(12));
}
fn recently(s: &mut Series) {
    s.last_info_sync = Some(now() - Duration::minutes(30));
}

#[test]
fn should_return_true_if_running_series_last_refreshed_more_than_6_hours_ago() {
    let (mut s, e) = setup();
    half_a_day_ago(&mut s);
    assert!(should_refresh_series(&s, &e, now()));
}

#[test]
fn should_return_false_if_running_series_last_refreshed_less_than_6_hours_ago() {
    let (mut s, e) = setup();
    recently(&mut s);
    assert!(!should_refresh_series(&s, &e, now()));
}

#[test]
fn should_return_false_if_ended_series_last_refreshed_yesterday() {
    let (mut s, e) = setup();
    s.status = SeriesStatus::Ended;
    yesterday(&mut s);
    assert!(!should_refresh_series(&s, &e, now()));
}

#[test]
fn should_return_true_if_series_last_refreshed_more_than_30_days_ago() {
    let (mut s, e) = setup();
    s.status = SeriesStatus::Ended;
    months_ago(&mut s);
    assert!(should_refresh_series(&s, &e, now()));
}

#[test]
fn should_return_true_if_episode_aired_in_last_30_days() {
    let (mut s, _) = setup();
    s.status = SeriesStatus::Ended;
    yesterday(&mut s);
    assert!(should_refresh_series(&s, &recently_aired(), now()));
}

#[test]
fn should_return_false_when_recently_refreshed_ended_show_has_not_aired_for_30_days() {
    let (mut s, e) = setup();
    s.status = SeriesStatus::Ended;
    yesterday(&mut s);
    assert!(!should_refresh_series(&s, &e, now()));
}

#[test]
fn should_return_false_when_recently_refreshed_ended_show_aired_in_last_30_days() {
    let (mut s, _) = setup();
    s.status = SeriesStatus::Ended;
    recently(&mut s);
    assert!(!should_refresh_series(&s, &recently_aired(), now()));
}

#[test]
fn should_return_true_if_deleted_series_last_refreshed_more_than_6_hours_ago() {
    let (mut s, e) = setup();
    half_a_day_ago(&mut s);
    s.status = SeriesStatus::Deleted;
    assert!(should_refresh_series(&s, &e, now()));
}

#[test]
fn should_return_true_if_upcoming_series_last_refreshed_more_than_6_hours_ago() {
    let (mut s, e) = setup();
    half_a_day_ago(&mut s);
    s.status = SeriesStatus::Upcoming;
    assert!(should_refresh_series(&s, &e, now()));
}

#[test]
fn should_refresh_when_an_aired_episode_is_still_tba() {
    let (mut s, mut e) = setup();
    recently(&mut s);
    e[0].title = "TBA".into();
    assert!(should_refresh_series(&s, &e, now()));
}
