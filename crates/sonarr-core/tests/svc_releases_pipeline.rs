//! The release pipeline end to end over an in-memory database: a Newznab
//! indexer and SABnzbd served by wiremock, RSS sync, delay profiles and
//! pending releases, blocked indexers, and episode searches.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::json;
use sonarr_core::app::AppContext;
use sonarr_core::decision::DownloadRejectionReason;
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::services::activity::download_history::DownloadHistoryService;
use sonarr_core::services::activity::history::HistoryService;
use sonarr_core::services::commands::types::EpisodeSearch;
use sonarr_core::services::commands::{
    CommandBody, CommandModel, CommandPriority, CommandQueueManager, CommandTrigger,
    HandlerRegistry,
};
use sonarr_core::services::providers::{
    DownloadClientExtra, DownloadClientService, IndexerExtra, IndexerService, ProviderDefinition,
    ProviderStatusService,
};
use sonarr_core::services::releases::decisions::Decider;
use sonarr_core::services::releases::fetch::fetch_rss;
use sonarr_core::services::releases::handlers::rss_sync;
use sonarr_core::services::releases::{register_handlers, Progress};
use sonarr_core::services::settings::DelayProfileService;
use sonarr_db::repositories::media::{
    EpisodeRepository, EpisodeRow, PendingReleaseRepository, SeriesRepository, SeriesRow,
};
use sonarr_db::{Database, DbKind};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const NZB: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
  <file poster="poster" date="1300000000" subject="Series.Title.S01E01 &quot;a.rar&quot; yEnc (1/1)">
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

struct Item {
    title: &'static str,
    guid: &'static str,
    published: DateTime<Utc>,
}

fn feed(base: &str, items: &[Item]) -> String {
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

struct Harness {
    ctx: AppContext,
    _dir: tempfile::TempDir,
    series_id: i32,
    episodes: Vec<i32>,
}

async fn harness() -> Harness {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ctx = AppContext::new(db, None, dir.path(), reqwest::Client::new());
    sonarr_core::services::settings::on_startup(&ctx).await.unwrap();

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
        _dir: dir,
        series_id,
        episodes,
    }
}

impl Harness {
    async fn add_newznab(&self, name: &str, server: &MockServer, rss: bool, search: bool) -> i32 {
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

    async fn no_rate_limits(&self) {
        let service = IndexerService::new(&self.ctx);
        for d in service.all().await.unwrap() {
            service
                .instance(&d)
                .await
                .unwrap()
                .set_rate_limit(Duration::ZERO);
        }
    }

    async fn add_sabnzbd(&self, server: &MockServer) -> i32 {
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

async fn indexer_server(items: &[Item]) -> MockServer {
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

async fn sab_server() -> MockServer {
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

async fn sab_adds(server: &MockServer) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| {
            r.method == wiremock::http::Method::POST
                && r.url.query_pairs().any(|(k, v)| k == "mode" && v == "addfile")
        })
        .collect()
}

fn wanted_items() -> Vec<Item> {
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

#[tokio::test]
async fn rss_sync_grabs_the_wanted_episode_exactly_once() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    let indexer_id = h.add_newznab("Mock Newznab", &indexer, true, true).await;
    let client_id = h.add_sabnzbd(&sab).await;

    let processed = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert_eq!(processed.grabbed.len(), 1);
    assert_eq!(
        processed.grabbed[0].remote_episode.release.title,
        "Series.Title.S01E01.720p.HDTV.x264-GRP"
    );
    assert!(processed.pending.is_empty());

    let adds = sab_adds(&sab).await;
    assert_eq!(adds.len(), 1, "SABnzbd received exactly one add");
    let query: Vec<(String, String)> = adds[0].url.query_pairs().into_owned().collect();
    assert!(query.contains(&("cat".into(), "tv".into())));
    assert!(query.contains(&("apikey".into(), "sab-key".into())));
    let body = String::from_utf8_lossy(&adds[0].body);
    assert!(body.contains("Series.Title.S01E01.720p.HDTV.x264-GRP.nzb"));

    // Episode history: one `Grabbed` entry with upstream's data keys.
    let history = HistoryService::new(&h.ctx)
        .find_by_episode_id(EpisodeId::new(h.episodes[0]))
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    let grab = &history[0];
    assert_eq!(grab.download_id.as_deref(), Some("SABnzbd_nzo_abc123"));
    assert_eq!(grab.source_title, "Series.Title.S01E01.720p.HDTV.x264-GRP");
    assert_eq!(grab.data_value("Indexer"), Some("Mock Newznab"));
    assert_eq!(grab.data_value("DownloadClient"), Some("SABnzbd"));
    assert_eq!(grab.data_value("DownloadClientName"), Some("My SAB"));
    assert_eq!(grab.data_value("ReleaseGroup"), Some("GRP"));
    assert_eq!(grab.data_value("Protocol"), Some("1"));
    assert_eq!(grab.data_value("ReleaseSource"), Some("Rss"));
    assert_eq!(grab.data_value("Size"), Some("1183105773"));
    assert!(grab
        .data_value("DownloadUrl")
        .is_some_and(|u| u.ends_with("/getnzb/aaa111.nzb")));

    // Download history: the grab row with the release document.
    let downloads = DownloadHistoryService::new(&h.ctx)
        .find_by_download_id("SABnzbd_nzo_abc123")
        .await
        .unwrap();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0].indexer_id, indexer_id);
    assert_eq!(downloads[0].download_client_id, client_id);
    assert_eq!(downloads[0].series_id, SeriesId::new(h.series_id));
    assert!(downloads[0].release.is_some());

    // The indexer's RSS position was stored.
    let last = ProviderStatusService::indexers(&h.ctx)
        .last_rss_sync_release_info(indexer_id)
        .await
        .unwrap();
    assert!(last.is_some());

    // A second sync finds the same feed but grabs nothing new.
    let again = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert!(again.grabbed.is_empty());
    assert_eq!(sab_adds(&sab).await.len(), 1);
}

#[tokio::test]
async fn rss_decisions_reject_unwanted_and_unknown_series() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    h.add_newznab("Mock Newznab", &indexer, true, false).await;

