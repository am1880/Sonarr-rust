//! Port of upstream `TvTests/RefreshSeriesServiceFixture`, plus the
//! rescan rules of `RefreshSeriesService.RescanSeries`.

mod tv_common;

use std::sync::Arc;

use chrono::Duration;
use sonarr_core::ids::{SeriesId, TagId};
use sonarr_core::models::{NewItemMonitorType, Series, SeriesStatus};
use sonarr_core::tv::commands::{CommandTrigger, RefreshSeriesCommand};
use sonarr_core::tv::events::{SeriesScanSkippedReason, TvEvent};
use sonarr_core::tv::memory::{MemoryTranslationStore, RecordingScanner};
use sonarr_core::tv::ports::TagChanges;
use sonarr_core::tv::refresh_series::{
    apply_series_info, rescan_decision, RefreshSeriesService, RescanAfterRefresh, RescanDecision,
};
use sonarr_metadata::{RemoteSeries, SeriesInfo, SeriesTranslation};
use sonarr_parser::Language;
use tv_common::*;

fn base_series() -> Series {
    Series {
        status: SeriesStatus::Continuing,
        season_type: Some("official".into()),
        seasons: vec![season(1, false)],
        ..series()
    }
}

struct Ctx {
    h: Harness,
    metadata: Arc<FakeMetadata>,
    scanner: Arc<RecordingScanner>,
    translations: Arc<MemoryTranslationStore>,
    svc: RefreshSeriesService,
}

fn ctx(series: Series, answer: MetadataAnswer) -> Ctx {
    let h = Harness::new(vec![series], Vec::new());
    let metadata = Arc::new(FakeMetadata::new(answer));
    let scanner = Arc::new(RecordingScanner::new());
    let translations = Arc::new(MemoryTranslationStore::new());
    let svc = RefreshSeriesService {
        metadata: metadata.clone(),
        series_service: h.service.clone(),
        episodes: h.episodes.clone(),
        translations: translations.clone(),
        scanner: scanner.clone(),
        rescan_after_refresh: RescanAfterRefresh::Always,
        language: Language::ENGLISH,
    };
    Ctx {
        h,
        metadata,
        scanner,
        translations,
        svc,
    }
}

fn info(series: &Series, seasons: &[i32]) -> RemoteSeries {
    let mut remote = remote_series(series.tvdb_id, &series.title, seasons);
    remote.tv_rage_id = series.tv_rage_id;
    remote.tv_maze_id = series.tv_maze_id;
    remote.tmdb_id = series.tmdb_id;
    remote
}

fn answer(remote: RemoteSeries) -> MetadataAnswer {
    MetadataAnswer::Info(SeriesInfo {
        series: remote,
        episodes: Vec::new(),
    })
}

fn targeted(series: &Series) -> RefreshSeriesCommand {
    RefreshSeriesCommand::new(vec![series.id], false)
}

fn last_update(c: &Ctx) -> Series {
    c.h.series.updates().last().cloned().unwrap()
}

#[tokio::test]
async fn should_monitor_new_seasons_automatically_if_monitor_new_items_is_all() {
    let mut s = base_series();
    s.monitor_new_items = NewItemMonitorType::All;
    let c = ctx(s.clone(), answer(info(&s, &[1, 2])));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    let updated = last_update(&c);
    assert_eq!(updated.seasons.len(), 2);
    assert!(updated.season(2).unwrap().monitored);
}

#[tokio::test]
async fn should_not_monitor_new_seasons_automatically_if_monitor_new_items_is_none() {
    let mut s = base_series();
    s.monitor_new_items = NewItemMonitorType::None;
    let c = ctx(s.clone(), answer(info(&s, &[1, 2])));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    let updated = last_update(&c);
    assert_eq!(updated.seasons.len(), 2);
    assert!(!updated.season(2).unwrap().monitored);
}

#[tokio::test]
async fn should_not_monitor_new_special_season_automatically() {
    let s = base_series();
    let c = ctx(s.clone(), answer(info(&s, &[1, 0])));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    let updated = last_update(&c);
    assert_eq!(updated.seasons.len(), 2);
    assert!(!updated.season(0).unwrap().monitored);
}

