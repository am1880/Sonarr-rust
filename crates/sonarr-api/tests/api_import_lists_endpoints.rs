//! `/api/v3/importlist` with the import list implementations: schema,
//! create from the body the v4 UI posts, test, testall and provider
//! actions.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::services::import_lists::{install_endpoints, ImportListEndpoints};
use sonarr_core::services::providers::ImportListService;
use sonarr_core::services::series::RootFolderService;
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Env {
    app: Router,
    ctx: AppContext,
    server: MockServer,
    root: String,
    profile: i32,
    _media: tempfile::TempDir,
    _app_data: tempfile::TempDir,
}

async fn setup() -> Env {
    let server = MockServer::start().await;
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let app_data = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, app_data.path(), reqwest::Client::new());
    install_endpoints(
        &ctx,
        ImportListEndpoints::with_single_base(&server.uri()).unwrap(),
    );
    let media = tempfile::tempdir().unwrap();
    let root = media.path().to_string_lossy().to_string();
    RootFolderService::new(&ctx).add(&root).await.unwrap();
    let profile = sqlx::query(
        "INSERT INTO \"QualityProfiles\" (\"Name\", \"Cutoff\", \"Items\", \"UpgradeAllowed\", \"FormatItems\", \"MinFormatScore\", \"CutoffFormatScore\", \"MinUpgradeFormatScore\") VALUES ('Any', 1, '[]', 1, '[]', 0, 0, 1)",
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap()
    .last_insert_rowid() as i32;
    let config = ApiConfig {
        api_key: KEY.into(),
        ..Default::default()
    };
    let app = sonarr_api::router(AppState::new(config).with_core(ctx.clone()));
    Env {
        app,
        ctx,
        server,
        root,
        profile,
        _media: media,
        _app_data: app_data,
    }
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

fn field<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("no field {name}"))
}

fn set_field(resource: &mut Value, name: &str, value: Value) {
    let fields = resource["fields"].as_array_mut().unwrap();
    let f = fields
        .iter_mut()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("no field {name}"));
    f["value"] = value;
}

async fn template(app: &Router, implementation: &str) -> Value {
    let (status, schema) = call(app, Method::GET, "/api/v3/importlist/schema", None).await;
    assert_eq!(status, StatusCode::OK);
    schema
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["implementation"] == implementation)
        .cloned()
        .unwrap()
}

/// What the v4 UI's import list modal posts for a new Sonarr list (the
/// schema entry after `selectImportListSchema` and the user's edits).
fn ui_body(e: &Env, mut t: Value) -> Value {
    t["name"] = json!("Other Sonarr");
    t["enableAutomaticAdd"] = json!(true);
    t["searchForMissingEpisodes"] = json!(true);
    t["shouldMonitor"] = json!("all");
    t["monitorNewItems"] = json!("all");
    t["rootFolderPath"] = json!(e.root);
    t["qualityProfileId"] = json!(e.profile);
    t["seriesType"] = json!("standard");
    t["seasonFolder"] = json!(true);
    t["tags"] = json!([]);
    set_field(&mut t, "baseUrl", json!(e.server.uri()));
    set_field(&mut t, "apiKey", json!("remote-key"));
    set_field(&mut t, "profileIds", json!([1]));
    t
}

async fn mount_remote(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/v3/series"))
        .and(header("X-Api-Key", "remote-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"title": "Family Guy", "tvdbId": 75978, "qualityProfileId": 1, "tags": [], "seasons": []}
        ])))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/qualityprofile"))
        .and(header("X-Api-Key", "remote-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id": 4, "name": "WEB"}, {"id": 1, "name": "Any"}
        ])))
        .mount(server)
        .await;
}

