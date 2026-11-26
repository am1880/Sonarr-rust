//! Port of upstream `NewznabFixture`, plus paging/error coverage of the
//! `HttpIndexerBase` behaviour.

mod newznab_common;

use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeZone, Utc};
use newznab_common::*;
use sonarr_indexers::newznab::{Newznab, NewznabCapabilitiesProvider, NewznabSettings};
use sonarr_indexers::IndexerDefinition;
use sonarr_indexers::{
    DownloadProtocol, Indexer, IndexerError, IndexerFlags, ReleaseInfo, SearchCriteria,
    SearchCriteriaBase, SeriesSearchInfo, SingleEpisodeSearchCriteria,
};
use wiremock::matchers::{method, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn subject(server: &MockServer) -> Newznab {
    let settings = NewznabSettings {
        base_url: format!("{}/", server.uri()),
        categories: vec![1],
        ..Default::default()
    };
    let client = reqwest::Client::new();
    let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
    let indexer = Newznab::new(IndexerDefinition::new(5, "Newznab"), settings, client, caps);
    indexer.set_rate_limit(Duration::ZERO);
    indexer
}

async fn server_with(caps: &str, feed: &str) -> MockServer {
    let server = MockServer::start().await;
    mount_caps(&server, caps).await;
    mount_feed(&server, "tvsearch", feed).await;
    server
}

#[tokio::test]
async fn should_parse_recent_feed_from_newznab_nzb_su() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/newznab_nzb_su.xml")).await;
    let subject = subject(&server);

    let releases = subject.fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 100);

    let r = &releases[0];
    assert_eq!(r.title, "White.Collar.S03E05.720p.HDTV.X264-DIMENSION");
    assert_eq!(r.download_protocol, DownloadProtocol::Usenet);
    assert_eq!(
        r.download_url,
        "http://nzb.su/getnzb/24967ef4c2e26296c65d3bbfa97aa8fe.nzb&i=37292&r=xxx"
    );
    assert_eq!(
        r.info_url.as_deref(),
        Some("http://nzb.su/details/24967ef4c2e26296c65d3bbfa97aa8fe")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("http://nzb.su/details/24967ef4c2e26296c65d3bbfa97aa8fe#comments")
    );
    assert_eq!(r.indexer_id, 5);
    assert_eq!(r.indexer, "Newznab");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2012, 2, 27, 16, 9, 39).unwrap()
    );
    assert_eq!(r.size, 1183105773);
}

#[tokio::test]
async fn should_parse_recent_feed_from_newznab_animetosho() {
    let server = server_with(DEFAULT_CAPS, &fixture("torznab/torznab_animetosho.xml")).await;
    let subject = subject(&server);

    let releases = subject.fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 1);

    let r = &releases[0];
    assert_eq!(r.title, "[HorribleSubs] Frame Arms Girl - 07 [720p].mkv");
    assert_eq!(r.download_protocol, DownloadProtocol::Usenet);
    assert_eq!(r.download_url, "http://storage.localhost/nzb/123452.nzb");
    assert_eq!(
        r.info_url.as_deref(),
        Some("https://localhost/view/horriblesubs-frame-arms-girl-07-720p-mkv.123452")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("https://localhost/view/horriblesubs-frame-arms-girl-07-720p-mkv.123452")
    );
    assert_eq!(r.indexer, "Newznab");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2017, 5, 15, 19, 15, 56).unwrap()
    );
    assert_eq!(r.size, 473987489);
    assert_eq!(r.tvdb_id, 0);
    assert_eq!(r.tv_rage_id, 0);
}

async fn page_size_for(caps: &str) -> i32 {
    let server = MockServer::start().await;
    mount_caps(&server, caps).await;
    subject(&server).page_size().await
}