    let reports = fetch_rss(&h.ctx).await.unwrap();
    assert_eq!(reports.len(), 3);
    let decider = Decider::load(&h.ctx).await.unwrap();
    let decisions = decider
        .maker
        .rss_decisions(reports, false, &decider.settings)
        .await;
    assert_eq!(decisions.len(), 3);

    let by_title = |t: &str| {
        decisions
            .iter()
            .find(|d| d.remote_episode.release.title == t)
            .unwrap()
    };
    assert!(by_title("Series.Title.S01E01.720p.HDTV.x264-GRP").approved());

    let unmonitored = by_title("Series.Title.S01E02.720p.HDTV.x264-GRP");
    assert!(unmonitored.rejected());
    assert_eq!(
        unmonitored.rejections[0].reason,
        DownloadRejectionReason::EpisodeNotMonitored
    );

    let unknown = by_title("Other.Show.S05E01.720p.HDTV.x264-GRP");
    assert_eq!(
        unknown.rejections[0].reason,
        DownloadRejectionReason::UnknownSeries
    );
    assert_eq!(unknown.rejections[0].message, "Unknown Series");
}

#[tokio::test]
async fn upstream_fixture_feed_maps_series_and_rejects_the_rest() {
    let h = harness().await;
    let server = MockServer::start().await;
    let fixture = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../sonarr-indexers/tests/fixtures/newznab/newznab_nzb_su.xml"
    ))
    .unwrap();
    Mock::given(method("GET"))
        .and(query_param("t", "caps"))
        .respond_with(ResponseTemplate::new(200).set_body_string(caps()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("t", "tvsearch"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture))
        .mount(&server)
        .await;
    h.add_newznab("nzb.su", &server, true, false).await;

    let reports = fetch_rss(&h.ctx).await.unwrap();
    assert_eq!(reports.len(), 100);
    assert!(reports.iter().all(|r| r.indexer == "nzb.su"));
    let decider = Decider::load(&h.ctx).await.unwrap();
    let decisions = decider
        .maker
        .rss_decisions(reports, false, &decider.settings)
        .await;
    assert!(!decisions.is_empty());
    assert!(decisions.iter().all(|d| !d.approved()));
    assert!(decisions.iter().any(|d| d
        .rejections
        .iter()
        .any(|r| r.reason == DownloadRejectionReason::UnknownSeries)));
}

