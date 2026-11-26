//! Ports of upstream `TvTests/EpisodeServiceTests/*` (`ByAirDateFixture`,
//! `FindEpisodeByTitleFixture`, `HandleEpisodeFileDeletedFixture`,
//! `SetMonitoredFixture`).

mod tv_common;

use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::Episode;
use sonarr_core::tv::episode_service::{
    find_episode_by_title, find_one_by_air_date, set_episode_monitored, set_monitored, ClearFileId,
    DeleteMediaFileReason, MissingFileUnmonitorTracker,
};
use sonarr_core::tv::events::TvEvent;
use sonarr_core::tv::memory::{EpisodeStoreCall, MemoryEpisodeStore, RecordingEventSink};
use sonarr_core::tv::TvError;
use tv_common::*;

// --- ByAirDateFixture -------------------------------------------------------

const AIR_DATE: &str = "2014-04-02";

fn dated(season_number: i32, episode_number: i32) -> Episode {
    Episode {
        series_id: SeriesId::new(1),
        season_number,
        episode_number,
        air_date: Some(AIR_DATE.into()),
        ..Default::default()
    }
}

#[test]
fn should_throw_when_multiple_regular_episodes_are_found_and_not_part_provided() {
    let episodes = [dated(1, 1), dated(2, 1)];
    assert!(matches!(
        find_one_by_air_date(&episodes, AIR_DATE, None),
        Err(TvError::MultipleEpisodesForAirDate(_))
    ));
}

#[test]
fn should_return_null_when_finds_no_episode() {
    assert!(find_one_by_air_date(&[], AIR_DATE, None).unwrap().is_none());
}

#[test]
fn should_get_episode_when_single_episode_exists_for_air_date() {
    assert!(find_one_by_air_date(&[dated(1, 1)], AIR_DATE, None)
        .unwrap()
        .is_some());
}

#[test]
fn should_get_episode_when_regular_episode_and_special_share_the_same_air_date() {
    let episodes = [dated(1, 1), dated(0, 1)];
    let found = find_one_by_air_date(&episodes, AIR_DATE, None).unwrap();
    assert_eq!(found.map(|e| e.season_number), Some(1));
}

#[test]
fn should_get_special_when_its_the_only_episode_for_the_date_provided() {
    assert!(find_one_by_air_date(&[dated(0, 1)], AIR_DATE, None)
        .unwrap()
        .is_some());
}

#[test]
fn should_get_episode_when_two_regular_episodes_share_the_same_air_date_and_part_is_provided() {
    let episodes = [dated(1, 2), dated(1, 1)];
    let first = find_one_by_air_date(&episodes, AIR_DATE, Some(1)).unwrap();
    let second = find_one_by_air_date(&episodes, AIR_DATE, Some(2)).unwrap();
    assert_eq!(first.map(|e| e.episode_number), Some(1));
    assert_eq!(second.map(|e| e.episode_number), Some(2));
}

// --- FindEpisodeByTitleFixture ----------------------------------------------

fn with_titles(titles: &[&str]) -> Vec<Episode> {
    let mut episodes = episodes(5);
    for (e, t) in episodes.iter_mut().zip(titles) {
        e.title = (*t).to_string();
    }
    episodes
}

fn found_title(episodes: &[Episode], release: &str) -> Option<String> {
    find_episode_by_title(episodes, release).map(|e| e.title.clone())
}

#[test]
fn should_find_episode_by_title() {
    let expected = "A Journey to the Highlands";
    let episodes = with_titles(&[expected]);
    assert_eq!(
        found_title(
            &episodes,
            "Downton.Abbey.A.Journey.To.The.Highlands.720p.BluRay.x264-aAF"
        )
        .as_deref(),
        Some(expected)
    );
}

#[test]
fn should_prefer_longer_match() {
    let expected = "Inside The Walking Dead: Walker University";
    let episodes = with_titles(&["Inside The Walking Dead", expected]);
    assert_eq!(
        found_title(
            &episodes,
            "The.Walking.Dead.S04.Special.Inside.The.Walking.Dead.Walker.University.720p.HDTV.x264-W4F"
        )
        .as_deref(),
        Some(expected)
    );
}

