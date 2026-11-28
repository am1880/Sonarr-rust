//! Rename previews and `RenameFiles` / `RenameSeries` on a temp folder.

mod svc_library_support;

use chrono::Utc;
use sonarr_core::ids::{EpisodeFileId, SeriesId};
use sonarr_core::models::{EpisodeFile, Season, Series};
use sonarr_core::services::activity::history::HistoryService;
use sonarr_core::services::commands::CommandStatus;
use sonarr_core::services::episodes::EpisodeFileService;
use sonarr_core::services::library::rename_previews;
use sonarr_core::services::series::{DbSeriesStore, RootFolderService};
use sonarr_core::services::settings::NamingConfigService;
use sonarr_core::tv::ports::SeriesStore;
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow};
use svc_library_support::*;

struct Fixture {
    series: Series,
    files: Vec<EpisodeFileId>,
}

/// A series folder with two episode files under old names.
async fn fixture(e: &Env) -> Fixture {
    RootFolderService::new(&e.ctx).add(&e.root()).await.unwrap();
    let profile = insert_profile(&e.ctx).await;
    let naming = NamingConfigService::new(&e.ctx);
    let mut config = naming.get().await.unwrap();
    config.rename_episodes = true;
    naming.save(&config).await.unwrap();

    let path = format!("{}/Family Guy", e.root());
    std::fs::create_dir_all(format!("{path}/old")).unwrap();
    let series = DbSeriesStore::new(e.ctx.main_db().pool())
        .insert(Series {
            tvdb_id: 75978,
            title: "Family Guy".into(),
            clean_title: "familyguy".into(),
            sort_title: "family guy".into(),
            title_slug: "family-guy".into(),
            path: path.clone(),
            quality_profile_id: profile,
            season_folder: true,
            monitored: true,
            added: Utc::now(),
            seasons: vec![
                Season {
                    season_number: 1,
                    monitored: true,
                    ..Default::default()
                },
                Season {
                    season_number: 2,
                    monitored: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        })
        .await
        .unwrap();

    let files = EpisodeFileService::new(&e.ctx);
    let mut ids = Vec::new();
    for (season, number, name) in [(1, 1, "old/fg.101.mkv"), (2, 3, "fg.203.mkv")] {
        std::fs::write(format!("{path}/{name}"), b"video").unwrap();
        let file = files
            .add(&EpisodeFile {
                series_id: series.id,
                season_number: season,
                relative_path: name.into(),
                size: 5,
                date_added: Utc::now(),
                ..Default::default()
            })
            .await
            .unwrap();
        EpisodeRepository::new(e.ctx.main_db().pool())
            .insert(&EpisodeRow {
                series_id: series.id.get(),
                season_number: season,
                episode_number: number,
                title: Some(format!("Title {season}x{number}")),
                episode_file_id: file.id.get(),
                monitored: true,
                ..Default::default()
            })
            .await
            .unwrap();
        ids.push(file.id);
    }
    Fixture { series, files: ids }
}

#[tokio::test]
async fn previews_list_files_whose_name_changes() {
    let e = env().await;
    let f = fixture(&e).await;

    let all = rename_previews(&e.ctx, f.series.id, None).await.unwrap();
    assert_eq!(all.len(), 2);
    // Newest season first.
    assert_eq!(all[0].season_number, 2);
    assert_eq!(all[0].episode_numbers, vec![3]);
    assert_eq!(all[0].episode_file_id, f.files[1]);
    assert_eq!(all[0].existing_path, "fg.203.mkv");
    assert!(
        all[0]
            .new_path
            .starts_with("Season 2/Family Guy - S02E03 - Title 2x3"),
        "{}",
        all[0].new_path
    );
    assert!(all[0].new_path.ends_with(".mkv"));

    let season = rename_previews(&e.ctx, f.series.id, Some(1)).await.unwrap();
    assert_eq!(season.len(), 1);
    assert_eq!(season[0].existing_path, "old/fg.101.mkv");

    assert!(rename_previews(&e.ctx, SeriesId::new(99), None)
        .await
        .is_err());
    e.stop().await;
}

#[tokio::test]
async fn rename_files_moves_updates_rows_and_records_history() {
    let e = env().await;
    let f = fixture(&e).await;
    let previews = rename_previews(&e.ctx, f.series.id, Some(1)).await.unwrap();
    let expected = previews[0].new_path.clone();

    let done = e
        .run(
            "RenameFiles",
            serde_json::json!({"seriesId": f.series.id.get(), "files": [f.files[0].get()]}),
        )
        .await;
    assert_eq!(
        done.status,
        CommandStatus::Completed,
        "{:?}",
        done.exception
    );

    let path = &f.series.path;
    assert!(std::path::Path::new(&format!("{path}/{expected}")).is_file());
    assert!(!std::path::Path::new(&format!("{path}/old/fg.101.mkv")).exists());
    // The emptied folder was removed.
    assert!(!std::path::Path::new(&format!("{path}/old")).exists());
    // Only the selected file was renamed.
    assert!(std::path::Path::new(&format!("{path}/fg.203.mkv")).is_file());

    let file = EpisodeFileService::new(&e.ctx)
        .get(f.files[0])
        .await
        .unwrap();
    assert_eq!(file.relative_path, expected);

    let history = HistoryService::new(&e.ctx)
        .get_by_series(f.series.id, None)
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    let h = &history[0].history;
    assert_eq!(h.event_type.as_i32(), 6); // EpisodeFileRenamed
    assert_eq!(h.source_title, format!("{path}/old/fg.101.mkv"));
    assert_eq!(h.data_value("SourceRelativePath"), Some("old/fg.101.mkv"));
    assert_eq!(h.data_value("RelativePath"), Some(expected.as_str()));

    assert!(rename_previews(&e.ctx, f.series.id, Some(1))
        .await
        .unwrap()
        .is_empty());

    // Renaming the whole series renames the rest.
    let done = e
        .run(
            "RenameSeries",
            serde_json::json!({"seriesIds": [f.series.id.get()]}),
        )
        .await;
    assert_eq!(
        done.status,
        CommandStatus::Completed,
        "{:?}",
        done.exception
    );
    assert!(rename_previews(&e.ctx, f.series.id, None)
        .await
        .unwrap()
        .is_empty());
    assert!(!std::path::Path::new(&format!("{path}/fg.203.mkv")).exists());
    e.stop().await;
}

/// Upstream renames the extra files in its synchronous
/// `SeriesRenamedEvent` handler: when `RenameFiles` reports completion the
/// subtitles already carry the new name (we used to rename them later,
/// from the command's completion broadcast).
#[tokio::test]
async fn rename_files_renames_extras_before_completing() {
    use sonarr_core::models::Language;
    use sonarr_core::services::extras::files::upsert;
    use sonarr_core::services::extras::SubtitleFile;

    let e = env().await;
    let f = fixture(&e).await;
    let path = &f.series.path;
    std::fs::write(format!("{path}/old/fg.101.en.srt"), b"subs").unwrap();
    let mut subs = vec![SubtitleFile {
        series_id: f.series.id,
        season_number: 1,
        episode_file_id: f.files[0],
        relative_path: "old/fg.101.en.srt".into(),
        extension: ".srt".into(),
        language: Language::ENGLISH,
        ..Default::default()
    }];
    upsert(&e.ctx, &mut subs).await.unwrap();
    let expected = rename_previews(&e.ctx, f.series.id, Some(1)).await.unwrap()[0]
        .new_path
        .clone();

    let done = e
        .run(
            "RenameFiles",
            serde_json::json!({"seriesId": f.series.id.get(), "files": [f.files[0].get()]}),
        )
        .await;
    assert_eq!(
        done.status,
        CommandStatus::Completed,
        "{:?}",
        done.exception
    );

    let srt = format!("{path}/{}.en.srt", expected.trim_end_matches(".mkv"));
    assert!(std::path::Path::new(&srt).is_file(), "{srt}");
    assert!(!std::path::Path::new(&format!("{path}/old/fg.101.en.srt")).exists());
    e.stop().await;
}
