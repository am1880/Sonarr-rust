//! Ported from upstream `NzbDrone.Core.Test/IndexerTests/BroadcastheNetTests`.

use std::time::Duration;

use chrono::{NaiveDate, TimeZone, Utc};
use serde_json::Value;
use sonarr_indexers::broadcasthenet::{
    parse_response, BroadcastheNet, BroadcastheNetRequestGenerator, BroadcastheNetSettings,
    HttpResponse, IndexerDefinition, IndexerRequest, RequestChain,
};
use sonarr_indexers::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DailyEpisodeSearchCriteria,
    DailySeasonSearchCriteria, DownloadProtocol, Indexer, IndexerError, IndexerFlags, ReleaseInfo,
    SearchCriteria, SearchCriteriaBase, SearchEpisodeInfo, SeasonSearchCriteria, SeriesSearchInfo,
    SingleEpisodeSearchCriteria, SpecialEpisodeSearchCriteria,
};
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const RECENT_FEED: &str = include_str!("fixtures/broadcasthenet/RecentFeed.json");

fn settings(base_url: &str) -> BroadcastheNetSettings {
    BroadcastheNetSettings {
        api_key: "abc".into(),
        base_url: base_url.into(),
        ..Default::default()
    }
}

fn definition() -> IndexerDefinition {
    IndexerDefinition {
        id: 7,
        name: "BroadcastheNet".into(),
        priority: 25,
        ..Default::default()
    }
}

fn indexer(server: &MockServer) -> BroadcastheNet {
    BroadcastheNet::new(definition(), settings(&format!("{}/", server.uri())))
        .unwrap()
        .with_rate_limit(Duration::ZERO)
}

fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

fn https_request() -> IndexerRequest {
    IndexerRequest::post("https://api.broadcasthe.net/".into(), String::new())
}

fn ok(content: &str) -> HttpResponse {
    HttpResponse {
        status: 200,
        content_type: Some("application/json".into()),
        content: content.trim_start_matches('\u{feff}').into(),
        retry_after: None,
    }
}

fn status(code: u16) -> HttpResponse {
    HttpResponse {
        status: code,
        ..Default::default()
    }
}

fn assert_first(torrent: &ReleaseInfo, scheme: &str) {
    assert_eq!(torrent.guid, "BTN-123");
    assert_eq!(
        torrent.title,
        "Jimmy.Kimmel.2014.09.15.Jane.Fonda.HDTV.x264-aAF"
    );
    assert_eq!(
        torrent.download_url,
        format!("{scheme}://broadcasthe.net/torrents.php?action=download&id=123&authkey=123&torrent_pass=123")
    );
    assert_eq!(
        torrent.info_url.as_deref(),
        Some(format!("{scheme}://broadcasthe.net/torrents.php?id=237457&torrentid=123").as_str())
    );
    assert!(torrent.comment_url.as_deref().unwrap_or("").is_empty());
    assert_eq!(
        torrent.publish_date,
        Utc.with_ymd_and_hms(2014, 9, 16, 21, 15, 33).unwrap()
    );
    assert_eq!(torrent.size, 505099926);
    assert_eq!(torrent.info_hash.as_deref(), Some("123"));
    assert_eq!(torrent.tvdb_id, 71998);
    assert_eq!(torrent.tv_rage_id, 4055);
    assert_eq!(torrent.imdb_id.as_deref(), Some("tt0320037"));
    assert!(torrent.magnet_url.as_deref().unwrap_or("").is_empty());
    assert_eq!(torrent.peers, Some(40 + 9));
    assert_eq!(torrent.seeders, Some(40));
    assert_eq!(torrent.origin.as_deref(), Some("Scene"));
    assert_eq!(torrent.source.as_deref(), Some("HDTV"));
    assert_eq!(torrent.container.as_deref(), Some("MP4"));
    assert_eq!(torrent.codec.as_deref(), Some("x264"));
    assert_eq!(torrent.resolution.as_deref(), Some("SD"));
    assert!(torrent.indexer_flags.contains(IndexerFlags::SUBTITLES));
    assert!(torrent.indexer_flags.contains(IndexerFlags::FREELEECH));
    assert!(torrent.indexer_flags.contains(IndexerFlags::SCENE));
}

