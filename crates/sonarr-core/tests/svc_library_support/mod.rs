//! Shared set-up for the `svc_library_*` tests: an in-memory database,
//! SkyHook and an image server on wiremock, and the command runtime with
//! the library handlers.

#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use sonarr_core::app::{AppContext, ResourceEvent};
use sonarr_core::ids::{CommandId, QualityProfileId};
use sonarr_core::services::commands::{
    CommandBody, CommandModel, CommandPriority, CommandQueueManager, CommandRuntime, CommandStatus,
    CommandTrigger, HandlerRegistry,
};
use sonarr_core::services::series::events::install_series_renderer;
use sonarr_db::{Database, DbKind};
use sonarr_metadata::CloudUrls;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const SHOW_75978: &str =
    include_str!("../../../sonarr-metadata/tests/fixtures/show_75978.json");
pub const IMAGE: &[u8] = b"\xff\xd8\xff\xe0 not really a jpeg";

pub struct Env {
    pub ctx: AppContext,
    pub server: MockServer,
    pub app_data: tempfile::TempDir,
    pub media: tempfile::TempDir,
    pub events: Arc<Mutex<Vec<ResourceEvent>>>,
    /// `RescanSeries` commands the stub scan handler ran.
    pub rescans: Arc<Mutex<Vec<serde_json::Value>>>,
    pub runtime: Option<CommandRuntime>,
}

impl Env {
    pub fn root(&self) -> String {
        self.media.path().to_string_lossy().to_string()
    }

    pub fn events(&self) -> Vec<ResourceEvent> {
        self.events.lock().unwrap().clone()
    }

    pub fn queue(&self) -> Arc<CommandQueueManager> {
        CommandQueueManager::for_context(&self.ctx)
    }

    /// Pushes a command and waits until it ended.
    pub async fn run(&self, name: &str, body: serde_json::Value) -> CommandModel {
        let body = CommandBody::from_json(&body, Some(name)).unwrap();
        let model = self
            .queue()
            .push(body, CommandPriority::Normal, CommandTrigger::Manual)
            .await
            .unwrap();
        self.wait_for(model.id).await
    }

    /// Waits until a command ended.
    pub async fn wait_for(&self, id: CommandId) -> CommandModel {
        for _ in 0..500 {
            if let Some(c) = self.queue().find(id) {
                if !matches!(c.status, CommandStatus::Queued | CommandStatus::Started) {
                    return c;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("command {id:?} did not finish");
    }

    /// Waits until `f` holds.
    pub async fn until<F: Fn() -> bool>(&self, what: &str, f: F) {
        for _ in 0..500 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("timed out waiting for {what}");
    }

    /// Waits until nothing is queued or running.
    pub async fn idle(&self) {
        for _ in 0..500 {
            let busy = self
                .queue()
                .all()
                .iter()
                .any(|c| matches!(c.status, CommandStatus::Queued | CommandStatus::Started));
            if !busy {
                // Let the post-scan listener finish its work.
                tokio::time::sleep(Duration::from_millis(100)).await;
                if !self
                    .queue()
                    .all()
                    .iter()
                    .any(|c| matches!(c.status, CommandStatus::Queued | CommandStatus::Started))
                {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("queue did not become idle");
    }

    /// Names of every command in the queue.
    pub fn command_names(&self) -> Vec<String> {
        self.queue().all().iter().map(|c| c.name.clone()).collect()
    }

    pub async fn stop(mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.stop().await;
        }
    }
}

/// The SkyHook show JSON with image URLs pointing at the mock server.
pub fn show_json(server: &MockServer) -> String {
    SHOW_75978.replace("https://artworks.thetvdb.com", &server.uri())
}

pub async fn mount_show(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/eng/75978/official"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(show_json(server).into_bytes(), "application/json"),
        )
        .mount(server)
        .await;
}

pub async fn mount_images(server: &MockServer) {
    for m in ["GET", "HEAD"] {
        Mock::given(method(m))
            .and(path_regex("^/banners/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(IMAGE.to_vec(), "image/jpeg"))
            .mount(server)
            .await;
    }
}

/// GET requests the image server answered.
pub async fn image_downloads(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.method.as_str() == "GET" && r.url.path().starts_with("/banners/"))
        .count()
}

pub async fn insert_profile(ctx: &AppContext) -> QualityProfileId {
    sqlx::query(
        "INSERT OR IGNORE INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") VALUES ('Any', 1, '[]', 1, '[]', 0, 0, 1)",
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap();
    let id: i64 =
        sqlx::query_scalar("SELECT \"Id\" FROM \"QualityProfiles\" WHERE \"Name\" = 'Any'")
            .fetch_one(ctx.main_db().pool())
            .await
            .unwrap();
    QualityProfileId::new(id as i32)
}

/// The environment with the runtime running the library handlers and a
/// stub `RescanSeries` (the imports area's) that succeeds.
pub async fn env() -> Env {
    let server = MockServer::start().await;
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, app_data.path(), reqwest::Client::new())
        .with_cloud_urls(CloudUrls::with_single_base(&server.uri()).unwrap());

    let events = Arc::new(Mutex::new(Vec::new()));
    let mut rx = ctx.events().subscribe();
    let sink = events.clone();
    tokio::spawn(async move {
        while let Ok(e) = rx.recv().await {
            sink.lock().unwrap().push(e);
        }
    });

    install_series_renderer(
        &ctx,
        Arc::new(|_ctx, series| {
            Box::pin(async move { Some(json!({"id": series.id.get(), "title": series.title})) })
        }),
    );

    let rescans = Arc::new(Mutex::new(Vec::new()));
    let mut registry = HandlerRegistry::with_builtin();
    sonarr_core::services::library::register_handlers(&mut registry);
    let seen = rescans.clone();
    registry.register_fn("RescanSeries", move |_ctx, command| {
        let seen = seen.clone();
        async move {
            seen.lock().unwrap().push(command.body.to_json());
            Ok(())
        }
    });
    let runtime = CommandRuntime::start_with(&ctx, registry, std::future::pending(), None);

    Env {
        ctx,
        server,
        app_data,
        media,
        events,
        rescans,
        runtime: Some(runtime),
    }
}