#[tokio::test]
async fn schema_lists_the_implementations_with_fields() {
    let e = setup().await;
    let (status, schema) = call(&e.app, Method::GET, "/api/v3/importlist/schema", None).await;
    assert_eq!(status, StatusCode::OK);
    let items = schema.as_array().unwrap();
    let names: Vec<&str> = items
        .iter()
        .map(|i| i["implementationName"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "AniList List",
            "Custom List",
            "IMDb List",
            "MyAnimeList",
            "Plex Watchlist",
            "Plex Watchlist RSS",
            "Simkl User Watchlist",
            "Sonarr",
            "Trakt List",
            "Trakt Popular List",
            "Trakt User"
        ]
    );
    for item in items {
        assert!(!item["fields"].as_array().unwrap().is_empty(), "{item}");
        assert!(item["presets"].is_array());
        assert!(item["configContract"]
            .as_str()
            .unwrap()
            .ends_with("Settings"));
    }
    let sonarr = template(&e.app, "SonarrImport").await;
    assert_eq!(sonarr["listType"], "program");
    assert_eq!(sonarr["listOrder"], 0);
    assert_eq!(sonarr["minRefreshInterval"], "00:05:00");
    assert_eq!(sonarr["configContract"], "SonarrSettings");
    assert_eq!(
        sonarr["infoLink"],
        "https://wiki.servarr.com/sonarr/supported#sonarrimport"
    );
    let base = field(&sonarr, "baseUrl");
    assert_eq!(base["label"], "Full URL");
    assert_eq!(
        base["helpText"],
        "URL, including port, of the Sonarr instance to import from"
    );
    let profiles = field(&sonarr, "profileIds");
    assert_eq!(profiles["type"], "select");
    assert_eq!(profiles["selectOptionsProviderAction"], "getProfiles");
    assert_eq!(profiles["value"], json!([]));

    let plex = template(&e.app, "PlexImport").await;
    assert_eq!(plex["listType"], "plex");
    assert_eq!(plex["minRefreshInterval"], "06:00:00");
    assert_eq!(field(&plex, "signIn")["type"], "oAuth");
    assert_eq!(field(&plex, "accessToken")["hidden"], "hidden");
    let trakt = template(&e.app, "TraktUserImport").await;
    assert_eq!(trakt["listType"], "trakt");
    assert_eq!(trakt["listOrder"], 2);
    assert_eq!(trakt["minRefreshInterval"], "12:00:00");
    // Orders renumbered 0..n like upstream's SchemaBuilder (a real Sonarr
    // 4.0.20 reports the OAuth sign-in as the last index, not 99).
    let orders: Vec<i64> = trakt["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["order"].as_i64().unwrap())
        .collect();
    assert_eq!(orders, (0..orders.len() as i64).collect::<Vec<_>>());
    assert_eq!(
        field(&plex, "signIn")["order"],
        plex["fields"].as_array().unwrap().len() as i64 - 1
    );
    let sorting = field(&trakt, "traktWatchSorting");
    assert_eq!(sorting["selectOptions"][2]["name"], "Title");
    assert_eq!(
        template(&e.app, "CustomImport").await["listType"],
        "advanced"
    );
    assert_eq!(
        template(&e.app, "SimklUserImport").await["listType"],
        "simkl"
    );
    assert_eq!(
        template(&e.app, "ImdbListImport").await["listType"],
        "other"
    );
}

#[tokio::test]
async fn create_a_sonarr_list_from_the_ui_body_then_test_and_mask_the_key() {
    let e = setup().await;
    mount_remote(&e.server).await;
    let body = ui_body(&e, template(&e.app, "SonarrImport").await);
    let (status, created) = call(&e.app, Method::POST, "/api/v3/importlist", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_i64().unwrap() as i32;
    assert_eq!(created["implementation"], "SonarrImport");
    assert_eq!(created["enableAutomaticAdd"], true);
    assert_eq!(created["shouldMonitor"], "all");
    assert_eq!(created["rootFolderPath"], e.root);
    assert_eq!(field(&created, "apiKey")["value"], "********");
    assert_eq!(field(&created, "profileIds")["value"], json!([1]));

    let stored = ImportListService::new(&e.ctx).get(id).await.unwrap();
    assert_eq!(stored.config_contract, "SonarrSettings");
    assert_eq!(stored.settings["apiKey"], "remote-key");
    assert_eq!(stored.settings["baseUrl"], e.server.uri());
    assert_eq!(stored.settings["profileIds"], json!([1]));
    assert_eq!(stored.extra.should_monitor, 1);

    // Saving the masked key back keeps the stored one.
    let mut update = created.clone();
    update["name"] = json!("Renamed");
    let (status, updated) = call(
        &e.app,
        Method::PUT,
        &format!("/api/v3/importlist/{id}"),
        Some(update),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{updated}");
    let stored = ImportListService::new(&e.ctx).get(id).await.unwrap();
    assert_eq!(stored.name, "Renamed");
    assert_eq!(stored.settings["apiKey"], "remote-key");

    let (status, _) = call(
        &e.app,
        Method::POST,
        "/api/v3/importlist/test",
        Some(created),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, all) = call(&e.app, Method::POST, "/api/v3/importlist/testall", None).await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(all[0]["isValid"], true);
}

#[tokio::test]
async fn invalid_settings_and_failing_tests_are_rejected() {
    let e = setup().await;
    let mut body = ui_body(&e, template(&e.app, "SonarrImport").await);
    set_field(&mut body, "apiKey", json!(""));
    let (status, failures) = call(&e.app, Method::POST, "/api/v3/importlist", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(failures
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["propertyName"] == "ApiKey"));

    Mock::given(method("GET"))
        .and(path("/api/v3/series"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&e.server)
        .await;
    let body = ui_body(&e, template(&e.app, "SonarrImport").await);
    let (status, failures) =
        call(&e.app, Method::POST, "/api/v3/importlist/test", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(failures[0]["propertyName"], "ApiKey");
    assert_eq!(failures[0]["errorMessage"], "API Key is invalid");
}

#[tokio::test]
async fn provider_actions_reach_the_list() {
    let e = setup().await;
    mount_remote(&e.server).await;
    let body = ui_body(&e, template(&e.app, "SonarrImport").await);
    let (status, options) = call(
        &e.app,
        Method::POST,
        "/api/v3/importlist/action/getProfiles",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(
        options,
        json!({"options": [{"value": 1, "name": "Any"}, {"value": 4, "name": "WEB"}]})
    );

    // The same call for a saved list with the masked key uses the stored
    // key.
    let (status, created) = call(&e.app, Method::POST, "/api/v3/importlist", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, options) = call(
        &e.app,
        Method::POST,
        "/api/v3/importlist/action/getProfiles",
        Some(created),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(options["options"].as_array().unwrap().len(), 2);

    let trakt = template(&e.app, "TraktListImport").await;
    let (status, start) = call(
        &e.app,
        Method::POST,
        "/api/v3/importlist/action/startOAuth?callbackUrl=http%3A%2F%2Flocalhost%3A8989%2Foauth.html",
        Some(trakt),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(start["oauthUrl"]
        .as_str()
        .unwrap()
        .starts_with("https://trakt.tv/oauth/authorize?"));
}
