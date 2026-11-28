//! Episode, episode file, calendar, feed and wanted endpoints through the
//! whole router.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use chrono::{Duration, TimeZone, Utc};
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::{AppContext, ResourceAction};
use sonarr_core::ids::{EpisodeFileId, SeriesId};
use sonarr_core::models::{Episode, EpisodeFile, Language, MediaCover, MediaCoverType, Quality};
use sonarr_core::services::episodes::{EpisodeFileService, EpisodeService};
use sonarr_core::QualityModel;
use sonarr_db::repositories::media::{SeriesRepository, SeriesRow};
use sonarr_db::repositories::profiles::{
    CustomFormatRepository, CustomFormatRow, ProfileFormatItemRow, QualityProfileRepository,
    QualityProfileRow, RootFolderRepository, RootFolderRow, SpecificationRow, TagRepository,
    TagRow,
};
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;

const KEY: &str = "0123456789abcdef0123456789abcdef";

struct Fixture {
    ctx: AppContext,
    app: Router,
    series: SeriesId,
    episodes: Vec<Episode>,
    file: EpisodeFile,
}

async fn fixture_with_path(series_path: &str, root: Option<&str>) -> Fixture {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let ctx = AppContext::new(db, None, "/config", reqwest::Client::new());
    let pool = ctx.main_db().pool();

    if let Some(root) = root {
        RootFolderRepository::new(pool)
            .insert(RootFolderRow {
                id: 0,
                path: root.into(),
            })
            .await
            .unwrap();
    }
    let tag = TagRepository::new(pool)
        .insert(TagRow {
            id: 0,
            label: "anime".into(),
        })
        .await
        .unwrap();
    let format = CustomFormatRepository::new(pool)
        .insert(CustomFormatRow {
            id: 0,
            name: "x264".into(),
            include_custom_format_when_renaming: false,
            specifications: vec![SpecificationRow {
                type_name: "ReleaseTitleSpecification".into(),
                body: json!({"name": "x264", "value": "x264", "negate": false, "required": true}),
            }],
        })
        .await
        .unwrap();
    let profile = QualityProfileRepository::new(pool)
        .insert(QualityProfileRow {
            id: 0,
            name: "HD".into(),
            upgrade_allowed: true,
            cutoff: Quality::HDTV_720P.id,
            format_items: vec![ProfileFormatItemRow {
                format: format.id,
                score: 25,
            }],
            items: vec![
                json!({"quality": 1, "items": [], "allowed": true}),
                json!({"quality": 4, "items": [], "allowed": true}),
                json!({"quality": 7, "items": [], "allowed": true}),
            ],
            ..Default::default()
        })
        .await
        .unwrap();
    let series = SeriesId::new(
        SeriesRepository::new(pool)
            .insert(&SeriesRow {
                title: "The Show".into(),
                clean_title: "theshow".into(),
                sort_title: Some("show".into()),
                title_slug: Some("the-show".into()),
                path: series_path.into(),
                monitored: true,
                runtime: 45,
                network: Some("HBO".into()),
                quality_profile_id: profile.id,
                tags: sonarr_db::encoding::Json([tag.id].into_iter().collect()),
                images: json!([]),
                added: Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
                ..Default::default()
            })
            .await
            .unwrap(),
    );

    let soon = Utc::now() + Duration::days(1);
    let past = Utc.with_ymd_and_hms(2024, 1, 1, 21, 0, 0).unwrap();
    let ep = |season: i32, number: i32, title: &str, air: chrono::DateTime<Utc>| Episode {
        series_id: series,
        tvdb_id: 1000 + number,
        season_number: season,
        episode_number: number,
        title: title.into(),
        overview: Some(format!("About {title}")),
        monitored: true,
        air_date: Some(air.format("%Y-%m-%d").to_string()),
        air_date_utc: Some(air),
        runtime: 45,
        images: vec![MediaCover {
            cover_type: MediaCoverType::Screenshot,
            url: None,
            remote_url: Some(format!("https://img/{number}.jpg")),
        }],
        ..Default::default()
    };
    let service = EpisodeService::new(&ctx);
    let mut episodes = service
        .insert_many(&[
            ep(1, 1, "Pilot", past),
            ep(1, 2, "Second", past + Duration::days(7)),
            ep(1, 3, "Upcoming", soon),
        ])
        .await
        .unwrap();

    let file = EpisodeFileService::new(&ctx)
        .add(&EpisodeFile {
            series_id: series,
            season_number: 1,
            relative_path: "Season 1/The.Show.S01E01.mkv".into(),
            size: 123_456,
            date_added: Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap(),
            scene_name: Some("The.Show.S01E01.720p.HDTV.x264-GRP".into()),
            release_group: Some("GRP".into()),
            quality: QualityModel::from(Quality::SDTV),
            languages: vec![Language::ENGLISH],
            ..Default::default()
        })
        .await
        .unwrap();
    episodes[0].episode_file_id = file.id;
    service
        .update_many(std::slice::from_ref(&episodes[0]))
        .await
        .unwrap();

    let state = AppState::new(ApiConfig {
        api_key: KEY.into(),
        ..Default::default()
    })
    .with_core(ctx.clone());
    Fixture {
        app: sonarr_api::router(state),
        ctx,
        series,
        episodes,
        file,
    }
}

