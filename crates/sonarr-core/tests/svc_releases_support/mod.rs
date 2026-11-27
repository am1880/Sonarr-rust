//! Shared fixtures of the release service tests: an in-memory database
//! with a series, and wiremock Newznab / SABnzbd servers.
#![allow(dead_code)]

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::json;
use sonarr_core::app::AppContext;
use sonarr_core::services::providers::{
    DownloadClientExtra, DownloadClientService, IndexerExtra, IndexerService, ProviderDefinition,
};
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow, SeriesRepository, SeriesRow};
use sonarr_db::{Database, DbKind};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

pub const NZB: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
  <file poster="poster" date="1300000000" subject="Series.Title.S01E01 &quot;a.rar&quot; yEnc (1/1)">
    <groups><group>alt.binaries.teevee</group></groups>
    <segments><segment bytes="100" number="1">part1@example</segment></segments>
  </file>
</nzb>"#;

pub fn caps() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../sonarr-indexers/tests/fixtures/newznab/newznab_caps.xml"
    ))
    .unwrap()
}

pub struct Item {
    pub title: &'static str,
    pub guid: &'static str,
    pub published: DateTime<Utc>,
}

pub fn feed(base: &str, items: &[Item]) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
<channel><title>Mock</title><description>Mock feed</description><link>http://mock/</link>
<newznab:response offset="0" total="2" />"#,
    );
    for i in items {
        out.push_str(&format!(
            r#"<item><title>{title}</title><guid isPermaLink="true">{base}/details/{guid}</guid>
<link>{base}/getnzb/{guid}.nzb</link><comments>{base}/details/{guid}#comments</comments>
<pubDate>{date}</pubDate><category>TV &gt; HD</category><description>{title}</description>
<enclosure url="{base}/getnzb/{guid}.nzb" length="1183105773" type="application/x-nzb" />
<newznab:attr name="category" value="5040" /><newznab:attr name="size" value="1183105773" />
<newznab:attr name="guid" value="{guid}" /></item>"#,
            title = i.title,
            guid = i.guid,
            date = i.published.to_rfc2822(),
        ));
    }
    out.push_str("</channel></rss>");
    out
}

pub struct Harness {
    pub ctx: AppContext,
    pub dir: tempfile::TempDir,
    pub series_id: i32,
    pub episodes: Vec<i32>,
}

pub async fn harness() -> Harness {
    harness_with(0, 1).await
}

/// A harness whose series has this `SeriesType` and original language id.
pub async fn harness_with(series_type: i32, original_language: i32) -> Harness {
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
            series_type,
            original_language,
            added: Utc::now(),
            ..Default::default()
        })
        .await
        .unwrap();
    let repo = EpisodeRepository::new(pool);
    let aired = Utc::now() - TimeDelta::days(1);
    let mut episodes = Vec::new();
    for (n, monitored) in [(1, true), (2, false)] {
        episodes.push(
            repo.insert(&EpisodeRow {
                series_id,
                season_number: 1,
                episode_number: n,
                title: Some(format!("Episode {n}")),
                monitored,
                air_date_utc: Some(aired),
                air_date: Some(aired.format("%Y-%m-%d").to_string()),
                runtime: 45,
                ..Default::default()
            })
            .await
            .unwrap(),
        );
    }
    Harness {
        ctx,
        dir,
        series_id,
        episodes,
    }
}

impl Harness {
    pub async fn add_newznab(
        &self,
        name: &str,
        server: &MockServer,
        rss: bool,
        search: bool,
    ) -> i32 {
        let def = IndexerService::new(&self.ctx)
            .create(ProviderDefinition {
                name: name.into(),
                implementation: "Newznab".into(),
                config_contract: "NewznabSettings".into(),
                settings: json!({
                    "baseUrl": server.uri(),
                    "apiPath": "/api",
                    "apiKey": "secret-key",
                    "categories": [5030, 5040],
                }),
                extra: IndexerExtra {
                    enable_rss: rss,
                    enable_automatic_search: search,
                    enable_interactive_search: search,
                    ..Default::default()
                },
                ..Default::default()
            })
            .await
            .unwrap();
        self.no_rate_limits().await;
        def.id
    }

    pub async fn no_rate_limits(&self) {
        let service = IndexerService::new(&self.ctx);
        for d in service.all().await.unwrap() {
            service
                .instance(&d)
                .await
                .unwrap()
                .set_rate_limit(Duration::ZERO);
        }
    }

    pub async fn add_sabnzbd(&self, server: &MockServer) -> i32 {
        let port = server.address().port();
        DownloadClientService::new(&self.ctx)
            .create(ProviderDefinition {
                name: "My SAB".into(),
                implementation: "Sabnzbd".into(),
                config_contract: "SabnzbdSettings".into(),
                settings: json!({
                    "host": "127.0.0.1",
                    "port": port,
                    "apiKey": "sab-key",
                    "tvCategory": "tv",
                    "useSsl": false,
                }),
                extra: DownloadClientExtra {
                    enable: true,
                    priority: 1,
                    ..Default::default()
                },
                ..Default::default()
            })
            .await
            .unwrap()
            .id
    }
}

pub async fn indexer_server(items: &[Item]) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(ResponseTemplate::new(200).set_body_string(caps()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "tvsearch"))
        .respond_with(ResponseTemplate::new(200).set_body_string(feed(&server.uri(), items)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex("^/getnzb/.*"))
        .respond_with(ResponseTemplate::new(200).set_body_string(NZB))
        .mount(&server)
        .await;
    server
}

pub async fn sab_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(query_param("mode", "addfile"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"status": true, "nzo_ids": ["SABnzbd_nzo_abc123"]})),
        )
        .mount(&server)
        .await;
    server
}

pub async fn sab_adds(server: &MockServer) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| {
            r.method == wiremock::http::Method::POST
                && r.url
                    .query_pairs()
                    .any(|(k, v)| k == "mode" && v == "addfile")
        })
        .collect()
}

pub fn wanted_items() -> Vec<Item> {
    let recent = Utc::now() - TimeDelta::minutes(5);
    vec![
        Item {
            title: "Series.Title.S01E01.720p.HDTV.x264-GRP",
            guid: "aaa111",
            published: recent,
        },
        Item {
            title: "Series.Title.S01E02.720p.HDTV.x264-GRP",
            guid: "bbb222",
            published: recent,
        },
        Item {
            title: "Other.Show.S05E01.720p.HDTV.x264-GRP",
            guid: "ccc333",
            published: recent,
        },
    ]
}
