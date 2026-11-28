//! `/api/v3/{indexer,downloadclient,notification,importlist,metadata}`
//! through the whole router, with request bodies shaped like the ones the
//! upstream UI posts (a schema entry with edited `fields`).

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::services::providers::{IndexerService, NotificationService};
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";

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

/// The schema entry for `implementation`, as the UI's `selectSchema`.
async fn template(app: &Router, kind: &str, implementation: &str) -> Value {
    let (status, schema) = call(app, Method::GET, &format!("/api/v3/{kind}/schema"), None).await;
    assert_eq!(status, StatusCode::OK);
    schema
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["implementation"] == implementation)
        .cloned()
        .unwrap_or_else(|| panic!("{implementation} not in {kind} schema"))
}

fn set_field(resource: &mut Value, name: &str, value: Value) {
    let fields = resource["fields"].as_array_mut().unwrap();
    let field = fields
        .iter_mut()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("no field {name}"));
    field["value"] = value;
}

fn field<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .map(|f| &f["value"])
        .unwrap_or(&Value::Null)
}

#[tokio::test]
async fn schema_lists_every_implementation_with_fields() {
    let (app, ctx) = setup().await;
    use sonarr_core::services::providers::DownloadClientService;
    for (kind, count) in [
        ("indexer", IndexerService::new(&ctx).implementations().len()),
        (
            "downloadclient",
            DownloadClientService::new(&ctx).implementations().len(),
        ),
        (
            "notification",
            NotificationService::new(&ctx).implementations().len(),
        ),
        // Upstream v4: Kodi, WDTV, Roksbox, Plex and the deprecated Kometa.
        ("metadata", 5),
        // v4 also has AniList and Plex Watchlist RSS.
        ("importlist", 11),
    ] {
        let (status, schema) =
            call(&app, Method::GET, &format!("/api/v3/{kind}/schema"), None).await;
        assert_eq!(status, StatusCode::OK, "{kind}");
        let items = schema.as_array().unwrap();
        assert_eq!(items.len(), count, "{kind}");
        for item in items {
            assert!(item["implementationName"].is_string(), "{kind}: {item}");
            assert!(item["configContract"].is_string());
            assert!(item["infoLink"]
                .as_str()
                .unwrap()
                .starts_with("https://wiki.servarr.com/sonarr/supported#"));
            assert!(
                !item["fields"].as_array().unwrap().is_empty(),
                "{kind} {}",
                item["implementation"]
            );
            assert!(item["presets"].is_array());
            assert!(item.get("id").is_none());
        }
    }
    let newznab = template(&app, "indexer", "Newznab").await;
    assert_eq!(newznab["protocol"], "usenet");
    assert!(newznab["supportsRss"].as_bool().unwrap());
    assert!(newznab["presets"].as_array().unwrap().len() > 3);
    let categories = newznab["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "categories")
        .unwrap();
    assert_eq!(
        categories["selectOptionsProviderAction"],
        "newznabCategories"
    );
    assert_eq!(categories["type"], "select");
    let api_key = newznab["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "apiKey")
        .unwrap();
    assert_eq!(api_key["privacy"], "apiKey");
    let webhook = template(&app, "notification", "Webhook").await;
    assert!(webhook["supportsOnGrab"].as_bool().unwrap());
}

#[tokio::test]
async fn newznab_indexer_crud_masks_and_keeps_the_api_key() {
    let (app, ctx) = setup().await;
    let mut body = template(&app, "indexer", "Newznab").await;
    body["name"] = json!("My Indexer");
    body["enableRss"] = json!(false);
    body["enableAutomaticSearch"] = json!(false);
    body["enableInteractiveSearch"] = json!(false);
    body["tags"] = json!([1]);
    body.as_object_mut().unwrap().remove("presets");
    set_field(&mut body, "baseUrl", json!("https://nzb.example"));
    set_field(&mut body, "apiKey", json!("supersecret"));
    set_field(&mut body, "categories", json!([5030, 5040]));

    let (status, created) = call(&app, Method::POST, "/api/v3/indexer", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_i64().unwrap();
    assert_eq!(field(&created, "apiKey"), &json!("********"));
    assert_eq!(field(&created, "baseUrl"), &json!("https://nzb.example"));
    assert_eq!(created["implementationName"], "Newznab");
    assert_eq!(created["priority"], 25);
    assert_eq!(created["tags"], json!([1]));

    // Stored as upstream does: the full settings document.
    let stored = IndexerService::new(&ctx).get(id as i32).await.unwrap();
    assert_eq!(stored.settings["apiKey"], "supersecret");
    assert_eq!(stored.settings["apiPath"], "/api");
    assert_eq!(stored.config_contract, "NewznabSettings");

    // The UI sends the masked value back unchanged.
    let mut update = created.clone();
    update["name"] = json!("Renamed");
    update["priority"] = json!(10);
    let (status, updated) = call(
        &app,
        Method::PUT,
        &format!("/api/v3/indexer/{id}"),
        Some(update),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{updated}");
    assert_eq!(updated["name"], "Renamed");
    assert_eq!(updated["priority"], 10);
    let stored = IndexerService::new(&ctx).get(id as i32).await.unwrap();
    assert_eq!(stored.settings["apiKey"], "supersecret");

    let (status, list) = call(&app, Method::GET, "/api/v3/indexer", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);

    // Duplicate names are rejected in upstream's validation shape.
    let mut dup = created.clone();
    dup.as_object_mut().unwrap().remove("id");
    dup["name"] = json!("renamed");
    let (status, errors) = call(&app, Method::POST, "/api/v3/indexer", Some(dup)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(errors[0]["propertyName"], "Name");
    assert_eq!(errors[0]["errorMessage"], "Should be unique");
    assert_eq!(errors[0]["isWarning"], false);

    // Bulk edit.
    let (status, bulk) = call(
        &app,
        Method::PUT,
        "/api/v3/indexer/bulk",
        Some(json!({"ids": [id], "priority": 5, "tags": [2], "applyTags": "add"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(bulk[0]["priority"], 5);
    assert_eq!(bulk[0]["tags"], json!([1, 2]));

    let (status, body) = call(&app, Method::DELETE, &format!("/api/v3/indexer/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({}));
    let (status, _) = call(&app, Method::GET, &format!("/api/v3/indexer/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn validation_failures_use_upstream_property_names() {
    let (app, _) = setup().await;
    let mut body = template(&app, "indexer", "Newznab").await;
    body["name"] = json!("");
    let (status, errors) = call(&app, Method::POST, "/api/v3/indexer", Some(body.clone())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(errors[0]["propertyName"], "Name");
    assert_eq!(errors[0]["errorMessage"], "'Name' must not be empty.");

    // Enabled with an empty URL: the settings validation runs.
    body["name"] = json!("Broken");
    body["enableRss"] = json!(true);
    let (status, errors) = call(&app, Method::POST, "/api/v3/indexer", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{errors}");
    assert!(errors
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["propertyName"] == "BaseUrl"));
}

#[tokio::test]
async fn qbittorrent_client_create_masks_password_and_bulk_edits() {
    let (app, _) = setup().await;
    let mut body = template(&app, "downloadclient", "QBittorrent").await;
    body["name"] = json!("qBit");
    body["enable"] = json!(true);
    set_field(&mut body, "host", json!("127.0.0.1"));
    set_field(&mut body, "port", json!(1));
    set_field(&mut body, "username", json!("admin"));
    set_field(&mut body, "password", json!("hunter2"));
    // Enabled clients are tested before saving, even with forceSave.
    let (status, errors) = call(
        &app,
        Method::POST,
        "/api/v3/downloadclient?forceSave=true",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{errors}");
    assert_eq!(errors[0]["propertyName"], "Host");

    body["enable"] = json!(false);
    let (status, created) = call(&app, Method::POST, "/api/v3/downloadclient", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["protocol"], "torrent");
    assert_eq!(created["implementationName"], "qBittorrent");
    assert_eq!(field(&created, "password"), &json!("********"));
    assert_eq!(field(&created, "username"), &json!("admin"));
    assert_eq!(created["removeCompletedDownloads"], true);
    let id = created["id"].as_i64().unwrap();

    let (status, bulk) = call(
        &app,
        Method::PUT,
        "/api/v3/downloadclient/bulk",
        Some(json!({"ids": [id], "priority": 3})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(bulk[0]["enable"], false);
    assert_eq!(bulk[0]["priority"], 3);

    let (status, _) = call(
        &app,
        Method::PUT,
        "/api/v3/downloadclient/bulk",
        Some(json!({"ids": []})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = call(
        &app,
        Method::DELETE,
        "/api/v3/downloadclient/bulk",
        Some(json!({"ids": [id]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({}));
    let (_, list) = call(&app, Method::GET, "/api/v3/downloadclient", None).await;
    assert_eq!(list, json!([]));
}

#[tokio::test]
async fn webhook_notification_is_tested_before_saving() {
    let (app, ctx) = setup().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let mut body = template(&app, "notification", "Webhook").await;
    body["name"] = json!("Hook");
    body["onGrab"] = json!(true);
    body["onDownload"] = json!(true);
    set_field(&mut body, "url", json!(format!("{}/hook", server.uri())));
    set_field(&mut body, "password", json!("pw"));

    let (status, ok) = call(
        &app,
        Method::POST,
        "/api/v3/notification/test",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ok}");

    let (status, created) = call(&app, Method::POST, "/api/v3/notification", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["onGrab"], true);
    assert_eq!(created["supportsOnGrab"], true);
    assert_eq!(field(&created, "password"), &json!("********"));
    let id = created["id"].as_i64().unwrap() as i32;
    assert!(server.received_requests().await.unwrap().len() >= 2);
    let stored = NotificationService::new(&ctx).get(id).await.unwrap();
    assert_eq!(stored.settings["password"], "pw");

    let (status, results) = call(&app, Method::POST, "/api/v3/notification/testall", None).await;
    assert_eq!(status, StatusCode::OK, "{results}");
    assert_eq!(results[0]["id"], id);
    assert_eq!(results[0]["isValid"], true);

    // A failing endpoint fails the test with upstream's failure array.
    let failing = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&failing)
        .await;
    let mut broken = created.clone();
    set_field(&mut broken, "url", json!(format!("{}/hook", failing.uri())));
    let (status, errors) = call(
        &app,
        Method::POST,
        "/api/v3/notification/test",
        Some(broken.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{errors}");
    assert!(errors[0]["errorMessage"]
        .as_str()
        .unwrap()
        .contains("Unable to send test message"));

    // Saving a broken change fails unless forced.
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/v3/notification/{id}"),
        Some(broken.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/api/v3/notification/{id}?forceSave=true"),
        Some(broken),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let stored = NotificationService::new(&ctx).get(id).await.unwrap();
    assert_eq!(stored.settings["password"], "pw");

    // No bulk endpoints for notifications.
    let (status, _) = call(
        &app,
        Method::PUT,
        "/api/v3/notification/bulk",
        Some(json!({"ids": [id]})),
    )
    .await;
    assert_ne!(status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn upstream_rows_read_back_and_actions_answer() {
    let (app, ctx) = setup().await;
    sqlx::query(
        "INSERT INTO \"Indexers\" (\"Name\", \"Implementation\", \"Settings\", \"ConfigContract\", \"EnableRss\", \"EnableAutomaticSearch\", \"EnableInteractiveSearch\", \"Priority\", \"Tags\", \"DownloadClientId\", \"SeasonSearchMaximumSingleEpisodeAge\") \
         VALUES ('NZBgeek', 'Newznab', ?, 'NewznabSettings', 1, 1, 0, 25, '[]', 0, 0)",
    )
    .bind("{\n  \"baseUrl\": \"https://api.nzbgeek.info\",\n  \"apiPath\": \"/api\",\n  \"apiKey\": \"abc\",\n  \"categories\": [\n    5030,\n    5040\n  ],\n  \"animeCategories\": [],\n  \"animeStandardFormatSearch\": false,\n  \"multiLanguages\": [],\n  \"failDownloads\": [\n    0,\n    1\n  ]\n}")
    .execute(ctx.main_db().pool())
    .await
    .unwrap();
    let (status, list) = call(&app, Method::GET, "/api/v3/indexer", None).await;
    assert_eq!(status, StatusCode::OK);
    let item = &list[0];
    assert_eq!(item["name"], "NZBgeek");
    assert_eq!(item["enableRss"], true);
    assert_eq!(item["enableInteractiveSearch"], false);
    assert_eq!(
        item["infoLink"],
        "https://wiki.servarr.com/sonarr/supported#newznab"
    );
    assert_eq!(field(item, "categories"), &json!([5030, 5040]));
    assert_eq!(field(item, "apiKey"), &json!("********"));

    // Category options without a reachable indexer fall back to defaults.
    let mut body = template(&app, "indexer", "Newznab").await;
    set_field(&mut body, "baseUrl", json!(""));
    let (status, data) = call(
        &app,
        Method::POST,
        "/api/v3/indexer/action/newznabCategories",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(data["options"]
        .as_array()
        .unwrap_or_else(|| panic!("{data}"))
        .iter()
        .any(|o| o["value"] == 5030));
    let (status, data) = call(
        &app,
        Method::POST,
        "/api/v3/indexer/action/nope",
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data, json!({}));

    let (status, flags) = call(&app, Method::GET, "/api/v3/indexerflag", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        flags[0],
        json!({"id": 1, "name": "Freeleech", "nameLower": "freeleech"})
    );
}

#[tokio::test]
async fn metadata_definitions_after_startup() {
    let (app, ctx) = setup().await;
    sonarr_core::services::providers::on_startup(&ctx)
        .await
        .unwrap();
    let (status, list) = call(&app, Method::GET, "/api/v3/metadata", None).await;
    assert_eq!(status, StatusCode::OK);
    let items = list.as_array().unwrap();
    assert_eq!(items.len(), 5);
    // The ids a fresh upstream 4.0.20 database gives them (the order the
    // enabled consumers run in).
    let mut ids: Vec<(i64, &str)> = items
        .iter()
        .map(|m| {
            (
                m["id"].as_i64().unwrap(),
                m["implementation"].as_str().unwrap(),
            )
        })
        .collect();
    ids.sort();
    assert_eq!(
        ids,
        vec![
            (1, "XbmcMetadata"),
            (2, "WdtvMetadata"),
            (3, "RoksboxMetadata"),
            (4, "PlexMetadata"),
            (5, "KometaMetadata"),
        ]
    );
    let kometa = items
        .iter()
        .find(|m| m["implementation"] == "KometaMetadata")
        .unwrap();
    assert_eq!(kometa["message"]["type"], "warning");
    assert_eq!(kometa["fields"][0]["hidden"], "hidden");
    let kodi = items
        .iter()
        .find(|m| m["implementation"] == "XbmcMetadata")
        .unwrap();
    assert_eq!(kodi["enable"], false);
    let mut edit = kodi.clone();
    edit["enable"] = json!(true);
    set_field(&mut edit, "episodeImageThumb", json!(true));
    let id = kodi["id"].as_i64().unwrap();
    let (status, updated) = call(
        &app,
        Method::PUT,
        &format!("/api/v3/metadata/{id}"),
        Some(edit),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{updated}");
    assert_eq!(updated["enable"], true);
    assert_eq!(field(&updated, "episodeImageThumb"), &json!(true));
    assert_eq!(field(&updated, "seriesMetadata"), &json!(true));
}

/// Templates are ordered by implementation name ignoring case, as .NET's
/// culture-aware `OrderBy`: the Add modals list "ntfy.sh" after
/// "Notifiarr" and "qBittorrent" before "rTorrent" and "Transmission".
#[tokio::test]
async fn schema_is_ordered_by_name_ignoring_case() {
    let (app, _ctx) = setup().await;
    for kind in ["notification", "downloadclient", "indexer", "importlist"] {
        let (_, schema) = call(&app, Method::GET, &format!("/api/v3/{kind}/schema"), None).await;
        let names: Vec<String> = schema
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["implementationName"].as_str().unwrap().to_lowercase())
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "{kind}");
    }
}

fn field_def<'a>(schema: &'a Value, name: &str) -> &'a Value {
    schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("no field {name} in {}", schema["implementation"]))
}

/// Field flags and messages as a real Sonarr 4.0.20 reports them in
/// `/schema`: we had `advanced: false` on every download-client field and
/// on many indexer / notification / metadata fields (the UI then shows
/// them without "Show Advanced"), literal `{appName}` in download-client
/// help texts, no provider messages for rTorrent / Flood / Download
/// Station, and a `number` Plex port where upstream has a `textbox`.
#[tokio::test]
async fn schema_flags_match_upstream() {
    let (app, _ctx) = setup().await;
    for kind in [
        "downloadclient",
        "indexer",
        "notification",
        "importlist",
        "metadata",
    ] {
        let (_, schema) = call(&app, Method::GET, &format!("/api/v3/{kind}/schema"), None).await;
        let text = schema.to_string();
        assert!(
            !text.contains("{appName}"),
            "{kind} schema has an unresolved token"
        );
    }
    let qbit = template(&app, "downloadclient", "QBittorrent").await;
    assert_eq!(field_def(&qbit, "urlBase")["advanced"], true);
    assert_eq!(field_def(&qbit, "tvImportedCategory")["advanced"], true);
    assert_eq!(field_def(&qbit, "host")["advanced"], false);
    assert_eq!(
        field_def(&qbit, "tvCategory")["helpText"],
        "Adding a category specific to Sonarr avoids conflicts with unrelated non-Sonarr downloads. Using a category is optional, but strongly recommended."
    );
    let rtorrent = template(&app, "downloadclient", "RTorrent").await;
    assert_eq!(rtorrent["message"]["type"], "info");
    let ds = template(&app, "downloadclient", "TorrentDownloadStation").await;
    assert_eq!(ds["message"]["type"], "warning");

    let torznab = template(&app, "indexer", "Torznab").await;
    for name in [
        "minimumSeeders",
        "seedCriteria.seedTime",
        "multiLanguages",
        "failDownloads",
    ] {
        assert_eq!(field_def(&torznab, name)["advanced"], true, "{name}");
    }
    assert_eq!(
        field_def(&torznab, "seedCriteria.seedRatio")["advanced"],
        false
    );

    let discord = template(&app, "notification", "Discord").await;
    assert_eq!(field_def(&discord, "grabFields")["advanced"], true);
    let plex = template(&app, "notification", "PlexServer").await;
    assert_eq!(field_def(&plex, "port")["type"], "textbox");
    assert_eq!(field_def(&plex, "mapFrom")["advanced"], true);

    let xbmc = template(&app, "metadata", "XbmcMetadata").await;
    assert_eq!(field_def(&xbmc, "episodeImageThumb")["advanced"], true);
    assert_eq!(field_def(&xbmc, "seriesMetadata")["advanced"], false);
}