async fn fixture() -> Fixture {
    fixture_with_path("/tv/The Show", None).await
}

struct Reply {
    status: StatusCode,
    content_type: Option<String>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&self.body)))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

async fn call(app: &Router, method: Method, uri: &str, body: Option<Value>, auth: bool) -> Reply {
    let mut req = Request::builder().method(method).uri(uri);
    if auth {
        req = req.header("X-Api-Key", KEY);
    }
    let req = match body {
        Some(b) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        content_type,
        body,
    }
}

async fn get(app: &Router, uri: &str) -> Reply {
    call(app, Method::GET, uri, None, true).await
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

#[tokio::test]
async fn episode_list_requires_auth_and_a_filter() {
    let f = fixture().await;
    let r = call(
        &f.app,
        Method::GET,
        "/api/v3/episode?seriesId=1",
        None,
        false,
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    let r = get(&f.app, "/api/v3/episode").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        r.json()["message"],
        "BadRequest: seriesId or episodeIds must be provided"
    );
}

#[tokio::test]
async fn episode_list_fields_match_openapi() {
    let f = fixture().await;
    let r = get(&f.app, &format!("/api/v3/episode?seriesId={}", f.series)).await;
    assert_eq!(r.status, StatusCode::OK);
    let list = r.json();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 3);
    let pilot = list.iter().find(|e| e["title"] == "Pilot").unwrap();
    assert_eq!(
        keys(pilot),
        [
            "airDate",
            "airDateUtc",
            "episodeFileId",
            "episodeNumber",
            "hasFile",
            "id",
            "monitored",
            "overview",
            "runtime",
            "seasonNumber",
            "seriesId",
            "title",
            "tvdbId",
            "unverifiedSceneNumbering",
        ]
    );
    assert_eq!(pilot["hasFile"], true);
    assert_eq!(pilot["airDateUtc"], "2024-01-01T21:00:00Z");
    assert_eq!(pilot["episodeFileId"], f.file.id.get());

    // Season and id filters, and episodes by file.
    let season = get(
        &f.app,
        &format!("/api/v3/episode?seriesId={}&seasonNumber=2", f.series),
    )
    .await
    .json();
    assert_eq!(season.as_array().unwrap().len(), 0);
    let ids = format!(
        "/api/v3/episode?episodeIds={}&episodeIds={}",
        f.episodes[0].id, f.episodes[1].id
    );
    assert_eq!(get(&f.app, &ids).await.json().as_array().unwrap().len(), 2);
    let by_file = get(
        &f.app,
        &format!("/api/v3/episode?episodeFileId={}", f.file.id),
    )
    .await
    .json();
    assert_eq!(by_file[0]["title"], "Pilot");
}

#[tokio::test]
async fn episode_includes_series_file_and_images() {
    let f = fixture().await;
    let r = get(
        &f.app,
        &format!(
            "/api/v3/episode?seriesId={}&includeSeries=true&includeEpisodeFile=true&includeImages=true",
            f.series
        ),
    )
    .await;
    let list = r.json();
    let pilot = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["title"] == "Pilot")
        .unwrap()
        .clone();
    assert_eq!(pilot["series"]["title"], "The Show");
    assert_eq!(pilot["series"]["network"], "HBO");
    assert_eq!(pilot["images"][0]["coverType"], "screenshot");
    assert_eq!(pilot["images"][0]["remoteUrl"], "https://img/1.jpg");
    let file = &pilot["episodeFile"];
    assert_eq!(file["path"], "/tv/The Show/Season 1/The.Show.S01E01.mkv");
    assert_eq!(file["quality"]["quality"]["name"], "SDTV");
    assert_eq!(file["qualityCutoffNotMet"], true);
    assert_eq!(file["customFormats"][0]["name"], "x264");
    assert_eq!(file["customFormatScore"], 25);
    assert_eq!(file["languages"][0]["name"], "English");
    assert_eq!(file["releaseType"], "unknown");
    let second = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["title"] == "Second")
        .unwrap();
    assert!(second.get("episodeFile").is_none());
}

