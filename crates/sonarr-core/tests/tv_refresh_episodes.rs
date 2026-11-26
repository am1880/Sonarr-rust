//! Port of upstream `TvTests/RefreshEpisodeServiceFixture`. Upstream loads
//! Game of Thrones from SkyHook over real HTTP; here an offline stand-in
//! with the same shape (8 aired seasons, specials removed) is used.

mod tv_common;

use chrono::Duration;
use sonarr_core::models::{Episode, Series, SeriesStatus, SeriesType};
use sonarr_core::tv::mapping::IncomingEpisode;
use sonarr_core::tv::refresh_episodes::{
    refresh_episode_info, EpisodeRefreshChanges, OldEpisodesWarning,
};
use tv_common::*;

fn incoming(episodes: Vec<Episode>) -> Vec<IncomingEpisode> {
    episodes.into_iter().map(IncomingEpisode::from).collect()
}

fn refresh(series: &Series, existing: Vec<Episode>, remote: Vec<Episode>) -> EpisodeRefreshChanges {
    refresh_episode_info(series, existing, incoming(remote), now())
}

fn anime_series() -> Series {
    Series {
        series_type: SeriesType::Anime,
        ..series()
    }
}

#[test]
fn should_create_all_when_no_existing_episodes() {
    let result = refresh(&got_series(), Vec::new(), got_episodes());

    assert_eq!(result.added.len(), got_episodes().len());
    assert!(result.updated.is_empty());
    assert!(result.removed.is_empty());
    // ExpectedWarns(1)
    assert!(matches!(
        result.warning,
        Some(OldEpisodesWarning::Unmonitored { .. })
    ));
    assert!(result.added.iter().all(|e| !e.monitored));
}

#[test]
fn should_update_all_when_all_existing_episodes() {
    let result = refresh(&got_series(), got_episodes(), got_episodes());

    assert!(result.added.is_empty());
    assert_eq!(result.updated.len(), got_episodes().len());
    assert!(result.removed.is_empty());
}

#[test]
fn should_delete_all_when_all_existing_episodes_are_gone_from_datasource() {
    let result = refresh(&got_series(), got_episodes(), Vec::new());

    assert!(result.added.is_empty());
    assert!(result.updated.is_empty());
    assert_eq!(result.removed.len(), got_episodes().len());
}

#[test]
fn should_delete_duplicated_episodes_based_on_season_episode_number() {
    let duplicates: Vec<Episode> = got_episodes().into_iter().skip(5).take(2).collect();
    let mut existing = got_episodes();
    existing.extend(duplicates.clone());

    let result = refresh(&got_series(), existing, got_episodes());

    assert!(result.added.is_empty());
    assert_eq!(result.updated.len(), got_episodes().len());
    assert_eq!(result.removed.len(), duplicates.len());
}

#[test]
fn should_not_change_monitored_status_for_existing_episodes() {
    let mut series = got_series();
    series.seasons = vec![season(1, false)];

    let mut existing = got_episodes();
    for e in &mut existing {
        e.monitored = true;
    }

    let result = refresh(&series, existing, got_episodes());

    assert_eq!(result.updated.len(), got_episodes().len());
    assert!(result.updated.iter().all(|e| e.monitored));
}

#[test]
fn should_not_set_monitored_status_for_old_episodes_to_false_if_episodes_existed() {
    let mut series = got_series();
    series.seasons = vec![season(1, true)];

    let mut episodes: Vec<Episode> = got_episodes().into_iter().take(5).collect();
    episodes[1].air_date_utc = Some(now() - Duration::days(15));
    episodes[2].air_date_utc = Some(now() - Duration::days(10));
    episodes[3].air_date_utc = Some(now() + Duration::days(1));

    let existing: Vec<Episode> = episodes.iter().skip(4).cloned().collect();

    let result = refresh(&series, existing, episodes);

    let mut inserted = result.added;
    inserted.sort_by_key(|e| e.episode_number);
    assert_eq!(inserted.len(), 4);
    assert!(inserted.iter().all(|e| e.monitored));
    // ExpectedWarns(1)
    assert!(matches!(
        result.warning,
        Some(OldEpisodesWarning::Appeared { .. })
    ));
}