// --- BroadcastheNetFixture -------------------------------------------------

#[test]
fn should_parse_recent_feed_from_broadcasthenet() {
    let releases = parse_response(&https_request(), &ok(RECENT_FEED)).unwrap();
    assert_eq!(releases.len(), 2);
    assert_first(&releases[0], "https");

    let second = &releases[1];
    assert_eq!(second.guid, "BTN-1234");
    assert_eq!(
        second.indexer_flags,
        IndexerFlags::FREELEECH | IndexerFlags::INTERNAL
    );
    assert_eq!(second.peers, Some(24));
}

#[tokio::test]
async fn should_fetch_recent_feed_with_post() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(RECENT_FEED))
        .mount(&server)
        .await;

    let subject = indexer(&server);
    let releases = subject.fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 2);
    let first = &releases[0];
    assert_eq!(first.indexer, "BroadcastheNet");
    assert_eq!(first.indexer_id, 7);
    assert_eq!(first.indexer_priority, 25);
    assert_eq!(first.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(subject.name(), "BroadcasTheNet");

    // the newest release is remembered for the next RSS sync
    assert_eq!(
        subject.last_rss_sync_release().map(|r| r.guid),
        Some("BTN-123".to_string())
    );
}

async fn fetch_with_status(code: u16) -> IndexerError {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(code))
        .mount(&server)
        .await;
    indexer(&server).fetch_recent().await.unwrap_err()
}

