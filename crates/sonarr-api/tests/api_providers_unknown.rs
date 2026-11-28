//! Provider rows as upstream wrote them:
//!
//! - rows whose `Implementation` this version does not know (a provider a
//!   newer or older upstream has) must be hidden from the API, as upstream
//!   never lists them, and never be rewritten or deleted by anything we do,
//!   so the user's settings survive a swap in both directions;
//! - rows of known providers must survive a save from the UI: an unchanged
//!   save is neither tested nor written (upstream `hasDefinitionChanged`),
//!   and what we write omits null members as upstream's serializer does.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

/// Settings as a future upstream might write them: indented, keys we do
/// not model, a nested object, escaped characters.
const SETTINGS: &str = "{\n  \"serverUrl\": \"https://example.invalid/hook?a=1\\u0026b=2\",\n  \"apiKey\": \"future-secret\",\n  \"zOrder\": 3,\n  \"nested\": {\n    \"b\": [\n      2,\n      1\n    ],\n    \"a\": null\n  },\n  \"isValid\": true\n}";

const TABLES: [&str; 5] = [
    "Indexers",
    "DownloadClients",
    "Notifications",
    "ImportLists",
    "Metadata",
];

async fn setup() -> (Router, AppContext) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let ctx = AppContext::new(db, None, std::env::temp_dir(), reqwest::Client::new());
    let config = ApiConfig {
        api_key: KEY.into(),
        ..Default::default()
    };
    let app = sonarr_api::router(AppState::new(config).with_core(ctx.clone()));
    (app, ctx)
}

async fn call(app: &Router, m: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(m)
        .uri(uri)
        .header("X-Api-Key", KEY);
    let body = match body {
        Some(b) => {
            req = req.header("content-type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let mut req = req.body(body).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 2], 5000))));
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()))
    };
    (status, json)
}

async fn exec(ctx: &AppContext, sql: &str) {
    sqlx::query(sql)
        .execute(ctx.main_db().pool())
        .await
        .unwrap();
}

/// Inserts one unknown row (id 50) and one known row (id 1) per table.
async fn seed(ctx: &AppContext) {
    exec(
        ctx,
        "INSERT INTO \"Tags\" (\"Id\", \"Label\") VALUES (7, 'future')",
    )
    .await;
    let s = SETTINGS.replace('\'', "''");
    exec(ctx, &format!(
        "INSERT INTO \"Indexers\" (\"Id\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"EnableRss\", \"EnableAutomaticSearch\", \"EnableInteractiveSearch\", \"Priority\", \"Tags\", \"DownloadClientId\", \"SeasonSearchMaximumSingleEpisodeAge\") \
         VALUES (50, 'Future Indexer', 'FutureIndexer', '{s}', 'FutureIndexerSettings', 1, 1, 1, 7, '[\n  7\n]', 0, 0)"
    )).await;
    exec(ctx,
        "INSERT INTO \"Indexers\" (\"Id\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"EnableRss\", \"EnableAutomaticSearch\", \"EnableInteractiveSearch\", \"Priority\", \"Tags\", \"DownloadClientId\", \"SeasonSearchMaximumSingleEpisodeAge\") \
         VALUES (1, 'Nyaa', 'Nyaa', '{\n  \"baseUrl\": \"https://nyaa.si\",\n  \"additionalParameters\": \"&cats=1_0\"\n}', 'NyaaSettings', 0, 0, 0, 25, '[]', 0, 0)"
    ).await;
    exec(ctx, &format!(
        "INSERT INTO \"DownloadClients\" (\"Id\", \"Enable\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"Priority\", \"RemoveCompletedDownloads\", \"RemoveFailedDownloads\", \"Tags\") \
         VALUES (50, 1, 'Future Client', 'FutureClient', '{s}', 'FutureClientSettings', 1, 1, 1, '[\n  7\n]')"
    )).await;
    exec(ctx,
        "INSERT INTO \"DownloadClients\" (\"Id\", \"Enable\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"Priority\", \"RemoveCompletedDownloads\", \"RemoveFailedDownloads\", \"Tags\") \
         VALUES (1, 0, 'Blackhole', 'UsenetBlackhole', '{\n  \"nzbFolder\": \"/nzb\",\n  \"watchFolder\": \"/watch\"\n}', 'UsenetBlackholeSettings', 1, 1, 1, '[]')"
    ).await;
    exec(ctx, &format!(
        "INSERT INTO \"Notifications\" (\"Id\", \"Name\", \"OnGrab\", \"OnDownload\", \"Settings\", \"Implementation\", \"ConfigContract\", \"OnUpgrade\", \"Tags\", \"OnRename\", \"OnHealthIssue\", \"OnApplicationUpdate\") \
         VALUES (50, 'Future Notifier', 1, 1, '{s}', 'FutureNotifier', 'FutureNotifierSettings', 1, '[\n  7\n]', 1, 1, 1)"
    )).await;
    exec(ctx,
        "INSERT INTO \"Notifications\" (\"Id\", \"Name\", \"OnGrab\", \"OnDownload\", \"Settings\", \"Implementation\", \"ConfigContract\", \"OnUpgrade\", \"Tags\", \"OnRename\") \
         VALUES (1, 'Hook', 0, 0, '{\n  \"url\": \"http://127.0.0.1:9/hook\",\n  \"method\": 1\n}', 'Webhook', 'WebhookSettings', 0, '[]', 0)"
    ).await;
    exec(ctx, &format!(
        "INSERT INTO \"ImportLists\" (\"Id\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"EnableAutomaticAdd\", \"RootFolderPath\", \"ShouldMonitor\", \"QualityProfileId\", \"Tags\", \"SeriesType\", \"SeasonFolder\", \"SearchForMissingEpisodes\", \"MonitorNewItems\", \"Language\", \"TagExisting\") \
         VALUES (50, 'Future List', 'FutureListImport', '{s}', 'FutureListSettings', 1, '/tv', 1, 1, '[\n  7\n]', 0, 1, 1, 0, 1, 0)"
    )).await;
    exec(ctx, &format!(
        "INSERT INTO \"Metadata\" (\"Id\", \"Enable\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\") \
         VALUES (50, 1, 'Future Metadata', 'FutureMetadata', '{s}', 'FutureMetadataSettings')"
    )).await;
}