#[tokio::test]
async fn episode_by_id_and_monitoring() {
    let f = fixture().await;
    let id = f.episodes[1].id;
    let r = get(&f.app, &format!("/api/v3/episode/{id}")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["series"]["title"], "The Show");

    let r = get(&f.app, "/api/v3/episode/9999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let mut events = f.ctx.events().subscribe();
    let r = call(
        &f.app,
        Method::PUT,
        &format!("/api/v3/episode/{id}"),
        Some(json!({"monitored": false})),
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.json()["monitored"], false);
    assert!(r.json().get("series").is_none());
    let event = events.try_recv().unwrap();
    assert_eq!(event.name, "episode");
    assert_eq!(event.action, ResourceAction::Updated);
    assert_eq!(event.resource.unwrap()["monitored"], false);

    let r = call(
        &f.app,
        Method::PUT,
        "/api/v3/episode/monitor?includeImages=true",
        Some(json!({"episodeIds": [f.episodes[0].id.get(), f.episodes[2].id.get()], "monitored": false})),
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let list = r.json();
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert!(list
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["monitored"] == false && e["images"].is_array()));
}

#[tokio::test]
async fn episode_file_queries() {
    let f = fixture().await;
    let r = get(&f.app, "/api/v3/episodefile").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // The frontend uses camel case; API paths are case-insensitive.
    let r = get(
        &f.app,
        &format!("/api/v3/episodeFile?seriesId={}", f.series),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let file = r.json()[0].clone();
    assert_eq!(
        keys(&file),
        [
            "customFormatScore",
            "customFormats",
            "dateAdded",
            "id",
            "indexerFlags",
            "languages",
            "path",
            "quality",
            "qualityCutoffNotMet",
            "relativePath",
            "releaseGroup",
            "releaseType",
            "sceneName",
            "seasonNumber",
            "seriesId",
            "size",
        ]
    );
    assert_eq!(file["dateAdded"], "2024-01-02T00:00:00Z");

    let by_ids = get(
        &f.app,
        &format!("/api/v3/episodefile?episodeFileIds={}", f.file.id),
    )
    .await
    .json();
    assert_eq!(by_ids[0]["id"], f.file.id.get());
    let one = get(&f.app, &format!("/api/v3/episodefile/{}", f.file.id)).await;
    assert_eq!(one.json()["releaseGroup"], "GRP");
    assert_eq!(
        get(&f.app, "/api/v3/episodefile?seriesId=99").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn episode_file_edits() {
    let f = fixture().await;
    let id = f.file.id.get();
    let quality = json!({"quality": {"id": 7, "name": "Bluray-1080p"}, "revision": {"version": 2, "real": 0, "isRepack": false}});
    let r = call(
        &f.app,
        Method::PUT,
        &format!("/api/v3/episodefile/{id}"),
        Some(json!({"id": id, "quality": quality, "sceneName": "not a scene name", "releaseGroup": "NEW"})),
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text());
    let body = r.json();
    assert_eq!(body["quality"]["quality"]["id"], 7);
    assert_eq!(body["quality"]["revision"]["version"], 2);
    assert_eq!(body["qualityCutoffNotMet"], false);
    assert_eq!(body["releaseGroup"], "NEW");
    assert_eq!(body["sceneName"], "The.Show.S01E01.720p.HDTV.x264-GRP");

    let r = call(
        &f.app,
        Method::PUT,
        "/api/v3/episodefile/bulk",
        Some(json!([{"id": id, "languages": [{"id": 2, "name": "French"}, {"id": -2, "name": "Original"}], "releaseType": "singleEpisode", "indexerFlags": 8}])),
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text());
    let body = r.json();
    assert_eq!(body[0]["languages"], json!([{"id": 2, "name": "French"}]));
    assert_eq!(body[0]["releaseType"], "singleEpisode");
    assert_eq!(body[0]["indexerFlags"], 8);
    // Unchanged properties survive a partial bulk edit.
    assert_eq!(body[0]["releaseGroup"], "NEW");

    let r = call(
        &f.app,
        Method::PUT,
        "/api/v3/episodefile/bulk",
        Some(json!([{"id": id, "releaseGroup": "OTHER"}])),
        true,
    )
    .await;
    assert_eq!(r.json()[0]["releaseType"], "singleEpisode");

    let r = call(
        &f.app,
        Method::PUT,
        "/api/v3/episodefile/editor",
        Some(json!({"episodeFileIds": [id], "languages": [{"id": 1, "name": "English"}], "releaseGroup": "ED"})),
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.json()[0]["languages"][0]["id"], 1);
    assert_eq!(r.json()[0]["releaseGroup"], "ED");
}

#[tokio::test]
async fn episode_file_delete_removes_file_and_detaches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tv");
    let series_path = root.join("The Show");
    std::fs::create_dir_all(series_path.join("Season 1")).unwrap();
    let on_disk = series_path.join("Season 1/The.Show.S01E01.mkv");
    std::fs::write(&on_disk, b"x").unwrap();
    let f = fixture_with_path(
        &series_path.to_string_lossy(),
        Some(&root.to_string_lossy()),
    )
    .await;

    let mut events = f.ctx.events().subscribe();
    let r = call(
        &f.app,
        Method::DELETE,
        &format!("/api/v3/episodefile/{}", f.file.id),
        None,
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(!on_disk.exists());
    // The episode is detached before the file is announced as deleted, as
    // upstream; the UI would otherwise refetch the deleted file.
    let updated = events.try_recv().unwrap();
    assert_eq!(updated.name, "episode");
    let updated = updated.resource.unwrap();
    assert_eq!(updated["hasFile"], false);
    assert_eq!(updated["episodeFileId"], 0);
    let series = events.try_recv().unwrap();
    assert_eq!(series.name, "series", "statistics changed");
    let deleted = events.try_recv().unwrap();
    assert_eq!(
        (deleted.name.as_str(), deleted.action),
        ("episodefile", ResourceAction::Deleted)
    );
    assert_eq!(deleted.resource.unwrap(), json!({"id": f.file.id.get()}));

    let pilot = get(&f.app, &format!("/api/v3/episode/{}", f.episodes[0].id))
        .await
        .json();
    assert_eq!(pilot["hasFile"], false);
    assert_eq!(pilot["episodeFileId"], 0);

    let r = call(
        &f.app,
        Method::DELETE,
        &format!("/api/v3/episodefile/{}", f.file.id),
        None,
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.json()["message"], "Episode file not found");
}

#[tokio::test]
async fn episode_file_delete_conflicts_without_root_folder_and_bulk_delete() {
    let f = fixture().await;
    let r = call(
        &f.app,
        Method::DELETE,
        &format!("/api/v3/episodefile/{}", f.file.id),
        None,
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(
        r.json()["message"],
        "Series' root folder (/tv) doesn't exist."
    );

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tv");
    let series_path = root.join("The Show");
    std::fs::create_dir_all(&series_path).unwrap();
    let f = fixture_with_path(
        &series_path.to_string_lossy(),
        Some(&root.to_string_lossy()),
    )
    .await;
    let r = call(
        &f.app,
        Method::DELETE,
        "/api/v3/episodefile/bulk",
        Some(json!({"episodeFileIds": [f.file.id.get()]})),
        true,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.json(), json!({}));
    assert!(EpisodeFileService::new(&f.ctx)
        .find(EpisodeFileId::new(f.file.id.get()))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn calendar_range_includes_and_tags() {
    let f = fixture().await;
    let r = get(
        &f.app,
        "/api/v3/calendar?start=2023-12-31T00:00:00.000Z&end=2024-01-10T00:00:00.000Z&includeSeries=true&includeEpisodeFile=true&includeEpisodeImages=true",
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let list = r.json();
    let titles: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["title"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(titles, ["Pilot", "Second"]);
    assert_eq!(list[0]["series"]["title"], "The Show");
    assert_eq!(list[0]["episodeFile"]["id"], f.file.id.get());
    assert!(list[0]["images"].is_array());

    let tagged = get(
        &f.app,
        "/api/v3/calendar?start=2023-12-31&end=2024-01-10&tags=1",
    )
    .await
    .json();
    assert_eq!(tagged.as_array().unwrap().len(), 2);

    // Default range: today to two days from now.
    let upcoming = get(&f.app, "/api/v3/calendar").await.json();
    assert_eq!(upcoming[0]["title"], "Upcoming");

    let one = get(&f.app, &format!("/api/v3/calendar/{}", f.episodes[0].id))
        .await
        .json();
    assert_eq!(one["series"]["title"], "The Show");
    assert_eq!(
        get(&f.app, "/api/v3/calendar?start=notadate").await.status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn ical_feed() {
    let f = fixture().await;
    let r = call(
        &f.app,
        Method::GET,
        "/feed/v3/calendar/Sonarr.ics",
        None,
        false,
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    let r = call(
        &f.app,
        Method::GET,
        &format!("/feed/v3/calendar/Sonarr.ics?apikey={KEY}&tags=anime"),
        None,
        false,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r
        .content_type
        .as_deref()
        .unwrap_or_default()
        .starts_with("text/calendar"));
    let text = r.text();
    assert!(text.starts_with("BEGIN:VCALENDAR\r\n"));
    assert!(text.contains("X-WR-CALNAME:Sonarr TV Schedule\r\n"));
    assert!(text.contains("SUMMARY:The Show - 1x03 - Upcoming\r\n"));
    assert!(text.contains(&format!("UID:NzbDrone_episode_{}\r\n", f.episodes[2].id)));
    assert!(text.contains("STATUS:TENTATIVE\r\n"));
    assert!(text.contains("CATEGORIES:HBO\r\n"));
    assert!(!text.contains("Pilot"), "outside the default window");

    let all_day = call(
        &f.app,
        Method::GET,
        "/feed/v3/calendar/sonarr.ics?asAllDay=true&premieresOnly=true&pastDays=10000",
        None,
        false,
    )
    .await;
    assert_eq!(all_day.status, StatusCode::UNAUTHORIZED);
    let all_day = call(
        &f.app,
        Method::GET,
        &format!("/feed/v3/calendar/sonarr.ics?apikey={KEY}&asAllDay=true&premieresOnly=true&pastDays=10000"),
        None,
        false,
    )
    .await
    .text();
    assert!(all_day.contains("SUMMARY:The Show - 1x01 - Pilot"));
    assert!(all_day.contains("DTSTART;VALUE=DATE:"));
    assert!(!all_day.contains("Upcoming"));
}

#[tokio::test]
async fn wanted_missing_and_cutoff() {
    let f = fixture().await;
    let r = get(&f.app, "/api/v3/wanted/missing?includeSeries=true").await;
    assert_eq!(r.status, StatusCode::OK);
    let page = r.json();
    assert_eq!(
        keys(&page),
        [
            "page",
            "pageSize",
            "records",
            "sortDirection",
            "sortKey",
            "totalRecords"
        ]
    );
    assert_eq!(page["sortKey"], "episodes.airDateUtc");
    // Upstream's `PagingResource` defaults an absent direction to descending.
    assert_eq!(page["sortDirection"], "descending");
    assert_eq!(page["totalRecords"], 1);
    assert_eq!(page["records"][0]["title"], "Second");
    assert_eq!(page["records"][0]["series"]["title"], "The Show");

    let r = get(
        &f.app,
        "/api/v3/wanted/missing?monitored=false&sortKey=series.sortTitle&sortDirection=descending",
    )
    .await
    .json();
    assert_eq!(r["totalRecords"], 0);
    assert_eq!(r["sortKey"], "series.sortTitle");

    let r = get(&f.app, "/api/v3/wanted/cutoff?includeEpisodeFile=true").await;
    let page = r.json();
    assert_eq!(page["totalRecords"], 1);
    assert_eq!(page["records"][0]["title"], "Pilot");
    assert_eq!(
        page["records"][0]["episodeFile"]["qualityCutoffNotMet"],
        true
    );

    let one = get(
        &f.app,
        &format!("/api/v3/wanted/missing/{}", f.episodes[1].id),
    )
    .await;
    assert_eq!(one.json()["series"]["title"], "The Show");
    let one = get(
        &f.app,
        &format!("/api/v3/wanted/cutoff/{}", f.episodes[0].id),
    )
    .await;
    assert_eq!(one.json()["episodeFile"]["id"], f.file.id.get());
}