#[tokio::test]
async fn should_back_off_on_bad_request() {
    let err = fetch_with_status(400).await;
    assert!(
        matches!(err, IndexerError::HttpStatus { status: 400, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_back_off_and_report_api_key_invalid() {
    let err = fetch_with_status(401).await;
    assert!(matches!(err, IndexerError::Auth(_)), "{err:?}");
}

#[tokio::test]
async fn should_back_off_on_unknown_method() {
    let err = fetch_with_status(404).await;
    assert!(
        matches!(err, IndexerError::Other(ref m) if m.contains("NotFound")),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_back_off_api_limit_reached() {
    let err = fetch_with_status(503).await;
    assert!(
        matches!(err, IndexerError::RequestLimitReached { .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_report_request_limit_on_429_with_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "120"))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(
            err,
            IndexerError::RequestLimitReached {
                retry_after: Some(d)
            } if d == Duration::from_secs(120)
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_replace_https_http_as_needed() {
    let server = MockServer::start().await;
    let feed = RECENT_FEED.replace("http:", "https:");
    Mock::given(method("POST"))
        .respond_with(json_response(&feed))
        .mount(&server)
        .await;

    // the mock server is plain http, like the upstream http:// base url case
    let releases = indexer(&server).fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 2);
    assert_eq!(
        releases[0].download_url,
        "http://broadcasthe.net/torrents.php?action=download&id=123&authkey=123&torrent_pass=123"
    );
    assert_eq!(
        releases[0].info_url.as_deref(),
        Some("http://broadcasthe.net/torrents.php?id=237457&torrentid=123")
    );
}

#[test]
fn should_map_call_limit_and_api_errors() {
    let req = https_request();
    assert!(matches!(
        parse_response(&req, &ok("Call Limit Exceeded")),
        Err(IndexerError::RequestLimitReached { .. })
    ));
    assert!(matches!(
        parse_response(&req, &ok("Query execution was interrupted")),
        Err(IndexerError::Other(_))
    ));
    let err = parse_response(
        &req,
        &ok(r#"{"id":"1","result":null,"error":{"code":-32001,"message":"Invalid API Key"}}"#),
    )
    .unwrap_err();
    assert!(matches!(err, IndexerError::Other(ref m) if m.contains("Invalid API Key")));
    let html = HttpResponse {
        content_type: Some("text/html; charset=utf-8".into()),
        ..ok("<html></html>")
    };
    assert!(matches!(
        parse_response(&req, &html),
        Err(IndexerError::Other(ref m)) if m.contains("html")
    ));
    assert!(matches!(
        parse_response(&req, &status(500)),
        Err(IndexerError::HttpStatus { status: 500, .. })
    ));
}

#[test]
fn should_return_empty_for_no_results() {
    let req = https_request();
    let empty_list = r#"{"id":"1","result":{"torrents":[],"results":"0"}}"#;
    assert!(parse_response(&req, &ok(empty_list)).unwrap().is_empty());
    let no_torrents = r#"{"id":"1","result":{"results":0}}"#;
    assert!(parse_response(&req, &ok(no_torrents)).unwrap().is_empty());
}

#[test]
fn should_strip_backslashes_from_release_name() {
    let feed = r#"{"id":"1","result":{"torrents":{"5":{"TorrentID":"5","GroupID":"1","ReleaseName":"Show.S01E01.720p\\\\-GRP","DownloadURL":"https://x/y","Origin":"P2P","Time":"0","Size":"1"}},"results":"1"}}"#;
    let releases = parse_response(&https_request(), &ok(feed)).unwrap();
    assert_eq!(releases[0].title, "Show.S01E01.720p-GRP");
    assert_eq!(releases[0].indexer_flags, IndexerFlags::FREELEECH);
    assert_eq!(releases[0].seeders, None);
    assert_eq!(releases[0].peers, None);
}

fn page_of(start_id: usize, count: usize) -> String {
    let torrents: Vec<String> = (start_id..start_id + count)
        .map(|id| {
            format!(
                r#""{id}":{{"TorrentID":"{id}","GroupID":"1","ReleaseName":"Show.S01E{id}","DownloadURL":"https://broadcasthe.net/dl?id={id}","Origin":"Scene","Time":"{}","Size":"1","Seeders":"1","Leechers":"0"}}"#,
                1_600_000_000 - id
            )
        })
        .collect();
    format!(
        r#"{{"id":"1","result":{{"torrents":{{{}}},"results":"{count}"}}}}"#,
        torrents.join(",")
    )
}

#[tokio::test]
async fn should_page_until_a_short_page() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains(",100,0]"))
        .respond_with(json_response(&page_of(0, 100)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains(",100,100]"))
        .respond_with(json_response(&page_of(100, 5)))
        .expect(1)
        .mount(&server)
        .await;

    let subject = indexer(&server);
    let releases = subject.search(&single_episode(1, &[1])).await.unwrap();
    assert_eq!(releases.len(), 105);
}

#[tokio::test]
async fn recent_feed_stops_after_first_page_without_previous_sync() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(&page_of(0, 100)))
        .expect(1)
        .mount(&server)
        .await;
    let releases = indexer(&server).fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 100);
}

#[tokio::test]
async fn recent_feed_uses_last_torrent_id() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains(r#"{"id":">=4900"}"#))
        .respond_with(json_response(RECENT_FEED))
        .expect(1)
        .mount(&server)
        .await;

    let subject = indexer(&server);
    subject.set_last_rss_sync_release(Some(ReleaseInfo {
        guid: "BTN-5000".into(),
        publish_date: Utc.with_ymd_and_hms(2014, 9, 16, 0, 0, 0).unwrap(),
        ..Default::default()
    }));
    let releases = subject.fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 2);
}

#[tokio::test]
async fn test_succeeds_with_results_and_fails_without() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(RECENT_FEED))
        .mount(&server)
        .await;
    indexer(&server).test().await.unwrap();

    let empty = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(
            r#"{"id":"1","result":{"torrents":[],"results":"0"}}"#,
        ))
        .mount(&empty)
        .await;
    let err = indexer(&empty).test().await.unwrap_err();
    assert!(matches!(err, IndexerError::Other(ref m) if m.contains("no results")));
}

#[tokio::test]
async fn sends_json_rpc_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(RECENT_FEED))
        .mount(&server)
        .await;
    indexer(&server).fetch_recent().await.unwrap();

    let requests: Vec<Request> = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["jsonrpc"], "2.0");
    assert_eq!(body["method"], "getTorrents");
    assert_eq!(body["params"][0], "abc");
    assert_eq!(body["params"][1], serde_json::json!({"age": "<=86400"}));
    assert_eq!(body["params"][2], 100);
    assert_eq!(body["params"][3], 0);
    assert_eq!(body["id"].as_str().unwrap().len(), 8);
    assert_eq!(
        requests[0].headers.get("content-type").unwrap(),
        "application/json"
    );
}