#[tokio::test]
async fn should_use_best_pagesize_reported_by_caps() {
    assert_eq!(
        page_size_for(r#"<caps><limits max="30" default="25"/></caps>"#).await,
        30
    );
}

#[tokio::test]
async fn should_not_use_pagesize_over_100_even_if_reported_in_caps() {
    assert_eq!(
        page_size_for(r#"<caps><limits max="250" default="25"/></caps>"#).await,
        100
    );
}

#[tokio::test]
async fn should_use_pagesize_over_100_if_reported_in_caps() {
    assert_eq!(
        page_size_for(r#"<caps><limits max="250" default="200"/></caps>"#).await,
        200
    );
}

#[tokio::test]
async fn should_use_default_pagesize_if_caps_fail() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    assert_eq!(subject(&server).page_size().await, 100);
}

#[tokio::test]
async fn should_record_indexer_failure_if_caps_throw() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("t", "caps"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "300"))
        .mount(&server)
        .await;

    let err = subject(&server).fetch_recent().await.unwrap_err();
    match err {
        IndexerError::RequestLimitReached { retry_after } => {
            assert_eq!(retry_after, Some(Duration::from_secs(300)));
        }
        other => panic!("unexpected error {other:?}"),
    }
    assert!(requests_for(&server, "tvsearch").await.is_empty());
}

#[tokio::test]
async fn should_parse_languages() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/newznab_language.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 100);
    assert_eq!(releases[0].languages, vec!["English", "Japanese"]);
    assert_eq!(releases[1].languages, vec!["English", "Spanish"]);
    assert_eq!(releases[2].languages, vec!["French"]);
}

#[tokio::test]
async fn should_parse_indexer_flags() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/newznab_indexerflags.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();

    let cases: &[(&str, &[IndexerFlags])] = &[
        ("no custom attributes", &[]),
        ("prematch=1 attribute", &[IndexerFlags::SCENE]),
        ("haspretime=1 attribute", &[IndexerFlags::SCENE]),
        ("prematch=0 attribute", &[]),
        ("haspretime=0 attribute", &[]),
        ("nuked=1 attribute", &[IndexerFlags::NUKED]),
        ("nuked=0 attribute", &[]),
        (
            "prematch=1 and nuked=1 attributes",
            &[IndexerFlags::SCENE, IndexerFlags::NUKED],
        ),
        ("haspretime=0 and nuked=0 attributes", &[]),
        ("subs=eng", &[IndexerFlags::SUBTITLES]),
        ("subs=''", &[]),
    ];

    for (guid, flags) in cases {
        let matching: Vec<&ReleaseInfo> = releases.iter().filter(|r| r.guid == *guid).collect();
        assert_eq!(matching.len(), 1, "release {guid}");
        for flag in *flags {
            assert!(
                matching[0].indexer_flags.contains(*flag),
                "{guid} lacks {flag:?}"
            );
        }
        if flags.is_empty() {
            assert_eq!(matching[0].indexer_flags, IndexerFlags::NONE, "{guid}");
        }
    }
}

// --- Additional coverage ---------------------------------------------------

#[tokio::test]
async fn sends_api_key_and_categories() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/newznab_nzb_su.xml")).await;
    let mut settings = NewznabSettings {
        base_url: server.uri(),
        categories: vec![5030],
        anime_categories: vec![5070],
        api_key: "secret".into(),
        ..Default::default()
    };
    settings.additional_parameters = "&foo=bar".into();
    let client = reqwest::Client::new();
    let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
    let indexer = Newznab::new(IndexerDefinition::new(1, "Geek"), settings, client, caps);
    indexer.set_rate_limit(Duration::ZERO);

    indexer.fetch_recent().await.unwrap();

    let caps_requests = requests_for(&server, "caps").await;
    assert_eq!(caps_requests.len(), 1);
    assert!(caps_requests[0]
        .url
        .query()
        .unwrap()
        .contains("apikey=secret"));

    let feed = requests_for(&server, "tvsearch").await;
    assert_eq!(feed.len(), 1);
    let query = feed[0].url.query().unwrap().to_string();
    assert_eq!(
        query,
        "t=tvsearch&cat=5030,5070&extended=1&foo=bar&apikey=secret&offset=0&limit=100"
    );
    assert!(feed[0]
        .headers
        .get("accept")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("application/rss+xml")));
}

fn two_item_feed(first_date: &str, second_date: &str) -> String {
    format!(
        r#"<rss version="2.0"><channel>
        <item><title>A.S01E01</title><guid>a</guid><pubDate>{first_date}</pubDate>
          <enclosure url="http://x/a.nzb" length="1" type="application/x-nzb"/></item>
        <item><title>A.S01E02</title><guid>b</guid><pubDate>{second_date}</pubDate>
          <enclosure url="http://x/b.nzb" length="1" type="application/x-nzb"/></item>
        </channel></rss>"#
    )
}

