//! Maintenance endpoints through the full router: backups (list, delete,
//! restore by id, upload), shutdown / restart, and `GET /health` over the
//! core health service.

use std::io::Write;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::controllers::health::CoreHealth;
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::services::activity::backups::BackupType;
use sonarr_core::services::maintenance::backup::{BackupService, DB_RESTORE};
use sonarr_core::services::maintenance::health::HealthCheckService;
use sonarr_core::services::maintenance::lifecycle::{Lifecycle, LifecycleRequest};
use sonarr_db::Database;
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Harness {
    ctx: AppContext,
    dir: tempfile::TempDir,
}

impl Harness {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.xml"),
            "<Config><ApiKey>0123456789abcdef0123456789abcdef</ApiKey></Config>",
        )
        .unwrap();
        let db = Database::open_main(dir.path()).await.unwrap();
        let ctx = AppContext::new(db, None, dir.path(), reqwest::Client::new());
        Self { ctx, dir }
    }

    fn app(&self) -> Router {
        let config = ApiConfig {
            api_key: KEY.into(),
            ..Default::default()
        };
        sonarr_api::router(
            AppState::new(config)
                .with_core(self.ctx.clone())
                .with_health(Arc::new(CoreHealth::new(self.ctx.clone()))),
        )
    }

    async fn send_raw(&self, req: Request<Body>) -> (StatusCode, Value) {
        let res = self.app().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body)
    }

    async fn send(&self, method: Method, uri: &str) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("X-Api-Key", KEY)
            .body(Body::empty())
            .unwrap();
        self.send_raw(req).await
    }

    async fn upload(&self, file_name: &str, data: &[u8]) -> (StatusCode, Value) {
        let boundary = "XBOUNDARYX";
        let mut body = Vec::new();
        write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"restore\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .unwrap();
        body.extend_from_slice(data);
        write!(body, "\r\n--{boundary}--\r\n").unwrap();
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v3/system/backup/restore/upload")
            .header("X-Api-Key", KEY)
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        self.send_raw(req).await
    }
}

#[tokio::test]
async fn backup_list_restore_and_delete() {
    let h = Harness::new().await;
    let (status, body) = h.send(Method::GET, "/api/v3/system/backup").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!([]));

    let path = BackupService::new(&h.ctx)
        .with_temp_folder(h.dir.path().join("tmp"))
        .backup(BackupType::Manual)
        .await
        .unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let (_, list) = h.send(Method::GET, "/api/v3/system/backup").await;
    let item = &list[0];
    assert_eq!(item["name"], name.as_str());
    assert_eq!(item["type"], "manual");
    assert_eq!(item["path"], format!("/backup/manual/{name}"));
    let id = item["id"].as_i64().unwrap();

    let (status, body) = h
        .send(Method::POST, &format!("/api/v3/system/backup/restore/{id}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "restartRequired": true }));
    assert!(h.dir.path().join(DB_RESTORE).is_file());

    let (status, _) = h
        .send(Method::POST, "/api/v3/system/backup/restore/12345")
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = h
        .send(Method::DELETE, &format!("/api/v3/system/backup/{id}"))
        .await;
    assert_eq!((status, body), (StatusCode::OK, json!({})));
    let (status, _) = h
        .send(Method::DELETE, &format!("/api/v3/system/backup/{id}"))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn backup_upload() {
    let h = Harness::new().await;
    let path = BackupService::new(&h.ctx)
        .with_temp_folder(h.dir.path().join("tmp"))
        .backup(BackupType::Manual)
        .await
        .unwrap();
    let zip = std::fs::read(&path).unwrap();

    let (status, body) = h.upload("backup.zip", &zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "restartRequired": true }));

    let (status, body) = h.upload("backup.exe", b"nope").await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        body["message"],
        "Invalid extension, must be one of: .zip, .db, .xml"
    );

    // A zip with a path escaping the folder is refused.
    let mut evil = Vec::new();
    {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut evil));
        w.start_file("../evil.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"x").unwrap();
        w.finish().unwrap();
    }
    let (status, body) = h.upload("evil.zip", &evil).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn shutdown_and_restart_are_requested() {
    let h = Harness::new().await;
    let lifecycle = Lifecycle::for_context(&h.ctx);
    assert_eq!(lifecycle.requested(), None);
    let (status, body) = h.send(Method::POST, "/api/v3/system/shutdown").await;
    assert_eq!(
        (status, body),
        (StatusCode::OK, json!({ "shuttingDown": true }))
    );
    assert_eq!(lifecycle.requested(), Some(LifecycleRequest::Shutdown));
    let (_, body) = h.send(Method::POST, "/api/v3/system/restart").await;
    assert_eq!(body, json!({ "restarting": true }));
    assert_eq!(lifecycle.wait().await, LifecycleRequest::Restart);
}

#[tokio::test]
async fn health_endpoint_serves_the_check_results() {
    let h = Harness::new().await;
    let service = HealthCheckService::for_context(&h.ctx);
    service.run_sources(&h.ctx, &["IndexerRssCheck"]).await;
    let (status, body) = h.send(Method::GET, "/api/v3/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!([{
            "source": "IndexerRssCheck",
            "type": "error",
            "message": "No indexers available with RSS sync enabled, Sonarr will not grab new releases automatically",
            "wikiUrl": "https://wiki.servarr.com/sonarr/system#no-indexers-available-with-rss-sync-enabled-sonarr-will-not-grab-new-releases-automatically"
        }])
    );
}
