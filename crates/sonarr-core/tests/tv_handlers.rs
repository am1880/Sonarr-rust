//! Port of upstream `TvTests/SeriesScannedHandlerFixture`, plus the
//! follow-up decisions of `SeriesAddedHandler`, `SeriesEditedService` and
//! `EpisodeRefreshedService`.

mod tv_common;

use std::sync::Arc;

use chrono::Duration;
use sonarr_core::ids::{EpisodeFileId, EpisodeId, SeriesId};
use sonarr_core::models::{AddSeriesOptions, Episode, MonitorType, Series, SeriesType};
use sonarr_core::tv::commands::{RefreshSeriesCommand, TvCommand};
use sonarr_core::tv::events::TvEvent;
use sonarr_core::tv::handlers::{
    episodes_to_search_after_refresh, post_add_searches, refresh_command_for_edit,
    refresh_commands_for_added, scan_follow_up, RefreshedEpisodeSearchCache, ScanFollowUp,
    SeriesScannedHandler,
};
use sonarr_core::tv::monitoring::EpisodeMonitoredService;
use tv_common::*;

fn handler(h: &Harness, cache: Arc<RefreshedEpisodeSearchCache>) -> SeriesScannedHandler {
    SeriesScannedHandler {
        series_service: h.service.clone(),
        monitored_service: Arc::new(EpisodeMonitoredService::new(
            h.service.clone(),
            h.episodes.clone(),
        )),
        commands: h.commands.clone(),
        episodes: h.episodes.clone(),
        search_cache: cache,
    }
}

#[tokio::test]
async fn should_queue_search_before_publishing_series_add_completed() {
    let s = Series {
        add_options: Some(AddSeriesOptions {
            search_for_missing_episodes: true,
            monitor: MonitorType::All,
            ..Default::default()
        }),
        ..series()
    };
    let h = Harness::new(vec![s.clone()], Vec::new());
    let handler = handler(&h, Arc::new(RefreshedEpisodeSearchCache::new()));

    let follow_up = handler.handle(s.clone(), now()).await.unwrap();

    assert!(matches!(follow_up, ScanFollowUp::PostAdd { .. }));
    // The search is queued (before) the add-completed event is published.
    assert_eq!(
        h.commands
            .pushed()
            .iter()
            .map(|(c, _)| c.clone())
            .collect::<Vec<_>>(),
        vec![TvCommand::MissingEpisodeSearch { series_id: s.id }]
    );
    assert!(matches!(
        h.events.events().last(),
        Some(TvEvent::SeriesAddCompleted(done)) if done.add_options.is_none()
    ));
    assert_eq!(h.series.snapshot()[0].add_options, None);
}

#[test]
fn post_add_searches_follow_add_options() {
    let id = SeriesId::new(3);
    let both = AddSeriesOptions {
        search_for_missing_episodes: true,
        search_for_cutoff_unmet_episodes: true,
        ..Default::default()
    };
    assert_eq!(
        post_add_searches(id, &both),
        vec![TvCommand::SeriesSearch { series_id: id }]
    );

    let cutoff = AddSeriesOptions {
        search_for_cutoff_unmet_episodes: true,
        ..Default::default()
    };
    assert_eq!(
        post_add_searches(id, &cutoff),
        vec![TvCommand::CutoffUnmetEpisodeSearch { series_id: id }]
    );
    assert!(post_add_searches(id, &AddSeriesOptions::default()).is_empty());
}

#[test]
fn scan_without_add_options_searches_recently_refreshed() {
    assert_eq!(
        scan_follow_up(&series()),
        ScanFollowUp::SearchRecentlyRefreshed
    );
}

#[test]
fn added_series_get_a_new_series_refresh_each() {
    let ids = [SeriesId::new(1), SeriesId::new(2)];
    assert_eq!(
        refresh_commands_for_added(&ids),
        vec![
            TvCommand::RefreshSeries(RefreshSeriesCommand::new(vec![ids[0]], true)),
            TvCommand::RefreshSeries(RefreshSeriesCommand::new(vec![ids[1]], true)),
        ]
    );
}

#[test]
fn edit_refreshes_on_series_type_or_season_type_change() {
    let old = series();
    assert_eq!(refresh_command_for_edit(&old, &old), None);

    let anime = Series {
        series_type: SeriesType::Anime,
        ..old.clone()
    };
    assert_eq!(
        refresh_command_for_edit(&anime, &old),
        Some(TvCommand::RefreshSeries(RefreshSeriesCommand::new(
            vec![old.id],
            false
        )))
    );

    let dvd = Series {
        season_type: Some("dvd".into()),
        ..old.clone()
    };
    assert!(refresh_command_for_edit(&dvd, &old).is_some());
}

fn aired(id: i32, days: i64, monitored: bool) -> Episode {
    Episode {
        id: EpisodeId::new(id),
        series_id: SeriesId::new(1),
        monitored,
        air_date_utc: Some(now() + Duration::days(days)),
        ..Default::default()
    }
}

#[test]
fn searches_recently_aired_added_and_absolute_number_added_episodes() {
    let s = Series {
        monitored: true,
        ..series()
    };
    let added = vec![
        aired(1, -3, true),
        aired(2, -30, true),
        aired(3, -1, false),
        aired(4, 5, true),
    ];
    let mut abs = aired(5, -2, true);
    abs.absolute_episode_number_added = true;
    let updated = vec![abs, aired(6, -2, true)];

    assert_eq!(
        episodes_to_search_after_refresh(&s, &added, &updated, now()),
        vec![EpisodeId::new(1), EpisodeId::new(5)]
    );

    let unmonitored = Series {
        monitored: false,
        ..s.clone()
    };
    assert!(episodes_to_search_after_refresh(&unmonitored, &added, &updated, now()).is_empty());

    let adding = Series {
        add_options: Some(Default::default()),
        ..s
    };
    assert!(episodes_to_search_after_refresh(&adding, &added, &updated, now()).is_empty());
}

#[tokio::test]
async fn scan_after_refresh_searches_missing_recent_episodes() {
    let s = Series {
        monitored: true,
        ..series()
    };
    let mut with_file = aired(2, -1, true);
    with_file.episode_file_id = EpisodeFileId::new(9);
    let episodes = vec![aired(1, -1, true), with_file];
    let h = Harness::new(vec![s.clone()], episodes.clone());
    let cache = Arc::new(RefreshedEpisodeSearchCache::new());
    cache.on_episode_info_refreshed(
        &TvEvent::EpisodeInfoRefreshed {
            series: s.clone(),
            added: episodes,
            updated: Vec::new(),
            removed: Vec::new(),
        },
        now(),
    );

    let handler = handler(&h, cache.clone());
    let follow_up = handler.handle(s.clone(), now()).await.unwrap();

    assert_eq!(follow_up, ScanFollowUp::SearchRecentlyRefreshed);
    assert_eq!(
        h.commands
            .pushed()
            .iter()
            .map(|(c, _)| c.clone())
            .collect::<Vec<_>>(),
        vec![TvCommand::EpisodeSearch {
            episode_ids: vec![EpisodeId::new(1)]
        }]
    );
    // The cache entry is consumed.
    assert!(cache.take(s.id).is_empty());
}