/// Every column of row 50 of `table`, exactly as SQLite stores it.
async fn raw_row(ctx: &AppContext, table: &str) -> Option<String> {
    let pool = ctx.main_db().pool();
    let columns: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT \"name\" FROM pragma_table_info('{table}')"
    ))
    .fetch_all(pool)
    .await
    .unwrap();
    let expr = columns
        .iter()
        .map(|c| format!("quote(\"{c}\")"))
        .collect::<Vec<_>>()
        .join(" || char(31) || ");
    sqlx::query_scalar(&format!("SELECT {expr} FROM \"{table}\" WHERE \"Id\" = 50"))
        .fetch_optional(pool)
        .await
        .unwrap()
}

async fn snapshot(ctx: &AppContext) -> Vec<Option<String>> {
    let mut out = Vec::new();
    for table in TABLES {
        let row = raw_row(ctx, table).await;
        assert!(row.is_some(), "{table} row 50 missing");
        out.push(row);
    }
    out
}

#[tokio::test]
async fn unknown_provider_rows_are_hidden_and_never_modified() {
    let (app, ctx) = setup().await;
    seed(&ctx).await;
    let before = snapshot(&ctx).await;
    assert!(before[0].as_deref().unwrap().contains("future-secret"));

    // Start-up (upstream would delete these rows here) and metadata seeding.
    sonarr_core::services::providers::on_startup(&ctx)
        .await
        .unwrap();

    for kind in [
        "indexer",
        "downloadclient",
        "notification",
        "importlist",
        "metadata",
    ] {
        // Listed: only known implementations (upstream lists no row it
        // cannot instantiate).
        let (status, list) = call(&app, Method::GET, &format!("/api/v3/{kind}"), None).await;
        assert_eq!(status, StatusCode::OK, "{kind}");
        let list = list.as_array().unwrap();
        assert!(
            list.iter().all(|r| r["id"] != 50),
            "{kind} lists the unknown row: {list:?}"
        );
        // By id: not found, so the UI never gets a schema-less resource to
        // save.
        let (status, _) = call(&app, Method::GET, &format!("/api/v3/{kind}/50"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{kind}");

        // A save aimed at it changes nothing.
        let body = json!({
            "id": 50, "name": "Overwritten", "implementation": "FutureNotifier",
            "configContract": "FutureNotifierSettings", "fields": [], "tags": [],
            "enable": false, "enableRss": false, "enableAutomaticSearch": false,
            "enableInteractiveSearch": false, "priority": 1,
        });
        let (status, _) = call(
            &app,
            Method::PUT,
            &format!("/api/v3/{kind}/50?forceSave=true"),
            Some(body),
        )
        .await;
        assert!(status.is_client_error(), "{kind}: {status}");

        // Delete of the hidden row is a no-op.
        let (status, _) = call(&app, Method::DELETE, &format!("/api/v3/{kind}/50"), None).await;
        assert!(status.is_success() || status.is_client_error(), "{kind}");
        // Test all skips it.
        let _ = call(&app, Method::POST, &format!("/api/v3/{kind}/testall"), None).await;
    }

    // Bulk edits that name it are refused as a whole.
    for kind in ["indexer", "downloadclient", "importlist"] {
        let (status, _) = call(
            &app,
            Method::PUT,
            &format!("/api/v3/{kind}/bulk"),
            Some(json!({"ids": [1, 50], "tags": [], "applyTags": "replace"})),
        )
        .await;
        assert!(status.is_client_error(), "{kind} bulk: {status}");
        let (_, _) = call(
            &app,
            Method::DELETE,
            &format!("/api/v3/{kind}/bulk"),
            Some(json!({"ids": [50]})),
        )
        .await;
    }

    // Editing the known providers next to it.
    let (status, hook) = call(&app, Method::GET, "/api/v3/notification/1", None).await;
    assert_eq!(status, StatusCode::OK);
    let mut hook = hook;
    hook["name"] = json!("Hook renamed");
    let (status, saved) = call(
        &app,
        Method::PUT,
        "/api/v3/notification/1?forceSave=true",
        Some(hook),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{saved}");
    let (status, saved) = call(
        &app,
        Method::PUT,
        "/api/v3/indexer/bulk",
        Some(json!({"ids": [1], "tags": [7], "applyTags": "add", "priority": 10})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{saved}");
    let (status, _) = call(&app, Method::DELETE, "/api/v3/downloadclient/1", None).await;
    assert!(status.is_success());

    // The tag it uses stays in use.
    let (status, _) = call(&app, Method::DELETE, "/api/v3/tag/7", None).await;
    assert!(status.is_client_error());

    // Housekeeping (orphaned status rows, unused tags, VACUUM).
    sonarr_core::services::commands::builtin::housekeeping(&ctx)
        .await
        .unwrap();

    assert_eq!(snapshot(&ctx).await, before);
}

/// Upstream v4's Kometa row (as a real 4.0.20 database has it) is listed
/// like upstream: deprecation warning, one hidden checkbox.
#[tokio::test]
async fn kometa_metadata_row_reads_back_as_upstream() {
    let (app, ctx) = setup().await;
    exec(&ctx, "INSERT INTO \"Metadata\" (\"Id\", \"Enable\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\") \
         VALUES (5, 0, 'Kometa', 'KometaMetadata', '{\n  \"deprecated\": true,\n  \"isValid\": true\n}', 'KometaMetadataSettings')").await;
    sonarr_core::services::providers::on_startup(&ctx)
        .await
        .unwrap();
    let (status, list) = call(&app, Method::GET, "/api/v3/metadata", None).await;
    assert_eq!(status, StatusCode::OK);
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 5, "no second Kometa row is seeded");
    let kometa = list.iter().find(|m| m["id"] == 5).unwrap();
    assert_eq!(kometa["implementationName"], "Kometa");
    assert_eq!(
        kometa["message"],
        json!({
            "message": "Kometa files will no longer be created, support will be removed completely in v5",
            "type": "warning"
        })
    );
    let fields = kometa["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0]["name"], "deprecated");
    assert_eq!(fields[0]["label"], "Deprecated");
    assert_eq!(fields[0]["type"], "checkbox");
    assert_eq!(fields[0]["section"], "image");
    assert_eq!(fields[0]["hidden"], "hidden");
    assert_eq!(fields[0]["value"], true);
    assert!(fields[0].get("helpText").is_none_or(Value::is_null));
}

/// The upstream v4 providers that were missing are now listed, and the
/// Twitter sign-in action reaches the provider.
#[tokio::test]
async fn upstream_v4_notifications_are_in_the_schema() {
    let (app, _ctx) = setup().await;
    let (status, schema) = call(&app, Method::GET, "/api/v3/notification/schema", None).await;
    assert_eq!(status, StatusCode::OK);
    let schema = schema.as_array().unwrap();
    for implementation in ["Join", "Pushcut", "Twitter"] {
        let item = schema
            .iter()
            .find(|s| s["implementation"] == implementation)
            .unwrap_or_else(|| panic!("{implementation} missing"));
        assert_eq!(item["configContract"], format!("{implementation}Settings"));
        assert!(!item["fields"].as_array().unwrap().is_empty());
    }
    let twitter = schema
        .iter()
        .find(|s| s["implementation"] == "Twitter")
        .unwrap()
        .clone();
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v3/notification/action/startOAuth?callbackUrl=http%3A%2F%2Flocalhost%2Foauth.html",
        Some(twitter),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("Consumer Key"), "{body}");
}

/// The Sabnzbd row of a real Sonarr 4.0.20 database (nulls such as
/// `urlBase` omitted), enabled, pointing at a client that is down.
const UPSTREAM_SAB: &str = "{\n  \"host\": \"127.0.0.1\",\n  \"port\": 1,\n  \"useSsl\": false,\n  \"apiKey\": \"sabsecretkey\",\n  \"username\": \"u\",\n  \"password\": \"sabpass\",\n  \"tvCategory\": \"tv\",\n  \"recentTvPriority\": 1,\n  \"olderTvPriority\": -100\n}";

async fn sab_settings(ctx: &AppContext) -> String {
    sqlx::query_scalar("SELECT \"Settings\" FROM \"DownloadClients\" WHERE \"Id\" = 3")
        .fetch_one(ctx.main_db().pool())
        .await
        .unwrap()
}

/// Upstream answers an unchanged save with 202 without testing or writing
/// (checked against a real Sonarr 4.0.20: unchanged PUT 202, changed PUT
/// 400 while the client is down). We used to see the rebuilt settings
/// (`"urlBase": null`, ...) as a change, test the client and refuse.
#[tokio::test]
async fn unchanged_save_of_an_upstream_row_is_not_tested_or_rewritten() {
    let (app, ctx) = setup().await;
    exec(&ctx, &format!(
        "INSERT INTO \"DownloadClients\" (\"Id\", \"Enable\", \"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"Priority\", \"RemoveCompletedDownloads\", \"RemoveFailedDownloads\", \"Tags\") \
         VALUES (3, 1, 'SAB', 'Sabnzbd', '{UPSTREAM_SAB}', 'SabnzbdSettings', 3, 1, 1, '[]')"
    )).await;

    let (status, sab) = call(&app, Method::GET, "/api/v3/downloadclient/3", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        &app,
        Method::PUT,
        "/api/v3/downloadclient/3",
        Some(sab.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(
        sab_settings(&ctx).await,
        UPSTREAM_SAB,
        "an unchanged save writes nothing"
    );

    let mut changed = sab.clone();
    changed["priority"] = json!(2);
    let (status, _) = call(&app, Method::PUT, "/api/v3/downloadclient/3", Some(changed)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a real change is tested");

    // A forced save writes it the way upstream would: no null members, all
    // of upstream's values kept.
    let mut changed = sab;
    changed["priority"] = json!(2);
    let (status, _) = call(
        &app,
        Method::PUT,
        "/api/v3/downloadclient/3?forceSave=true",
        Some(changed),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let stored = sab_settings(&ctx).await;
    assert!(!stored.contains("null"), "{stored}");
    let stored: Value = serde_json::from_str(&stored).unwrap();
    let upstream: Value = serde_json::from_str(UPSTREAM_SAB).unwrap();
    for (key, value) in upstream.as_object().unwrap() {
        assert_eq!(&stored[key], value, "{key}");
    }
}
