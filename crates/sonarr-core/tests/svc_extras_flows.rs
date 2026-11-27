//! Extras through their triggers: a disk scan claiming existing extras
//! (the `on_series_scanned` hook), renames (the `RenameFiles` completion
//! broadcast), deleting episode files, imports with metadata, downloads
//! processed, folders created and media covers updated.

mod svc_extras_support;

use std::path::Path;
use std::time::Duration;

use sonarr_core::app::{ResourceAction, ResourceEvent};
use sonarr_core::media_files::EpisodeFolderCreated;
use sonarr_core::models::Language;
use sonarr_core::services::episodes::{DeleteMediaFileReason, EpisodeFileService};
use sonarr_core::services::extras::files::{upsert, ExtraKind};
use sonarr_core::services::extras::{
    self, MetadataFile, MetadataType, OtherExtraFile, SubtitleFile,
};
use sonarr_core::services::imports::{disk_scan, ImportEnv};
use svc_extras_support::{s, write, Fixture};

const KODI_NFO: &str = "<?xml version=\"1.0\"?>\n<tvshow>\n  <title>x</title>\n</tvshow>";

async fn wait_until(mut done: impl FnMut() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn completed(name: &str, body: serde_json::Value) -> ResourceEvent {
    ResourceEvent {
        name: "command".into(),
        action: ResourceAction::Updated,
        resource: Some(serde_json::json!({ "name": name, "status": "completed", "body": body })),
    }
}

fn exists(p: &Path) -> bool {
    p.exists()
}

// ---- Disk scan --------------------------------------------------------------------

#[tokio::test]
async fn scan_claims_existing_subtitles_others_and_metadata() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", false, serde_json::json!({}))
        .await;
    extras::start(&f.ctx).await;
    let season = f.series_path().join("Season 1");
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    write(&season.join("Series Title - S01E01.en.forced.srt"), "sub");
    write(&season.join("Series Title - S01E01.nfo"), "scene notes");
    write(&season.join("Unrelated.txt"), "?");
    write(&f.series_path().join("tvshow.nfo"), KODI_NFO);

    let env = ImportEnv::load(&f.ctx).await.unwrap();
    disk_scan::scan(&env, &f.series, None).await.unwrap();

    let files = EpisodeFileService::new(&f.ctx)
        .by_series(f.series.id)
        .await
        .unwrap();
    assert_eq!(files.len(), 1);
    let subs = SubtitleFile::by_series(&f.ctx, f.series.id).await.unwrap();
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_eq!(
        subs[0].relative_path,
        "Season 1/Series Title - S01E01.en.forced.srt"
    );
    assert_eq!(subs[0].language, Language::ENGLISH);
    assert_eq!(subs[0].language_tags, vec!["forced".to_string()]);
    assert_eq!(subs[0].episode_file_id, files[0].id);
    assert_eq!(subs[0].season_number, 1);

    let others = OtherExtraFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap();
    assert_eq!(others.len(), 1, "{others:?}");
    assert_eq!(
        others[0].relative_path,
        "Season 1/Series Title - S01E01.nfo"
    );

    let metadata = MetadataFile::by_series(&f.ctx, f.series.id).await.unwrap();
    assert_eq!(metadata.len(), 1, "{metadata:?}");
    assert_eq!(metadata[0].relative_path, "tvshow.nfo");
    assert_eq!(metadata[0].consumer, "XbmcMetadata");
    assert_eq!(metadata[0].metadata_type, MetadataType::SeriesMetadata);

    // A second scan keeps the rows (no duplicates, nothing rewritten).
    disk_scan::scan(&env, &f.series, None).await.unwrap();
    let subs2 = SubtitleFile::by_series(&f.ctx, f.series.id).await.unwrap();
    assert_eq!(subs2.len(), 1);
    assert_eq!(subs2[0].id, subs[0].id);
    assert_eq!(
        OtherExtraFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        MetadataFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(f.series_path().join("tvshow.nfo")).unwrap(),
        KODI_NFO
    );

    // A file gone from disk loses its row on the next scan.
    std::fs::remove_file(season.join("Series Title - S01E01.nfo")).unwrap();
    disk_scan::scan(&env, &f.series, None).await.unwrap();
    assert!(OtherExtraFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn scan_writes_enabled_kodi_metadata() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", true, serde_json::json!({}))
        .await;
    extras::start(&f.ctx).await;
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let env = ImportEnv::load(&f.ctx).await.unwrap();
    disk_scan::scan(&env, &f.series, None).await.unwrap();
    assert!(f.series_path().join("tvshow.nfo").exists());
    assert!(f
        .series_path()
        .join("Season 1/Series Title - S01E01.nfo")
        .exists());
    assert_eq!(
        MetadataFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        2
    );
}

// ---- Rename ----------------------------------------------------------------------

#[tokio::test]
async fn rename_moves_extras_with_the_episode_file() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", false, serde_json::json!({}))
        .await;
    extras::start(&f.ctx).await;
    let season = f.series_path().join("Season 1");
    let mut file = f
        .add_episode_file("Season 1/Old Name - S01E01.mkv", &[1])
        .await;
    let other_file = f
        .add_episode_file("Season 1/Other - S01E02.mkv", &[2])
        .await;
    for name in [
        "Old Name - S01E01.1.en.srt",
        "Old Name - S01E01.2.en.srt",
        "Old Name - S01E01.fr.forced.srt",
        "Old Name - S01E01.nfo",
        "Old Name - S01E01-thumb.jpg",
        "Old Name - S01E01.jpg",
        "Other - S01E02.en.srt",
    ] {
        write(&season.join(name), name);
    }
    let sub = |rel: &str, lang: Language, tags: &[&str], file_id| SubtitleFile {
        series_id: f.series.id,
        season_number: 1,
        episode_file_id: file_id,
        relative_path: format!("Season 1/{rel}"),
        extension: ".srt".into(),
        language: lang,
        language_tags: tags.iter().map(|t| t.to_string()).collect(),
        ..Default::default()
    };
    let mut subs = vec![
        sub(
            "Old Name - S01E01.1.en.srt",
            Language::ENGLISH,
            &[],
            file.id,
        ),
        sub(
            "Old Name - S01E01.2.en.srt",
            Language::ENGLISH,
            &[],
            file.id,
        ),
        sub(
            "Old Name - S01E01.fr.forced.srt",
            Language::FRENCH,
            &["forced"],
            file.id,
        ),
        sub(
            "Other - S01E02.en.srt",
            Language::ENGLISH,
            &[],
            other_file.id,
        ),
    ];
    upsert(&f.ctx, &mut subs).await.unwrap();
    let other = |rel: &str, ext: &str| OtherExtraFile {
        series_id: f.series.id,
        season_number: 1,
        episode_file_id: file.id,
        relative_path: format!("Season 1/{rel}"),
        extension: ext.into(),
        ..Default::default()
    };
    let mut others = vec![
        other("Old Name - S01E01.nfo", ".nfo"),
        other("Old Name - S01E01.jpg", ".jpg"),
    ];
    upsert(&f.ctx, &mut others).await.unwrap();
    let mut thumb = vec![MetadataFile {
        series_id: f.series.id,
        season_number: Some(1),
        episode_file_id: Some(file.id),
        relative_path: "Season 1/Old Name - S01E01-thumb.jpg".into(),
        extension: ".jpg".into(),
        consumer: "XbmcMetadata".into(),
        metadata_type: MetadataType::EpisodeImage,
        ..Default::default()
    }];
    upsert(&f.ctx, &mut thumb).await.unwrap();
    // Something is already where the image would go: it is not replaced.
    write(&season.join("New Name - S01E01.jpg"), "user image");

    // What RenameFiles does to the video, then its completion broadcast.
    std::fs::rename(
        season.join("Old Name - S01E01.mkv"),
        season.join("New Name - S01E01.mkv"),
    )
    .unwrap();
    file.relative_path = "Season 1/New Name - S01E01.mkv".into();
    EpisodeFileService::new(&f.ctx).update(&file).await.unwrap();
    f.ctx.events().publish(completed(
        "RenameFiles",
        serde_json::json!({ "seriesId": f.series.id.get(), "files": [file.id.get()] }),
    ));

    let target = season.join("New Name - S01E01.fr.forced.srt");
    let thumb_target = season.join("New Name - S01E01-thumb.jpg");
    wait_until(|| exists(&target) && exists(&thumb_target)).await;
    // Give the listener a moment to finish its last moves.
    tokio::time::sleep(Duration::from_millis(200)).await;

    for name in [
        "New Name - S01E01.1.en.srt",
        "New Name - S01E01.2.en.srt",
        "New Name - S01E01.fr.forced.srt",
        "New Name - S01E01.nfo",
        "New Name - S01E01-thumb.jpg",
        "Other - S01E02.en.srt",
    ] {
        assert!(season.join(name).exists(), "{name}");
    }
    assert_eq!(
        std::fs::read_to_string(season.join("New Name - S01E01.jpg")).unwrap(),
        "user image"
    );
    assert!(season.join("Old Name - S01E01.jpg").exists());

    let mut sub_paths: Vec<_> = SubtitleFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.relative_path)
        .collect();
    sub_paths.sort();
    assert_eq!(
        sub_paths,
        vec![
            "Season 1/New Name - S01E01.1.en.srt",
            "Season 1/New Name - S01E01.2.en.srt",
            "Season 1/New Name - S01E01.fr.forced.srt",
            "Season 1/Other - S01E02.en.srt",
        ]
    );
    let mut other_paths: Vec<_> = OtherExtraFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.relative_path)
        .collect();
    other_paths.sort();
    assert_eq!(
        other_paths,
        vec![
            "Season 1/New Name - S01E01.nfo",
            "Season 1/Old Name - S01E01.jpg"
        ]
    );
    let meta = MetadataFile::by_series(&f.ctx, f.series.id).await.unwrap();
    assert_eq!(
        meta[0].relative_path,
        "Season 1/New Name - S01E01-thumb.jpg"
    );
}