#[test]
fn should_remove_duplicate_remote_episodes_before_processing() {
    let mut episodes = episodes(5);
    for e in episodes.iter_mut().take(2) {
        e.season_number = 1;
        e.episode_number = 1;
    }

    let result = refresh(&got_series(), Vec::new(), episodes.clone());

    assert_eq!(result.added.len(), episodes.len() - 1);
    assert!(result.updated.is_empty());
    assert!(result.removed.is_empty());
}

#[test]
fn should_set_absolute_episode_number_for_anime() {
    let result = refresh(&anime_series(), Vec::new(), episodes(3));

    assert!(result
        .added
        .iter()
        .all(|e| e.absolute_episode_number.is_some()));
    assert!(result.updated.is_empty());
    assert!(result.removed.is_empty());
}

#[test]
fn should_set_absolute_episode_number_even_if_not_previously_set_for_anime() {
    let episodes = episodes(3);
    let mut existing = episodes.clone();
    for e in &mut existing {
        e.absolute_episode_number = None;
    }

    let result = refresh(&anime_series(), existing, episodes);

    assert!(result.added.is_empty());
    assert!(result
        .updated
        .iter()
        .all(|e| e.absolute_episode_number.is_some()));
    assert!(result.removed.is_empty());
}

#[test]
fn should_ignore_episodes_with_no_absolute_episode_in_distinct_by_absolute() {
    let mut episodes = episodes(10);
    for e in episodes.iter_mut().take(5) {
        e.absolute_episode_number = None;
    }

    let result = refresh(&anime_series(), Vec::new(), episodes.clone());

    assert_eq!(result.added.len(), episodes.len());
}

#[test]
fn should_override_empty_airdate_for_direct_to_dvd() {
    let mut series = got_series();
    series.status = SeriesStatus::Ended;

    let mut episodes = episodes(10);
    for e in &mut episodes {
        e.id = Default::default();
        e.air_date_utc = None;
    }

    let result = refresh(&series, Vec::new(), episodes);

    assert!(!result.added.is_empty());
    assert!(result.added.iter().all(|e| e.air_date_utc.is_some()));
    assert!(result
        .added
        .iter()
        .all(|e| e.air_date.as_deref() == Some("2011-04-17")));
}

#[test]
fn should_use_tba_for_episode_title_when_null() {
    let remote = vec![IncomingEpisode::without_title(episode(1))];

    let result = refresh_episode_info(&got_series(), Vec::new(), remote, now());

    assert_eq!(result.added[0].title, "TBA");
}

#[test]
fn should_update_air_date_when_multiple_episodes_air_on_the_same_day() {
    let now = now();
    let series = got_series();

    let mut episodes = episodes(2);
    for e in &mut episodes {
        e.season_number = 1;
        e.air_date = Some(now.format("%Y-%m-%d").to_string());
        e.air_date_utc = Some(now);
    }

    let result = refresh_episode_info(&series, Vec::new(), incoming(episodes), now);

    let first = result.added.first().and_then(|e| e.air_date_utc);
    let last = result.added.last().and_then(|e| e.air_date_utc);
    assert_eq!(first, Some(now));
    assert_eq!(
        last,
        Some(now + Duration::minutes(i64::from(series.runtime)))
    );
}

#[test]
fn should_not_update_air_date_when_more_than_three_episodes_air_on_the_same_day() {
    let now = now();

    let mut episodes = episodes(4);
    for e in &mut episodes {
        e.season_number = 1;
        e.air_date = Some(now.format("%Y-%m-%d").to_string());
        e.air_date_utc = Some(now);
    }

    let result = refresh_episode_info(&got_series(), Vec::new(), incoming(episodes), now);

    assert!(result.added.iter().all(|e| e.air_date_utc == Some(now)));
}