#[tokio::test]
async fn should_update_tvrage_id_if_changed() {
    let s = base_series();
    let mut remote = info(&s, &[1]);
    remote.tv_rage_id = s.tv_rage_id + 1;
    let c = ctx(s.clone(), answer(remote));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(last_update(&c).tv_rage_id, s.tv_rage_id + 1);
}

#[tokio::test]
async fn should_update_tvmaze_id_if_changed() {
    let s = base_series();
    let mut remote = info(&s, &[1]);
    remote.tv_maze_id = s.tv_maze_id + 1;
    let c = ctx(s.clone(), answer(remote));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(last_update(&c).tv_maze_id, s.tv_maze_id + 1);
}

#[tokio::test]
async fn should_update_tmdb_id_if_changed() {
    let s = base_series();
    let mut remote = info(&s, &[1]);
    remote.tmdb_id = s.tmdb_id + 1;
    let c = ctx(s.clone(), answer(remote));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(last_update(&c).tmdb_id, s.tmdb_id + 1);
}

#[tokio::test]
async fn should_log_error_if_tvdb_id_not_found() {
    let s = base_series();
    let c = ctx(s.clone(), MetadataAnswer::NotFound);

    let report = c
        .svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert!(report.indeterminate);
    assert_eq!(report.failed, vec![s.id]);
    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].status, SeriesStatus::Deleted);
}

#[tokio::test]
async fn should_mark_as_deleted_if_tvdb_id_not_found() {
    let s = base_series();
    let c = ctx(s.clone(), MetadataAnswer::NotFound);

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(c.h.series.snapshot()[0].status, SeriesStatus::Deleted);
    assert!(c
        .h
        .events
        .events()
        .iter()
        .any(|e| matches!(e, TvEvent::SeriesUpdated(s) if s.status == SeriesStatus::Deleted)));
}

#[tokio::test]
async fn should_not_remark_as_deleted_if_tvdb_id_not_found() {
    let mut s = base_series();
    s.status = SeriesStatus::Deleted;
    let c = ctx(s.clone(), MetadataAnswer::NotFound);

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert!(c.h.series.updates().is_empty());
}

#[tokio::test]
async fn should_update_if_tvdb_id_changed() {
    let s = base_series();
    let mut remote = info(&s, &[1]);
    remote.tvdb_id = s.tvdb_id + 1;
    let c = ctx(s.clone(), answer(remote));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(last_update(&c).tvdb_id, s.tvdb_id + 1);
}

#[tokio::test]
async fn should_not_throw_if_duplicate_season_is_in_existing_info() {
    let mut s = base_series();
    s.seasons.push(season(2, false));
    s.seasons.push(season(2, false));
    let c = ctx(s.clone(), answer(info(&s, &[1, 2])));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(last_update(&c).seasons.len(), 2);
}

#[tokio::test]
async fn should_filter_duplicate_seasons() {
    let s = base_series();
    let c = ctx(s.clone(), answer(info(&s, &[1, 2, 2])));

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(last_update(&c).seasons.len(), 2);
}

#[tokio::test]
async fn should_rescan_series_if_updating_fails() {
    let s = base_series();
    let c = ctx(s.clone(), MetadataAnswer::Unavailable);

    let report = c
        .svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert_eq!(c.scanner.scanned(), vec![s.id]);
    assert!(report.indeterminate);
}

#[tokio::test]
async fn should_not_rescan_series_if_updating_fails_with_series_not_found() {
    let s = base_series();
    let c = ctx(s.clone(), MetadataAnswer::NotFound);

    c.svc
        .execute(&targeted(&s), CommandTrigger::Manual, now())
        .await
        .unwrap();

    assert!(c.scanner.scanned().is_empty());
}

#[tokio::test]
async fn should_update_tags_on_refreshed_series_when_refreshing_all_series() {
    let s = base_series();
    let mut remote = info(&s, &[1]);
    remote.title = "Refreshed Title".into();
    // The stored series is stale (refresh needed: never synced).
    let c = ctx(s.clone(), answer(remote));
    c.h.tagger.set(
        s.id,
        TagChanges {
            tags_to_add: [TagId::new(5)].into_iter().collect(),
            ..Default::default()
        },
    );

    let report = c
        .svc
        .execute(
            &RefreshSeriesCommand::all(),
            CommandTrigger::Scheduled,
            now(),
        )
        .await
        .unwrap();

    assert_eq!(report.refreshed, vec![s.id]);
    // Tags were applied to the refreshed series, not the stale one.
    let updates = c.h.series.updates();
    assert!(updates.iter().all(|u| u.title == "Refreshed Title"));
    assert!(last_update(&c).tags.contains(&TagId::new(5)));
}