// ---- Episode file deleted --------------------------------------------------------

struct Deleted {
    f: Fixture,
    file: sonarr_core::models::EpisodeFile,
}

async fn with_extras() -> Deleted {
    let f = Fixture::new().await;
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let other_file = f
        .add_episode_file("Season 1/Series Title - S01E02.mkv", &[2])
        .await;
    let season = f.series_path().join("Season 1");
    for name in [
        "Series Title - S01E01.en.srt",
        "Series Title - S01E01.nfo",
        "Series Title - S01E01-thumb.jpg",
        "Series Title - S01E02.en.srt",
    ] {
        write(&season.join(name), name);
    }
    let mut subs = vec![
        SubtitleFile {
            series_id: f.series.id,
            season_number: 1,
            episode_file_id: file.id,
            relative_path: "Season 1/Series Title - S01E01.en.srt".into(),
            extension: ".srt".into(),
            language: Language::ENGLISH,
            ..Default::default()
        },
        SubtitleFile {
            series_id: f.series.id,
            season_number: 1,
            episode_file_id: other_file.id,
            relative_path: "Season 1/Series Title - S01E02.en.srt".into(),
            extension: ".srt".into(),
            language: Language::ENGLISH,
            ..Default::default()
        },
    ];
    upsert(&f.ctx, &mut subs).await.unwrap();
    upsert(
        &f.ctx,
        &mut [OtherExtraFile {
            series_id: f.series.id,
            season_number: 1,
            episode_file_id: file.id,
            relative_path: "Season 1/Series Title - S01E01.nfo".into(),
            extension: ".nfo".into(),
            ..Default::default()
        }],
    )
    .await
    .unwrap();
    upsert(
        &f.ctx,
        &mut [MetadataFile {
            series_id: f.series.id,
            season_number: Some(1),
            episode_file_id: Some(file.id),
            relative_path: "Season 1/Series Title - S01E01-thumb.jpg".into(),
            extension: ".jpg".into(),
            consumer: "XbmcMetadata".into(),
            metadata_type: MetadataType::EpisodeImage,
            ..Default::default()
        }],
    )
    .await
    .unwrap();
    Deleted { f, file }
}