#[test]
fn should_match_anime_episodes_by_season_and_episode_numbers() {
    let mut episodes = episodes(2);
    episodes[0].absolute_episode_number = None;
    assert_ne!(episodes[0].season_number, episodes[1].season_number);
    assert_ne!(episodes[0].episode_number, episodes[1].episode_number);

    let existing = Episode {
        season_number: episodes[0].season_number,
        episode_number: episodes[0].episode_number,
        absolute_episode_number: episodes[1].absolute_episode_number,
        ..Default::default()
    };

    let result = refresh(&anime_series(), vec![existing], episodes.clone());

    let updated = &result.updated[0];
    assert_eq!(updated.season_number, episodes[0].season_number);
    assert_eq!(updated.episode_number, episodes[0].episode_number);
    assert_eq!(
        updated.absolute_episode_number,
        episodes[0].absolute_episode_number
    );

    let inserted = &result.added[0];
    assert_eq!(inserted.season_number, episodes[1].season_number);
    assert_eq!(inserted.episode_number, episodes[1].episode_number);
    assert_eq!(
        inserted.absolute_episode_number,
        episodes[1].absolute_episode_number
    );
}

#[test]
fn should_mark_updated_episodes_that_have_newly_added_absolute_episode_number() {
    let episodes = episodes(3);
    let mut existing = vec![episodes[0].clone(), episodes[1].clone()];
    existing[0].absolute_episode_number = None;

    let result = refresh(&anime_series(), existing, episodes.clone());

    // Upstream's version shares objects between the existing and remote
    // lists and relies on NBuilder pre-setting the flag; this checks the
    // intended behaviour: only the stored episode without an absolute
    // number is flagged.
    let flagged: Vec<&Episode> = result
        .updated
        .iter()
        .filter(|e| e.absolute_episode_number_added)
        .collect();
    assert_eq!(flagged.len(), 1);
    assert_eq!(flagged[0].season_number, episodes[0].season_number);
    assert!(flagged[0].absolute_episode_number.is_some());

    assert!(!result.added.iter().any(|e| e.absolute_episode_number_added));
}

#[test]
fn should_monitor_new_episode_if_season_is_monitored() {
    let mut series = got_series();
    series.seasons = vec![season(1, true)];

    let mut episodes = episodes(2);
    for e in &mut episodes {
        e.season_number = 1;
    }

    let existing = Episode {
        season_number: episodes[0].season_number,
        episode_number: episodes[0].episode_number,
        monitored: true,
        ..Default::default()
    };

    let result = refresh(&series, vec![existing], episodes);

    assert_eq!(result.updated.len(), 1);
    assert_eq!(result.added.len(), 1);
    assert!(result.added.iter().all(|e| e.monitored));
}

#[test]
fn should_not_monitor_new_episode_if_season_is_not_monitored() {
    let mut series = got_series();
    series.seasons = vec![season(1, false)];

    let mut episodes = episodes(2);
    for e in &mut episodes {
        e.season_number = 1;
    }

    let existing = Episode {
        season_number: episodes[0].season_number,
        episode_number: episodes[0].episode_number,
        monitored: true,
        ..Default::default()
    };

    let result = refresh(&series, vec![existing], episodes);

    assert_eq!(result.updated.len(), 1);
    assert_eq!(result.added.len(), 1);
    assert!(result.added.iter().all(|e| !e.monitored));
}

// Extra coverage of upstream behaviour not exercised by its fixture.

#[test]
fn infers_series_finale_for_recently_ended_series() {
    let mut series = got_series();
    series.seasons = vec![season(1, true)];
    series.status = SeriesStatus::Ended;

    let mut episodes = episodes(3);
    for (i, e) in episodes.iter_mut().enumerate() {
        e.season_number = 1;
        e.episode_number = i32::try_from(i).unwrap() + 1;
        e.air_date_utc = Some(now() - Duration::days(2));
        e.air_date = Some(format!("d{i}"));
    }

    let result = refresh(&series, Vec::new(), episodes);

    let finale: Vec<_> = result
        .added
        .iter()
        .filter(|e| e.finale_type.as_deref() == Some("series"))
        .map(|e| e.episode_number)
        .collect();
    assert_eq!(finale, vec![3]);
}

#[test]
fn new_specials_other_than_season_one_episode_zero_are_unmonitored() {
    let mut series = got_series();
    series.seasons = vec![season(0, true), season(1, true)];
    series.add_options = Some(Default::default());

    let mut special = episode(1);
    special.season_number = 2;
    special.episode_number = 0;

    let result = refresh(&series, Vec::new(), vec![special]);
    assert!(!result.added[0].monitored);
}