#[test]
fn should_return_null_when_no_match_is_found() {
    let episodes = with_titles(&[]);
    assert_eq!(
        found_title(
            &episodes,
            "The.Walking.Dead.S04.Special.Inside.The.Walking.Dead.Walker.University.720p.HDTV.x264-W4F"
        ),
        None
    );
}

#[test]
fn should_handle_e00_specials() {
    let expected = "Inside The Walking Dead: Walker University";
    let episodes = with_titles(&[
        "Inside The Walking Dead",
        expected,
        "Inside The Walking Dead Walker University 2",
    ]);
    assert_eq!(
        found_title(
            &episodes,
            "The.Walking.Dead.S04E00.Inside.The.Walking.Dead.Walker.University.720p.HDTV.x264-W4F"
        )
        .as_deref(),
        Some(expected)
    );
}

#[test]
fn should_handle_special() {
    let cases: [(&str, &str, &[&str]); 4] = [
        (
            "Dead.Man.Walking.S04E00.Inside.The.Walking.Dead.Walker.University.720p.HDTV.x264-W4F",
            "Inside The Walking Dead: Walker University",
            &["Inside The Walking Dead", "Inside The Walking Dead Walker University 2"],
        ),
        (
            "Who.1999.S11E00.Twice.Upon.A.Time.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb",
            "Twice Upon A Time",
            &["Last Christmas"],
        ),
        (
            "Who.1999.S11E00.Twice.Upon.A.Time.Christmas.Special.720p.HDTV.x264-FoV",
            "Twice Upon A Time",
            &["Last Christmas"],
        ),
        (
            "Who.1999.S10E00.Christmas.Special.The.Return.Of.Doctor.Mysterio.1080p.BluRay.x264-OUIJA",
            "The Return Of Doctor Mysterio",
            &["Doctor Mysterio"],
        ),
    ];

    for (release, expected, rejected) in cases {
        let mut titles: Vec<&str> = rejected.to_vec();
        titles.push(expected);
        let episodes = with_titles(&titles);
        assert_eq!(
            found_title(&episodes, release).as_deref(),
            Some(expected),
            "{release}"
        );
    }
}

#[test]
fn should_handle_special_with_apostrophe_in_title() {
    let title = "An Inside Look- Sweet Petes";
    let episodes = with_titles(&[title]);
    assert_eq!(
        found_title(
            &episodes,
            "The.Profit.S06E00.An.Inside.Look-Sweet.Petes.720p.HDTV."
        )
        .as_deref(),
        Some(title)
    );
}

// --- HandleEpisodeFileDeletedFixture ----------------------------------------

fn file_episodes(n: i32) -> Vec<Episode> {
    let mut episodes = episodes(n);
    for e in &mut episodes {
        e.monitored = true;
    }
    episodes
}

#[test]
fn should_set_episode_file_id_to_zero() {
    let tracker = MissingFileUnmonitorTracker::new();
    let clears = tracker.on_file_deleted(
        &file_episodes(1),
        DeleteMediaFileReason::MissingFromDisk,
        false,
    );
    assert_eq!(clears.len(), 1);
}

#[test]
fn should_update_each_episode_for_file() {
    let tracker = MissingFileUnmonitorTracker::new();
    let clears = tracker.on_file_deleted(
        &file_episodes(2),
        DeleteMediaFileReason::MissingFromDisk,
        false,
    );
    assert_eq!(clears.len(), 2);
}

#[test]
fn should_set_monitored_to_false_if_auto_unmonitor_is_true_and_is_not_for_an_upgrade() {
    let tracker = MissingFileUnmonitorTracker::new();
    let episodes = file_episodes(1);
    tracker.on_file_deleted(&episodes, DeleteMediaFileReason::MissingFromDisk, true);

    let to_unmonitor = tracker.on_series_scanned(episodes[0].series_id);

    assert_eq!(to_unmonitor, vec![episodes[0].id]);
    assert!(tracker.on_series_scanned(episodes[0].series_id).is_empty());
}

