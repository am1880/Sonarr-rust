//! "Add series" through the API with the command runtime running: the
//! refresh fills episodes and covers, broadcasts full series resources and
//! queues the follow-up commands; then rename previews, season pass,
//! editor moves and delete with files.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::{AppContext, ResourceAction, ResourceEvent};
use sonarr_core::services::commands::{
    CommandQueueManager, CommandRuntime, CommandStatus, HandlerRegistry,
};
use sonarr_core::services::settings::NamingConfigService;
use sonarr_db::{Database, DbKind};
use sonarr_metadata::CloudUrls;
use tower::ServiceExt;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";
const SHOW_75978: &str = include_str!("../../sonarr-metadata/tests/fixtures/show_75978.json");
const IMAGE: &[u8] = b"image bytes";

struct Env {
    ctx: AppContext,
    _server: MockServer,
    app_data: tempfile::TempDir,
    media: tempfile::TempDir,
    events: Arc<Mutex<Vec<ResourceEvent>>>,
    runtime: Option<CommandRuntime>,
}

impl Env {
    fn app(&self) -> Router {
        let config = ApiConfig {
            api_key: KEY.into(),
            ..Default::default()
        };
        sonarr_api::router(AppState::new(config).with_core(self.ctx.clone()))
    }

    fn root(&self) -> String {
        self.media.path().to_string_lossy().to_string()
    }

    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("X-Api-Key", KEY);
        let body = match body {
            Some(b) => {
                req = req.header("content-type", "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let res = self.app().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).to_string()));
        (status, value)
    }

    async fn idle(&self) {
        let queue = CommandQueueManager::for_context(&self.ctx);
        let busy = || {
            queue
                .all()
                .iter()
                .any(|c| matches!(c.status, CommandStatus::Queued | CommandStatus::Started))
        };
        for _ in 0..500 {
            if !busy() {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if !busy() {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("queue did not become idle");
    }

    fn command(&self, name: &str) -> Option<sonarr_core::services::commands::CommandModel> {
        CommandQueueManager::for_context(&self.ctx)
            .all()
            .into_iter()
            .rev()
            .find(|c| c.name == name)
    }
}

async fn env() -> Env {
    let server = MockServer::start().await;
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, app_data.path(), reqwest::Client::new())
        .with_cloud_urls(CloudUrls::with_single_base(&server.uri()).unwrap());
    sqlx::query(
        "INSERT INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") VALUES ('Any', 1, '[]', 1, '[]', 0, 0, 1)",
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap();

    let show = SHOW_75978.replace("https://artworks.thetvdb.com", &server.uri());
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/eng/75978/official"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(show.into_bytes(), "application/json"),
        )
        .mount(&server)
        .await;
    for m in ["GET", "HEAD"] {
        Mock::given(method(m))
            .and(path_regex("^/banners/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(IMAGE.to_vec(), "image/jpeg"))
            .mount(&server)
            .await;
    }

    let events = Arc::new(Mutex::new(Vec::new()));
    let mut rx = ctx.events().subscribe();
    let sink = events.clone();
    tokio::spawn(async move {
        while let Ok(e) = rx.recv().await {
            sink.lock().unwrap().push(e);
        }
    });

    let mut registry = HandlerRegistry::with_builtin();
    sonarr_core::services::library::register_handlers(&mut registry);
    registry.register_fn("RescanSeries", |_ctx, _command| async move { Ok(()) });
    let runtime = CommandRuntime::start_with(&ctx, registry, std::future::pending(), None);
    Env {
        ctx,
        _server: server,
        app_data,
        media,
        events,
        runtime: Some(runtime),
    }
}

#[tokio::test]
async fn add_series_end_to_end() {
    let mut e = env().await;
    let (status, _) = e
        .call(
            Method::POST,
            "/api/v3/rootfolder",
            Some(json!({"path": e.root()})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, added) = e
        .call(
            Method::POST,
            "/api/v3/series",
            Some(json!({
                "tvdbId": 75978,
                "title": "Family Guy",
                "qualityProfileId": 1,
                "rootFolderPath": e.root(),
                "seasonFolder": true,
                "monitored": true,
                "addOptions": {"monitor": "all", "searchForMissingEpisodes": true}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    let id = added["id"].as_i64().unwrap();
    e.idle().await;

    // The refresh ran and the follow-ups were queued.
    assert_eq!(
        e.command("RefreshSeries").unwrap().status,
        CommandStatus::Completed
    );
    assert!(e.command("RescanSeries").is_some());
    assert!(e.command("MissingEpisodeSearch").is_some());
    let (_, commands) = e.call(Method::GET, "/api/v3/command", None).await;
    assert!(commands
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == "RefreshSeries" && c["status"] == "completed"));

    // Episodes, statistics and local covers.
    let (_, episodes) = e
        .call(Method::GET, &format!("/api/v3/episode?seriesId={id}"), None)
        .await;
    assert_eq!(episodes.as_array().unwrap().len(), 5);
    assert!(episodes
        .as_array()
        .unwrap()
        .iter()
        .all(|ep| ep["monitored"] == true || ep["seasonNumber"] == 0));
    let (_, series) = e
        .call(Method::GET, &format!("/api/v3/series/{id}"), None)
        .await;
    assert_eq!(series["statistics"]["totalEpisodeCount"], 5);
    assert!(series.get("addOptions").is_none() || series["addOptions"].is_null());
    let poster = series["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["coverType"] == "poster")
        .unwrap();
    assert!(poster["url"]
        .as_str()
        .unwrap()
        .starts_with(&format!("/MediaCover/{id}/poster.jpg?lastWrite=")));
    let resized = e
        .app_data
        .path()
        .join(format!("MediaCover/{id}/poster-250.jpg"));
    assert_eq!(std::fs::read(resized).unwrap(), IMAGE);

    // The open UI got full series resources.
    let updates: Vec<Value> = e
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|ev| ev.name == "series" && ev.action == ResourceAction::Updated)
        .filter_map(|ev| ev.resource.clone())
        .collect();
    assert!(updates
        .iter()
        .any(|r| r["id"] == id && r.get("statistics").is_some() && r["seasons"].is_array()));

    // Rename preview for a file on disk.
    let (_, none) = e
        .call(Method::GET, &format!("/api/v3/rename?seriesId={id}"), None)
        .await;
    assert_eq!(none, json!([]));
    let naming = NamingConfigService::new(&e.ctx);
    let mut config = naming.get().await.unwrap();
    config.rename_episodes = true;
    naming.save(&config).await.unwrap();
    let series_path = series["path"].as_str().unwrap().to_string();
    std::fs::create_dir_all(&series_path).unwrap();
    std::fs::write(format!("{series_path}/fg.mkv"), b"video").unwrap();
    let episode = episodes
        .as_array()
        .unwrap()
        .iter()
        .find(|ep| ep["seasonNumber"] == 1)
        .unwrap()
        .clone();
    let file_id = sqlx::query(
        "INSERT INTO \"EpisodeFiles\" (\"SeriesId\", \"Quality\", \"Size\", \"DateAdded\", \"SeasonNumber\", \"RelativePath\", \"Languages\", \"IndexerFlags\", \"ReleaseType\") VALUES (?, '{\"quality\":1,\"revision\":{\"version\":1,\"real\":0,\"isRepack\":false}}', 5, '2024-01-01 00:00:00Z', 1, 'fg.mkv', '[1]', 0, 1)",
    )
    .bind(id)
    .execute(e.ctx.main_db().pool())
    .await
    .unwrap()
    .last_insert_rowid();
    sqlx::query("UPDATE \"Episodes\" SET \"EpisodeFileId\" = ? WHERE \"Id\" = ?")
        .bind(file_id)
        .bind(episode["id"].as_i64().unwrap())
        .execute(e.ctx.main_db().pool())
        .await
        .unwrap();
    let (status, previews) = e
        .call(
            Method::GET,
            &format!("/api/v3/rename?seriesId={id}&seasonNumber=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let preview = &previews.as_array().unwrap()[0];
    assert_eq!(preview["seriesId"], id);
    assert_eq!(preview["seasonNumber"], 1);
    assert_eq!(preview["episodeFileId"], file_id);
    assert_eq!(preview["existingPath"], "fg.mkv");
    assert_eq!(preview["episodeNumbers"], json!([episode["episodeNumber"]]));
    assert!(preview["newPath"]
        .as_str()
        .unwrap()
        .starts_with("Season 1/Family Guy - S01E"));
    let (status, _) = e
        .call(Method::GET, "/api/v3/rename?seriesId=99", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Season pass unmonitors season 1.
    let (status, _) = e
        .call(
            Method::POST,
            "/api/v3/seasonpass",
            Some(json!({"series": [{"id": id, "seasons": [{"seasonNumber": 1, "monitored": false}]}]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (_, series) = e
        .call(Method::GET, &format!("/api/v3/series/{id}"), None)
        .await;
    let season1 = series["seasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["seasonNumber"] == 1)
        .unwrap();
    assert_eq!(season1["monitored"], false);
    // Without monitoring options upstream leaves the episodes as they are.
    let (_, episodes) = e
        .call(Method::GET, &format!("/api/v3/episode?seriesId={id}"), None)
        .await;
    assert!(episodes
        .as_array()
        .unwrap()
        .iter()
        .filter(|ep| ep["seasonNumber"] == 1)
        .all(|ep| ep["monitored"] == true));

    // Editor: a new root folder with moveFiles moves the folder.
    let new_root = format!("{}/new", e.root());
    std::fs::create_dir_all(&new_root).unwrap();
    let (status, _) = e
        .call(
            Method::PUT,
            "/api/v3/series/editor",
            Some(json!({"seriesIds": [id], "rootFolderPath": new_root, "moveFiles": true})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    e.idle().await;
    assert_eq!(
        e.command("BulkMoveSeries").unwrap().status,
        CommandStatus::Completed
    );
    let (_, series) = e
        .call(Method::GET, &format!("/api/v3/series/{id}"), None)
        .await;
    let moved = format!("{new_root}/Family Guy");
    assert_eq!(series["path"], moved);
    assert!(std::path::Path::new(&format!("{moved}/fg.mkv")).is_file());

    // Delete with files: rows, folder and covers go.
    let (status, _) = e
        .call(
            Method::DELETE,
            &format!("/api/v3/series/{id}?deleteFiles=true"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM \"EpisodeFiles\"")
        .fetch_one(e.ctx.main_db().pool())
        .await
        .unwrap();
    assert_eq!(files, 0);
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM \"Episodes\"")
        .fetch_one(e.ctx.main_db().pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
    assert!(!std::path::Path::new(&moved).exists());
    assert!(!e.app_data.path().join(format!("MediaCover/{id}")).exists());

    if let Some(rt) = e.runtime.take() {
        rt.stop().await;
    }
}
