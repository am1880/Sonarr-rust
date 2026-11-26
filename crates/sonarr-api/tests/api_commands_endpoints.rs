//! `/api/v3/command` and `/api/v3/system/task`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::resources::{CommandResource, TaskResource};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::services::commands::{CommandQueueManager, CommandRuntime, CommandStatus};
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

async fn setup() -> (Router, AppContext) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let ctx = AppContext::new(db, None, "/tmp/sonarr-test", reqwest::Client::new());
    CommandRuntime::on_startup(&ctx).await.unwrap();
    let config = ApiConfig {
        api_key: KEY.into(),
        ..ApiConfig::default()
    };
    let app = sonarr_api::router(AppState::new(config).with_core(ctx.clone()));
    (app, ctx)
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("X-Api-Key", KEY);
    let body = match body {
        Some(b) => {
            req = req.header("Content-Type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let location = res
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, location, json)
}

#[tokio::test]
async fn post_list_get_and_cancel_commands() {
    let (app, ctx) = setup().await;

    let (status, location, created) = call(
        &app,
        "POST",
        "/api/v3/command",
        Some(json!({"name": "refreshSeries", "seriesId": 12})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["id"].as_i64().unwrap();
    assert_eq!(
        location.as_deref(),
        Some(format!("/api/v3/command/{id}").as_str())
    );
    assert_eq!(created["name"], json!("RefreshSeries"));
    assert_eq!(created["commandName"], json!("Refresh Series"));
    assert_eq!(created["status"], json!("queued"));
    assert_eq!(created["trigger"], json!("manual"));
    assert_eq!(created["priority"], json!("normal"));
    assert_eq!(created["sendUpdatesToClient"], json!(true));
    assert_eq!(created["updateScheduledTask"], json!(false));
    assert_eq!(created["body"]["seriesIds"], json!([12]));
    assert_eq!(created["body"]["isNewSeries"], json!(false));
    assert_eq!(created["body"]["trigger"], json!("manual"));
    assert_eq!(created["body"]["suppressMessages"], json!(false));
    // The wire shape matches the generated DTO.
    let dto: CommandResource = serde_json::from_value(created.clone()).unwrap();
    assert_eq!(dto.id as i64, id);

    // Posting the same command again returns the queued one.
    let (_, _, again) = call(
        &app,
        "POST",
        "/api/v3/command",
        Some(json!({"name": "RefreshSeries", "seriesIds": [12]})),
    )
    .await;
    assert_eq!(again["id"], created["id"]);

    let (_, _, manual) = call(
        &app,
        "POST",
        "/api/v3/command",
        Some(json!({"name": "ManualImport", "files": [], "importMode": "move"})),
    )
    .await;
    assert_eq!(manual["priority"], json!("high"));
    assert_eq!(manual["body"]["importMode"], json!("move"));

    let (status, _, list) = call(&app, "GET", "/api/v3/command", None).await;
    assert_eq!(status, StatusCode::OK);
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        list[0]["name"],
        json!("ManualImport"),
        "higher priority first"
    );

    let (status, _, one) = call(&app, "GET", &format!("/api/v3/command/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["id"], json!(id));

    let (status, _, missing) = call(&app, "GET", "/api/v3/command/999", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        missing["message"],
        json!("CommandModel with ID 999 does not exist")
    );

    let (status, _, _) = call(&app, "DELETE", &format!("/api/v3/command/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, conflict) = call(&app, "DELETE", &format!("/api/v3/command/{id}"), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["message"], json!("Unable to cancel task"));

    let queue = CommandQueueManager::for_context(&ctx);
    assert!(queue
        .all()
        .iter()
        .all(|c| c.status == CommandStatus::Queued));
    assert_eq!(queue.all().len(), 1);
}

#[tokio::test]
async fn invalid_commands_are_rejected() {
    let (app, _ctx) = setup().await;
    let (status, _, body) = call(
        &app,
        "POST",
        "/api/v3/command",
        Some(json!({"name": "NoSuchThing"})),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body["message"],
        json!("Sequence contains no matching element")
    );

    let (status, _, body) = call(
        &app,
        "POST",
        "/api/v3/command",
        Some(json!({"seriesId": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body[0]["propertyName"], json!("Name"));

    let (status, _, _) = call(&app, "GET", "/api/v3/command", None).await;
    assert_eq!(status, StatusCode::OK);

    let res = app
        .clone()
        .oneshot(Request::get("/api/v3/command").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn task_list_matches_upstream() {
    let (app, _ctx) = setup().await;
    let (status, _, tasks) = call(&app, "GET", "/api/v3/system/task", None).await;
    assert_eq!(status, StatusCode::OK);
    let tasks: Vec<TaskResource> = serde_json::from_value(tasks).unwrap();
    assert_eq!(tasks.len(), 11);
    let names: Vec<&str> = tasks.iter().filter_map(|t| t.name.as_deref()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
    let rss = tasks
        .iter()
        .find(|t| t.task_name.as_deref() == Some("RssSync"))
        .unwrap();
    assert_eq!(rss.name.as_deref(), Some("Rss Sync"));
    assert_eq!(rss.interval, 15);
    assert_eq!(
        rss.next_execution,
        rss.last_execution + chrono::TimeDelta::minutes(15)
    );
    assert_eq!(rss.last_start_time.format("%Y").to_string(), "0001");

    let (status, _, one) = call(
        &app,
        "GET",
        &format!("/api/v3/system/task/{}", rss.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["taskName"], json!("RssSync"));
    assert_eq!(one["lastStartTime"], json!("0001-01-01T00:00:00Z"));

    let (status, _, _) = call(&app, "GET", "/api/v3/system/task/999", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