#[tokio::test]
async fn delayed_release_is_pending_then_grabbed_when_the_delay_is_over() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, true, false).await;
    h.add_sabnzbd(&sab).await;

    let delays = DelayProfileService::new(&h.ctx);
    let mut profile = delays.all().await.unwrap().remove(0);
    profile.usenet_delay = 60;
    delays.update(&profile).await.unwrap();

    let processed = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert!(processed.grabbed.is_empty());
    assert_eq!(processed.pending.len(), 1);
    let pending_repo = PendingReleaseRepository::new(h.ctx.main_db().pool());
    let rows = pending_repo.all().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Series.Title.S01E01.720p.HDTV.x264-GRP");
    assert_eq!(rows[0].reason, 0, "Delay");
    assert!(sab_adds(&sab).await.is_empty());

    // The queue lists it as delayed.
    let queue = sonarr_core::services::activity::queue::QueueService::new(&h.ctx)
        .pending_queue()
        .await
        .unwrap();
    assert_eq!(queue.len(), 1);

    // Same feed again: still pending, not stored twice.
    let again = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert!(again.grabbed.is_empty());
    assert_eq!(pending_repo.all().await.unwrap().len(), 1);

    // The delay is over: the pending release is grabbed and removed.
    profile.usenet_delay = 0;
    delays.update(&profile).await.unwrap();
    let done = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert_eq!(done.grabbed.len(), 1);
    assert_eq!(sab_adds(&sab).await.len(), 1);
    assert!(pending_repo.all().await.unwrap().is_empty());
}

#[tokio::test]
async fn unavailable_download_client_stores_the_release_as_pending() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    h.add_newznab("Mock Newznab", &indexer, true, false).await;
    // No download client configured.

    let processed = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert!(processed.grabbed.is_empty());
    let rows = PendingReleaseRepository::new(h.ctx.main_db().pool())
        .all()
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason, 1, "DownloadClientUnavailable");
}

#[tokio::test]
async fn blocked_indexers_are_skipped_and_failures_recorded() {
    let h = harness().await;
    let good = indexer_server(&wanted_items()).await;
    let blocked = MockServer::start().await;
    let broken = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&broken)
        .await;
    h.add_newznab("Good", &good, true, false).await;
    let blocked_id = h.add_newznab("Blocked", &blocked, true, false).await;
    let broken_id = h.add_newznab("Broken", &broken, true, false).await;

    let status = ProviderStatusService::indexers(&h.ctx);
    status.record_failure(blocked_id, None).await.unwrap();
    assert!(status
        .blocked_providers()
        .await
        .unwrap()
        .iter()
        .any(|s| s.provider_id == blocked_id));

    let reports = fetch_rss(&h.ctx).await.unwrap();
    assert_eq!(reports.len(), 3, "only the working indexer's releases");
    assert!(reports.iter().all(|r| r.indexer == "Good"));
    assert!(
        blocked.received_requests().await.unwrap().is_empty(),
        "a blocked indexer is not queried"
    );
    let broken_status = status.status(broken_id).await.unwrap();
    assert!(broken_status.escalation_level >= 1, "failure recorded");
}

#[tokio::test]
async fn episode_search_command_builds_the_expected_query_and_grabs() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, false, true).await;
    h.add_sabnzbd(&sab).await;

    let mut registry = HandlerRegistry::new();
    register_handlers(&mut registry);
    for name in [
        "RssSync",
        "EpisodeSearch",
        "SeasonSearch",
        "SeriesSearch",
        "MissingEpisodeSearch",
        "CutoffUnmetEpisodeSearch",
    ] {
        assert!(registry.contains(name), "{name} registered");
    }

    let body = CommandBody::from_typed(&EpisodeSearch {
        episode_ids: Some(vec![EpisodeId::new(h.episodes[0])]),
    })
    .unwrap();
    let queue = CommandQueueManager::for_context(&h.ctx);
    let command: CommandModel = queue
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    registry
        .get("EpisodeSearch")
        .unwrap()
        .execute(&h.ctx, &command)
        .await
        .unwrap();

    let searches: Vec<Vec<(String, String)>> = indexer
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.url.query_pairs().into_owned().collect::<Vec<_>>())
        .filter(|q| q.iter().any(|(k, v)| k == "t" && v == "tvsearch"))
        .collect();
    assert!(!searches.is_empty());
    let q = &searches[0];
    let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
    assert_eq!(get("season"), Some("1"));
    assert_eq!(get("ep"), Some("1"));
    assert_eq!(get("q"), Some("Series Title"));
    assert_eq!(get("cat"), Some("5030,5040"));

    // The feed's S01E01 release is grabbed.
    assert_eq!(sab_adds(&sab).await.len(), 1);
    let history = HistoryService::new(&h.ctx)
        .find_by_episode_id(EpisodeId::new(h.episodes[0]))
        .await
        .unwrap();
    assert_eq!(history[0].data_value("ReleaseSource"), Some("UserInvokedSearch"));

    // The progress message is upstream's.
    let message = queue.find(command.id).and_then(|c| c.message);
    assert_eq!(
        message.as_deref(),
        Some("Episode search completed. 1 reports downloaded.")
    );

    // The last search time is recorded.
    let row = EpisodeRepository::new(h.ctx.main_db().pool())
        .get(h.episodes[0])
        .await
        .unwrap();
    assert!(row.last_search_time.is_some());
}
