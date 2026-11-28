//! Settings endpoints through the whole router (`tower::ServiceExt::oneshot`).

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_api::{router, ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct App {
    router: Router,
    ctx: AppContext,
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    body: Value,
}

impl App {
    async fn new() -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let ctx = AppContext::new(db, None, std::env::temp_dir(), reqwest::Client::new());
        sonarr_core::services::settings::on_startup(&ctx)
            .await
            .unwrap();
        let state = AppState::new(ApiConfig {
            api_key: KEY.into(),
            ..Default::default()
        })
        .with_core(ctx.clone());
        Self {
            router: router(state),
            ctx,
        }
    }

    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("X-Api-Key", KEY);
        let body = match body {
            Some(b) => {
                req = req.header("Content-Type", "application/json");
                Body::from(serde_json::to_vec(&b).unwrap())
            }
            None => Body::empty(),
        };
        let res = self
            .router
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let location = res
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()))
        };
        Reply {
            status,
            location,
            body,
        }
    }

    async fn get(&self, uri: &str) -> Reply {
        self.call(Method::GET, uri, None).await
    }
    async fn post(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::POST, uri, Some(body)).await
    }
    async fn put(&self, uri: &str, body: Value) -> Reply {
        self.call(Method::PUT, uri, Some(body)).await
    }
    async fn delete(&self, uri: &str) -> Reply {
        self.call(Method::DELETE, uri, None).await
    }
}

