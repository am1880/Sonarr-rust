//! Activity endpoints through the full router: history, blocklist, queue,
//! logs, file system, disk space, updates, backups, media covers, parse.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use chrono::{TimeZone, Utc};
use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::models::{
    DownloadProtocol, Episode, Language, ReleaseInfo, RemoteEpisode, Series,
};
use sonarr_core::services::activity::download_clients::{
    pin_client, ClientProtocol, DownloadClient, DownloadClientDefinition, DownloadClientError,
    DownloadClientInfo, DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus,
    RemoteRelease, ValidationFailure,
};
use sonarr_core::services::activity::history::{EpisodeGrabbed, HistoryService};
use sonarr_core::services::activity::tracked::refresh_tracked_downloads;
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow, SeriesRepository, SeriesRow};
use sonarr_db::repositories::providers::{
    DownloadClientRepository, DownloadClientRow, LogRepository, LogRow,
};
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Harness {
    ctx: AppContext,
    dir: tempfile::TempDir,
}

impl Harness {
    async fn new(with_log_db: bool) -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let log_db = if with_log_db {
            Some(Database::open_in_memory(DbKind::Log).await.unwrap())
        } else {
            None
        };
        let dir = tempfile::tempdir().unwrap();
        let ctx = AppContext::new(db, log_db, dir.path(), reqwest::Client::new());
        Self { ctx, dir }
    }

    fn app(&self) -> Router {
        let config = ApiConfig {
            api_key: KEY.into(),
            ..Default::default()
        };
        sonarr_api::router(AppState::new(config).with_core(self.ctx.clone()))
    }

    async fn send(
        &self,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Vec<u8>, Option<String>) {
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
        let res = self.app().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let ct = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (status, bytes, ct)
    }

    async fn json(&self, uri: &str) -> Value {
        let (status, body, _) = self.send(Method::GET, uri, None).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{uri}: {}",
            String::from_utf8_lossy(&body)
        );
        serde_json::from_slice(&body).unwrap()
    }
}

