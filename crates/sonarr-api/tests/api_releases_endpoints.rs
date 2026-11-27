//! Release endpoints through the full router: interactive search
//! (`GET /release`), grabbing from the cache (`POST /release`), pushed
//! releases (`POST /release/push`) and grabbing pending releases
//! (`POST /queue/grab/{id}`), with Newznab and SABnzbd served by wiremock.

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{TimeDelta, Utc};
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::AppContext;
use sonarr_core::services::activity::queue::QueueService;
use sonarr_core::services::providers::{
    DownloadClientExtra, DownloadClientService, IndexerExtra, IndexerService, ProviderDefinition,
};
use sonarr_core::services::releases::handlers::rss_sync;
use sonarr_core::services::releases::Progress;
use sonarr_core::services::settings::DelayProfileService;
use sonarr_db::repositories::media::{
    EpisodeRepository, EpisodeRow, PendingReleaseRepository, SeriesRepository, SeriesRow,
};
use sonarr_db::{Database, DbKind};
use tower::ServiceExt;
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";

const NZB: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
  <file poster="poster" date="1300000000" subject="a.rar yEnc (1/1)">
    <groups><group>alt.binaries.teevee</group></groups>
    <segments><segment bytes="100" number="1">part1@example</segment></segments>
  </file>
</nzb>"#;

fn caps() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../sonarr-indexers/tests/fixtures/newznab/newznab_caps.xml"
    ))
    .unwrap()
}

fn feed(base: &str) -> String {
    let date = (Utc::now() - TimeDelta::minutes(5)).to_rfc2822();
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
<channel><title>Mock</title><newznab:response offset="0" total="2" />"#,
    );
    for (title, guid) in [
        ("Series.Title.S01E01.720p.HDTV.x264-GRP", "aaa111"),
        ("Series.Title.S01E02.720p.HDTV.x264-GRP", "bbb222"),
    ] {
        out.push_str(&format!(
            r#"<item><title>{title}</title><guid isPermaLink="true">{base}/details/{guid}</guid>
<link>{base}/getnzb/{guid}.nzb</link><pubDate>{date}</pubDate>
<enclosure url="{base}/getnzb/{guid}.nzb" length="1183105773" type="application/x-nzb" />
<newznab:attr name="category" value="5040" /><newznab:attr name="size" value="1183105773" /></item>"#
        ));
    }
    out.push_str("</channel></rss>");
    out
}

struct Harness {
    ctx: AppContext,
    _dir: tempfile::TempDir,
    indexer: MockServer,
    sab: MockServer,
    episodes: Vec<i32>,
}

impl Harness {
    async fn new() -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ctx = AppContext::new(db, None, dir.path(), reqwest::Client::new());
        sonarr_core::services::settings::on_startup(&ctx)
            .await
            .unwrap();

        let pool = ctx.main_db().pool();
        let series_id = SeriesRepository::new(pool)
            .insert(&SeriesRow {
                tvdb_id: 1234,
                title: "Series Title".into(),
                clean_title: "seriestitle".into(),
                sort_title: Some("series title".into()),
                title_slug: Some("series-title".into()),
                path: dir.path().join("Series Title").display().to_string(),
                images: json!([]),
                monitored: true,
                runtime: 45,
                seasons: Some(json!([{"seasonNumber": 1, "monitored": true, "images": []}])),
                quality_profile_id: 1,
                year: 2020,
                original_language: 1,
                added: Utc::now(),
                ..Default::default()
            })
            .await
            .unwrap();
        let aired = Utc::now() - TimeDelta::days(1);
        let mut episodes = Vec::new();
        for n in 1..=2 {
            episodes.push(
                EpisodeRepository::new(pool)
                    .insert(&EpisodeRow {
                        series_id,
                        season_number: 1,
                        episode_number: n,
                        title: Some(format!("Episode {n}")),
                        monitored: true,
                        air_date_utc: Some(aired),
                        air_date: Some(aired.format("%Y-%m-%d").to_string()),
                        runtime: 45,
                        ..Default::default()
                    })
                    .await
                    .unwrap(),
            );
        }

        let indexer = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", "caps"))
            .respond_with(ResponseTemplate::new(200).set_body_string(caps()))
            .mount(&indexer)
            .await;
        Mock::given(method("GET"))
            .and(path("/api"))
            .and(query_param("t", "tvsearch"))
            .respond_with(ResponseTemplate::new(200).set_body_string(feed(&indexer.uri())))
            .mount(&indexer)
            .await;
        Mock::given(method("GET"))
            .and(path_regex("^/getnzb/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_string(NZB))
            .mount(&indexer)
            .await;

        let sab = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api"))
            .and(query_param("mode", "addfile"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"status": true, "nzo_ids": ["SABnzbd_nzo_1"]})),
            )
            .mount(&sab)
            .await;

