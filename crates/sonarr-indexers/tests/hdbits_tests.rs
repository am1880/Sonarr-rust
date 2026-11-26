//! Ported from upstream `NzbDrone.Core.Test/IndexerTests/HDBitsTests`.

use std::time::Duration;

use chrono::{NaiveDate, TimeZone, Utc};
use serde_json::{json, Value};
use sonarr_indexers::common::HttpMethod;
use sonarr_indexers::hdbits::{HdBits, HdBitsRequestGenerator, HdBitsSettings};
use sonarr_indexers::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DailyEpisodeSearchCriteria,
    DailySeasonSearchCriteria, DownloadProtocol, Indexer, IndexerError, IndexerFlags,
    SearchCriteria, SearchCriteriaBase, SearchEpisodeInfo, SeasonSearchCriteria, SeriesSearchInfo,
    SingleEpisodeSearchCriteria, SpecialEpisodeSearchCriteria,
};
use sonarr_indexers::{IndexerDefinition, RequestChain, RequestGenerator};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const LONG_IDS: &str = include_str!("fixtures/hdbits/RecentFeedLongIDs.json");
const STRING_IDS: &str = include_str!("fixtures/hdbits/RecentFeedStringIDs.json");

fn definition() -> IndexerDefinition {
    IndexerDefinition {
        id: 3,
        name: "HdBits".into(),
        ..Default::default()
    }
}

fn indexer(server: &MockServer) -> HdBits {
    let settings = HdBitsSettings {
        api_key: "fakekey".into(),
        username: "user".into(),
        base_url: server.uri(),
        ..Default::default()
    };
    let indexer = HdBits::new(definition(), settings, reqwest::Client::new());
    indexer.set_rate_limit(Duration::ZERO);
    indexer
}

fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

// --- HDBitsFixture ---------------------------------------------------------

async fn parse_recent_feed(feed: &str) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/torrents"))
        .and(header("content-type", "application/json"))
        .and(header("accept", "application/json"))
        .respond_with(json_response(feed))
        .mount(&server)
        .await;

    let torrents = indexer(&server).fetch_recent().await.unwrap();
    assert_eq!(torrents.len(), 2);

    let first = &torrents[0];
    let base = server.uri();
    assert_eq!(first.guid, "HDBits-257142");
    assert_eq!(
        first.title,
        "Supernatural S10E17 1080p WEB-DL DD5.1 H.264-ECI"
    );
    assert_eq!(first.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        first.download_url,
        format!("{base}/download.php?id=257142&passkey=fakekey")
    );
    assert_eq!(
        first.info_url.as_deref(),
        Some(format!("{base}/details.php?id=257142").as_str())
    );
    assert_eq!(
        first.publish_date,
        Utc.with_ymd_and_hms(2015, 4, 4, 20, 30, 46).unwrap()
    );
    assert_eq!(first.size, 1718009717);
    assert_eq!(
        first.info_hash.as_deref(),
        Some("EABC50AEF9F53CEDED84ADF14144D3368E586F3A")
    );
    assert!(first.magnet_url.as_deref().unwrap_or("").is_empty());
    assert_eq!(first.peers, Some(47));
    assert_eq!(first.seeders, Some(46));
    assert_eq!(first.tvdb_id, 78901);
    assert_eq!(first.indexer, "HdBits");
    assert_eq!(first.indexer_id, 3);
    assert_eq!(first.indexer_flags, IndexerFlags::NONE);
}

#[tokio::test]
async fn should_parse_recent_feed_from_hdbits_long_ids() {
    parse_recent_feed(LONG_IDS).await;
}

#[tokio::test]
async fn should_parse_recent_feed_from_hdbits_string_ids() {
    parse_recent_feed(STRING_IDS).await;
}

#[tokio::test]
async fn should_warn_on_wrong_passkey() {
    let server = MockServer::start().await;
    let body = json!({"status": 5, "message": "Invalid authentication credentials"}).to_string();
    Mock::given(method("POST"))
        .respond_with(json_response(&body))
        .mount(&server)
        .await;

    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Auth(ref m)
            if m == "HDBits API request returned status code AuthFailed: Invalid authentication credentials"),
        "{err:?}"
    );
    let err = indexer(&server).test().await.unwrap_err();
    assert!(matches!(err, IndexerError::Auth(_)));
}