async fn counts(f: &Fixture) -> (usize, usize, usize) {
    (
        SubtitleFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        OtherExtraFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        MetadataFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
    )
}

#[tokio::test]
async fn deleting_an_episode_file_deletes_its_extras() {
    let d = with_extras().await;
    extras::on_episode_file_deleted(&d.f.ctx, &d.file, DeleteMediaFileReason::Manual).await;
    let season = d.f.series_path().join("Season 1");
    assert!(!season.join("Series Title - S01E01.en.srt").exists());
    assert!(!season.join("Series Title - S01E01.nfo").exists());
    assert!(!season.join("Series Title - S01E01-thumb.jpg").exists());
    // The other episode's subtitle stays.
    assert!(season.join("Series Title - S01E02.en.srt").exists());
    assert_eq!(counts(&d.f).await, (1, 0, 0));
}

#[tokio::test]
async fn deleted_extras_go_to_the_recycle_bin() {
    let d = with_extras().await;
    let bin = d.f.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    d.f.set("RecycleBin", &s(&bin)).await;
    extras::on_episode_file_deleted(&d.f.ctx, &d.file, DeleteMediaFileReason::Upgrade).await;
    let recycled = bin.join("Series Title").join("Season 1");
    assert_eq!(
        std::fs::read_to_string(recycled.join("Series Title - S01E01.en.srt")).unwrap(),
        "Series Title - S01E01.en.srt"
    );
    assert!(recycled.join("Series Title - S01E01.nfo").exists());
    assert!(recycled.join("Series Title - S01E01-thumb.jpg").exists());
    assert_eq!(counts(&d.f).await, (1, 0, 0));
}