        let indexers = IndexerService::new(&ctx);
        indexers
            .create(ProviderDefinition {
                name: "Mock Newznab".into(),
                implementation: "Newznab".into(),
                config_contract: "NewznabSettings".into(),
                settings: json!({
                    "baseUrl": indexer.uri(),
                    "apiPath": "/api",
                    "apiKey": "secret-key",
                    "categories": [5030, 5040],
                }),
                extra: IndexerExtra {
                    enable_rss: true,
                    enable_automatic_search: true,
                    enable_interactive_search: true,
                    ..Default::default()
                },
                ..Default::default()
            })
            .await
            .unwrap();
        for d in indexers.all().await.unwrap() {
            indexers
                .instance(&d)
                .await
                .unwrap()
                .set_rate_limit(Duration::ZERO);
        }
        DownloadClientService::new(&ctx)
            .create(ProviderDefinition {
                name: "My SAB".into(),
                implementation: "Sabnzbd".into(),
                config_contract: "SabnzbdSettings".into(),
                settings: json!({
                    "host": "127.0.0.1",
                    "port": sab.address().port(),
                    "apiKey": "sab-key",
                    "tvCategory": "tv",
                }),
                extra: DownloadClientExtra {
                    enable: true,
                    priority: 1,
                    ..Default::default()
                },
                ..Default::default()
            })
            .await
            .unwrap();

        Self {
            ctx,
            _dir: dir,
            indexer,
            sab,
            episodes,
        }
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let config = ApiConfig {
            api_key: KEY.into(),
            ..Default::default()
        };
        let app = sonarr_api::router(AppState::new(config).with_core(self.ctx.clone()));
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("X-Api-Key", KEY);
        let body = match body {
            Some(v) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let res = app.oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    async fn sab_adds(&self) -> usize {
        self.sab
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|r| {
                r.url
                    .query_pairs()
                    .any(|(k, v)| k == "mode" && v == "addfile")
            })
            .count()
    }
}

