//! Ports of upstream `TvTests/SeriesServiceTests/*` (`UpdateSeriesFixture`,
//! `UpdateSingleSeriesFixture`, `UpdateMultipleSeriesFixture`,
//! `ClearStalePendingPathFixture`, `FindByTitleInexactFixture`), plus the
//! translation diff of `SeriesTranslationService.UpdateTranslations`.

mod tv_common;

use std::collections::BTreeSet;

use sonarr_core::ids::{SeriesId, TagId};
use sonarr_core::models::{Series, SeriesTranslation};
use sonarr_core::tv::commands::{
    BulkMoveSeries, BulkMoveSeriesCommand, CommandTrigger, MoveSeriesCommand, TvCommand,
};
use sonarr_core::tv::events::TvEvent;
use sonarr_core::tv::memory::{EpisodeStoreCall, RecordingCommandQueue};
use sonarr_core::tv::ports::TagChanges;
use sonarr_core::tv::series_service::{find_by_title_inexact, path_changes, translation_changes};
use sonarr_parser::Language;
use tv_common::*;

fn tags(ids: &[i32]) -> BTreeSet<TagId> {
    ids.iter().map(|i| TagId::new(*i)).collect()
}

// --- UpdateSeriesFixture ----------------------------------------------------

fn update_setup() -> (Series, Series) {
    let fake = Series {
        seasons: vec![season(1, true), season(2, true)],
        ..series()
    };
    let existing = Series {
        seasons: vec![season(1, true), season(2, true)],
        ..series()
    };
    (fake, existing)
}

fn season_calls(h: &Harness) -> Vec<EpisodeStoreCall> {
    h.episodes
        .calls()
        .into_iter()
        .filter(|c| matches!(c, EpisodeStoreCall::SetMonitoredBySeason { .. }))
        .collect()
}

#[tokio::test]
async fn should_not_update_episodes_if_season_hasnt_changed() {
    let (fake, existing) = update_setup();
    let h = Harness::new(vec![existing], Vec::new());

    h.service.update_series(fake, true, true).await.unwrap();

    assert!(season_calls(&h).is_empty());
}

#[tokio::test]
async fn should_update_series_when_it_changes() {
    let (mut fake, existing) = update_setup();
    fake.seasons[0].monitored = false;
    let h = Harness::new(vec![existing], Vec::new());

    h.service
        .update_series(fake.clone(), true, true)
        .await
        .unwrap();

    assert_eq!(
        season_calls(&h),
        vec![EpisodeStoreCall::SetMonitoredBySeason {
            series_id: fake.id,
            season_number: 1,
            monitored: false,
        }]
    );
    assert!(h.events.events().iter().any(|e| matches!(
        e,
        TvEvent::SeriesEdited {
            episodes_changed: true,
            ..
        }
    )));
}

#[tokio::test]
async fn should_add_and_remove_tags() {
    let (mut fake, existing) = update_setup();
    fake.tags = tags(&[1, 2]);
    fake.seasons[0].monitored = false;
    let h = Harness::new(vec![existing], Vec::new());
    h.tagger.set(
        fake.id,
        TagChanges {
            tags_to_add: tags(&[3]),
            tags_to_remove: tags(&[1]),
        },
    );

    let result = h.service.update_series(fake, true, true).await.unwrap();

    assert_eq!(result.tags, tags(&[2, 3]));
}

#[tokio::test]
async fn update_keeps_stored_add_options() {
    let (mut fake, mut existing) = update_setup();
    existing.add_options = Some(Default::default());
    fake.add_options = None;
    let h = Harness::new(vec![existing], Vec::new());

    let result = h.service.update_series(fake, true, false).await.unwrap();

    assert!(result.add_options.is_some());
    assert!(h.events.events().is_empty());
}

// --- UpdateSingleSeriesFixture ----------------------------------------------

const SOURCE: &str = "/C/Test/source";

fn single_series() -> Series {
    Series {
        path: SOURCE.into(),
        pending_path: None,
        ..series()
    }
}