#[tokio::test]
async fn database_cleanup_keeps_extra_files_on_disk() {
    let d = with_extras().await;
    extras::on_episode_file_deleted(&d.f.ctx, &d.file, DeleteMediaFileReason::NoLinkedEpisodes)
        .await;
    let season = d.f.series_path().join("Season 1");
    assert!(season.join("Series Title - S01E01.en.srt").exists());
    assert!(season.join("Series Title - S01E01.nfo").exists());
    assert_eq!(counts(&d.f).await, (1, 0, 0));
}

#[tokio::test]
async fn extras_already_gone_from_disk_only_lose_their_rows() {
    let d = with_extras().await;
    let season = d.f.series_path().join("Season 1");
    std::fs::remove_file(season.join("Series Title - S01E01.en.srt")).unwrap();
    extras::on_episode_file_deleted(&d.f.ctx, &d.file, DeleteMediaFileReason::MissingFromDisk)
        .await;
    assert_eq!(counts(&d.f).await, (1, 0, 0));
}

// ---- Import with metadata ----------------------------------------------------------

#[tokio::test]
async fn import_writes_kodi_nfo_and_keeps_the_scene_nfo_as_orig() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", true, serde_json::json!({}))
        .await;
    let video = f
        .downloads
        .join("Series.Title.S01E01")
        .join("Series.Title.S01E01.mkv");
    write(&video, "video");
    write(&video.with_extension("nfo"), "scene notes");
    write(&video.with_extension("srt"), "sub");
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let local = f.local(&video, &[1]);
    extras::import_episode(&f.ctx, &local, &file, false).await;

    let season = f.series_path().join("Season 1");
    let kodi = std::fs::read_to_string(season.join("Series Title - S01E01.nfo")).unwrap();
    assert!(kodi.contains("<episodedetails>"), "{kodi}");
    assert_eq!(
        std::fs::read_to_string(season.join("Series Title - S01E01.nfo-orig")).unwrap(),
        "scene notes"
    );
    assert!(season.join("Series Title - S01E01.srt").exists());
    let others = OtherExtraFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap();
    assert_eq!(others.len(), 1);
    assert_eq!(
        others[0].relative_path,
        "Season 1/Series Title - S01E01.nfo-orig"
    );
    assert_eq!(others[0].extension, ".nfo-orig");
    let metadata = MetadataFile::by_series(&f.ctx, f.series.id).await.unwrap();
    assert_eq!(metadata.len(), 1);
    assert_eq!(metadata[0].metadata_type, MetadataType::EpisodeMetadata);
}

#[tokio::test]
async fn downloads_processed_writes_series_metadata_of_imported_series() {
    let f = Fixture::new().await;
    f.add_consumer(
        "PlexMetadata",
        true,
        serde_json::json!({ "episodeMappings": true }),
    )
    .await;
    extras::start(&f.ctx).await;
    let video = f.downloads.join("Series.Title.S01E01.mkv");
    write(&video, "video");
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    extras::import_episode(&f.ctx, &f.local(&video, &[1]), &file, true).await;
    let plexmatch = f.series_path().join(".plexmatch");
    assert!(!plexmatch.exists());

    f.ctx.events().publish(completed(
        "ProcessMonitoredDownloads",
        serde_json::json!({}),
    ));
    wait_until(|| exists(&plexmatch)).await;
    let content = std::fs::read_to_string(&plexmatch).unwrap();
    assert!(
        content.contains("Episode: S01E01: Season 1/Series Title - S01E01.mkv"),
        "{content}"
    );
}

#[tokio::test]
async fn episode_folder_created_and_media_covers_updated() {
    let f = Fixture::with_series(|row| {
        row.images = serde_json::json!([{"coverType": "poster", "remoteUrl": "https://example.invalid/p.jpg"}]);
    })
    .await;
    f.add_consumer("XbmcMetadata", true, serde_json::json!({}))
        .await;
    let created = EpisodeFolderCreated {
        series_folder: Some(f.series.path.clone()),
        ..Default::default()
    };
    extras::on_episode_folder_created(&f.ctx, &f.series, &created).await;
    assert!(f.series_path().join("tvshow.nfo").exists());
    assert!(!f.series_path().join("poster.jpg").exists());

    let cover = f
        .root
        .join("config/MediaCover")
        .join(f.series.id.get().to_string())
        .join("poster.jpg");
    write(&cover, "poster");
    extras::on_media_covers_updated(&f.ctx, &f.series).await;
    assert_eq!(
        std::fs::read_to_string(f.series_path().join("poster.jpg")).unwrap(),
        "poster"
    );
    let images: Vec<_> = MetadataFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap()
        .into_iter()
        .filter(|m| m.metadata_type == MetadataType::SeriesImage)
        .collect();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].relative_path, "poster.jpg");
}