#[tokio::test]
async fn refresh_all_skips_series_that_do_not_need_refresh() {
    let mut s = base_series();
    s.last_info_sync = Some(now() - Duration::minutes(5));
    let c = ctx(s.clone(), answer(info(&s, &[1])));

    let report = c
        .svc
        .execute(
            &RefreshSeriesCommand::all(),
            CommandTrigger::Scheduled,
            now(),
        )
        .await
        .unwrap();

    assert_eq!(report.skipped, vec![s.id]);
    assert!(c.metadata.calls().is_empty());
    // Skipped series are still rescanned.
    assert_eq!(c.scanner.scanned(), vec![s.id]);
}

#[tokio::test]
async fn refresh_stores_episodes_and_translations() {
    let s = base_series();
    let mut remote = info(&s, &[1]);
    remote.translations = vec![SeriesTranslation {
        language: "fra".into(),
        title: "Titre".into(),
        overview: None,
    }];
    let c = ctx(
        s.clone(),
        MetadataAnswer::Info(SeriesInfo {
            series: remote,
            episodes: vec![remote_episode(1, 1), remote_episode(1, 2)],
        }),
    );

    c.svc
        .execute(
            &RefreshSeriesCommand::new(vec![s.id], true),
            CommandTrigger::Manual,
            now(),
        )
        .await
        .unwrap();

    let stored = c.h.episodes.snapshot();
    assert_eq!(stored.len(), 2);
    assert!(stored.iter().all(|e| e.series_id == s.id && e.id.get() > 0));
    assert_eq!(c.translations.snapshot(s.id).len(), 1);
    assert_eq!(c.translations.snapshot(s.id)[0].language, Language::FRENCH);

    let events = c.h.events.events();
    assert!(matches!(
        events.first(),
        Some(TvEvent::SeriesRefreshStarting {
            manual_trigger: true
        })
    ));
    assert!(matches!(
        events.last(),
        Some(TvEvent::SeriesRefreshComplete)
    ));
    assert!(events.iter().any(|e| matches!(
        e,
        TvEvent::EpisodeInfoRefreshed { added, .. } if added.len() == 2 && added.iter().all(|a| a.id.get() > 0)
    )));
    assert_eq!(
        c.metadata.calls(),
        vec![(s.tvdb_id, "eng".into(), "official".into())]
    );
}

#[test]
fn apply_series_info_preserves_library_fields() {
    let mut s = base_series();
    s.path = "/tv/Show".into();
    s.monitored = true;
    s.tags = [TagId::new(1)].into_iter().collect();
    s.id = SeriesId::new(4);
    let mut info = s.clone();
    info.id = SeriesId::default();
    info.path = String::new();
    info.monitored = false;
    info.tags.clear();
    info.title = "New".into();
    info.seasons = vec![season(1, true)];

    apply_series_info(&mut s, &info, fixed_now());

    assert_eq!(s.title, "New");
    assert_eq!(s.path, "/tv/Show");
    assert!(s.monitored);
    assert_eq!(s.id, SeriesId::new(4));
    assert_eq!(s.last_info_sync, Some(fixed_now()));
    // Existing season keeps its monitored flag.
    assert!(!s.season(1).unwrap().monitored);
}

#[test]
fn rescan_rules() {
    use CommandTrigger::*;
    use RescanAfterRefresh::*;

    assert_eq!(
        rescan_decision(true, Never, Scheduled),
        RescanDecision::Scan
    );
    assert_eq!(
        rescan_decision(false, Always, Scheduled),
        RescanDecision::Scan
    );
    assert_eq!(
        rescan_decision(false, Never, Manual),
        RescanDecision::Skip(SeriesScanSkippedReason::NeverRescanAfterRefresh)
    );
    assert_eq!(
        rescan_decision(false, AfterManual, Scheduled),
        RescanDecision::Skip(SeriesScanSkippedReason::RescanAfterManualRefreshOnly)
    );
    assert_eq!(
        rescan_decision(false, AfterManual, Manual),
        RescanDecision::Scan
    );
}