// --- settings --------------------------------------------------------------

#[test]
fn settings_use_upstream_field_names_and_defaults() {
    let s: BroadcastheNetSettings = serde_json::from_str(
        r#"{"baseUrl":"https://api.broadcasthe.net/","apiKey":"k","minimumSeeders":3,
            "seedCriteria":{"seedRatio":2.0,"seedTime":2000,"seasonPackSeedTime":8000},
            "rejectBlocklistedTorrentHashesWhileGrabbing":true,"multiLanguages":[1],"failDownloads":null}"#,
    )
    .unwrap();
    assert_eq!(s.api_key, "k");
    assert_eq!(s.minimum_seeders, 3);
    assert_eq!(s.seed_criteria.seed_time, Some(2000));
    assert!(s.reject_blocklisted_torrent_hashes_while_grabbing);
    assert!(s.fail_downloads.is_empty());
    assert!(s.validate().is_empty());

    let d = BroadcastheNetSettings::default();
    assert_eq!(d.base_url, "https://api.broadcasthe.net/");
    assert_eq!(d.minimum_seeders, 1);
    let v = serde_json::to_value(&d).unwrap();
    assert!(v
        .get("rejectTorrentFilesWithBlockedExtensionsWhileGrabbing")
        .is_some());
}

#[test]
fn settings_validation() {
    let mut s = BroadcastheNetSettings::default();
    let failures = s.validate();
    assert!(failures
        .iter()
        .any(|f| f.property_name == "apiKey" && !f.is_warning));

    s.api_key = "k".into();
    s.base_url = "api.broadcasthe.net".into();
    assert!(s.validate().iter().any(|f| f.property_name == "baseUrl"));

    s.base_url = "https://api.broadcasthe.net/".into();
    s.seed_criteria.seed_ratio = Some(0.5);
    s.seed_criteria.seed_time = Some(60);
    s.seed_criteria.season_pack_seed_time = Some(60);
    let failures = s.validate();
    assert_eq!(failures.len(), 3);
    assert!(failures
        .iter()
        .all(|f| f.is_warning && f.message.contains("H&R")));
}

// --- BroadcastheNetRequestGeneratorFixture --------------------------------

const TVDB_ID: i32 = 433335;

fn generator() -> BroadcastheNetRequestGenerator {
    let mut g = BroadcastheNetRequestGenerator::new(settings("https://api.broadcasthe.net/"));
    g.page_size = 100;
    g
}