fn move_started(id: SeriesId) -> RecordingCommandQueue {
    RecordingCommandQueue::with_active(vec![TvCommand::MoveSeries(MoveSeriesCommand {
        series_id: id,
        ..Default::default()
    })])
}

#[tokio::test]
async fn should_defer_path_and_queue_move_when_no_move_pending() {
    let s = single_series();
    let h = Harness::new(vec![s.clone()], Vec::new());
    let destination = "/C/Test/destination";

    let result = h
        .service
        .update_series_path(s.clone(), SOURCE, destination, true)
        .await
        .unwrap();

    assert_eq!(
        h.commands.pushed(),
        vec![(
            TvCommand::MoveSeries(MoveSeriesCommand {
                series_id: s.id,
                source_path: SOURCE.into(),
                destination_path: destination.into(),
            }),
            CommandTrigger::Manual
        )]
    );
    assert_eq!(result.path, SOURCE);
    assert_eq!(result.pending_path.as_deref(), Some(destination));
}

#[tokio::test]
async fn should_not_queue_second_move_when_one_already_pending() {
    let mut s = single_series();
    s.pending_path = Some("/C/Test/pending".into());
    let h = Harness::with_commands(vec![s.clone()], Vec::new(), move_started(s.id));

    let result = h
        .service
        .update_series_path(s, SOURCE, "/C/Test/new-destination", true)
        .await
        .unwrap();

    assert!(h.commands.pushed().is_empty());
    assert_eq!(result.path, SOURCE);
    assert_eq!(result.pending_path.as_deref(), Some("/C/Test/pending"));
}

#[tokio::test]
async fn should_queue_move_when_pending_path_is_stale() {
    let mut s = single_series();
    s.pending_path = Some("/C/Test/pending".into());
    let h = Harness::new(vec![s.clone()], Vec::new());

    let result = h
        .service
        .update_series_path(s.clone(), SOURCE, "/C/Test/new-destination", true)
        .await
        .unwrap();

    assert_eq!(
        result.pending_path.as_deref(),
        Some("/C/Test/new-destination")
    );
    let pushed = h.commands.pushed();
    assert_eq!(pushed.len(), 1);
    assert!(
        matches!(&pushed[0], (TvCommand::MoveSeries(c), CommandTrigger::Manual) if c.series_id == s.id)
    );
}

#[tokio::test]
async fn should_update_path_immediately_when_not_moving_files() {
    let s = single_series();
    let h = Harness::new(vec![s.clone()], Vec::new());

    let result = h
        .service
        .update_series_path(s, SOURCE, "/C/Test/destination", false)
        .await
        .unwrap();

    assert!(h.commands.pushed().is_empty());
    assert_eq!(result.path, "/C/Test/destination");
}

#[tokio::test]
async fn should_clear_stale_pending_path_when_updating_immediately() {
    let mut s = single_series();
    s.pending_path = Some("/C/Test/pending".into());
    let h = Harness::new(vec![s.clone()], Vec::new());

    let result = h
        .service
        .update_series_path(s, SOURCE, "/C/Test/destination", false)
        .await
        .unwrap();

    assert_eq!(result.pending_path, None);
}

#[tokio::test]
async fn should_not_overwrite_pending_path_when_a_move_is_already_pending_and_not_moving_files() {
    let mut s = single_series();
    s.pending_path = Some("/C/Test/pending".into());
    let h = Harness::with_commands(vec![s.clone()], Vec::new(), move_started(s.id));

    let result = h
        .service
        .update_series_path(s, SOURCE, "/C/Test/destination", false)
        .await
        .unwrap();

    assert_eq!(result.path, SOURCE);
    assert_eq!(result.pending_path.as_deref(), Some("/C/Test/pending"));
}

// --- UpdateMultipleSeriesFixture --------------------------------------------

const NEW_ROOT: &str = "/C/Test/TV2";

fn many() -> Vec<Series> {
    (1..=5)
        .map(|i| Series {
            id: SeriesId::new(i),
            title: format!("Title{i}"),
            monitored: true,
            season_folder: true,
            path: "/C/Test/name".into(),
            root_folder_path: Some(String::new()),
            pending_path: None,
            ..series()
        })
        .collect()
}