#[tokio::test]
async fn interactive_search_lists_decisions_and_post_grabs_from_the_cache() {
    let h = Harness::new().await;

    let (status, body) = h
        .send(
            Method::GET,
            &format!("/api/v3/release?episodeId={}", h.episodes[0]),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let releases = body.as_array().unwrap();
    assert_eq!(releases.len(), 2);

    let approved = &releases[0];
    assert_eq!(approved["title"], "Series.Title.S01E01.720p.HDTV.x264-GRP");
    assert_eq!(approved["approved"], true);
    assert_eq!(approved["rejected"], false);
    assert_eq!(approved["temporarilyRejected"], false);
    assert_eq!(approved["downloadAllowed"], true);
    assert_eq!(approved["episodeRequested"], true);
    assert_eq!(approved["releaseWeight"], 0);
    assert_eq!(approved["indexer"], "Mock Newznab");
    assert_eq!(approved["releaseGroup"], "GRP");
    assert_eq!(approved["protocol"], "usenet");
    assert_eq!(approved["size"], 1_183_105_773_i64);
    assert_eq!(approved["quality"]["quality"]["name"], "HDTV-720p");
    assert_eq!(approved["languages"][0]["name"], "English");
    assert_eq!(approved["mappedEpisodeNumbers"], json!([1]));
    assert_eq!(approved["mappedSeasonNumber"], 1);
    assert_eq!(approved["seasonNumber"], 1);
    assert_eq!(approved["rejections"], json!([]));
    assert_eq!(approved["customFormats"], json!([]));
    assert_eq!(approved["customFormatScore"], 0);
    assert!(approved["ageMinutes"].as_f64().unwrap() >= 4.0);
    assert!(approved["qualityWeight"].as_i64().unwrap() > 0);
    assert!(approved["guid"]
        .as_str()
        .unwrap()
        .ends_with("/details/aaa111"));

    let rejected = &releases[1];
    assert_eq!(rejected["title"], "Series.Title.S01E02.720p.HDTV.x264-GRP");
    assert_eq!(rejected["approved"], false);
    assert_eq!(rejected["rejected"], true);
    assert_eq!(rejected["releaseWeight"], 1);
    assert!(!rejected["rejections"].as_array().unwrap().is_empty());

    // Grab the approved release from the cache.
    let (status, body) = h
        .send(Method::POST, "/api/v3/release", Some(approved.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["guid"], approved["guid"]);
    assert_eq!(h.sab_adds().await, 1);

    // Unknown releases are not in the cache.
    let (status, body) = h
        .send(
            Method::POST,
            "/api/v3/release",
            Some(json!({"guid": "nope", "indexerId": 1})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        body["message"],
        "Couldn't find requested release in cache, try searching again"
    );

    // Validation.
    let (status, body) = h
        .send(Method::POST, "/api/v3/release", Some(json!({"guid": ""})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let props: Vec<&str> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["propertyName"].as_str().unwrap())
        .collect();
    assert_eq!(props, vec!["IndexerId", "Guid"]);

    // The indexer was searched for the episode.
    let searched = h
        .indexer
        .received_requests()
        .await
        .unwrap()
        .iter()
        .any(|r| r.url.query_pairs().any(|(k, v)| k == "ep" && v == "1"));
    assert!(searched);
}

#[tokio::test]
async fn season_search_and_rss_listing() {
    let h = Harness::new().await;
    let (status, body) = h
        .send(
            Method::GET,
            "/api/v3/release?seriesId=1&seasonNumber=1",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let releases = body.as_array().unwrap();
    assert_eq!(releases.len(), 2);
    assert!(releases.iter().all(|r| r["approved"] == true));

    let (status, body) = h.send(Method::GET, "/api/v3/release", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 2);
    // Listing never grabs.
    assert_eq!(h.sab_adds().await, 0);

    let (status, _) = h
        .send(Method::GET, "/api/v3/release?episodeId=999", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pushed_releases_are_decided_and_grabbed() {
    let h = Harness::new().await;
    let release = json!({
        "title": "Series.Title.S01E02.720p.HDTV.x264-GRP",
        "downloadUrl": format!("{}/getnzb/pushed.nzb", h.indexer.uri()),
        "protocol": "usenet",
        "publishDate": Utc::now().to_rfc3339(),
        "indexer": "Mock Newznab",
    });
    let (status, body) = h
        .send(Method::POST, "/api/v3/release/push", Some(release))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = body.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["approved"], true);
    assert_eq!(list[0]["indexerId"], 1);
    assert!(list[0]["guid"].as_str().unwrap().starts_with("PUSH-"));
    assert_eq!(h.sab_adds().await, 1);

    let (status, body) = h
        .send(
            Method::POST,
            "/api/v3/release/push",
            Some(json!({"title": "", "protocol": "unknown"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body[0]["propertyName"], "Title");

    let (status, body) = h
        .send(
            Method::POST,
            "/api/v3/release/push",
            Some(json!({
                "title": "Unknown.Show.S01E01.720p.HDTV.x264-GRP",
                "downloadUrl": "http://example.invalid/x.nzb",
                "protocol": "usenet",
                "publishDate": Utc::now().to_rfc3339(),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body[0]["rejected"], true);
    assert_eq!(body[0]["rejections"], json!(["Unknown Series"]));
    assert_eq!(h.sab_adds().await, 1);
}

#[tokio::test]
async fn pending_releases_can_be_grabbed_from_the_queue() {
    let h = Harness::new().await;
    let delays = DelayProfileService::new(&h.ctx);
    let mut profile = delays.all().await.unwrap().remove(0);
    profile.usenet_delay = 120;
    delays.update(&profile).await.unwrap();

    let processed = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert_eq!(processed.pending.len(), 2);
    let queue = QueueService::new(&h.ctx).pending_queue().await.unwrap();
    assert_eq!(queue.len(), 2);

    let (status, body) = h
        .send(
            Method::GET,
            "/api/v3/queue?includeUnknownSeriesItems=true",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["totalRecords"], 2);

    let (status, body) = h
        .send(
            Method::POST,
            &format!("/api/v3/queue/grab/{}", queue[0].id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(h.sab_adds().await, 1);
    let left = PendingReleaseRepository::new(h.ctx.main_db().pool())
        .all()
        .await
        .unwrap();
    assert_eq!(left.len(), 1);

    let remaining = QueueService::new(&h.ctx).pending_queue().await.unwrap();
    let (status, _) = h
        .send(
            Method::POST,
            "/api/v3/queue/grab/bulk",
            Some(json!({"ids": [remaining[0].id]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h.sab_adds().await, 2);

    let (status, _) = h.send(Method::POST, "/api/v3/queue/grab/12345", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