fn base(episodes: Vec<(i32, i32)>) -> SearchCriteriaBase {
    SearchCriteriaBase {
        series: SeriesSearchInfo {
            tvdb_id: TVDB_ID,
            ..Default::default()
        },
        scene_titles: vec!["Series Title".into()],
        episodes: episodes
            .into_iter()
            .map(|(s, e)| SearchEpisodeInfo {
                season_number: s,
                episode_number: e,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn single_episode(season: i32, episodes: &[i32]) -> SearchCriteria {
    SearchCriteria::SingleEpisode(SingleEpisodeSearchCriteria {
        base: base(episodes.iter().map(|e| (season, *e)).collect()),
        season_number: season,
        episode_number: episodes[0],
    })
}

fn season_criteria(episodes: Vec<(i32, i32)>) -> SeasonSearchCriteria {
    SeasonSearchCriteria {
        base: base(episodes),
        season_number: 1,
    }
}

fn queried_names(chain: &RequestChain, tier: usize) -> Vec<String> {
    chain
        .tier(tier)
        .iter()
        .map(|p| p[0].content_summary.clone().unwrap())
        .collect()
}

#[test]
fn should_search_for_three_digit_episode_number_in_the_same_request() {
    let results = generator().search_requests(&single_episode(1, &[99]));
    assert_eq!(results.tier_count(), 1);
    let names = queried_names(&results, 0);
    assert_eq!(names.len(), 1);
    assert!(names[0].contains(r#""Name":"S01%E%99%""#), "{}", names[0]);
}

#[test]
fn should_wildcard_episode_numbers_below_one_hundred() {
    for (episode, expected) in [
        (1, "S01%E%01%"),
        (9, "S01%E%09%"),
        (97, "S01%E%97%"),
        (99, "S01%E%99%"),
    ] {
        let results = generator().search_requests(&single_episode(1, &[episode]));
        assert_eq!(results.tier_count(), 1);
        let names = queried_names(&results, 0);
        assert_eq!(names.len(), 1);
        assert!(
            names[0].contains(&format!(r#""Name":"{expected}""#)),
            "{}",
            names[0]
        );
    }
}

#[test]
fn should_not_wildcard_episode_numbers_over_ninety_nine() {
    for (episode, expected) in [(100, "S01%E100%"), (101, "S01%E101%"), (999, "S01%E999%")] {
        let results = generator().search_requests(&single_episode(1, &[episode]));
        assert_eq!(results.tier_count(), 1);
        let names = queried_names(&results, 0);
        assert_eq!(names.len(), 1);
        assert!(
            names[0].contains(&format!(r#""Name":"{expected}""#)),
            "{}",
            names[0]
        );
    }
}

#[test]
fn should_only_wildcard_the_episodes_below_one_hundred_of_a_multi_episode_search() {
    let results = generator().search_requests(&single_episode(1, &[99, 100]));
    assert_eq!(results.tier_count(), 1);
    let names = queried_names(&results, 0);
    assert_eq!(names.len(), 2);
    assert!(names[0].contains(r#""Name":"S01%E%99%""#));
    assert!(names[1].contains(r#""Name":"S01%E100%""#));
}

#[test]
fn should_not_search_without_a_tvdb_or_tvrage_id() {
    let mut criteria = single_episode(1, &[99]);
    if let SearchCriteria::SingleEpisode(c) = &mut criteria {
        c.base.series.tvdb_id = 0;
    }
    let results = generator().search_requests(&criteria);
    assert_eq!(results.all_tiers().count(), 0);
}

#[test]
fn should_fall_back_to_tvrage_id() {
    let mut criteria = single_episode(1, &[2]);
    if let SearchCriteria::SingleEpisode(c) = &mut criteria {
        c.base.series.tvdb_id = 0;
        c.base.series.tv_rage_id = 4055;
    }
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert!(names[0].contains(r#""Tvrage":"4055""#), "{}", names[0]);
    assert!(!names[0].contains("Tvdb"));
}

#[test]
fn should_not_change_season_search() {
    let criteria = SearchCriteria::Season(season_criteria(vec![(1, 99)]));
    let results = generator().search_requests(&criteria);
    assert_eq!(results.tier_count(), 1);
    let names = queried_names(&results, 0);
    assert_eq!(names.len(), 2);
    assert!(names[0].contains(r#""Name":"Season 1%""#));
    // the season wildcard already matches three digit episode numbers
    assert!(names[1].contains(r#""Name":"S01E%""#));
}

#[test]
fn should_search_each_season_of_a_multi_season_search() {
    let criteria = SearchCriteria::Season(season_criteria(vec![(1, 1), (2, 1)]));
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert_eq!(names.len(), 4);
    assert!(names[0].contains(r#""Name":"Season 1%""#));
    assert!(names[1].contains(r#""Name":"S01E%""#));
    assert!(names[2].contains(r#""Name":"Season 2%""#));
    assert!(names[3].contains(r#""Name":"S02E%""#));
}

#[test]
fn should_search_for_three_digit_episode_number_for_anime() {
    for (episode, expected) in [(99, "S01E%99"), (100, "S01E100")] {
        let criteria = SearchCriteria::AnimeEpisode(AnimeEpisodeSearchCriteria {
            base: base(vec![(1, episode)]),
            season_number: 1,
            episode_number: episode,
            absolute_episode_number: episode,
            is_season_search: false,
        });
        let results = generator().search_requests(&criteria);
        assert_eq!(results.tier_count(), 1);
        let names = queried_names(&results, 0);
        assert!(
            names[0].contains(&format!(r#""Name":"{expected}""#)),
            "{}",
            names[0]
        );
        // followed by the season pack query
        assert!(names[1].contains(r#""Category":"Season","Name":"Season 1%""#));
    }
}

#[test]
fn should_search_daily_episode_by_air_date_then_episode() {
    let criteria = SearchCriteria::DailyEpisode(DailyEpisodeSearchCriteria {
        base: base(vec![(2014, 150)]),
        air_date: NaiveDate::from_ymd_opt(2014, 9, 15).unwrap(),
    });
    let results = generator().search_requests(&criteria);
    assert_eq!(results.tier_count(), 2);
    let tier0 = queried_names(&results, 0);
    assert_eq!(tier0.len(), 1);
    assert!(
        tier0[0].contains(r#"{"Category":"Episode","Name":"2014.09.15","Tvdb":"433335"}"#),
        "{}",
        tier0[0]
    );
    let tier1 = queried_names(&results, 1);
    assert!(tier1[0].contains(r#""Name":"S2014E150""#), "{}", tier1[0]);
}

#[test]
fn should_search_daily_season_by_year_then_episodes() {
    let criteria = SearchCriteria::DailySeason(DailySeasonSearchCriteria {
        base: base(vec![(2014, 1), (2014, 2)]),
        year: 2014,
    });
    let results = generator().search_requests(&criteria);
    assert_eq!(results.tier_count(), 2);
    assert!(queried_names(&results, 0)[0].contains(r#""Name":"2014%""#));
    let tier1 = queried_names(&results, 1);
    assert_eq!(tier1.len(), 2);
    assert!(tier1[1].contains(r#""Name":"S2014E02""#));
}

#[test]
fn should_search_anime_season_like_a_season() {
    let criteria = SearchCriteria::AnimeSeason(AnimeSeasonSearchCriteria {
        base: base(vec![(3, 1), (3, 2)]),
        season_number: 3,
        season_scene_titles: vec![],
    });
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert_eq!(names.len(), 2);
    assert!(names[0].contains(r#""Name":"Season 3%""#));
    assert!(names[1].contains(r#""Name":"S03E%""#));
}

#[test]
fn should_search_specials_by_clean_episode_title() {
    let mut b = base(vec![(0, 1), (0, 2)]);
    b.episodes[0].title = Some("The Making of: Part 1".into());
    b.episodes[1].title = Some("  ".into());
    let criteria = SearchCriteria::Special(SpecialEpisodeSearchCriteria {
        base: b,
        episode_query_titles: vec![],
    });
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert_eq!(names.len(), 1);
    assert!(
        names[0].contains(r#""Name":"%Making+of+Part+1%""#),
        "{}",
        names[0]
    );
}

#[test]
fn recent_requests_page_ten_times_and_use_last_id_tier() {
    let g = generator();
    let chain = g.recent_requests();
    assert_eq!(chain.tier_count(), 1);
    let pages = &chain.tier(0)[0];
    assert_eq!(pages.len(), 10);
    assert!(pages[9].body.as_deref().unwrap().contains(",100,900]"));
    assert!(pages[0].suppress_http_error);
    assert_eq!(pages[0].url, "https://api.broadcasthe.net/");

    let mut g = generator();
    g.last_recent_torrent_id = Some(1000);
    let chain = g.recent_requests();
    assert_eq!(chain.tier_count(), 2);
    assert!(queried_names(&chain, 0)[0].contains(r#"{"Id":">=900"}"#));
    assert!(queried_names(&chain, 1)[0].contains(r#"{"Age":"<=86400"}"#));
}

#[test]
fn content_summary_does_not_contain_the_api_key() {
    let chain = generator().recent_requests();
    let summary = chain.tier(0)[0][0].content_summary.clone().unwrap();
    assert!(!summary.contains("abc"), "{summary}");
    assert!(!format!("{:?}", chain.tier(0)[0][0]).contains("abc"));
}