fn with_root(mut series: Vec<Series>) -> Vec<Series> {
    for s in &mut series {
        s.root_folder_path = Some(NEW_ROOT.into());
    }
    series
}

fn bulk_pending(ids: &[SeriesId]) -> RecordingCommandQueue {
    RecordingCommandQueue::with_active(vec![TvCommand::BulkMoveSeries(BulkMoveSeriesCommand {
        series: ids
            .iter()
            .map(|id| BulkMoveSeries {
                series_id: *id,
                source_path: String::new(),
            })
            .collect(),
        destination_root_folder: String::new(),
    })])
}

#[tokio::test]
async fn should_call_repo_update_many() {
    let series = many();
    let h = Harness::new(series.clone(), Vec::new());

    h.service
        .update_many_series(series.clone(), true)
        .await
        .unwrap();

    assert_eq!(h.series.updates().len(), series.len());
    assert!(h
        .events
        .events()
        .iter()
        .any(|e| matches!(e, TvEvent::SeriesBulkEdited(list) if list.len() == 5)));
}

#[tokio::test]
async fn should_update_path_when_root_folder_path_is_supplied() {
    let series = with_root(many());
    let h = Harness::new(series.clone(), Vec::new());

    let result = h.service.update_many_series(series, false).await.unwrap();

    assert!(result.iter().all(|s| s.path.starts_with(NEW_ROOT)));
}

#[tokio::test]
async fn should_not_update_path_directly_when_deferring() {
    let series = with_root(many());
    let h = Harness::new(series.clone(), Vec::new());

    let result = h
        .service
        .update_many_series(series.clone(), true)
        .await
        .unwrap();

    for (r, s) in result.iter().zip(&series) {
        assert_eq!(r.path, s.path);
    }
}

#[tokio::test]
async fn should_not_update_path_when_deferred_and_root_folder_path_is_empty() {
    let series = many();
    let h = Harness::new(series.clone(), Vec::new());

    let result = h
        .service
        .update_many_series(series.clone(), true)
        .await
        .unwrap();

    for (r, s) in result.iter().zip(&series) {
        assert_eq!(r.path, s.path);
        assert_eq!(r.pending_path, None);
    }
    assert!(h.commands.pushed().is_empty());
}

#[tokio::test]
async fn should_be_able_to_update_many_series() {
    let series: Vec<Series> = (1..=50)
        .map(|i| Series {
            id: SeriesId::new(i),
            title: format!("Title{i}"),
            path: format!("/C/Test/TV/Path{i}"),
            root_folder_path: Some(NEW_ROOT.into()),
            ..series()
        })
        .collect();
    let h = Harness::new(series.clone(), Vec::new());

    let result = h.service.update_many_series(series, false).await.unwrap();

    assert_eq!(result.len(), 50);
    assert_eq!(result[0].path, "/C/Test/TV2/Path1");
}

#[tokio::test]
async fn bulk_should_add_and_remove_tags() {
    let mut series = many();
    series[0].tags = tags(&[1, 2]);
    let h = Harness::new(series.clone(), Vec::new());
    h.tagger.set(
        series[0].id,
        TagChanges {
            tags_to_add: tags(&[3]),
            tags_to_remove: tags(&[1]),
        },
    );

    let result = h.service.update_many_series(series, false).await.unwrap();

    assert_eq!(result[0].tags, tags(&[2, 3]));
}

#[tokio::test]
async fn should_not_overwrite_pending_path_when_a_move_is_already_pending() {
    let mut series = with_root(many());
    for s in &mut series {
        s.pending_path = Some("/C/Test/TV3/name".into());
    }
    let ids: Vec<SeriesId> = series.iter().map(|s| s.id).collect();
    let h = Harness::with_commands(series.clone(), Vec::new(), bulk_pending(&ids));

    let result = h.service.update_many_series(series, true).await.unwrap();

    assert!(result
        .iter()
        .all(|s| s.pending_path.as_deref() == Some("/C/Test/TV3/name")));
    assert!(h.commands.pushed().is_empty());
}

