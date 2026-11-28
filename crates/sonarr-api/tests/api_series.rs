//! `/api/v3/series*`, `/api/v3/rootfolder*`, `/api/v3/seasonpass` and
//! `/MediaCover` through the whole router, against an in-memory database.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::{AppContext, ResourceAction};
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow};
use sonarr_db::repositories::profiles::ImportListExclusionRepository;
use sonarr_db::repositories::providers::CommandRepository;
use sonarr_db::{Database, DbKind};
use sonarr_metadata::CloudUrls;
use sqlx::Row;
use tower::ServiceExt;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";
const SHOW_75978: &str = include_str!("../../sonarr-metadata/tests/fixtures/show_75978.json");
const SEARCH_SIMPSONS: &str =
    include_str!("../../sonarr-metadata/tests/fixtures/search_the_simpsons.json");

struct Env {
    ctx: AppContext,
    server: MockServer,
    app_data: tempfile::TempDir,
    media: tempfile::TempDir,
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
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).to_string()))
        };
        (status, value)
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
    Env {
        ctx,
        server,
        app_data,
        media,
    }
}

fn json_body(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

async fn mount_show(e: &Env) {
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/eng/75978/official"))
        .respond_with(json_body(SHOW_75978))
        .mount(&e.server)
        .await;
}

/// Adds a root folder and Family Guy through the API; returns the series.
async fn add_family_guy(e: &Env) -> Value {
    mount_show(e).await;
    let (status, _) = e
        .call(
            Method::POST,
            "/api/v3/rootfolder",
            Some(json!({"path": e.root()})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = e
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
                "seriesType": "standard",
                "tags": [],
                "addOptions": {"monitor": "all", "searchForMissingEpisodes": false}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body
}

#[tokio::test]
async fn requires_api_key() {
    let e = env().await;
    let res = e
        .app()
        .oneshot(Request::get("/api/v3/series").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn add_returns_full_resource_and_queues_refresh() {
    let e = env().await;
    let mut events = e.ctx.events().subscribe();
    let body = add_family_guy(&e).await;

    assert_eq!(body["id"], 1);
    assert_eq!(body["title"], "Family Guy");
    assert_eq!(body["path"], format!("{}/Family Guy", e.root()));
    assert_eq!(body["rootFolderPath"], e.root());
    assert_eq!(body["qualityProfileId"], 1);
    assert_eq!(body["languageProfileId"], 1);
    assert_eq!(body["status"], "continuing");
    assert_eq!(body["ended"], false);
    assert_eq!(body["seriesType"], "standard");
    assert_eq!(body["alternateTitles"], json!([]));
    assert_eq!(body["originalLanguage"]["name"], "English");
    assert!(body["added"].as_str().unwrap().ends_with('Z'));
    assert!(body["seasons"].as_array().unwrap().len() > 1);
    assert!(body.get("language").is_none(), "v4 has no language");
    assert!(body.get("translations").is_none());
    let poster = body["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["coverType"] == "poster")
        .unwrap();
    assert_eq!(poster["url"], "/MediaCover/1/poster.jpg");
    assert!(poster["remoteUrl"]
        .as_str()
        .unwrap()
        .starts_with("https://"));
    for key in [
        "sortTitle",
        "overview",
        "network",
        "airTime",
        "year",
        "seasonFolder",
        "monitored",
        "monitorNewItems",
        "useSceneNumbering",
        "runtime",
        "tvdbId",
        "tvRageId",
        "tvMazeId",
        "tmdbId",
        "cleanTitle",
        "imdbId",
        "titleSlug",
        "certification",
        "genres",
        "tags",
        "ratings",
    ] {
        assert!(body.get(key).is_some(), "missing {key}: {body}");
    }

    let commands = CommandRepository::new(e.ctx.main_db().pool())
        .queued()
        .await
        .unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "RefreshSeries");
    assert_eq!(commands[0].body["seriesIds"], json!([1]));
    assert_eq!(commands[0].body["isNewSeries"], true);

    let mut names = Vec::new();
    while let Ok(ev) = events.try_recv() {
        names.push((ev.name, ev.action));
    }
    assert!(names.contains(&("rootfolder".into(), ResourceAction::Created)));
    assert!(names.contains(&("series".into(), ResourceAction::Created)));

    // Upstream readable: the row carries upstream encodings.
    let row = sqlx::query(
        "SELECT \"Seasons\", \"AddOptions\", \"Tags\" FROM \"Series\" WHERE \"Id\" = 1",
    )
    .fetch_one(e.ctx.main_db().pool())
    .await
    .unwrap();
    let seasons: Value = serde_json::from_str(&row.get::<String, _>("Seasons")).unwrap();
    assert!(seasons[0].get("seasonNumber").is_some());
    let add_options: Value = serde_json::from_str(&row.get::<String, _>("AddOptions")).unwrap();
    assert_eq!(add_options["monitor"], "all");
    assert_eq!(row.get::<String, _>("Tags").trim(), "[]");
}

#[tokio::test]
async fn add_validation_errors_use_upstream_array() {
    let e = env().await;
    let (status, body) = e
        .call(
            Method::POST,
            "/api/v3/series",
            Some(json!({"tvdbId": 0, "qualityProfileId": 7, "rootFolderPath": "/nope"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let failures = body.as_array().unwrap();
    let props: Vec<&str> = failures
        .iter()
        .map(|f| f["propertyName"].as_str().unwrap())
        .collect();
    assert_eq!(
        props,
        vec!["RootFolderPath", "QualityProfileId", "Title", "TvdbId"]
    );
    assert_eq!(
        failures[1]["errorMessage"],
        "Quality Profile does not exist"
    );
    assert_eq!(failures[1]["severity"], "error");
    assert_eq!(failures[1]["isWarning"], false);
}

#[tokio::test]
async fn list_get_and_tvdb_filter_with_statistics() {
    let e = env().await;
    add_family_guy(&e).await;
    let eps = EpisodeRepository::new(e.ctx.main_db().pool());
    let now = chrono::Utc::now();
    eps.insert_many(&[
        EpisodeRow {
            series_id: 1,
            season_number: 1,
            episode_number: 1,
            episode_file_id: 3,
            monitored: true,
            air_date_utc: Some(now - chrono::Duration::days(3)),
            air_date: Some("2020-01-01".into()),
            ..Default::default()
        },
        EpisodeRow {
            series_id: 1,
            season_number: 1,
            episode_number: 2,
            monitored: true,
            air_date_utc: Some(now - chrono::Duration::days(1)),
            ..Default::default()
        },
    ])
    .await
    .unwrap();

    let (status, list) = e.call(Method::GET, "/api/v3/series", None).await;
    assert_eq!(status, StatusCode::OK);
    let s = &list[0];
    let stats = &s["statistics"];
    assert_eq!(stats["episodeFileCount"], 1);
    assert_eq!(stats["episodeCount"], 2);
    assert_eq!(stats["totalEpisodeCount"], 2);
    assert_eq!(stats["percentOfEpisodes"], 50.0);
    assert!(stats["seasonCount"].as_i64().unwrap() >= 1);
    assert!(s["previousAiring"].is_string());
    let season1 = s["seasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["seasonNumber"] == 1)
        .unwrap();
    assert_eq!(season1["statistics"]["episodeCount"], 2);
    assert!(season1.get("images").is_none());

    let (_, filtered) = e
        .call(Method::GET, "/api/v3/series?tvdbId=75978", None)
        .await;
    assert_eq!(filtered.as_array().unwrap().len(), 1);
    let (_, none) = e.call(Method::GET, "/api/v3/series?tvdbId=1", None).await;
    assert_eq!(none, json!([]));

    let (status, one) = e
        .call(
            Method::GET,
            "/api/v3/series/1?includeSeasonImages=true",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["id"], 1);
    assert!(one["seasons"][1]["images"].is_array());

    let (status, body) = e.call(Method::GET, "/api/v3/series/42", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body, Value::Null);

    let (status, folder) = e.call(Method::GET, "/api/v3/series/1/folder", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(folder, json!({"folder": "Family Guy"}));
}

#[tokio::test]
async fn update_and_editor() {
    let e = env().await;
    let mut body = add_family_guy(&e).await;
    body["monitored"] = json!(false);
    body["tags"] = json!([3]);
    let (status, updated) = e.call(Method::PUT, "/api/v3/series/1", Some(body)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{updated}");
    assert_eq!(updated["monitored"], false);
    assert_eq!(updated["tags"], json!([3]));

    let (status, edited) = e
        .call(
            Method::PUT,
            "/api/v3/series/editor",
            Some(json!({"seriesIds": [1], "monitored": true, "tags": [4], "applyTags": "replace"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{edited}");
    assert_eq!(edited[0]["monitored"], true);
    assert_eq!(edited[0]["tags"], json!([4]));

    let (status, _) = e
        .call(
            Method::POST,
            "/api/v3/seasonpass",
            Some(json!({"series": [{"id": 1, "monitored": false}]})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (_, one) = e.call(Method::GET, "/api/v3/series/1", None).await;
    assert_eq!(one["monitored"], false);
}

#[tokio::test]
async fn delete_with_exclusion_and_editor_delete() {
    let e = env().await;
    add_family_guy(&e).await;
    let (status, _) = e
        .call(
            Method::DELETE,
            "/api/v3/series/1?deleteFiles=false&addImportListExclusion=true",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = e.call(Method::GET, "/api/v3/series/1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(ImportListExclusionRepository::new(e.ctx.main_db().pool())
        .find_by_tvdb_id(75978)
        .await
        .unwrap()
        .is_some());

    let (status, body) = e
        .call(
            Method::DELETE,
            "/api/v3/series/editor",
            Some(json!({"seriesIds": [5], "deleteFiles": false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({}));
}

#[tokio::test]
async fn lookup_returns_proxied_covers_folder_and_library_ids() {
    let e = env().await;
    add_family_guy(&e).await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/"))
        .and(query_param("term", "the simpsons"))
        .respond_with(json_body(SEARCH_SIMPSONS))
        .mount(&e.server)
        .await;
    let (status, body) = e
        .call(
            Method::GET,
            "/api/v3/series/lookup?term=The%20Simpsons",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let first = &body[0];
    assert_eq!(first["tvdbId"], 71663);
    assert!(first.get("id").is_none(), "not in the library");
    assert_eq!(first["folder"], "The Simpsons");
    assert!(first["remotePoster"].as_str().is_some());
    assert_eq!(first["statistics"]["episodeCount"], 0);
    let url = first["images"][0]["url"].as_str().unwrap();
    assert!(url.starts_with("/MediaCoverProxy/"), "{url}");

    let (_, body) = e
        .call(Method::GET, "/api/v3/series/lookup?term=tvdb:75978", None)
        .await;
    assert_eq!(body[0]["id"], 1);

    let (status, body) = e
        .call(Method::GET, "/api/v3/series/lookup?term=/tmp/x", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn import_adds_several() {
    let e = env().await;
    mount_show(&e).await;
    let (status, body) = e
        .call(
            Method::POST,
            "/api/v3/series/import",
            Some(json!([{
                "tvdbId": 75978,
                "title": "Family Guy",
                "qualityProfileId": 1,
                "path": format!("{}/FG", e.root()),
                "monitored": true
            }])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body[0]["id"], 1);
    assert_eq!(body[0]["path"], format!("{}/FG", e.root()));
}

#[tokio::test]
async fn root_folder_endpoints() {
    let e = env().await;
    std::fs::create_dir_all(e.media.path().join("Some Show")).unwrap();
    let (status, created) = e
        .call(
            Method::POST,
            "/api/v3/rootfolder",
            Some(json!({"path": e.root()})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["id"], 1);
    assert_eq!(created["path"], e.root());
    assert_eq!(created["accessible"], true);
    assert!(created["freeSpace"].is_number());
    assert!(created["totalSpace"].is_number());
    assert_eq!(
        created["unmappedFolders"],
        json!([{"name": "Some Show", "path": format!("{}/Some Show", e.root()), "relativePath": "Some Show"}])
    );

    let (status, list) = e.call(Method::GET, "/api/v3/rootfolder", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (status, one) = e
        .call(Method::GET, "/api/v3/rootfolder/1?timeout=false", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["id"], 1);

    let (status, dup) = e
        .call(
            Method::POST,
            "/api/v3/rootfolder",
            Some(json!({"path": e.root()})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(dup[0]["propertyName"], "Path");
    assert_eq!(dup[0]["errorCode"], "RootFolderValidator");

    let (status, _) = e.call(Method::DELETE, "/api/v3/rootfolder/1", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = e.call(Method::GET, "/api/v3/rootfolder/1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn media_cover_is_served_from_app_data() {
    let e = env().await;
    let dir = e.app_data.path().join("MediaCover").join("1");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("poster.jpg"), b"jpeg").unwrap();
    let res = e
        .app()
        .oneshot(
            Request::get("/MediaCover/1/poster-250.jpg")
                .header("X-Api-Key", KEY)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "image/jpeg");
    let res = e
        .app()
        .oneshot(
            Request::get("/MediaCover/2/poster.jpg")
                .header("X-Api-Key", KEY)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// The file browser adds a root folder with a trailing slash; the resource
/// path is `GetCleanPath()`ed, so the Library Import page links and the
/// add-series root folder picker show it without one.
#[tokio::test]
async fn root_folder_resource_path_has_no_trailing_slash() {
    let e = env().await;
    let (status, body) = e
        .call(
            Method::POST,
            "/api/v3/rootfolder",
            Some(json!({"path": format!("{}/", e.root())})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["path"], e.root());
    let (_, list) = e.call(Method::GET, "/api/v3/rootfolder", None).await;
    assert_eq!(list[0]["path"], e.root());
}
