//! Metadata consumers: upstream's `FindMetadataFileFixture`s, the files
//! Kodi / Plex / Roksbox / WDTV write (snapshots of upstream's format),
//! enabled / disabled consumers, hash-based rewrites, images and failure
//! paths.

mod svc_extras_support;

use std::time::Duration;

use chrono::{TimeZone, Utc};
use sonarr_core::disk::LocalDiskProvider;
use sonarr_core::models::{
    EpisodeFile, MediaCover, MediaCoverType, MediaInfo, MediaInfoAudioStream,
    MediaInfoSubtitleStream, Series,
};
use sonarr_core::services::episodes::EpisodeFileService;
use sonarr_core::services::extras::files::ExtraKind;
use sonarr_core::services::extras::metadata::{
    self, roksbox::RoksboxMetadata, wdtv::WdtvMetadata, xbmc::XbmcMetadata, MetadataConsumer,
};
use sonarr_core::services::extras::{self, episode_files_of, MetadataFile, MetadataType};
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::profiles::{TagRepository, TagRow};
use svc_extras_support::{s, write, Fixture};

fn bare_series(path: &str) -> Series {
    Series {
        path: path.into(),
        title: "The Series".into(),
        ..Default::default()
    }
}

// ---- FindMetadataFile fixtures ----------------------------------------------------

#[test]
fn roksbox_find_metadata_file() {
    let disk = LocalDiskProvider::new();
    let series = bare_series("/test/tv/The.Series");
    let c = RoksboxMetadata::from_settings(&serde_json::Value::Null);
    let find = |p: &str| c.find_metadata_file(&disk, &series, &format!("/test/tv/The.Series/{p}"));

    assert!(find("file.jpg").is_none());
    for folder in ["Specials", "specials", "Season 1"] {
        let m = find(&format!("{folder}/{folder}.jpg")).unwrap();
        assert_eq!(m.metadata_type, MetadataType::SeasonImage, "{folder}");
    }
    assert_eq!(
        find("Season 1/Season 1.jpg").unwrap().season_number,
        Some(1)
    );
    assert_eq!(
        find("Specials/Specials.jpg").unwrap().season_number,
        Some(0)
    );
    assert_eq!(
        find("the.series.s01e01.episode.xml").unwrap().metadata_type,
        MetadataType::EpisodeMetadata
    );
    assert_eq!(
        find("the.series.s01e01.episode.jpg").unwrap().metadata_type,
        MetadataType::EpisodeImage
    );
    assert!(find("the.series.episode.xml").is_none());
    assert!(find("the.series.episode.jpg").is_none());
    assert!(find("the.series.s01e01.episode-thumb.jpg").is_none());
    let series_image = find("The.Series.jpg").unwrap();
    assert_eq!(series_image.metadata_type, MetadataType::SeriesImage);
    assert_eq!(series_image.relative_path, "The.Series.jpg");
    assert_eq!(series_image.consumer, "RoksboxMetadata");
}

#[test]
fn wdtv_find_metadata_file() {
    let disk = LocalDiskProvider::new();
    let series = bare_series("/test/tv/The.Series");
    let c = WdtvMetadata::from_settings(&serde_json::Value::Null);
    let find = |p: &str| c.find_metadata_file(&disk, &series, &format!("/test/tv/The.Series/{p}"));

    assert!(find("file.jpg").is_none());
    for folder in ["Specials", "specials", "Season 1"] {
        let m = find(&format!("{folder}/folder.jpg")).unwrap();
        assert_eq!(m.metadata_type, MetadataType::SeasonImage, "{folder}");
    }
    assert_eq!(
        find("the.series.s01e01.episode.xml").unwrap().metadata_type,
        MetadataType::EpisodeMetadata
    );
    assert_eq!(
        find("the.series.s01e01.episode.metathumb")
            .unwrap()
            .metadata_type,
        MetadataType::EpisodeImage
    );
    assert!(find("the.series.episode.xml").is_none());
    assert!(find("the.series.episode.metathumb").is_none());
    assert_eq!(
        find("folder.jpg").unwrap().metadata_type,
        MetadataType::SeriesImage
    );
}