#[tokio::test]
async fn should_set_pending_path_when_deferring() {
    let series = with_root(many());
    let h = Harness::new(series.clone(), Vec::new());

    let result = h.service.update_many_series(series, true).await.unwrap();

    assert!(result.iter().all(|s| s
        .pending_path
        .as_deref()
        .is_some_and(|p| p.starts_with(NEW_ROOT))));
}

#[tokio::test]
async fn should_push_bulk_move_command_when_deferring() {
    let series = with_root(many());
    let h = Harness::new(series.clone(), Vec::new());

    h.service
        .update_many_series(series.clone(), true)
        .await
        .unwrap();

    let pushed = h.commands.pushed();
    assert_eq!(pushed.len(), 1);
    match &pushed[0].0 {
        TvCommand::BulkMoveSeries(c) => {
            let ids: Vec<SeriesId> = c.series.iter().map(|m| m.series_id).collect();
            let expected: Vec<SeriesId> = series.iter().map(|s| s.id).collect();
            assert_eq!(ids, expected);
            assert_eq!(c.destination_root_folder, NEW_ROOT);
        }
        other => panic!("unexpected command {other:?}"),
    }
}

#[tokio::test]
async fn should_not_push_bulk_move_command_when_a_move_is_already_pending() {
    let mut series = with_root(many());
    for s in &mut series {
        s.pending_path = Some("/C/Test/TV3/name".into());
    }
    let ids: Vec<SeriesId> = series.iter().map(|s| s.id).collect();
    let h = Harness::with_commands(series.clone(), Vec::new(), bulk_pending(&ids));

    h.service.update_many_series(series, true).await.unwrap();

    assert!(h.commands.pushed().is_empty());
}

#[tokio::test]
async fn should_not_push_bulk_move_command_when_not_deferring() {
    let series = with_root(many());
    let h = Harness::new(series.clone(), Vec::new());

    h.service.update_many_series(series, false).await.unwrap();

    assert!(h.commands.pushed().is_empty());
}

#[tokio::test]
async fn should_not_touch_path_or_pending_path_for_series_with_genuine_pending_move_when_not_moving_files(
) {
    let mut series = many();
    for s in &mut series {
        s.pending_path = Some("/C/Test/TV3/name".into());
    }
    series[0].tags = tags(&[1]);
    let ids: Vec<SeriesId> = series.iter().map(|s| s.id).collect();
    let h = Harness::with_commands(series.clone(), Vec::new(), bulk_pending(&ids));
    h.tagger.set(
        series[0].id,
        TagChanges {
            tags_to_add: tags(&[2]),
            ..Default::default()
        },
    );

    let result = h
        .service
        .update_many_series(series.clone(), false)
        .await
        .unwrap();

    for (r, s) in result.iter().zip(&series) {
        assert_eq!(r.path, s.path);
        assert_eq!(r.pending_path.as_deref(), Some("/C/Test/TV3/name"));
    }
    assert!(result[0].tags.contains(&TagId::new(2)));
}

// --- ClearStalePendingPathFixture -------------------------------------------

#[tokio::test]
async fn should_clear_stale_pending_path_with_no_backing_command() {
    let stale = Series {
        pending_path: Some("/C/Test/destination".into()),
        ..series()
    };
    let h = Harness::new(vec![stale.clone()], Vec::new());

    let cleared = h.service.clear_stale_pending_paths().await.unwrap();

    assert_eq!(cleared, vec![stale.id]);
    assert_eq!(h.series.snapshot()[0].pending_path, None);
}

#[tokio::test]
async fn should_not_clear_pending_path_with_a_genuine_pending_move() {
    let genuine = Series {
        pending_path: Some("/C/Test/destination".into()),
        ..series()
    };
    let h = Harness::with_commands(vec![genuine.clone()], Vec::new(), move_started(genuine.id));

    let cleared = h.service.clear_stale_pending_paths().await.unwrap();

    assert!(cleared.is_empty());
    assert_eq!(
        h.series.snapshot()[0].pending_path.as_deref(),
        Some("/C/Test/destination")
    );
}

