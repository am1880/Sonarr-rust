//! Port of upstream `TvTests/MoveSeriesServiceFixture`.

mod tv_common;

use std::sync::Arc;

use sonarr_core::ids::SeriesId;
use sonarr_core::models::Series;
use sonarr_core::tv::commands::{BulkMoveSeries, BulkMoveSeriesCommand, MoveSeriesCommand};
use sonarr_core::tv::events::TvEvent;
use sonarr_core::tv::memory::MemoryMoveFs;
use sonarr_core::tv::move_series::{plan_move, MovePlan, MoveSeriesService};
use tv_common::*;

const SOURCE: &str = "/C/Test/TV/Series";
const DESTINATION: &str = "/C/Test/TV2/Series";

fn command() -> MoveSeriesCommand {
    MoveSeriesCommand {
        series_id: SeriesId::new(1),
        source_path: SOURCE.into(),
        destination_path: DESTINATION.into(),
    }
}

fn bulk_command() -> BulkMoveSeriesCommand {
    BulkMoveSeriesCommand {
        series: vec![BulkMoveSeries {
            series_id: SeriesId::new(1),
            source_path: SOURCE.into(),
        }],
        destination_root_folder: "/C/Test/TV2".into(),
    }
}

struct Ctx {
    h: Harness,
    fs: Arc<MemoryMoveFs>,
    svc: MoveSeriesService,
}

fn ctx(series: Series, fs: MemoryMoveFs) -> Ctx {
    let h = Harness::new(vec![series], Vec::new());
    let fs = Arc::new(fs);
    let svc = MoveSeriesService {
        series_service: h.service.clone(),
        fs: fs.clone(),
        namer: Arc::new(|_: &Series| "Series".to_string()),
    };
    Ctx { h, fs, svc }
}

fn both_exist() -> MemoryMoveFs {
    MemoryMoveFs::new([SOURCE.to_string(), DESTINATION.to_string()])
}

fn failing() -> MemoryMoveFs {
    both_exist().failing_moves("io error")
}

#[tokio::test]
async fn should_log_error_when_move_throws_an_exception() {
    let c = ctx(series(), failing());
    let outcome = c.svc.execute_move(&command()).await.unwrap();
    assert!(outcome.error.is_some());
}

#[tokio::test]
async fn should_revert_series_path_on_error() {
    let c = ctx(series(), failing());
    c.svc.execute_move(&command()).await.unwrap();

    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].path, SOURCE);
}

#[tokio::test]
async fn should_update_series_path_after_successful_move() {
    let c = ctx(series(), both_exist());
    c.svc.execute_move(&command()).await.unwrap();

    assert_eq!(
        c.fs.moves(),
        vec![(SOURCE.to_string(), DESTINATION.to_string())]
    );
    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].path, DESTINATION);
    assert!(c
        .h
        .events
        .events()
        .iter()
        .any(|e| matches!(e, TvEvent::SeriesMoved { .. })));
}

#[tokio::test]
async fn should_use_destination_path() {
    let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = called.clone();
    let mut c = ctx(series(), both_exist());
    c.svc.namer = Arc::new(move |_: &Series| {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        "Other".to_string()
    });

    c.svc.execute_move(&command()).await.unwrap();

    assert_eq!(
        c.fs.moves(),
        vec![(SOURCE.to_string(), DESTINATION.to_string())]
    );
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn should_build_new_path_when_root_folder_is_provided() {
    let c = ctx(series(), both_exist());
    c.svc.execute_bulk_move(&bulk_command()).await.unwrap();

    assert_eq!(
        c.fs.moves(),
        vec![(SOURCE.to_string(), "/C/Test/TV2/Series".to_string())]
    );
}

#[tokio::test]
async fn should_skip_series_folder_if_it_does_not_exist_and_update_path_when_destination_exists() {
    let c = ctx(series(), MemoryMoveFs::new([DESTINATION.to_string()]));
    let outcome = c.svc.execute_move(&command()).await.unwrap();

    assert_eq!(outcome.plan, MovePlan::AlreadyMoved);
    assert!(c.fs.moves().is_empty());
    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].path, DESTINATION);
}

#[tokio::test]
async fn should_update_path_to_destination_if_neither_source_nor_destination_folder_exists() {
    let c = ctx(series(), MemoryMoveFs::new(Vec::<String>::new()));
    let outcome = c.svc.execute_move(&command()).await.unwrap();

    assert_eq!(outcome.plan, MovePlan::NothingToMove);
    assert!(c.fs.moves().is_empty());
    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].path, DESTINATION);
    assert_eq!(updates[0].pending_path, None);
}

#[tokio::test]
async fn should_update_path_to_destination_when_source_path_is_invalid() {
    let c = ctx(series(), both_exist());
    let mut cmd = command();
    cmd.source_path = String::new();

    let outcome = c.svc.execute_move(&cmd).await.unwrap();

    assert_eq!(outcome.plan, MovePlan::InvalidSource);
    assert_eq!(c.h.series.updates()[0].path, DESTINATION);
}

#[tokio::test]
async fn should_clear_pending_path_after_successful_move() {
    let s = Series {
        pending_path: Some(DESTINATION.into()),
        ..series()
    };
    let c = ctx(s, both_exist());
    c.svc.execute_move(&command()).await.unwrap();

    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].pending_path, None);
}

#[tokio::test]
async fn should_clear_pending_path_after_failed_move() {
    let s = Series {
        pending_path: Some(DESTINATION.into()),
        ..series()
    };
    let c = ctx(s, failing());
    c.svc.execute_move(&command()).await.unwrap();

    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].pending_path, None);
}

#[tokio::test]
async fn should_clear_pending_path_when_already_at_destination() {
    let s = Series {
        pending_path: Some(DESTINATION.into()),
        ..series()
    };
    let c = ctx(s, both_exist());
    let cmd = MoveSeriesCommand {
        series_id: SeriesId::new(1),
        source_path: SOURCE.into(),
        destination_path: SOURCE.into(),
    };

    let outcome = c.svc.execute_move(&cmd).await.unwrap();

    assert_eq!(outcome.plan, MovePlan::SameLocation);
    let updates = c.h.series.updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].pending_path, None);
}

#[test]
fn plan_move_creates_parent_folder() {
    assert_eq!(
        plan_move(SOURCE, "/C/Test/TV2/S/Series", true, false),
        MovePlan::Move {
            parent: Some("/C/Test/TV2/S".into())
        }
    );
}