#[test]
fn xbmc_find_metadata_file() {
    let dir = tempfile::tempdir().unwrap();
    let series_path = dir.path().join("The.Series");
    let disk = LocalDiskProvider::new();
    let series = bare_series(&s(&series_path));
    let c = XbmcMetadata::from_settings(&serde_json::Value::Null);
    let find = |p: &str| c.find_metadata_file(&disk, &series, &s(&series_path.join(p)));

    assert!(find("file.jpg").is_none());

    let kodi = series_path.join("the.series.s01e01.episode.nfo");
    write(
        &kodi,
        "<?xml version=\"1.0\"?>\n<episodedetails>\n</episodedetails>",
    );
    assert_eq!(
        find("the.series.s01e01.episode.nfo").unwrap().metadata_type,
        MetadataType::EpisodeMetadata
    );
    // A scene nfo is not Kodi's.
    write(&kodi, "Release notes, greetings to the group");
    assert!(find("the.series.s01e01.episode.nfo").is_none());

    assert_eq!(
        find("tvshow.nfo").unwrap().metadata_type,
        MetadataType::SeriesMetadata
    );
    assert_eq!(
        find("poster.jpg").unwrap().metadata_type,
        MetadataType::SeriesImage
    );
    assert_eq!(
        find("fanart.png").unwrap().metadata_type,
        MetadataType::SeriesImage
    );
    let season = find("season02-banner.jpg").unwrap();
    assert_eq!(season.metadata_type, MetadataType::SeasonImage);
    assert_eq!(season.season_number, Some(2));
    assert_eq!(
        find("season-specials-poster.jpg").unwrap().season_number,
        Some(0)
    );
    assert!(find("season-all-poster.jpg").is_none());
    assert_eq!(
        find("The Series - S01E01-thumb.jpg").unwrap().metadata_type,
        MetadataType::EpisodeImage
    );
}

#[test]
fn file_names_after_move() {
    let series = bare_series("/tv/S");
    let file = EpisodeFile {
        relative_path: "Season 1/New Name.mkv".into(),
        ..Default::default()
    };
    let meta = |t, rel: &str| MetadataFile {
        metadata_type: t,
        relative_path: rel.into(),
        ..Default::default()
    };
    let xbmc = XbmcMetadata::default();
    assert_eq!(
        xbmc.filename_after_move(
            &series,
            &file,
            &meta(MetadataType::EpisodeMetadata, "Season 1/Old.nfo")
        ),
        "/tv/S/Season 1/New Name.nfo"
    );
    assert_eq!(
        xbmc.filename_after_move(
            &series,
            &file,
            &meta(MetadataType::EpisodeImage, "Season 1/Old-thumb.jpg")
        ),
        "/tv/S/Season 1/New Name-thumb.jpg"
    );
    let wdtv = WdtvMetadata::from_settings(&serde_json::Value::Null);
    assert_eq!(
        wdtv.filename_after_move(
            &series,
            &file,
            &meta(MetadataType::EpisodeImage, "Season 1/Old.metathumb")
        ),
        "/tv/S/Season 1/New Name.metathumb"
    );
}

// ---- Generated files ----------------------------------------------------------------