async fn seed_series(ctx: &AppContext, images: Value) -> (Series, Vec<Episode>) {
    let pool = ctx.main_db().pool();
    let id = SeriesRepository::new(pool)
        .insert(&SeriesRow {
            tvdb_id: 1234,
            title: "Series Title".into(),
            clean_title: "seriestitle".into(),
            sort_title: Some("series title".into()),
            title_slug: Some("series-title".into()),
            path: "/tv/Series Title".into(),
            images,
            quality_profile_id: 1,
            added: Utc::now(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut episodes = Vec::new();
    for n in 1..=2 {
        let eid = EpisodeRepository::new(pool)
            .insert(&EpisodeRow {
                series_id: id,
                season_number: 1,
                episode_number: n,
                title: Some(format!("Episode {n}")),
                ..Default::default()
            })
            .await
            .unwrap();
        episodes.push(Episode {
            id: EpisodeId::new(eid),
            series_id: SeriesId::new(id),
            season_number: 1,
            episode_number: n,
            ..Default::default()
        });
    }
    (
        Series {
            id: SeriesId::new(id),
            title: "Series Title".into(),
            ..Default::default()
        },
        episodes,
    )
}

async fn grab(ctx: &AppContext, series: &Series, episodes: &[Episode], download_id: &str) {
    let mut remote = RemoteEpisode {
        series: Some(series.clone()),
        episodes: episodes.to_vec(),
        languages: vec![Language::ENGLISH],
        ..Default::default()
    };
    remote.release = ReleaseInfo {
        title: "Series.Title.S01E01.720p.HDTV-GRP".into(),
        indexer: "MyIndexer".into(),
        size: 100,
        download_protocol: DownloadProtocol::Usenet,
        publish_date: Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap(),
        ..Default::default()
    };
    HistoryService::new(ctx)
        .record_grabbed(&EpisodeGrabbed {
            remote_episode: &remote,
            download_client: "Sabnzbd".into(),
            download_client_name: "SAB".into(),
            download_client_id: 1,
            download_id: Some(download_id.into()),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn empty_database_returns_well_formed_pages() {
    let h = Harness::new(false).await;
    assert_eq!(
        h.json("/api/v3/history").await,
        json!({"page":1,"pageSize":10,"sortKey":"date","sortDirection":"descending","totalRecords":0,"records":[]})
    );
    assert_eq!(
        h.json("/api/v3/blocklist?page=2&pageSize=20").await,
        json!({"page":2,"pageSize":20,"sortKey":"date","sortDirection":"descending","totalRecords":0,"records":[]})
    );
    assert_eq!(
        h.json("/api/v3/queue?page=1&pageSize=20&sortKey=timeleft&sortDirection=ascending&includeUnknownSeriesItems=true").await,
        json!({"page":1,"pageSize":20,"sortKey":"timeleft","sortDirection":"ascending","totalRecords":0,"records":[]})
    );
    // Log database disabled: `new PagingResource<LogResource>()`.
    assert_eq!(
        h.json("/api/v3/log").await,
        json!({"page":0,"pageSize":0,"sortDirection":"default","totalRecords":0,"records":[]})
    );
    assert_eq!(
        h.json("/api/v3/queue/status").await,
        json!({"totalCount":0,"count":0,"unknownCount":0,"errors":false,"warnings":false,"unknownErrors":false,"unknownWarnings":false})
    );
    for uri in [
        "/api/v3/queue/details",
        "/api/v3/history/since?date=2024-01-01",
        "/api/v3/update",
        "/api/v3/system/backup",
        "/api/v3/log/file",
        "/api/v3/log/file/update",
        "/api/v3/release?seriesId=1",
        "/api/v3/manualimport",
    ] {
        assert_eq!(h.json(uri).await, json!([]), "{uri}");
    }
    let disks = h.json("/api/v3/diskspace").await;
    // Upstream writes `label` even when the volume has none.
    for d in disks.as_array().unwrap() {
        assert!(d["label"].is_string(), "{d}");
    }
}

/// Deprecated upstream but still served (v3 clients such as Overseerr and
/// LunaSea call it); we answered 404.
#[tokio::test]
async fn language_profile_endpoints_answer_the_deprecated_profile() {
    let h = Harness::new(false).await;
    let profile = json!({
        "name": "Deprecated",
        "upgradeAllowed": true,
        "cutoff": {"id": 1, "name": "English"},
        "languages": [{"language": {"id": 1, "name": "English"}, "allowed": true}],
        "id": 1
    });
    assert_eq!(h.json("/api/v3/languageprofile").await, json!([profile]));
    assert_eq!(h.json("/api/v3/languageprofile/1").await, profile);
    assert_eq!(h.json("/api/v3/languageprofile/schema").await, profile);
    let (status, _, _) = h
        .send(
            Method::PUT,
            "/api/v3/languageprofile/1",
            Some(profile.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, _, _) = h
        .send(Method::DELETE, "/api/v3/languageprofile/0", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn requires_the_api_key() {
    let h = Harness::new(false).await;
    let res = h
        .app()
        .oneshot(Request::get("/api/v3/queue").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn history_records_with_embeds_filters_and_mark_failed() {
    let h = Harness::new(false).await;
    let (series, episodes) = seed_series(&h.ctx, json!([])).await;
    grab(&h.ctx, &series, &episodes, "SAB_1").await;

    let page = h
        .json("/api/v3/history?includeSeries=true&includeEpisode=true&sortKey=series.sortTitle&sortDirection=ascending")
        .await;
    assert_eq!(page["totalRecords"], 2);
    assert_eq!(page["sortKey"], "series.sortTitle");
    let r = &page["records"][0];
    for key in [
        "id",
        "episodeId",
        "seriesId",
        "sourceTitle",
        "languages",
        "quality",
        "customFormats",
        "customFormatScore",
        "qualityCutoffNotMet",
        "date",
        "downloadId",
        "eventType",
        "data",
        "episode",
        "series",
    ] {
        assert!(r.get(key).is_some(), "missing {key} in {r}");
    }
    assert_eq!(r["eventType"], "grabbed");
    assert_eq!(r["data"]["indexer"], "MyIndexer");
    assert_eq!(r["quality"]["quality"]["id"], 0);
    assert_eq!(r["languages"][0]["name"], "English");
    assert_eq!(r["series"]["title"], "Series Title");

    // Filters.
    let eid = episodes[0].id.get();
    assert_eq!(
        h.json(&format!("/api/v3/history?episodeId={eid}")).await["totalRecords"],
        1
    );
    assert_eq!(
        h.json("/api/v3/history?eventType=4").await["totalRecords"],
        0
    );
    assert_eq!(
        h.json("/api/v3/history?eventType=1&downloadId=SAB_1").await["totalRecords"],
        2
    );
    assert_eq!(
        h.json("/api/v3/history?seriesIds=999").await["totalRecords"],
        0
    );
    let (status, _, _) = h
        .send(Method::GET, "/api/v3/history?episodeId=abc", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let series_history = h
        .json(&format!(
            "/api/v3/history/series?seriesId={}&seasonNumber=1",
            series.id
        ))
        .await;
    assert_eq!(series_history.as_array().unwrap().len(), 2);
    assert!(series_history[0].get("series").is_none());
    let (status, _, _) = h
        .send(Method::GET, "/api/v3/history/series?seriesId=999", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        h.json("/api/v3/history/since?date=2000-01-01&eventType=grabbed")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let id = r["id"].as_i64().unwrap();
    let (status, body, _) = h
        .send(Method::POST, &format!("/api/v3/history/failed/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        h.json("/api/v3/history?eventType=downloadFailed").await["totalRecords"],
        2
    );

    // The failure is blocklisted.
    let blocklist = h.json("/api/v3/blocklist").await;
    assert_eq!(blocklist["totalRecords"], 1);
    let b = &blocklist["records"][0];
    for key in [
        "id",
        "seriesId",
        "episodeIds",
        "sourceTitle",
        "languages",
        "quality",
        "customFormats",
        "date",
        "protocol",
        "indexer",
        "message",
        "series",
    ] {
        assert!(b.get(key).is_some(), "missing {key} in {b}");
    }
    assert_eq!(b["protocol"], "usenet");
    assert_eq!(b["message"], "Manually marked as failed");
    assert_eq!(
        h.json("/api/v3/blocklist?protocols=torrent").await["totalRecords"],
        0
    );
    assert_eq!(
        h.json(&format!("/api/v3/blocklist?seriesIds={}", series.id))
            .await["totalRecords"],
        1
    );

    let bid = b["id"].as_i64().unwrap();
    let (status, _, _) = h
        .send(
            Method::DELETE,
            "/api/v3/blocklist/bulk",
            Some(json!({"ids": [bid]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h.json("/api/v3/blocklist").await["totalRecords"], 0);

    // Unknown history id.
    let (status, _, _) = h
        .send(Method::POST, "/api/v3/history/failed/9999", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

struct FakeClient {
    definition: DownloadClientDefinition,
    items: Vec<DownloadClientItem>,
    removed: Mutex<Vec<String>>,
}

#[async_trait]
impl DownloadClient for FakeClient {
    fn name(&self) -> &str {
        "Fake"
    }
    fn protocol(&self) -> ClientProtocol {
        ClientProtocol::Usenet
    }
    fn definition(&self) -> &DownloadClientDefinition {
        &self.definition
    }
    async fn download(&self, _: &RemoteRelease) -> Result<Option<String>, DownloadClientError> {
        Ok(None)
    }
    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError> {
        Ok(self.items.clone())
    }
    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        _: bool,
    ) -> Result<(), DownloadClientError> {
        self.removed.lock().unwrap().push(item.download_id.clone());
        Ok(())
    }
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError> {
        Ok(DownloadClientInfo::default())
    }
    async fn validate(&self) -> Vec<ValidationFailure> {
        Vec::new()
    }
}

#[tokio::test]
async fn queue_lists_and_removes_tracked_downloads() {
    let h = Harness::new(false).await;
    let (series, episodes) = seed_series(&h.ctx, json!([])).await;
    let mut row = DownloadClientRow {
        enable: true,
        name: "Fake SAB".into(),
        implementation: "Sabnzbd".into(),
        config_contract: "SabnzbdSettings".into(),
        settings: json!({}),
        priority: 1,
        ..Default::default()
    };
    let cid = DownloadClientRepository::new(h.ctx.main_db().pool())
        .insert(&mut row)
        .await
        .unwrap();
    let item = |id: &str, title: &str| DownloadClientItem {
        client_info: DownloadClientItemClientInfo {
            protocol: ClientProtocol::Usenet,
            type_name: "Fake".into(),
            id: cid,
            name: "Fake SAB".into(),
            ..Default::default()
        },
        download_id: id.into(),
        title: title.into(),
        total_size: 1000,
        remaining_size: 250,
        remaining_time: Some(std::time::Duration::from_secs(90)),
        status: DownloadItemStatus::Downloading,
        can_be_removed: true,
        ..Default::default()
    };
    let client = Arc::new(FakeClient {
        definition: DownloadClientDefinition {
            id: cid,
            name: "Fake SAB".into(),
            ..Default::default()
        },
        items: vec![
            item("SAB_A", "Series.Title.S01E01E02.720p.HDTV-GRP"),
            item("SAB_U", "Unknown.Show.S02E02.720p.HDTV-GRP"),
        ],
        removed: Mutex::new(Vec::new()),
    });
    pin_client(&h.ctx, cid, client.clone());
    refresh_tracked_downloads(&h.ctx).await.unwrap();

    // Unknown-series items are hidden unless asked for.
    let page = h
        .json("/api/v3/queue?includeSeries=true&includeEpisode=true")
        .await;
    assert_eq!(page["totalRecords"], 2);
    let records = page["records"].as_array().unwrap();
    let ids: Vec<i64> = records
        .iter()
        .map(|r| r["episodeId"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&i64::from(episodes[0].id.get())));
    assert!(ids.contains(&i64::from(episodes[1].id.get())));
    let r = &records[0];
    for key in [
        "id",
        "seriesId",
        "episodeId",
        "seasonNumber",
        "series",
        "episode",
        "languages",
        "quality",
        "customFormats",
        "customFormatScore",
        "size",
        "title",
        "estimatedCompletionTime",
        "status",
        "trackedDownloadStatus",
        "trackedDownloadState",
        "statusMessages",
        "downloadId",
        "protocol",
        "downloadClient",
        "downloadClientHasPostImportCategory",
        "outputPath",
        "episodeHasFile",
        "sizeleft",
        "timeleft",
    ] {
        if key == "outputPath" {
            continue;
        }
        assert!(r.get(key).is_some(), "missing {key} in {r}");
    }
    assert_eq!(r["status"], "downloading");
    assert_eq!(r["trackedDownloadState"], "downloading");
    assert_eq!(r["trackedDownloadStatus"], "ok");
    assert_eq!(r["protocol"], "usenet");
    assert_eq!(r["sizeleft"], 250.0);
    assert_eq!(r["timeleft"], "00:01:30");
    assert_eq!(r["seriesId"], series.id.get());

    let all = h.json("/api/v3/queue?includeUnknownSeriesItems=true").await;
    assert_eq!(all["totalRecords"], 3);
    assert_eq!(
        h.json("/api/v3/queue?protocol=torrent").await["totalRecords"],
        0
    );
    assert_eq!(
        h.json("/api/v3/queue?status=downloading").await["totalRecords"],
        2
    );
    assert_eq!(
        h.json(&format!("/api/v3/queue?seriesIds={}", series.id))
            .await["totalRecords"],
        2
    );

    let status = h.json("/api/v3/queue/status").await;
    assert_eq!(
        (
            status["totalCount"].as_i64(),
            status["count"].as_i64(),
            status["unknownCount"].as_i64()
        ),
        (Some(3), Some(2), Some(1))
    );

    let details = h
        .json(&format!(
            "/api/v3/queue/details?episodeIds={}",
            episodes[1].id
        ))
        .await;
    assert_eq!(details.as_array().unwrap().len(), 1);

    // Remove one episode's entry: the whole download goes.
    let qid = r["id"].as_i64().unwrap();
    let (status, body, _) = h
        .send(
            Method::DELETE,
            &format!("/api/v3/queue/{qid}?removeFromClient=true&blocklist=false"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        client.removed.lock().unwrap().as_slice(),
        ["SAB_A".to_string()]
    );
    assert_eq!(
        h.json("/api/v3/queue?includeUnknownSeriesItems=true").await["totalRecords"],
        1
    );

    // Unknown id: 404.
    let (status, _, _) = h.send(Method::DELETE, "/api/v3/queue/12345", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = h.send(Method::POST, "/api/v3/queue/grab/12345", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Bulk removal skips unknown ids.
    let unknown_id =
        h.json("/api/v3/queue?includeUnknownSeriesItems=true").await["records"][0]["id"].clone();
    let (status, _, _) = h
        .send(
            Method::DELETE,
            "/api/v3/queue/bulk?removeFromClient=true",
            Some(json!({"ids": [unknown_id, 777]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        h.json("/api/v3/queue?includeUnknownSeriesItems=true").await["totalRecords"],
        0
    );
}

#[tokio::test]
async fn logs_from_the_log_database() {
    let h = Harness::new(true).await;
    let repo = LogRepository::new(h.ctx.log_db().unwrap().pool());
    for (level, msg) in [("Info", "started"), ("Error", "boom"), ("Debug", "detail")] {
        let mut row = LogRow {
            message: msg.into(),
            time: Utc::now(),
            logger: "Test".into(),
            level: level.into(),
            ..Default::default()
        };
        repo.insert(&mut row).await.unwrap();
    }
    let page = h
        .json("/api/v3/log?page=1&pageSize=50&sortKey=time&sortDirection=descending")
        .await;
    assert_eq!(page["totalRecords"], 3);
    assert_eq!(page["sortKey"], "time");
    assert_eq!(page["records"][0]["message"], "detail");
    assert_eq!(page["records"][0]["level"], "debug");
    assert_eq!(h.json("/api/v3/log?level=warn").await["totalRecords"], 1);
    assert_eq!(h.json("/api/v3/log?level=info").await["totalRecords"], 2);
}

#[tokio::test]
async fn log_files_are_listed_served_and_guarded() {
    let h = Harness::new(false).await;
    let logs = h.dir.path().join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("sonarr.txt"), "hello log").unwrap();
    std::fs::write(h.dir.path().join("config.xml"), "<Config/>").unwrap();

    let files = h.json("/api/v3/log/file").await;
    assert_eq!(files[0]["id"], 1);
    assert_eq!(files[0]["filename"], "sonarr.txt");
    assert_eq!(files[0]["contentsUrl"], "/api/v1//sonarr.txt");
    assert_eq!(files[0]["downloadUrl"], "/logfile/sonarr.txt");
    assert!(files[0]["lastWriteTime"].as_str().unwrap().ends_with('Z'));

    let (status, body, ct) = h
        .send(Method::GET, "/api/v3/log/file/sonarr.txt", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"hello log");
    assert_eq!(ct.as_deref(), Some("text/plain"));
    let (status, body, _) = h.send(Method::GET, "/logfile/sonarr.txt", None).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"hello log".as_slice())
    );

    for bad in [
        "/api/v3/log/file/..%2Fconfig.xml",
        "/api/v3/log/file/config.xml",
        "/api/v3/log/file/missing.txt",
        "/logfile/..%2F..%2Fconfig.xml",
    ] {
        let (status, _, _) = h.send(Method::GET, bad, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
}

#[tokio::test]
async fn filesystem_lists_a_folder() {
    let h = Harness::new(false).await;
    let root = h.dir.path().join("browse");
    std::fs::create_dir_all(root.join("Sub Folder")).unwrap();
    std::fs::create_dir_all(root.join("@eaDir")).unwrap();
    std::fs::write(root.join("Show.S01E01.mkv"), "x").unwrap();
    std::fs::write(root.join("notes.txt"), "x").unwrap();
    let root_s = root.to_string_lossy().into_owned();
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();

    let res = h
        .json(&format!(
            "/api/v3/filesystem?path={}&includeFiles=true",
            enc(&format!("{root_s}/"))
        ))
        .await;
    assert_eq!(
        res["parent"],
        format!("{}/", h.dir.path().to_string_lossy())
    );
    let dirs = res["directories"].as_array().unwrap();
    assert_eq!(dirs.len(), 1, "{res}");
    assert_eq!(dirs[0]["type"], "folder");
    assert_eq!(dirs[0]["name"], "Sub Folder");
    assert_eq!(dirs[0]["path"], format!("{root_s}/Sub Folder/"));
    assert_eq!(dirs[0]["size"], 0);
    let files = res["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["name"], "Show.S01E01.mkv");
    assert_eq!(files[0]["extension"], ".mkv");
    assert_eq!(files[0]["type"], "file");

    // Without a trailing slash the parent folder is listed, unless allowed.
    let res = h
        .json(&format!("/api/v3/filesystem?path={}", enc(&root_s)))
        .await;
    assert!(res["directories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["name"] == "browse"));
    assert!(res["files"].as_array().unwrap().is_empty());
    let res = h
        .json(&format!(
            "/api/v3/filesystem?path={}&allowFoldersWithoutTrailingSlashes=true",
            enc(&root_s)
        ))
        .await;
    assert_eq!(res["directories"][0]["name"], "Sub Folder");

    let file = format!("{root_s}/notes.txt");
    assert_eq!(
        h.json(&format!("/api/v3/filesystem/type?path={}", enc(&file)))
            .await,
        json!({"type":"file"})
    );
    assert_eq!(
        h.json("/api/v3/filesystem/type?path=/no/such/thing").await,
        json!({"type":"folder"})
    );

    let media = h
        .json(&format!(
            "/api/v3/filesystem/mediafiles?path={}",
            enc(&root_s)
        ))
        .await;
    assert_eq!(
        media,
        json!([{"path": format!("{root_s}/Show.S01E01.mkv"), "relativePath": "Show.S01E01.mkv", "name": "Show.S01E01.mkv"}])
    );
    assert_eq!(
        h.json("/api/v3/filesystem/mediafiles?path=/no/such").await,
        json!([])
    );

    let manual = h
        .json(&format!("/api/v3/manualimport?folder={}", enc(&root_s)))
        .await;
    assert_eq!(manual[0]["name"], "Show.S01E01");
    // Unknown series: rejected, no season (upstream `ProcessFile`).
    assert!(manual[0].get("seasonNumber").is_none());
    assert_eq!(manual[0]["rejections"][0]["reason"], "Unknown Series");
}

#[tokio::test]
async fn backups_are_listed_and_deleted() {
    let h = Harness::new(false).await;
    let folder = h.dir.path().join("Backups").join("manual");
    std::fs::create_dir_all(&folder).unwrap();
    let name = "sonarr_backup_v4.0.0.1_2024.01.01_00.00.00.zip";
    std::fs::write(folder.join(name), "zip").unwrap();
    std::fs::write(folder.join("other.zip"), "zip").unwrap();

    let list = h.json("/api/v3/system/backup").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["name"], name);
    assert_eq!(list[0]["type"], "manual");
    assert_eq!(list[0]["path"], format!("/backup/manual/{name}"));
    assert_eq!(list[0]["size"], 3);

    let (status, body, _) = h
        .send(Method::GET, &format!("/backup/manual/{name}"), None)
        .await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"zip".as_slice())
    );

    let id = list[0]["id"].as_i64().unwrap();
    let (status, _, _) = h
        .send(Method::DELETE, &format!("/api/v3/system/backup/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!folder.join(name).exists());
    let (status, _, _) = h
        .send(Method::DELETE, &format!("/api/v3/system/backup/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn media_covers_are_served_and_fetched_on_a_miss() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::path("/poster.jpg"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_bytes(b"remote-poster".to_vec()),
        )
        .mount(&server)
        .await;
    let h = Harness::new(false).await;
    let (series, _) = seed_series(
        &h.ctx,
        json!([{"coverType": "poster", "remoteUrl": format!("{}/poster.jpg", server.uri())}]),
    )
    .await;
    let sid = series.id.get();

    // Not cached: downloaded, then served; resized names fall back.
    let (status, body, ct) = h
        .send(
            Method::GET,
            &format!("/MediaCover/{sid}/poster-500.jpg?lastWrite=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"remote-poster");
    assert_eq!(ct.as_deref(), Some("image/jpeg"));
    assert!(h
        .dir
        .path()
        .join(format!("MediaCover/{sid}/poster.jpg"))
        .exists());

    let (status, body, _) = h
        .send(
            Method::GET,
            &format!("/api/v3/mediacover/{sid}/poster.jpg"),
            None,
        )
        .await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"remote-poster".as_slice())
    );

    for bad in [
        format!("/api/v3/mediacover/{sid}/banner.jpg"),
        format!("/api/v3/mediacover/{sid}/poster.txt"),
        "/api/v3/mediacover/999/poster.jpg".to_string(),
        format!("/MediaCover/{sid}/..%2F..%2Fconfig.jpg"),
    ] {
        let (status, _, _) = h.send(Method::GET, &bad, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
}

#[tokio::test]
async fn parse_maps_titles_to_series() {
    let h = Harness::new(false).await;
    let (series, episodes) = seed_series(&h.ctx, json!([])).await;
    let res = h
        .json("/api/v3/parse?title=Series.Title.S01E02.720p.HDTV-GRP")
        .await;
    assert_eq!(res["title"], "Series.Title.S01E02.720p.HDTV-GRP");
    let p = &res["parsedEpisodeInfo"];
    assert_eq!(p["seriesTitle"], "Series Title");
    assert_eq!(p["seasonNumber"], 1);
    assert_eq!(p["episodeNumbers"], json!([2]));
    assert_eq!(p["releaseGroup"], "GRP");
    assert_eq!(p["quality"]["quality"]["name"], "HDTV-720p");
    assert_eq!(res["series"]["id"], series.id.get());
    assert_eq!(res["episodes"][0]["id"], episodes[1].id.get());
    // Real upstream (4.0.20 and 5.0 develop) answers with the derived
    // release type, an empty release hash, and no `allTitles`.
    assert_eq!(p["releaseType"], "singleEpisode");
    assert_eq!(p["releaseHash"], "");
    assert!(p["seriesTitleInfo"].get("allTitles").is_none(), "{p}");

    let res = h
        .json("/api/v3/parse?title=Series.Title.S01.720p.HDTV-GRP")
        .await;
    assert_eq!(res["parsedEpisodeInfo"]["releaseType"], "seasonPack");

    let res = h.json("/api/v3/parse?title=not%20a%20release").await;
    assert_eq!(
        res,
        json!({"title": "not a release", "customFormatScore": 0})
    );
}

/// Upstream's `[RestPutById]` is `PUT {resource}/{id:int?}`: without the id
/// segment the body's id is used. Real Sonarr 4.0.20 answers 202 to
/// `PUT /api/v3/config/naming` and `PUT /api/v3/series` with the resource
/// in the body; we answered 405 to every one of them.
#[tokio::test]
async fn put_without_id_segment_uses_the_body_id() {
    let h = Harness::new(false).await;
    for path in ["/api/v3/config/naming", "/api/v3/config/ui"] {
        let mut body = h.json(path).await;
        if path.ends_with("naming") {
            body["renameEpisodes"] = json!(true);
        }
        let (status, reply, _) = h.send(Method::PUT, path, Some(body)).await;
        assert_eq!(
            status,
            StatusCode::ACCEPTED,
            "{path}: {}",
            String::from_utf8_lossy(&reply)
        );
    }
    assert_eq!(
        h.json("/api/v3/config/naming").await["renameEpisodes"],
        true
    );

    // A resource that does not exist is the handler's 404, as upstream.
    let (status, _, _) = h
        .send(
            Method::PUT,
            "/api/v3/series",
            Some(json!({"id": 999, "title": "x"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Paths without a PUT route keep their 405.
    let (status, _, _) = h
        .send(Method::PUT, "/api/v3/system/status", Some(json!({"id": 1})))
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

/// Creates custom format "HDTV Tier" (release title contains HDTV) and a
/// quality profile (id 1, the one `seed_series` uses) scoring it 25, with
/// the cutoff above HDTV-720p.
async fn seed_scoring_profile(h: &Harness) -> i64 {
    let mut spec = h.json("/api/v3/customformat/schema").await[0].clone();
    assert_eq!(spec["implementation"], "ReleaseTitleSpecification");
    spec["name"] = json!("hdtv");
    spec["required"] = json!(true);
    spec["fields"][0]["value"] = json!("HDTV");
    let (status, body, _) = h
        .send(
            Method::POST,
            "/api/v3/customformat",
            Some(json!({"name": "HDTV Tier", "specifications": [spec]})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let cf: Value = serde_json::from_slice(&body).unwrap();
    let mut profile = h.json("/api/v3/qualityprofile/schema").await;
    profile["name"] = json!("Scored");
    for item in profile["items"].as_array_mut().unwrap() {
        item["allowed"] = json!(true);
    }
    // Bluray-1080p (7): HDTV-720p is below the cutoff.
    profile["cutoff"] = json!(7);
    profile["upgradeAllowed"] = json!(true);
    for fi in profile["formatItems"].as_array_mut().unwrap() {
        fi["score"] = json!(25);
    }
    let (status, body, _) = h
        .send(Method::POST, "/api/v3/qualityprofile", Some(profile))
        .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let p: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(p["id"], 1);
    cf["id"].as_i64().unwrap()
}

/// Real Sonarr 4.0.20 computes custom formats, their score and
/// `qualityCutoffNotMet` for every history record, custom formats for
/// blocklist records and for `/parse`; we returned `[]`, `0` and `false`.
#[tokio::test]
async fn history_blocklist_and_parse_carry_custom_formats() {
    let h = Harness::new(false).await;
    let cf_id = seed_scoring_profile(&h).await;
    let (series, episodes) = seed_series(&h.ctx, json!([])).await;
    grab(&h.ctx, &series, &episodes, "SAB_CF").await;

    let page = h.json("/api/v3/history").await;
    let r = &page["records"][0];
    assert_eq!(
        r["customFormats"],
        json!([{"id": cf_id, "name": "HDTV Tier"}]),
        "{r}"
    );
    assert_eq!(r["customFormatScore"], 25);
    assert_eq!(r["qualityCutoffNotMet"], true);
    for uri in [
        "/api/v3/history/since?date=2000-01-01".to_string(),
        format!("/api/v3/history/series?seriesId={}", series.id),
    ] {
        let list = h.json(&uri).await;
        assert_eq!(list[0]["customFormatScore"], 25, "{uri}");
        assert_eq!(list[0]["qualityCutoffNotMet"], true, "{uri}");
    }

    let id = r["id"].as_i64().unwrap();
    let (status, _, _) = h
        .send(Method::POST, &format!("/api/v3/history/failed/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let blocklist = h.json("/api/v3/blocklist").await;
    assert_eq!(
        blocklist["records"][0]["customFormats"],
        json!([{"id": cf_id, "name": "HDTV Tier"}])
    );

    let res = h
        .json("/api/v3/parse?title=Series.Title.S01E02.720p.HDTV-GRP")
        .await;
    assert_eq!(
        res["customFormats"],
        json!([{"id": cf_id, "name": "HDTV Tier"}])
    );
    assert_eq!(res["customFormatScore"], 25);
    // Upstream's computed `ReleaseType` and the empty hash of a title
    // without one.
    assert_eq!(res["parsedEpisodeInfo"]["releaseType"], "singleEpisode");
    assert_eq!(res["parsedEpisodeInfo"]["releaseHash"], "");

    // `return null` is a 204 without a body.
    let (status, body, _) = h.send(Method::GET, "/api/v3/parse", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_empty());
}