#[test]
fn should_leave_monitored_if_auto_unmonitor_is_true_and_missing_episode_is_replaced() {
    let tracker = MissingFileUnmonitorTracker::new();
    let episodes = file_episodes(1);
    tracker.on_file_deleted(&episodes, DeleteMediaFileReason::MissingFromDisk, true);
    tracker.on_file_added(&episodes);

    assert!(tracker.on_series_scanned(episodes[0].series_id).is_empty());
}

#[test]
fn should_leave_monitored_to_true_if_auto_unmonitor_is_false() {
    let tracker = MissingFileUnmonitorTracker::new();
    let episodes = file_episodes(1);
    let clears = tracker.on_file_deleted(&episodes, DeleteMediaFileReason::Upgrade, false);
    assert_eq!(
        clears,
        vec![ClearFileId {
            episode_id: episodes[0].id,
            unmonitor: false
        }]
    );
}

#[test]
fn should_leave_monitored_to_true_if_auto_unmonitor_is_true_and_is_for_an_upgrade() {
    let tracker = MissingFileUnmonitorTracker::new();
    let clears = tracker.on_file_deleted(&file_episodes(1), DeleteMediaFileReason::Upgrade, true);
    assert!(clears.iter().all(|c| !c.unmonitor));
}

#[test]
fn should_leave_monitored_to_true_if_auto_unmonitor_is_true_and_is_for_manual_override() {
    let tracker = MissingFileUnmonitorTracker::new();
    let clears = tracker.on_file_deleted(
        &file_episodes(1),
        DeleteMediaFileReason::ManualOverride,
        true,
    );
    assert!(clears.iter().all(|c| !c.unmonitor));
}

#[test]
fn manual_delete_unmonitors_when_auto_unmonitor_is_on() {
    let tracker = MissingFileUnmonitorTracker::new();
    let clears = tracker.on_file_deleted(&file_episodes(1), DeleteMediaFileReason::Manual, true);
    assert!(clears.iter().all(|c| c.unmonitor));
}

// --- SetMonitoredFixture ----------------------------------------------------

#[tokio::test]
async fn should_publish_event_with_distinct_series_ids_when_setting_multiple_episodes() {
    let mut episodes = episodes(3);
    episodes[0].series_id = SeriesId::new(1);
    episodes[1].series_id = SeriesId::new(1);
    episodes[2].series_id = SeriesId::new(2);
    let ids: Vec<EpisodeId> = episodes.iter().map(|e| e.id).collect();
    let store = MemoryEpisodeStore::with(episodes);
    let events = RecordingEventSink::new();

    set_monitored(&store, &events, &ids, false).await.unwrap();

    assert_eq!(
        store.calls(),
        vec![EpisodeStoreCall::SetMonitored {
            ids: ids.clone(),
            monitored: false
        }]
    );
    let mut published = match events.events().as_slice() {
        [TvEvent::SeriesEpisodesMonitoredChanged(ids)] => ids.clone(),
        other => panic!("unexpected events {other:?}"),
    };
    published.sort();
    assert_eq!(published, vec![SeriesId::new(1), SeriesId::new(2)]);
}

#[tokio::test]
async fn should_publish_event_with_series_id_when_setting_single_episode() {
    let episode = Episode {
        id: EpisodeId::new(10),
        series_id: SeriesId::new(5),
        ..Default::default()
    };
    let store = MemoryEpisodeStore::with(vec![episode]);
    let events = RecordingEventSink::new();

    set_episode_monitored(&store, &events, EpisodeId::new(10), true)
        .await
        .unwrap();

    assert_eq!(
        events.events(),
        vec![TvEvent::SeriesEpisodesMonitoredChanged(vec![
            SeriesId::new(5)
        ])]
    );
    assert!(store.snapshot()[0].monitored);
}