async fn rich_fixture() -> Fixture {
    let f = Fixture::with_series(|row| {
        row.overview = Some("A show about <things> & stuff.".into());
        row.certification = Some("TV-14".into());
        row.network = Some("Network".into());
        row.imdb_id = Some("tt0123456".into());
        row.tmdb_id = 55;
        row.tv_maze_id = 66;
        row.tv_rage_id = 77;
        row.status = 1;
        row.first_aired = Some(Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap());
        row.last_aired = Some(Utc.with_ymd_and_hms(2021, 5, 2, 0, 0, 0).unwrap());
        row.ratings = Some(serde_json::json!({"votes": 120, "value": 8.4}));
        row.genres = StringList(vec!["Drama".into(), "Comedy".into()]);
        row.actors = Some(serde_json::json!([
            {"name": "Actor One", "character": "Hero", "images": [{"coverType": "headshot", "remoteUrl": "https://img/actor1.jpg"}]},
            {"name": "Actor Two", "character": "Villain", "images": []}
        ]));
        row.tags = Json([1].into_iter().collect());
    })
    .await;
    TagRepository::new(f.ctx.main_db().pool())
        .insert(TagRow::new("kids"))
        .await
        .unwrap();
    f
}

async fn file_with_media_info(f: &Fixture) -> EpisodeFile {
    let mut file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    file.scene_name = Some("Series.Title.S01E01.720p.HDTV.x264-GRP".into());
    file.media_info = Some(MediaInfo {
        schema_revision: 14,
        video_format: Some("h264".into()),
        video_bitrate: 2_000_000,
        width: 1280,
        height: 720,
        video_fps: 23.976,
        run_time: Duration::from_millis(2_701_500),
        scan_type: Some("Progressive".into()),
        audio_streams: vec![
            MediaInfoAudioStream {
                language: Some("eng".into()),
                format: Some("ac3".into()),
                bitrate: 384_000,
                channels: 6,
                ..Default::default()
            },
            MediaInfoAudioStream {
                language: Some("fre".into()),
                format: Some("aac".into()),
                channels: 2,
                ..Default::default()
            },
        ],
        subtitle_streams: vec![MediaInfoSubtitleStream {
            language: Some("eng".into()),
            ..Default::default()
        }],
        ..Default::default()
    });
    EpisodeFileService::new(&f.ctx).update(&file).await.unwrap();
    file
}

async fn read(f: &Fixture, rel: &str) -> String {
    std::fs::read_to_string(f.series_path().join(rel)).unwrap()
}

#[tokio::test]
async fn kodi_writes_tvshow_and_episode_nfo() {
    let f = rich_fixture().await;
    f.add_consumer(
        "XbmcMetadata",
        true,
        serde_json::json!({"seriesMetadata": true, "seriesMetadataEpisodeGuide": true, "episodeMetadata": true, "seriesImages": false, "seasonImages": false, "episodeImages": false}),
    )
    .await;
    file_with_media_info(&f).await;
    let series = sonarr_core::services::series::SeriesService::new(&f.ctx)
        .get(f.series.id)
        .await
        .unwrap();
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, series.id).await.unwrap();
    let written = metadata::create_after_series_scan(&env, &series, &files)
        .await
        .unwrap();
    assert_eq!(written.len(), 2);

    insta::assert_snapshot!("kodi_tvshow_nfo", read(&f, "tvshow.nfo").await);
    insta::assert_snapshot!(
        "kodi_episode_nfo",
        read(&f, "Season 1/Series Title - S01E01.nfo").await
    );

    let rows = MetadataFile::by_series(&f.ctx, series.id).await.unwrap();
    let tvshow = rows
        .iter()
        .find(|r| r.metadata_type == MetadataType::SeriesMetadata)
        .unwrap();
    assert_eq!(tvshow.relative_path, "tvshow.nfo");
    assert_eq!(tvshow.consumer, "XbmcMetadata");
    assert_eq!(tvshow.extension, ".nfo");
    assert_eq!(tvshow.hash.as_deref().map(str::len), Some(64));
    let episode = rows
        .iter()
        .find(|r| r.metadata_type == MetadataType::EpisodeMetadata)
        .unwrap();
    assert_eq!(episode.relative_path, "Season 1/Series Title - S01E01.nfo");
    assert_eq!(episode.season_number, Some(1));
    assert!(episode.episode_file_id.is_some());
}

