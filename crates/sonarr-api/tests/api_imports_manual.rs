//! `GET` / `POST /api/v3/manualimport` and the `ManualImport` command
//! through the full router, on a temporary folder.

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::models::{MediaInfo, MediaInfoAudioStream};
use sonarr_core::services::imports::{set_media_info_provider, MediaInfoProvider};
use sonarr_core::services::settings::ConfigService;
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow, SeriesRepository, SeriesRow};
use sonarr_db::repositories::profiles::{
    QualityProfileRepository, RootFolderRepository, RootFolderRow,
};
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Media;

#[async_trait]
impl MediaInfoProvider for Media {
    async fn media_info(&self, _path: &str) -> Option<MediaInfo> {
        Some(MediaInfo {
            schema_revision: 14,
            width: 1280,
            height: 720,
            run_time: std::time::Duration::from_secs(45 * 60),
            audio_streams: vec![MediaInfoAudioStream::default()],
            ..Default::default()
        })
    }
}

struct Harness {
    ctx: AppContext,
    dir: tempfile::TempDir,
    series_id: i32,
    episode_ids: Vec<i32>,
}

impl Harness {
    async fn new() -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ctx = AppContext::new(db, None, dir.path().join("config"), reqwest::Client::new());
        sonarr_core::services::settings::on_startup(&ctx)
            .await
            .unwrap();
        set_media_info_provider(&ctx, Arc::new(Media));
        ConfigService::new(&ctx)
            .set_value("SkipFreeSpaceCheckWhenImporting", "True")
            .await
            .unwrap();
        let pool = ctx.main_db().pool();
        let tv = dir.path().join("tv");
        std::fs::create_dir_all(&tv).unwrap();
        RootFolderRepository::new(pool)
            .insert(RootFolderRow {
                id: 0,
                path: tv.to_string_lossy().into_owned(),
            })
            .await
            .unwrap();
        let profile = QualityProfileRepository::new(pool).all().await.unwrap()[0].id;
        let series_id = SeriesRepository::new(pool)
            .insert(&SeriesRow {
                tvdb_id: 1234,
                title: "Series Title".into(),
                clean_title: "seriestitle".into(),
                sort_title: Some("series title".into()),
                title_slug: Some("series-title".into()),
                path: tv.join("Series Title").to_string_lossy().into_owned(),
                images: json!([]),
                season_folder: true,
                runtime: 45,
                quality_profile_id: profile,
                original_language: 1,
                added: Utc::now(),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut episode_ids = Vec::new();
        for n in 1..=2 {
            episode_ids.push(
                EpisodeRepository::new(pool)
                    .insert(&EpisodeRow {
                        series_id,
                        season_number: 1,
                        episode_number: n,
                        title: Some(format!("Episode {n}")),
                        monitored: true,
                        air_date_utc: Some(Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap()),
                        ..Default::default()
                    })
                    .await
                    .unwrap(),
            );
        }
        Self {
            ctx,
            dir,
            series_id,
            episode_ids,
        }
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("X-Api-Key", KEY);
        let body = match body {
            Some(v) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let config = ApiConfig {
            api_key: KEY.into(),
            ..Default::default()
        };
        let app = sonarr_api::router(AppState::new(config).with_core(self.ctx.clone()));
        let res = app.oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[tokio::test]
async fn lists_and_reprocesses_files_of_a_folder() {
    let h = Harness::new().await;
    let title = "Series.Title.S01E01.720p.HDTV-GRP";
    let folder = h.dir.path().join("downloads").join(title);
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join(format!("{title}.mkv"));
    std::fs::write(&file, vec![1u8; 2048]).unwrap();
    let folder_s = folder.to_string_lossy().into_owned();
    let file_s = file.to_string_lossy().into_owned();

    let (status, list) = h
        .send(
            Method::GET,
            &format!("/api/v3/manualimport?folder={}", enc(&folder_s)),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let item = &list[0];
    assert_eq!(item["path"], file_s.as_str());
    assert_eq!(item["relativePath"], format!("{title}.mkv"));
    assert_eq!(item["folderName"], title);
    assert_eq!(item["name"], title);
    assert_eq!(item["size"], 2048);
    assert_eq!(item["series"]["id"], h.series_id);
    assert_eq!(item["seasonNumber"], 1);
    assert_eq!(item["episodes"][0]["id"], h.episode_ids[0]);
    assert_eq!(item["quality"]["quality"]["name"], "HDTV-720p");
    // Weight 7 (HDTV-720p) + version 1.
    assert_eq!(item["qualityWeight"], 8);
    assert_eq!(item["releaseGroup"], "GRP");
    assert_eq!(item["releaseType"], "singleEpisode");
    assert_eq!(item["rejections"], json!([]));

    // Reassign to episode 2.
    let (status, processed) = h
        .send(
            Method::POST,
            "/api/v3/manualimport",
            Some(json!([{
                "path": file_s,
                "seriesId": h.series_id,
                "seasonNumber": 1,
                "episodeIds": [h.episode_ids[1]],
                "quality": item["quality"].clone(),
                "languages": [{"id": 1, "name": "English"}],
                "releaseGroup": "GRP",
                "indexerFlags": 0,
                "releaseType": "singleEpisode"
            }])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{processed}");
    let p = &processed[0];
    assert_eq!(p["episodes"][0]["id"], h.episode_ids[1]);
    assert_eq!(p["rejections"], json!([]));
    assert!(p.get("episodeIds").is_none());

    // Nothing selected: an empty list, as upstream with no parameters.
    let (_, empty) = h.send(Method::GET, "/api/v3/manualimport", None).await;
    assert_eq!(empty, json!([]));

    // The series' own files.
    let (_, by_series) = h
        .send(
            Method::GET,
            &format!("/api/v3/manualimport?seriesId={}", h.series_id),
            None,
        )
        .await;
    assert_eq!(by_series, json!([]));

    // The command imports the file.
    let (status, command) = h
        .send(
            Method::POST,
            "/api/v3/command",
            Some(json!({
                "name": "ManualImport",
                "importMode": "copy",
                "files": [{
                    "path": file_s,
                    "folderName": title,
                    "seriesId": h.series_id,
                    "episodeIds": [h.episode_ids[1]],
                    "quality": item["quality"].clone(),
                    "languages": [{"id": 1, "name": "English"}],
                    "releaseGroup": "GRP",
                    "indexerFlags": 0,
                    "releaseType": "singleEpisode"
                }]
            })),
        )
        .await;
    assert!(status.is_success(), "{command}");
    let model = sonarr_core::services::commands::CommandQueueManager::for_context(&h.ctx)
        .all()
        .into_iter()
        .find(|c| c.name == "ManualImport")
        .unwrap();
    sonarr_core::services::imports::manual_import(h.ctx.clone(), model)
        .await
        .unwrap();
    let (_, by_series) = h
        .send(
            Method::GET,
            &format!("/api/v3/manualimport?seriesId={}", h.series_id),
            None,
        )
        .await;
    assert_eq!(by_series.as_array().unwrap().len(), 1, "{by_series}");
    assert_eq!(by_series[0]["episodes"][0]["id"], h.episode_ids[1]);
    assert!(by_series[0]["episodeFileId"].as_i64().unwrap() > 0);
    assert!(file.exists(), "copied");
}