fn errors(r: &Reply) -> Vec<(String, String)> {
    r.body
        .as_array()
        .unwrap_or_else(|| panic!("not a failure array: {}", r.body))
        .iter()
        .map(|f| {
            (
                f["propertyName"].as_str().unwrap_or("").to_owned(),
                f["errorMessage"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

#[tokio::test]
async fn requires_api_key() {
    let app = App::new().await;
    let req = Request::get("/api/v3/qualityprofile")
        .body(Body::empty())
        .unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn quality_profiles_seeded_and_crud() {
    let app = App::new().await;
    let r = app.get("/api/v3/qualityprofile").await;
    assert_eq!(r.status, StatusCode::OK);
    let names: Vec<&str> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Any",
            "SD",
            "HD-720p",
            "HD-1080p",
            "Ultra-HD",
            "HD - 720p/1080p"
        ]
    );
    let first = &r.body[0];
    assert_eq!(
        keys(first),
        [
            "cutoff",
            "cutoffFormatScore",
            "formatItems",
            "id",
            "items",
            "minFormatScore",
            "minUpgradeFormatScore",
            "name",
            "upgradeAllowed"
        ]
    );
    assert_eq!(first["items"][0]["quality"]["name"], "Unknown");
    assert_eq!(first["items"][2]["name"], "WEB 480p");
    assert_eq!(first["items"][2]["id"], 1000);

    // Schema: the default profile with an empty name and no id.
    let schema = app.get("/api/v3/qualityprofile/schema").await;
    assert_eq!(schema.body["name"], "");
    assert!(schema.body.get("id").is_none());

    // Create from the schema.
    let mut body = schema.body.clone();
    body["name"] = json!("Mine");
    body["items"][1]["allowed"] = json!(true);
    body["cutoff"] = json!(1);
    let created = app.post("/api/v3/qualityprofile", body).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let id = created.body["id"].as_i64().unwrap();
    assert_eq!(
        created.location.as_deref(),
        Some(&*format!("/api/v3/qualityprofile/{id}"))
    );

    let mut body = created.body.clone();
    body["upgradeAllowed"] = json!(true);
    body.as_object_mut().unwrap().remove("id");
    let updated = app.put(&format!("/api/v3/qualityprofile/{id}"), body).await;
    assert_eq!(updated.status, StatusCode::ACCEPTED);
    assert_eq!(updated.body["upgradeAllowed"], true);

    let got = app.get(&format!("/api/v3/qualityprofile/{id}")).await;
    assert_eq!(got.body["name"], "Mine");
    assert_eq!(
        app.get("/api/v3/qualityprofile/999").await.status,
        StatusCode::NOT_FOUND
    );

    let del = app.delete(&format!("/api/v3/qualityprofile/{id}")).await;
    assert_eq!(del.status, StatusCode::OK);
    assert_eq!(
        app.get("/api/v3/qualityprofile")
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        6
    );
}

/// Item sizes of a stored profile, by quality id (groups flattened).
async fn stored_sizes(app: &App, id: i64) -> Vec<(i32, Option<f64>, Option<f64>, Option<f64>)> {
    let profile = sonarr_core::services::settings::QualityProfileService::new(&app.ctx)
        .get(sonarr_core::ids::QualityProfileId::new(
            i32::try_from(id).unwrap(),
        ))
        .await
        .unwrap();
    let mut out = Vec::new();
    for item in &profile.items {
        for i in std::iter::once(item).chain(item.items.iter()) {
            if let Some(q) = i.quality {
                out.push((q.id, i.min_size, i.max_size, i.preferred_size));
            }
        }
    }
    out.sort_by_key(|s| s.0);
    out
}

/// v4's profile items carry no sizes: they are not sent, and a POST or PUT
/// without them keeps the stored (or default) sizes.
#[tokio::test]
async fn quality_profile_sizes_are_not_sent_and_survive_updates() {
    let app = App::new().await;
    let list = app.get("/api/v3/qualityprofile").await;
    let text = list.body.to_string();
    for member in ["minSize", "maxSize", "preferredSize"] {
        assert!(!text.contains(member), "{member} sent");
    }

    let id = list.body[0]["id"].as_i64().unwrap();
    let before = stored_sizes(&app, id).await;
    assert!(before.iter().any(|s| s.1.is_some()), "{before:?}");
    let mut body = list.body[0].clone();
    body["upgradeAllowed"] = json!(true);
    let updated = app.put(&format!("/api/v3/qualityprofile/{id}"), body).await;
    assert_eq!(updated.status, StatusCode::ACCEPTED, "{}", updated.body);
    assert_eq!(stored_sizes(&app, id).await, before);

    let mut body = app.get("/api/v3/qualityprofile/schema").await.body;
    body["name"] = json!("Sized");
    body["items"][1]["allowed"] = json!(true);
    body["cutoff"] = json!(1);
    let created = app.post("/api/v3/qualityprofile", body.clone()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    // A taken name trips the UNIQUE index: a real Sonarr 4.0.20 answers
    // 409 Conflict (its error pipeline), we answered 500.
    let dup = app.post("/api/v3/qualityprofile", body).await;
    assert_eq!(dup.status, StatusCode::CONFLICT, "{}", dup.body);
    assert!(dup.body["message"]
        .as_str()
        .unwrap()
        .contains("UNIQUE constraint failed"));
    let new_id = created.body["id"].as_i64().unwrap();
    assert!(stored_sizes(&app, new_id)
        .await
        .iter()
        .any(|s| s.1.is_some()));
}

#[tokio::test]
async fn quality_profile_validation() {
    let app = App::new().await;
    let mut body = app.get("/api/v3/qualityprofile/schema").await.body;
    body["minUpgradeFormatScore"] = json!(0);
    let r = app.post("/api/v3/qualityprofile", body).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let e = errors(&r);
    assert!(
        e.contains(&("Name".into(), "'Name' must not be empty.".into())),
        "{e:?}"
    );
    assert!(e.contains(&(
        "MinUpgradeFormatScore".into(),
        "'Min Upgrade Format Score' must be greater than or equal to '1'.".into()
    )));
    assert!(e.contains(&(
        "Cutoff".into(),
        "Cutoff must be an allowed quality or group".into()
    )));
    assert!(e.contains(&(
        "Items".into(),
        "Must contain at least one allowed quality".into()
    )));
    assert_eq!(r.body[0]["severity"], "error");

    let mut body = app.get("/api/v3/qualityprofile/1").await.body;
    body["items"].as_array_mut().unwrap().pop();
    let r = app.put("/api/v3/qualityprofile/1", body).await;
    assert!(errors(&r).contains(&("Items".into(), "Must contain all qualities".into())));
}

#[tokio::test]
async fn quality_definitions_list_update_and_limits() {
    let app = App::new().await;
    let r = app.get("/api/v3/qualitydefinition").await;
    let list = r.body.as_array().unwrap();
    assert_eq!(list.len(), 22);
    assert_eq!(list[0]["title"], "Unknown");
    assert_eq!(
        keys(&list[1]),
        [
            "id",
            "maxSize",
            "minSize",
            "preferredSize",
            "quality",
            "title",
            "weight"
        ]
    );
    assert_eq!(list[1]["quality"]["name"], "SDTV");
    assert_eq!(list[1]["minSize"], 2.0);
    let raw_hd = list.iter().find(|d| d["title"] == "Raw-HD").unwrap();
    assert!(raw_hd.get("maxSize").is_none(), "unlimited is omitted");

    let mut def = list[1].clone();
    let id = def["id"].as_i64().unwrap();
    def["minSize"] = json!(5);
    def["preferredSize"] = json!(50);
    def["maxSize"] = json!(60);
    let r = app
        .put(&format!("/api/v3/qualitydefinition/{id}"), def.clone())
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.body);
    assert_eq!(r.body["minSize"], 5.0);

    def["minSize"] = json!(70);
    let r = app
        .put(&format!("/api/v3/qualitydefinition/{id}"), def.clone())
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        errors(&r),
        [
            (
                "MinSize".into(),
                "'Min Size' must be less than or equal to '50'.".into()
            ),
            (
                "PreferredSize".into(),
                "'Preferred Size' must be greater than or equal to '70'.".into()
            )
        ]
    );
    assert_eq!(r.body[0]["errorCode"], "LessThanOrEqualTo");

    let mut all = app.get("/api/v3/qualitydefinition").await.body;
    all[2]["title"] = json!("Web SD");
    let r = app
        .put("/api/v3/qualitydefinition/update", json!([all[2].clone()]))
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body.as_array().unwrap().len(), 22);
    assert_eq!(r.body[2]["title"], "Web SD");

    let r = app.get("/api/v3/qualitydefinition/limits").await;
    assert_eq!(r.body, json!({"min": 0, "max": 1000}));
}

fn release_title_format(name: &str) -> Value {
    json!({
        "name": name,
        "includeCustomFormatWhenRenaming": false,
        "specifications": [{
            "name": "x264",
            "implementation": "ReleaseTitleSpecification",
            "negate": false,
            "required": true,
            "fields": [{"name": "value", "value": "x264"}]
        }]
    })
}

#[tokio::test]
async fn custom_formats_crud_schema_and_bulk() {
    let app = App::new().await;
    let schema = app.get("/api/v3/customformat/schema").await;
    let impls: Vec<&str> = schema
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["implementation"].as_str().unwrap())
        .collect();
    assert!(impls.contains(&"ReleaseTitleSpecification"));
    let title = schema
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["implementation"] == "ReleaseTitleSpecification")
        .unwrap();
    assert_eq!(title["presets"].as_array().unwrap().len(), 6);

    let r = app
        .post("/api/v3/customformat", release_title_format("x264"))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let id = r.body["id"].as_i64().unwrap();
    assert_eq!(r.body["specifications"][0]["fields"][0]["value"], "x264");
    assert_eq!(
        r.body["specifications"][0]["implementationName"],
        "Release Title"
    );

    // Every profile now scores it.
    let p = app.get("/api/v3/qualityprofile/1").await.body;
    assert_eq!(
        p["formatItems"],
        json!([{"format": id, "name": "x264", "score": 0}])
    );

    let dup = app
        .post("/api/v3/customformat", release_title_format("x264"))
        .await;
    assert_eq!(errors(&dup), [("Name".into(), "Must be unique.".into())]);
    let empty = app
        .post(
            "/api/v3/customformat",
            json!({"name": "e", "specifications": []}),
        )
        .await;
    assert_eq!(
        errors(&empty),
        [
            (
                "Specifications".into(),
                "'Specifications' must not be empty.".into()
            ),
            ("".into(), "Must contain at least one Condition".into())
        ]
    );

    let r = app
        .put(
            "/api/v3/customformat/bulk",
            json!({"ids": [id], "includeCustomFormatWhenRenaming": true}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body[0]["includeCustomFormatWhenRenaming"], true);
    let r = app
        .put("/api/v3/customformat/bulk", json!({"ids": []}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Updating a profile without the format is refused.
    let mut p = app.get("/api/v3/qualityprofile/1").await.body;
    p["formatItems"] = json!([]);
    let r = app.put("/api/v3/qualityprofile/1", p).await;
    assert_eq!(r.body[0]["propertyName"], "FormatItems");

    let r = app
        .call(
            Method::DELETE,
            "/api/v3/customformat/bulk",
            Some(json!({"ids": [id]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, json!({}));
    assert_eq!(app.get("/api/v3/customformat").await.body, json!([]));
    assert_eq!(
        app.get("/api/v3/qualityprofile/1").await.body["formatItems"],
        json!([])
    );
}

#[tokio::test]
async fn delay_profiles_crud_reorder_and_rules() {
    let app = App::new().await;
    let list = app.get("/api/v3/delayprofile").await.body;
    assert_eq!(list[0]["id"], 1);
    assert_eq!(list[0]["order"], 2147483647);
    assert_eq!(list[0]["preferredProtocol"], "usenet");

    let tag = app.post("/api/v3/tag", json!({"label": "a"})).await.body["id"].clone();
    let body = json!({"enableUsenet": true, "enableTorrent": false, "preferredProtocol": "usenet",
                      "usenetDelay": 10, "torrentDelay": 0, "tags": [tag]});
    let a = app.post("/api/v3/delayprofile", body.clone()).await;
    assert_eq!(a.status, StatusCode::CREATED, "{}", a.body);
    assert_eq!(a.body["order"], 1);
    let dup = app.post("/api/v3/delayprofile", body).await;
    assert_eq!(
        errors(&dup),
        [(
            "Tags".into(),
            "One or more tags is used in another profile".into()
        )]
    );
    let r = app
        .post(
            "/api/v3/delayprofile",
            json!({"enableUsenet": false, "enableTorrent": false, "usenetDelay": -1, "tags": []}),
        )
        .await;
    assert_eq!(
        errors(&r),
        [
            ("Tags".into(), "'Tags' must not be empty.".into()),
            (
                "UsenetDelay".into(),
                "'Usenet Delay' must be greater than or equal to '0'.".into()
            ),
            (
                "".into(),
                "Either Usenet or Torrent should be enabled".into()
            )
        ]
    );

    let tag2 = app.post("/api/v3/tag", json!({"label": "b"})).await.body["id"].clone();
    let b = app
        .post(
            "/api/v3/delayprofile",
            json!({"enableTorrent": true, "tags": [tag2]}),
        )
        .await;
    let b_id = b.body["id"].as_i64().unwrap();
    let r = app
        .put(&format!("/api/v3/delayprofile/reorder/{b_id}"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let order_of = |v: &Value, id: i64| {
        v.as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["order"]
            .clone()
    };
    assert_eq!(order_of(&r.body, b_id), 1);
    assert_eq!(order_of(&r.body, a.body["id"].as_i64().unwrap()), 2);

    let r = app.delete("/api/v3/delayprofile/1").await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        app.delete(&format!("/api/v3/delayprofile/{b_id}"))
            .await
            .status,
        StatusCode::OK
    );

    // The global profile must keep no tags.
    let mut global = app.get("/api/v3/delayprofile/1").await.body;
    global["tags"] = json!([tag2]);
    let r = app.put("/api/v3/delayprofile/1", global).await;
    assert_eq!(
        errors(&r),
        [("Tags".into(), "Collection Must Be Empty".into())]
    );
}

#[tokio::test]
async fn release_profiles_crud() {
    let app = App::new().await;
    let r = app
        .post(
            "/api/v3/releaseprofile",
            json!({"name": "x", "enabled": true, "required": [], "ignored": []}),
        )
        .await;
    assert_eq!(
        errors(&r),
        [(
            "Required".into(),
            "'Must contain' or 'Must not contain' is required".into()
        )]
    );
    let r = app
        .post(
            "/api/v3/releaseprofile",
            json!({"name": "x", "enabled": true, "indexerId": 5, "required": "a, b"}),
        )
        .await;
    assert_eq!(
        errors(&r),
        [("IndexerId".into(), "Indexer does not exist".into())]
    );
    let r = app
        .post(
            "/api/v3/releaseprofile",
            json!({"name": "x", "enabled": true, "required": ["proper"], "tags": []}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.body["required"], json!(["proper"]));
    assert_eq!(r.body["indexerId"], 0);
    let id = r.body["id"].as_i64().unwrap();
    let r = app
        .put(
            &format!("/api/v3/releaseprofile/{id}"),
            json!({"enabled": false, "ignored": ["cam"]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body["enabled"], false);
    assert_eq!(
        app.delete(&format!("/api/v3/releaseprofile/{id}"))
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn tags_and_details() {
    let app = App::new().await;
    let r = app.post("/api/v3/tag", json!({"label": "HD"})).await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.body, json!({"id": 1, "label": "hd"}));
    // Same label again returns the existing tag.
    assert_eq!(
        app.post("/api/v3/tag", json!({"label": "hd"})).await.body["id"],
        1
    );
    app.post(
        "/api/v3/delayprofile",
        json!({"enableUsenet": true, "tags": [1]}),
    )
    .await;
    let d = app.get("/api/v3/tag/detail").await.body;
    assert_eq!(d[0]["delayProfileIds"], json!([2]));
    assert_eq!(d[0]["seriesIds"], json!([]));
    let d = app.get("/api/v3/tag/detail/1").await.body;
    assert_eq!(d["label"], "hd");

    let r = app.delete("/api/v3/tag/1").await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(
        r.body["message"],
        "Tag with ID 1 'hd' cannot be deleted since it's still in use"
    );
    let r = app.put("/api/v3/tag/1", json!({"label": "UHD"})).await;
    assert_eq!(r.body["label"], "uhd");
    assert_eq!(app.get("/api/v3/tag/5").await.status, StatusCode::NOT_FOUND);
    let r = app.put("/api/v3/tag/0", json!({"label": "x"})).await;
    assert_eq!(
        errors(&r),
        [("Id".into(), "'Id' must be greater than '0'.".into())]
    );
}

#[tokio::test]
async fn config_pages_round_trip() {
    let app = App::new().await;
    let mm = app.get("/api/v3/config/mediamanagement").await.body;
    assert_eq!(mm["id"], 1);
    assert_eq!(mm["downloadPropersAndRepacks"], "preferAndUpgrade");
    assert_eq!(mm["chmodFolder"], "755");
    assert_eq!(mm["recycleBinCleanupDays"], 7);
    assert_eq!(mm["rescanAfterRefresh"], "always");

    let mut body = mm.clone();
    body["downloadPropersAndRepacks"] = json!("doNotPrefer");
    body["minimumFreeSpaceWhenImporting"] = json!(500);
    let r = app
        .put("/api/v3/config/mediamanagement/1", body.clone())
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.body);
    assert_eq!(r.body["downloadPropersAndRepacks"], "doNotPrefer");
    assert_eq!(
        app.get("/api/v3/config/mediamanagement").await.body["minimumFreeSpaceWhenImporting"],
        500
    );
    body["minimumFreeSpaceWhenImporting"] = json!(10);
    body["recycleBinCleanupDays"] = json!(-1);
    let r = app.put("/api/v3/config/mediamanagement/1", body).await;
    assert_eq!(
        errors(&r),
        [
            (
                "RecycleBinCleanupDays".into(),
                "'Recycle Bin Cleanup Days' must be greater than or equal to '0'.".into()
            ),
            (
                "MinimumFreeSpaceWhenImporting".into(),
                "'Minimum Free Space When Importing' must be greater than or equal to '100'."
                    .into()
            )
        ]
    );

    let ix = app.get("/api/v3/config/indexer").await.body;
    assert_eq!(
        ix,
        json!({"id": 1, "minimumAge": 0, "retention": 0, "maximumSize": 0, "rssSyncInterval": 15})
    );
    let r = app
        .put(
            "/api/v3/config/indexer/1",
            json!({"rssSyncInterval": 5, "minimumAge": -1}),
        )
        .await;
    assert_eq!(
        errors(&r),
        [
            (
                "MinimumAge".into(),
                "'Minimum Age' must be greater than or equal to '0'.".into()
            ),
            (
                "RssSyncInterval".into(),
                "Must be between 10 and 120 or 0 to disable".into()
            )
        ]
    );
    let r = app
        .put(
            "/api/v3/config/indexer/1",
            json!({"rssSyncInterval": 60, "retention": 100}),
        )
        .await;
    assert_eq!(r.body["rssSyncInterval"], 60);

    let dc = app.get("/api/v3/config/downloadclient").await.body;
    assert_eq!(
        keys(&dc),
        [
            "autoRedownloadFailed",
            "autoRedownloadFailedFromInteractiveSearch",
            "downloadClientWorkingFolders",
            "enableCompletedDownloadHandling",
            "id"
        ]
    );
    assert_eq!(dc["downloadClientWorkingFolders"], "_UNPACK_|_FAILED_");

    let il = app.get("/api/v3/config/importlist").await.body;
    assert_eq!(
        il,
        json!({"id": 1, "listSyncLevel": "disabled", "listSyncTag": 0})
    );
    let r = app
        .put(
            "/api/v3/config/importlist/1",
            json!({"listSyncLevel": "keepAndTag", "listSyncTag": 0}),
        )
        .await;
    assert_eq!(
        errors(&r),
        [("ListSyncTag".into(), "Tag must be specified".into())]
    );

    let ui = app.get("/api/v3/config/ui").await.body;
    assert_eq!(ui["theme"], "auto");
    assert_eq!(ui["uiLanguage"], 1);
    assert_eq!(ui["shortDateFormat"], "MMM D YYYY");
    let mut body = ui.clone();
    body["theme"] = json!("dark");
    body["firstDayOfWeek"] = json!(1);
    let r = app.put("/api/v3/config/ui/1", body.clone()).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body["theme"], "dark");
    assert_eq!(r.body["firstDayOfWeek"], 1);
    body["uiLanguage"] = json!(0);
    let r = app.put("/api/v3/config/ui/1", body).await;
    assert_eq!(
        errors(&r),
        [(
            "UILanguage".into(),
            "The UI Language value cannot be less than 1".into()
        )]
    );
}

#[tokio::test]
async fn naming_config_and_examples() {
    let app = App::new().await;
    let n = app.get("/api/v3/config/naming").await.body;
    assert_eq!(n["seasonFolderFormat"], "Season {season}");
    assert_eq!(n["colonReplacementFormat"], 4);
    let id = n["id"].as_i64().unwrap();

    let ex = app.get("/api/v3/config/naming/examples").await.body;
    assert!(
        ex["singleEpisodeExample"]
            .as_str()
            .unwrap()
            .contains("S01E01"),
        "{ex}"
    );
    assert_eq!(ex["seriesFolderExample"], "The Series Title's!");

    let mut body = n.clone();
    body["renameEpisodes"] = json!(true);
    body["standardEpisodeFormat"] = json!("{Series Title} {season}");
    let r = app
        .put(&format!("/api/v3/config/naming/{id}"), body.clone())
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        errors(&r),
        [(
            "StandardEpisodeFormat".into(),
            "Must contain season and episode numbers OR Original Title".into()
        )]
    );
    body["standardEpisodeFormat"] = json!("{Series Title} - S{season:00}E{episode:00}");
    let r = app.put(&format!("/api/v3/config/naming/{id}"), body).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.body);
    assert_eq!(r.body["renameEpisodes"], true);

    let ex = app
        .get("/api/v3/config/naming/examples?id=1&renameEpisodes=true&standardEpisodeFormat=%7BSeries%20Title%7D%20S%7Bseason:00%7DE%7Bepisode:00%7D&seriesFolderFormat=&seasonFolderFormat=Season%20%7Bseason%7D&specialsFolderFormat=Specials&dailyEpisodeFormat=x&animeEpisodeFormat=y&multiEpisodeStyle=5&colonReplacementFormat=4")
        .await
        .body;
    assert!(ex.get("seriesFolderExample").is_none());
    assert!(ex.get("dailyEpisodeExample").is_none());
    assert_eq!(ex["seasonFolderExample"], "Season 1");
}

#[tokio::test]
async fn remote_path_mappings_crud() {
    let app = App::new().await;
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().to_string_lossy().to_string();
    let r = app
        .post(
            "/api/v3/remotepathmapping",
            json!({"host": "", "remotePath": "/dl", "localPath": "/does/not/exist"}),
        )
        .await;
    assert_eq!(
        errors(&r),
        [
            ("Host".into(), "'Host' must not be empty.".into()),
            (
                "LocalPath".into(),
                "Path '/does/not/exist' does not exist".into()
            )
        ]
    );
    let r = app
        .post(
            "/api/v3/remotepathmapping",
            json!({"host": "nas", "remotePath": "/dl", "localPath": local}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    assert_eq!(r.body["remotePath"], "/dl/");
    let id = r.body["id"].as_i64().unwrap();
    let r = app
        .put(
            &format!("/api/v3/remotepathmapping/{id}"),
            json!({"host": "nas2", "remotePath": "/dl/", "localPath": format!("{local}/")}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.body);
    assert_eq!(r.body["host"], "nas2");
    assert_eq!(
        app.get("/api/v3/remotepathmapping")
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        app.delete(&format!("/api/v3/remotepathmapping/{id}"))
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn auto_tagging_crud_and_schema() {
    let app = App::new().await;
    let schema = app.get("/api/v3/autotagging/schema").await.body;
    let impls: Vec<&str> = schema
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["implementation"].as_str().unwrap())
        .collect();
    assert_eq!(impls.len(), 9);
    assert_eq!(impls.last(), Some(&"SeriesTypeSpecification"));
    let st = schema.as_array().unwrap().last().unwrap();
    assert_eq!(st["fields"][0]["type"], "select");
    assert_eq!(st["fields"][0]["selectOptions"][2]["name"], "Anime");
    // Field order is 0-based, as a real Sonarr 4.0.20 reports it.
    assert_eq!(st["fields"][0]["order"], 0);
    let year = schema
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["implementation"] == "YearSpecification")
        .unwrap();
    assert_eq!(year["fields"][1]["name"], "max");
    assert_eq!(year["fields"][1]["order"], 1);

    let body = json!({
        "name": "anime", "removeTagsAutomatically": true, "tags": [1],
        "specifications": [{"name": "type", "implementation": "SeriesTypeSpecification",
                            "negate": false, "required": true,
                            "fields": [{"name": "value", "value": 2}]}]
    });
    let r = app.post("/api/v3/autotagging", body.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let id = r.body["id"].as_i64().unwrap();
    assert_eq!(r.body["specifications"][0]["fields"][0]["value"], 2);
    let dup = app.post("/api/v3/autotagging", body).await;
    assert_eq!(errors(&dup), [("Name".into(), "Must be unique.".into())]);
    let bad = app
        .post(
            "/api/v3/autotagging",
            json!({"name": "y", "tags": [1], "specifications": [{"name": "y",
                   "implementation": "YearSpecification", "fields": [{"name": "min", "value": 2000}, {"name": "max", "value": 1990}]}]}),
        )
        .await;
    assert_eq!(
        errors(&bad),
        [(
            "Max".into(),
            "'Max' must be greater than or equal to '2000'.".into()
        )]
    );
    let r = app.get("/api/v3/autotagging").await.body;
    assert_eq!(r[0]["name"], "anime");
    assert_eq!(
        app.delete(&format!("/api/v3/autotagging/{id}"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(app.get("/api/v3/autotagging").await.body, json!([]));
}

#[tokio::test]
async fn import_list_exclusions_crud_paged_bulk() {
    let app = App::new().await;
    for (tvdb, title) in [(1, "b"), (2, "a"), (3, "c")] {
        let r = app
            .post(
                "/api/v3/importlistexclusion",
                json!({"tvdbId": tvdb, "title": title}),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED);
    }
    let dup = app
        .post(
            "/api/v3/importlistexclusion",
            json!({"tvdbId": 1, "title": "again"}),
        )
        .await;
    assert_eq!(
        errors(&dup),
        [(
            "TvdbId".into(),
            "This exclusion has already been added.".into()
        )]
    );
    let r = app
        .get("/api/v3/importlistexclusion/paged?page=1&pageSize=2&sortKey=title&sortDirection=ascending")
        .await
        .body;
    assert_eq!(r["totalRecords"], 3);
    assert_eq!(r["sortKey"], "title");
    assert_eq!(r["records"][0]["title"], "a");
    assert_eq!(r["records"].as_array().unwrap().len(), 2);
    let r = app.get("/api/v3/importlistexclusion/paged").await.body;
    assert_eq!(r["sortDirection"], "descending");
    assert_eq!(r["records"][0]["tvdbId"], 3);

    let r = app
        .call(
            Method::DELETE,
            "/api/v3/importlistexclusion/bulk",
            Some(json!({"ids": [1, 2]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let all = app.get("/api/v3/importlistexclusion").await.body;
    assert_eq!(all, json!([{"id": 3, "tvdbId": 3, "title": "c"}]));
}

#[tokio::test]
async fn custom_filters_crud() {
    let app = App::new().await;
    let body = json!({"type": "series", "label": "Mine",
                      "filters": [{"key": "monitored", "value": true, "type": "equal"}]});
    let r = app.post("/api/v3/customfilter", body).await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.body["filters"][0]["key"], "monitored");
    let id = r.body["id"].as_i64().unwrap();
    let r = app
        .put(
            &format!("/api/v3/customfilter/{id}"),
            json!({"type": "series", "label": "Renamed", "filters": []}),
        )
        .await;
    assert_eq!(r.body["label"], "Renamed");
    assert_eq!(
        app.delete(&format!("/api/v3/customfilter/{id}"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(app.get("/api/v3/customfilter").await.body, json!([]));
}

#[tokio::test]
async fn indexer_flags_list() {
    let app = App::new().await;
    let r = app.get("/api/v3/indexerflag").await.body;
    assert_eq!(
        r[0],
        json!({"id": 1, "name": "Freeleech", "nameLower": "freeleech"})
    );
    assert_eq!(r[7]["name"], "Nuked");
}

/// `[RestPutById]` routes are `{id:int?}`: the UI's settings pages save with
/// `PUT /config/<section>` (no id), taking the id from the body.
#[tokio::test]
async fn put_without_route_id_uses_the_body_id() {
    let app = App::new().await;
    for section in [
        "mediamanagement",
        "naming",
        "ui",
        "indexer",
        "downloadclient",
        "importlist",
    ] {
        let uri = format!("/api/v3/config/{section}");
        let v = app.get(&uri).await.body;
        let r = app.put(&uri, v).await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "PUT {uri}: {}", r.body);
        assert_eq!(r.body["id"], 1, "PUT {uri}");
    }
    let mut ui = app.get("/api/v3/config/ui").await.body;
    ui["firstDayOfWeek"] = json!(1);
    // Case and a trailing slash do not matter, as with ASP.NET routing.
    let r = app.put("/api/v3/Config/UI/", ui).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(app.get("/api/v3/config/ui").await.body["firstDayOfWeek"], 1);

    app.post("/api/v3/tag", json!({"label": "hd"})).await;
    let r = app
        .put("/api/v3/tag", json!({"id": 1, "label": "UHD"}))
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body["label"], "uhd");
    // No id anywhere: upstream's `ValidId` failure.
    let r = app.put("/api/v3/tag", json!({"label": "x"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

/// The UI language setting picks the translation the UI loads, and the
/// English base has the v4 UI's keys.
#[tokio::test]
async fn localization_follows_the_ui_language() {
    let app = App::new().await;
    let r = app.get("/api/v3/localization").await.body;
    for key in [
        "Clone",
        "FormatAgeMinutes",
        "SupportedCustomConditions",
        "Min",
        "Max",
    ] {
        assert!(r["strings"][key].is_string(), "{key} missing from en");
    }
    assert_eq!(r["strings"]["Series"], "Series");
    assert_eq!(
        app.get("/api/v3/localization/language").await.body["identifier"],
        "en"
    );

    let mut ui = app.get("/api/v3/config/ui").await.body;
    ui["uiLanguage"] = json!(4);
    assert_eq!(
        app.put("/api/v3/config/ui", ui).await.status,
        StatusCode::ACCEPTED
    );
    let r = app.get("/api/v3/localization").await.body;
    assert_eq!(r["strings"]["Series"], "Serien");
    assert_eq!(
        app.get("/api/v3/localization/language").await.body["identifier"],
        "de-DE"
    );

    let mut ui = app.get("/api/v3/config/ui").await.body;
    ui["uiLanguage"] = json!(33);
    app.put("/api/v3/config/ui", ui).await;
    assert_eq!(
        app.get("/api/v3/localization/language").await.body["identifier"],
        "pt-BR"
    );
    assert_eq!(
        app.get("/api/v3/localization").await.body["strings"]["Series"],
        "Séries"
    );
}