/// An AVI whose audio stream has no language: upstream 4.0.20 writes
/// `<language />` (an empty `AudioLanguages` list gives the element no
/// content); we wrote `<language></language>`.
#[tokio::test]
async fn kodi_episode_nfo_with_untagged_audio_has_an_empty_language_element() {
    let f = rich_fixture().await;
    f.add_consumer(
        "XbmcMetadata",
        true,
        serde_json::json!({"seriesMetadata": false, "episodeMetadata": true, "seriesImages": false, "seasonImages": false, "episodeImages": false}),
    )
    .await;
    let mut file = file_with_media_info(&f).await;
    if let Some(mi) = file.media_info.as_mut() {
        for a in &mut mi.audio_streams {
            a.language = None;
        }
    }
    EpisodeFileService::new(&f.ctx).update(&file).await.unwrap();
    let series = sonarr_core::services::series::SeriesService::new(&f.ctx)
        .get(f.series.id)
        .await
        .unwrap();
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, series.id).await.unwrap();
    metadata::create_after_series_scan(&env, &series, &files)
        .await
        .unwrap();
    let nfo = read(&f, "Season 1/Series Title - S01E01.nfo").await;
    assert!(nfo.contains("<language />"), "{nfo}");
    assert!(!nfo.contains("<language></language>"), "{nfo}");
}

#[tokio::test]
async fn kodi_series_url_only_and_watched_status() {
    let f = Fixture::new().await;
    f.add_consumer(
        "XbmcMetadata",
        true,
        serde_json::json!({"seriesMetadata": false, "seriesMetadataUrl": true}),
    )
    .await;
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    // Kodi marked it watched in the existing nfo.
    write(
        &f.series_path().join("Season 1/Series Title - S01E01.nfo"),
        "<episodedetails><watched>true</watched></episodedetails>",
    );
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, f.series.id).await.unwrap();
    metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    assert_eq!(
        read(&f, "tvshow.nfo").await,
        "https://www.thetvdb.com/?tab=series&id=1234"
    );
    let nfo = read(&f, "Season 1/Series Title - S01E01.nfo").await;
    assert!(nfo.contains("<watched>true</watched>"), "{nfo}");
    assert!(nfo.contains("<thumb />"), "{nfo}");
    assert!(!nfo.contains("<fileinfo>"));
    let _ = file;
}

#[tokio::test]
async fn disabled_consumers_write_nothing() {
    let f = rich_fixture().await;
    for c in [
        "XbmcMetadata",
        "PlexMetadata",
        "RoksboxMetadata",
        "WdtvMetadata",
    ] {
        f.add_consumer(c, false, serde_json::json!({})).await;
    }
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, f.series.id).await.unwrap();
    let written = metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    assert!(written.is_empty());
    let mut entries: Vec<String> = walk(&f.series_path());
    entries.sort();
    assert_eq!(
        entries,
        vec!["Season 1/Series Title - S01E01.mkv".to_string()]
    );
    assert!(MetadataFile::by_series(&f.ctx, f.series.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn enabled_consumer_with_its_options_off_writes_nothing() {
    let f = Fixture::new().await;
    f.add_consumer(
        "XbmcMetadata",
        true,
        serde_json::json!({"seriesMetadata": false, "seriesMetadataUrl": false, "episodeMetadata": false, "seriesImages": false, "seasonImages": false, "episodeImages": false}),
    )
    .await;
    f.add_consumer(
        "PlexMetadata",
        true,
        serde_json::json!({"seriesPlexMatchFile": false}),
    )
    .await;
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, f.series.id).await.unwrap();
    let written = metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    assert!(written.is_empty());
    assert_eq!(walk(&f.series_path()).len(), 1);
}

fn walk(root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(s(p.strip_prefix(root).unwrap()));
            }
        }
    }
    out
}