#[tokio::test]
async fn should_report_other_api_failures_and_missing_data() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(r#"{"status":7,"message":"bad"}"#))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(matches!(err, IndexerError::Other(ref m) if m.contains("InvalidParameter: bad")));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(r#"{"status":0}"#))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(matches!(err, IndexerError::Other(ref m) if m.contains("missing result data")));
}

#[tokio::test]
async fn should_map_http_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(matches!(
        err,
        IndexerError::RequestLimitReached { retry_after: None }
    ));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(matches!(err, IndexerError::HttpStatus { status: 500, .. }));
    assert!(!err.to_string().contains("fakekey"));
}

#[tokio::test]
async fn should_flag_freeleech_and_internal() {
    let server = MockServer::start().await;
    let body = json!({"status": 0, "data": [
        {"id": 1, "name": "A", "freeleech": "yes", "type_origin": 1, "added": "2015-04-04T20:30:46+0000"},
        {"id": 2, "name": "B", "freeleech": "no", "type_origin": 0, "utadded": 1428179446}
    ]})
    .to_string();
    Mock::given(method("POST"))
        .respond_with(json_response(&body))
        .mount(&server)
        .await;
    let torrents = indexer(&server).fetch_recent().await.unwrap();
    assert_eq!(
        torrents[0].indexer_flags,
        IndexerFlags::FREELEECH | IndexerFlags::INTERNAL
    );
    assert_eq!(torrents[1].indexer_flags, IndexerFlags::NONE);
    assert_eq!(
        torrents[1].publish_date,
        Utc.timestamp_opt(1428179446, 0).unwrap()
    );
}

#[tokio::test]
async fn test_requires_results() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(r#"{"status":0,"data":[]}"#))
        .mount(&server)
        .await;
    assert!(indexer(&server).test().await.is_err());

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(LONG_IDS))
        .mount(&server)
        .await;
    indexer(&server).test().await.unwrap();
}

#[tokio::test]
async fn sends_settings_in_query_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json_response(LONG_IDS))
        .mount(&server)
        .await;
    indexer(&server).fetch_recent().await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        body,
        json!({"username": "user", "passkey": "fakekey", "category": [2, 3], "codec": [], "medium": [], "limit": 100})
    );
}

// --- settings --------------------------------------------------------------

#[test]
fn settings_defaults_names_and_validation() {
    let d = HdBitsSettings::default();
    assert_eq!(d.base_url, "https://hdbits.org");
    assert_eq!(d.categories, vec![2, 3]);
    assert!(d.validate().iter().any(|f| f.property_name == "ApiKey"));

    let s: HdBitsSettings = serde_json::from_str(
        r#"{"baseUrl":"https://hdbits.org","username":"u","apiKey":"k","categories":[1],"codecs":[5],"mediums":[6],"minimumSeeders":2}"#,
    )
    .unwrap();
    assert_eq!(s.codecs, vec![5]);
    assert_eq!(s.mediums, vec![6]);
    assert!(s.validate().is_empty());
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["apiKey"], "k");
}

// --- HDBitsRequestGeneratorFixture ----------------------------------------

const TVDB_ID: i32 = 433335;

fn generator() -> HdBitsRequestGenerator {
    HdBitsRequestGenerator::new(HdBitsSettings {
        base_url: "https://hdbits.org/".into(),
        api_key: "abc".into(),
        ..Default::default()
    })
}

