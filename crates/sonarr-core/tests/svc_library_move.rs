//! `MoveSeries` / `BulkMoveSeries` on temp folders, including a failed move.

mod svc_library_support;

use chrono::Utc;
use sonarr_core::models::Series;
use sonarr_core::services::commands::CommandStatus;
use sonarr_core::services::series::{DbSeriesStore, SeriesEditorChanges, SeriesService};
use sonarr_core::tv::ports::SeriesStore;
use svc_library_support::*;

async fn series_at(e: &Env, path: &str, tvdb_id: i32, title: &str) -> Series {
    let profile = insert_profile(&e.ctx).await;
    std::fs::create_dir_all(format!("{path}/Season 1")).unwrap();
    std::fs::write(format!("{path}/Season 1/ep.mkv"), b"video").unwrap();
    DbSeriesStore::new(e.ctx.main_db().pool())
        .insert(Series {
            tvdb_id,
            title: title.into(),
            clean_title: title.to_lowercase(),
            sort_title: title.to_lowercase(),
            title_slug: title.to_lowercase(),
            path: path.into(),
            quality_profile_id: profile,
            season_folder: true,
            monitored: true,
            added: Utc::now(),
            ..Default::default()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn update_with_move_files_moves_the_folder() {
    let e = env().await;
    let source = format!("{}/a/Show", e.root());
    let destination = format!("{}/b/Show", e.root());
    let series = series_at(&e, &source, 1, "Show").await;

    let mut changes = series.clone();
    changes.path = destination.clone();
    let updated = SeriesService::new(&e.ctx)
        .update(changes, true)
        .await
        .unwrap();
    // The path changes once the move is done.
    assert_eq!(updated.path, source);
    e.idle().await;

    let mv = e
        .queue()
        .all()
        .into_iter()
        .find(|c| c.name == "MoveSeries")
        .expect("move queued");
    assert_eq!(mv.status, CommandStatus::Completed, "{:?}", mv.exception);
    assert!(std::path::Path::new(&format!("{destination}/Season 1/ep.mkv")).is_file());
    assert!(!std::path::Path::new(&source).exists());
    let stored = SeriesService::new(&e.ctx).get(series.id).await.unwrap();
    assert_eq!(stored.path, destination);
    assert!(stored.pending_path.is_none());
    assert!(e.events().iter().any(|ev| ev.name == "series"));
    e.stop().await;
}

#[tokio::test]
async fn failed_move_keeps_the_files_and_reverts_the_path() {
    let e = env().await;
    let source = format!("{}/a/Show", e.root());
    let series = series_at(&e, &source, 1, "Show").await;
    // The destination's parent is a file: creating it fails.
    std::fs::write(format!("{}/blocker", e.root()), b"x").unwrap();
    let destination = format!("{}/blocker/Show", e.root());

    let done = e
        .run(
            "MoveSeries",
            serde_json::json!({
                "seriesId": series.id.get(),
                "sourcePath": source,
                "destinationPath": destination,
            }),
        )
        .await;
    assert_eq!(
        done.status,
        CommandStatus::Completed,
        "{:?}",
        done.exception
    );
    assert!(std::path::Path::new(&format!("{source}/Season 1/ep.mkv")).is_file());
    let stored = SeriesService::new(&e.ctx).get(series.id).await.unwrap();
    assert_eq!(stored.path, source);
    assert!(stored.pending_path.is_none());
    e.stop().await;
}

#[tokio::test]
async fn editor_root_folder_change_with_move_files_bulk_moves() {
    let e = env().await;
    let one = series_at(&e, &format!("{}/old/One", e.root()), 1, "One").await;
    let two = series_at(&e, &format!("{}/old/Two", e.root()), 2, "Two").await;
    let new_root = format!("{}/new", e.root());
    std::fs::create_dir_all(&new_root).unwrap();

    SeriesService::new(&e.ctx)
        .bulk_edit(SeriesEditorChanges {
            series_ids: vec![one.id, two.id],
            root_folder_path: Some(new_root.clone()),
            move_files: true,
            ..Default::default()
        })
        .await
        .unwrap();
    e.idle().await;

    let bulk = e
        .queue()
        .all()
        .into_iter()
        .find(|c| c.name == "BulkMoveSeries")
        .expect("bulk move queued");
    assert_eq!(
        bulk.status,
        CommandStatus::Completed,
        "{:?}",
        bulk.exception
    );
    for (s, name) in [(&one, "One"), (&two, "Two")] {
        let stored = SeriesService::new(&e.ctx).get(s.id).await.unwrap();
        assert_eq!(stored.path, format!("{new_root}/{name}"));
        assert!(std::path::Path::new(&format!("{new_root}/{name}/Season 1/ep.mkv")).is_file());
    }
    e.stop().await;
}