#[tokio::test]
async fn unchanged_metadata_is_not_rewritten() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", true, serde_json::json!({}))
        .await;
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, f.series.id).await.unwrap();
    metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();

    // A marker survives a second run: the contents' hash is unchanged.
    write(&f.series_path().join("tvshow.nfo"), "marker");
    let written = metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    assert!(written.is_empty(), "{written:?}");
    assert_eq!(read(&f, "tvshow.nfo").await, "marker");
    let rows = MetadataFile::by_series(&f.ctx, f.series.id).await.unwrap();
    assert_eq!(rows.len(), 2);

    // Changed series data is written.
    let mut series = f.series.clone();
    series.title = "Series Title Renamed".into();
    let written = metadata::create_after_series_scan(&env, &series, &files)
        .await
        .unwrap();
    assert_eq!(written.len(), 1);
    assert!(read(&f, "tvshow.nfo")
        .await
        .contains("<title>Series Title Renamed</title>"));
    assert_eq!(
        MetadataFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        2
    );

    // A deleted file is recreated (its row is cleaned first).
    std::fs::remove_file(f.series_path().join("tvshow.nfo")).unwrap();
    metadata::create_after_series_scan(&env, &series, &files)
        .await
        .unwrap();
    assert!(f.series_path().join("tvshow.nfo").exists());
    assert_eq!(
        MetadataFile::by_series(&f.ctx, f.series.id)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn unwritable_metadata_is_logged_and_the_rest_still_written() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", true, serde_json::json!({}))
        .await;
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    // A folder where tvshow.nfo should go.
    std::fs::create_dir_all(f.series_path().join("tvshow.nfo")).unwrap();
    let env = f.env().await;
    let files = episode_files_of(&f.ctx, f.series.id).await.unwrap();
    let written = metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].metadata_type, MetadataType::EpisodeMetadata);
    assert!(f.series_path().join("tvshow.nfo").is_dir());
}

#[tokio::test]
async fn missing_series_folder_skips_metadata() {
    let f = Fixture::new().await;
    f.add_consumer("XbmcMetadata", true, serde_json::json!({}))
        .await;
    let mut series = f.series.clone();
    series.path = s(&f.tv.join("Missing"));
    let env = f.env().await;
    let written = metadata::create_after_series_scan(&env, &series, &[])
        .await
        .unwrap();
    assert!(written.is_empty());
    assert!(!f.tv.join("Missing").exists());
}

#[tokio::test]
async fn plex_writes_plexmatch_with_episode_mappings() {
    let f = Fixture::with_series(|row| row.imdb_id = Some("tt0123456".into())).await;
    f.add_consumer(
        "PlexMetadata",
        true,
        serde_json::json!({"seriesPlexMatchFile": true, "episodeMappings": true}),
    )
    .await;
    f.add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    f.add_episode_file("Season 1/Series Title - S01E02-E03.mkv", &[2, 3])
        .await;
    let env = f.env().await;
    // Plex writes the series file on scan and after imports.
    metadata::create_after_episodes_imported(&env, &f.series)
        .await
        .unwrap();
    insta::assert_snapshot!("plex_plexmatch", read(&f, ".plexmatch").await);
}

#[tokio::test]
async fn roksbox_and_wdtv_episode_xml() {
    let f = rich_fixture().await;
    f.add_consumer("RoksboxMetadata", true, serde_json::json!({}))
        .await;
    f.add_consumer("WdtvMetadata", true, serde_json::json!({}))
        .await;
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01-E02.mkv", &[1, 2])
        .await;
    let series = sonarr_core::services::series::SeriesService::new(&f.ctx)
        .get(f.series.id)
        .await
        .unwrap();
    let env = f.env().await;
    let with = extras::FileWithEpisodes {
        episodes: f.episodes_of(&file).await,
        file,
    };
    metadata::create_after_episode_import(&env, &series, &with)
        .await
        .unwrap();
    // Both consumers write `<episode>.xml`; WDTV runs last and wins, as
    // upstream (consumers in definition order).
    let rows = MetadataFile::by_series(&f.ctx, series.id).await.unwrap();
    assert_eq!(rows.len(), 2);
    insta::assert_snapshot!(
        "wdtv_episode_xml",
        read(&f, "Season 1/Series Title - S01E01-E02.xml").await
    );
    let roksbox = metadata::roksbox::RoksboxMetadata::episode_xml(&series, &with);
    insta::assert_snapshot!("roksbox_episode_xml", roksbox);
}