fn base(tvdb_id: i32, episodes: Vec<(i32, i32)>) -> SearchCriteriaBase {
    SearchCriteriaBase {
        series: SeriesSearchInfo {
            tvdb_id,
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

fn queried_names(chain: &RequestChain, tier: usize) -> Vec<String> {
    chain
        .tier(tier)
        .iter()
        .map(|p| p[0].content_summary.clone().unwrap())
        .collect()
}

fn single_episode(tvdb_id: i32, season: i32, episodes: &[i32]) -> SearchCriteria {
    SearchCriteria::SingleEpisode(SingleEpisodeSearchCriteria {
        base: base(tvdb_id, episodes.iter().map(|e| (season, *e)).collect()),
        season_number: season,
        episode_number: episodes[0],
    })
}

#[test]
fn should_not_search_without_a_tvdb_id() {
    let results = generator().search_requests(&single_episode(0, 1, &[1]));
    assert_eq!(results.all_tiers().count(), 0);
}

#[test]
fn should_search_each_season_of_a_multi_season_search() {
    let criteria = SearchCriteria::Season(SeasonSearchCriteria {
        base: base(TVDB_ID, vec![(1, 1), (2, 1)]),
        season_number: 1,
    });
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert_eq!(names.len(), 2);
    assert!(names[0].contains(r#""season":1}"#), "{}", names[0]);
    assert!(names[1].contains(r#""season":2}"#), "{}", names[1]);
}

#[test]
fn should_search_each_episode_of_a_single_episode_search() {
    let chain = generator().search_requests(&single_episode(TVDB_ID, 1, &[1, 2]));
    let names = queried_names(&chain, 0);
    assert_eq!(names.len(), 2);
    assert!(
        names[0].contains(r#""tvdb":{"id":433335,"season":1,"episode":1}"#),
        "{}",
        names[0]
    );
    assert!(names[1].contains(r#""episode":2}"#));
    let req = &chain.tier(0)[0][0];
    assert_eq!(req.method, HttpMethod::Post);
    assert_eq!(req.url, "https://hdbits.org/api/torrents");
    assert!(req.body.as_deref().unwrap().contains(r#""passkey":"abc""#));
    assert!(!names[0].contains("abc"));
}

#[test]
fn should_search_daily_by_air_date_and_year() {
    let criteria = SearchCriteria::DailyEpisode(DailyEpisodeSearchCriteria {
        base: base(TVDB_ID, vec![(2015, 1)]),
        air_date: NaiveDate::from_ymd_opt(2015, 4, 4).unwrap(),
    });
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert_eq!(names.len(), 1);
    assert!(names[0].contains(r#""search":"2015-04-04""#));
    assert!(names[0].contains(r#""tvdb":{"id":433335}"#));

    let criteria = SearchCriteria::DailySeason(DailySeasonSearchCriteria {
        base: base(TVDB_ID, vec![(2015, 1)]),
        year: 2015,
    });
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert!(names[0].contains(r#""search":"2015-""#));
}

#[test]
fn should_search_anime_season_per_season() {
    let criteria = SearchCriteria::AnimeSeason(AnimeSeasonSearchCriteria {
        base: base(TVDB_ID, vec![(1, 1), (1, 2)]),
        season_number: 1,
        season_scene_titles: vec![],
    });
    let names = queried_names(&generator().search_requests(&criteria), 0);
    assert_eq!(names.len(), 1);
    assert!(names[0].contains(r#""season":1}"#));
}

// Upstream builds these queries but never adds them to the chain, so it
// sends nothing for anime episode searches; the fix searches per episode.
#[test]
fn should_search_anime_episodes_per_episode() {
    let criteria = SearchCriteria::AnimeEpisode(AnimeEpisodeSearchCriteria {
        base: base(TVDB_ID, vec![(1, 1), (1, 2)]),
        season_number: 1,
        episode_number: 1,
        absolute_episode_number: 1,
        is_season_search: false,
    });
    let chain = generator().search_requests(&criteria);
    assert_eq!(chain.tiers(), 1);
    let names = queried_names(&chain, 0);
    assert_eq!(names.len(), 2);
    assert!(
        names[0].contains(&format!(
            r#""tvdb":{{"id":{TVDB_ID},"season":1,"episode":1}}"#
        )),
        "{}",
        names[0]
    );
    assert!(
        names[1].contains(r#""season":1,"episode":2}"#),
        "{}",
        names[1]
    );

    let criteria = SearchCriteria::AnimeEpisode(AnimeEpisodeSearchCriteria {
        base: base(0, vec![(1, 1)]),
        season_number: 1,
        episode_number: 1,
        absolute_episode_number: 1,
        is_season_search: false,
    });
    assert_eq!(
        generator().search_requests(&criteria).all_tiers().count(),
        0,
        "no tvdb id, no search"
    );
}

#[test]
fn should_not_search_specials_like_upstream() {
    let criteria = SearchCriteria::Special(SpecialEpisodeSearchCriteria {
        base: base(TVDB_ID, vec![(0, 1)]),
        episode_query_titles: vec!["x".into()],
    });
    assert_eq!(
        generator().search_requests(&criteria).all_tiers().count(),
        0
    );
}

#[test]
fn recent_request_has_no_search_parameters() {
    let names = queried_names(&generator().recent_requests(), 0);
    assert_eq!(
        names,
        vec![
            r#"{"username":"","passkey":"(removed)","category":[2,3],"codec":[],"medium":[],"limit":100}"#
        ]
    );
}