const SMALL_PAGE_CAPS: &str = r#"<caps><limits max="2" default="2"/></caps>"#;

#[tokio::test]
async fn first_rss_sync_only_fetches_one_page() {
    let feed = two_item_feed(
        "Mon, 01 Jan 2024 10:00:00 +0000",
        "Mon, 01 Jan 2024 09:00:00 +0000",
    );
    let server = server_with(SMALL_PAGE_CAPS, &feed).await;
    let subject = subject(&server);

    let releases = subject.fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 2);
    assert_eq!(requests_for(&server, "tvsearch").await.len(), 1);
    assert_eq!(subject.last_rss_sync_release().unwrap().guid, "a");
}

#[tokio::test]
async fn rss_sync_pages_until_previous_release_is_reached() {
    let feed = two_item_feed(
        "Mon, 01 Jan 2024 10:00:00 +0000",
        "Mon, 01 Jan 2024 09:00:00 +0000",
    );
    let server = server_with(SMALL_PAGE_CAPS, &feed).await;
    let mut subject = subject(&server);
    subject.set_max_pages(3);

    // Previous sync is older than everything: every page is fetched.
    subject.set_last_rss_sync_release(Some(ReleaseInfo {
        download_url: "http://x/old.nzb".into(),
        publish_date: Utc.with_ymd_and_hms(2023, 1, 1, 0, 0, 0).unwrap(),
        ..Default::default()
    }));
    let releases = subject.fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 2, "duplicates are removed by guid");
    assert_eq!(requests_for(&server, "tvsearch").await.len(), 3);

    // Previous sync's release is on the first page: stop there.
    server.reset().await;
    mount_caps(&server, SMALL_PAGE_CAPS).await;
    mount_feed(&server, "tvsearch", &feed).await;
    subject.set_last_rss_sync_release(Some(ReleaseInfo {
        download_url: "http://x/b.nzb".into(),
        publish_date: Utc.with_ymd_and_hms(2024, 1, 1, 9, 0, 0).unwrap(),
        ..Default::default()
    }));
    subject.fetch_recent().await.unwrap();
    assert_eq!(requests_for(&server, "tvsearch").await.len(), 1);
}

#[tokio::test]
async fn search_stops_paging_on_partial_page() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/newznab_indexerflags.xml")).await;
    let subject = subject(&server);
    let criteria = SearchCriteria::SingleEpisode(SingleEpisodeSearchCriteria {
        base: SearchCriteriaBase {
            series: SeriesSearchInfo {
                tv_rage_id: 10,
                ..Default::default()
            },
            scene_titles: vec!["Title".into()],
            ..Default::default()
        },
        season_number: 1,
        episode_number: 1,
    });

    let releases = subject.search(&criteria).await.unwrap();
    assert_eq!(releases.len(), 11);
    let requests = requests_for(&server, "tvsearch").await;
    assert_eq!(requests.len(), 1);
    assert!(requests[0]
        .url
        .query()
        .unwrap()
        .contains("rid=10&season=1&ep=1"));
}