// ---- Images ------------------------------------------------------------------------

#[tokio::test]
async fn kodi_images_from_covers_and_remote_urls() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(b"jpeg".to_vec()))
        .mount(&server)
        .await;
    let season_url = format!("{}/season1.jpg", server.uri());
    let shot_url = format!("{}/shot.jpg", server.uri());
    let f = Fixture::with_series(|row| {
        row.images = serde_json::json!([{"coverType": "poster", "remoteUrl": "https://example.invalid/p.jpg"}]);
        row.seasons = Some(serde_json::json!([
            {"seasonNumber": 1, "monitored": true, "images": [{"coverType": "poster", "remoteUrl": season_url}]}
        ]));
    })
    .await;
    f.add_consumer(
        "XbmcMetadata",
        true,
        serde_json::json!({"seriesMetadata": false, "episodeMetadata": false}),
    )
    .await;
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    // The cached poster (MediaCoverService's copy).
    let cover = f
        .root
        .join("config/MediaCover")
        .join(f.series.id.get().to_string())
        .join("poster.jpg");
    write(&cover, "cached poster");

    let env = f.env().await;
    let mut files = episode_files_of(&f.ctx, f.series.id).await.unwrap();
    files[0].episodes[0].images = vec![MediaCover {
        cover_type: MediaCoverType::Screenshot,
        url: None,
        remote_url: Some(shot_url.clone()),
    }];
    let written = metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    let mut types: Vec<_> = written.iter().map(|w| w.metadata_type).collect();
    types.sort_by_key(|t| *t as i32);
    assert_eq!(
        types,
        vec![
            MetadataType::SeriesImage,
            MetadataType::SeasonImage,
            MetadataType::EpisodeImage
        ]
    );
    assert_eq!(read(&f, "poster.jpg").await, "cached poster");
    assert_eq!(read(&f, "season01-poster.jpg").await, "jpeg");
    assert_eq!(
        read(&f, "Season 1/Series Title - S01E01-thumb.jpg").await,
        "jpeg"
    );
    assert!(!f.series_path().join("season01-poster.jpg.part").exists());

    // Existing images are not downloaded again.
    std::fs::write(f.series_path().join("poster.jpg"), "user poster").unwrap();
    let again = metadata::create_after_series_scan(&env, &f.series, &files)
        .await
        .unwrap();
    assert!(again.is_empty());
    assert_eq!(read(&f, "poster.jpg").await, "user poster");
    let _ = file;
}

#[tokio::test]
async fn failed_image_download_is_logged_and_not_recorded() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .respond_with(wiremock::ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let season_url = format!("{}/season1.jpg", server.uri());
    let f = Fixture::with_series(|row| {
        row.seasons = Some(serde_json::json!([
            {"seasonNumber": 1, "monitored": true, "images": [{"coverType": "poster", "remoteUrl": season_url}]}
        ]));
    })
    .await;
    f.add_consumer(
        "XbmcMetadata",
        true,
        serde_json::json!({"seriesMetadata": false}),
    )
    .await;
    let env = f.env().await;
    let written = metadata::create_after_series_scan(&env, &f.series, &[])
        .await
        .unwrap();
    assert!(written.is_empty());
    assert!(!f.series_path().join("season01-poster.jpg").exists());
    assert!(!f.series_path().join("season01-poster.jpg.part").exists());
}