// --- FindByTitleInexactFixture ----------------------------------------------

fn named(id: i32, title: &str, clean: &str, original: Option<&str>) -> Series {
    Series {
        id: SeriesId::new(id),
        title: title.into(),
        clean_title: clean.into(),
        clean_original_title: original.map(Into::into),
        ..Default::default()
    }
}

#[test]
fn should_return_series_when_multiple_match_only_by_original_title() {
    let candidates = [
        named(0, "Translated One", "translatedone", Some("kaguya")),
        named(0, "Translated Two", "translatedtwo", Some("railgun")),
    ];
    let found = find_by_title_inexact(&candidates, "Kaguya Railgun 1080p");
    assert_eq!(found.map(|s| s.title.as_str()), Some("Translated One"));
}

#[test]
fn should_prefer_leftmost_match_across_title_and_original_title() {
    let candidates = [
        named(0, "Railgun", "railgun", None),
        named(0, "Translated", "translated", Some("kaguya")),
    ];
    let found = find_by_title_inexact(&candidates, "Kaguya Railgun 1080p");
    assert_eq!(found.map(|s| s.title.as_str()), Some("Translated"));
}

#[test]
fn should_return_longest_match_when_multiple_series_match() {
    let candidates = [
        named(1, "Show", "show", None),
        named(2, "Show Extra", "showextra", None),
    ];
    let found = find_by_title_inexact(&candidates, "Show.Extra.Special.Title");
    assert_eq!(found.map(|s| s.id), Some(SeriesId::new(2)));
}

#[test]
fn should_return_series_when_its_title_and_original_title_are_the_same() {
    let candidates = [
        named(1, "Show", "show", None),
        named(2, "Show Extra", "showextra", Some("showextra")),
    ];
    let found = find_by_title_inexact(&candidates, "Show.Extra.Special.Title");
    assert_eq!(found.map(|s| s.id), Some(SeriesId::new(2)));
}

#[test]
fn should_return_null_when_multiple_series_match_equally() {
    let candidates = [
        named(1, "Show", "show", None),
        named(2, "Show", "show", None),
    ];
    assert!(find_by_title_inexact(&candidates, "Show.Special.Title").is_none());
}

// --- SeriesTranslationService.UpdateTranslations ----------------------------

fn translation(language: Language, title: &str) -> SeriesTranslation {
    SeriesTranslation {
        language,
        title: title.into(),
        ..Default::default()
    }
}

#[test]
fn translations_are_matched_by_language() {
    let existing = vec![
        translation(Language::ENGLISH, "Old"),
        translation(Language::FRENCH, "Vieux"),
    ];
    let incoming = [
        translation(Language::ENGLISH, "New"),
        translation(Language::GERMAN, "Neu"),
    ];

    let changes = translation_changes(SeriesId::new(7), existing, &incoming);

    assert_eq!(changes.to_update.len(), 1);
    assert_eq!(changes.to_update[0].title, "New");
    assert_eq!(changes.to_update[0].series_id, SeriesId::new(7));
    assert_eq!(changes.to_add.len(), 1);
    assert_eq!(changes.to_add[0].language, Language::GERMAN);
    assert_eq!(changes.to_delete.len(), 1);
    assert_eq!(changes.to_delete[0].language, Language::FRENCH);
}

#[test]
fn detects_path_and_root_folder_changes() {
    let stored = Series {
        path: "/tv/a".into(),
        root_folder_path: Some("/tv".into()),
        ..Default::default()
    };
    let mut updated = stored.clone();
    assert_eq!(path_changes(&stored, &updated), Default::default());

    updated.path = "/tv2/a".into();
    updated.root_folder_path = Some("/tv2".into());
    let changes = path_changes(&stored, &updated);
    assert!(changes.path_changed);
    assert!(changes.root_folder_changed);
}