#[tokio::test]
async fn search_falls_back_to_title_tier_when_ids_return_nothing() {
    let server = MockServer::start().await;
    mount_caps(&server, DEFAULT_CAPS).await;
    Mock::given(method("GET"))
        .and(query_param("t", "tvsearch"))
        .and(query_param("rid", "10"))
        .respond_with(xml(r#"<rss><channel></channel></rss>"#))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("t", "tvsearch"))
        .and(query_param_is_missing("rid"))
        .respond_with(xml(fixture("newznab/newznab_indexerflags.xml")))
        .mount(&server)
        .await;

    let criteria = SearchCriteria::SingleEpisode(SingleEpisodeSearchCriteria {
        base: SearchCriteriaBase {
            series: SeriesSearchInfo {
                tv_rage_id: 10,
                ..Default::default()
            },
            scene_titles: vec!["Some Title".into()],
            ..Default::default()
        },
        season_number: 1,
        episode_number: 1,
    });

    let releases = subject(&server).search(&criteria).await.unwrap();
    assert_eq!(releases.len(), 11);
    let requests = requests_for(&server, "tvsearch").await;
    assert_eq!(requests.len(), 2);
    assert!(requests[1].url.query().unwrap().contains("q=Some%20Title"));
}

#[tokio::test]
async fn unsupported_search_returns_nothing_without_requests() {
    let server = server_with(
        r#"<caps><searching><search available="no"/><tv-search available="yes" supportedParams="q"/></searching></caps>"#,
        &fixture("newznab/newznab_nzb_su.xml"),
    )
    .await;
    let criteria = SearchCriteria::SingleEpisode(SingleEpisodeSearchCriteria {
        base: SearchCriteriaBase {
            scene_titles: vec!["Some Title".into()],
            ..Default::default()
        },
        season_number: 1,
        episode_number: 1,
    });
    let releases = subject(&server).search(&criteria).await.unwrap();
    assert!(releases.is_empty());
    assert!(requests_for(&server, "tvsearch").await.is_empty());
}

#[tokio::test]
async fn api_error_codes_map_to_errors() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/unauthorized.xml")).await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Auth(ref m) if m == "Incorrect user credentials"),
        "{err:?}"
    );

    let server = server_with(
        DEFAULT_CAPS,
        r#"<error code="500" description="Request limit reached"/>"#,
    )
    .await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::RequestLimitReached { retry_after: None }),
        "{err:?}"
    );

    let server = server_with(
        DEFAULT_CAPS,
        r#"<error code="200" description="Missing parameter"/>"#,
    )
    .await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Auth(ref m) if m == "Indexer requires an API key"),
        "{err:?}"
    );

    let server = server_with(
        DEFAULT_CAPS,
        r#"<error code="300" description="No such function"/>"#,
    )
    .await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Other(ref m) if m == "No such function"),
        "{err:?}"
    );
}

#[tokio::test]
async fn http_errors_map_to_errors() {
    let server = MockServer::start().await;
    mount_caps(&server, DEFAULT_CAPS).await;
    Mock::given(method("GET"))
        .and(query_param("t", "tvsearch"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::HttpStatus { status: 503, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn torrent_feed_on_newznab_is_rejected() {
    let server = server_with(DEFAULT_CAPS, &fixture("torznab/torznab_hdaccess_net.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();
    assert!(releases.is_empty());
}

#[tokio::test]
async fn missing_pub_date_is_an_unsupported_feed() {
    let feed = r#"<rss><channel><item><title>x</title>
        <enclosure url="http://x/a.nzb" type="application/x-nzb"/></item></channel></rss>"#;
    let server = server_with(DEFAULT_CAPS, feed).await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::UnsupportedFeed(ref m) if m.contains("pubDate")),
        "{err:?}"
    );
}

#[tokio::test]
async fn test_succeeds_with_results() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/newznab_nzb_su.xml")).await;
    subject(&server).test().await.unwrap();
}

#[tokio::test]
async fn test_reports_invalid_api_key() {
    let server = server_with(DEFAULT_CAPS, &fixture("newznab/unauthorized.xml")).await;
    let err = subject(&server).test().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Auth(ref m) if m == "Invalid API Key"),
        "{err:?}"
    );
}

#[tokio::test]
async fn test_reports_no_results() {
    let server = server_with(DEFAULT_CAPS, "<rss><channel></channel></rss>").await;
    let err = subject(&server).test().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Other(ref m) if m.starts_with("Query successful")),
        "{err:?}"
    );
}

#[tokio::test]
async fn test_reports_unsupported_search_parameters() {
    let server = server_with(
        r#"<caps><searching><search available="no"/><tv-search available="yes" supportedParams="q"/></searching></caps>"#,
        &fixture("newznab/newznab_nzb_su.xml"),
    )
    .await;
    let err = subject(&server).test().await.unwrap_err();
    assert!(matches!(err, IndexerError::Unsupported(_)), "{err:?}");
}

#[tokio::test]
async fn category_options_use_caps_categories() {
    let server = MockServer::start().await;
    mount_caps(&server, &fixture("newznab/newznab_caps.xml")).await;
    let options = subject(&server).category_options().await;
    let ids: Vec<i32> = options.iter().map(|o| o.value).collect();
    // 7000 "Other" is ignored; subcategories are sorted by id.
    assert_eq!(
        ids,
        vec![5000, 5010, 5020, 5030, 5040, 5050, 5060, 5070, 5080, 8000, 8020]
    );
}
