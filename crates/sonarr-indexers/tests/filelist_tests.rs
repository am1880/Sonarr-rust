//! Ported from upstream `NzbDrone.Core.Test/IndexerTests/FileListTests`.

use std::time::Duration;

use chrono::{Local, NaiveDate, TimeZone, Utc};
use sonarr_indexers::common::HttpMethod;
use sonarr_indexers::filelist::{FileList, FileListRequestGenerator, FileListSettings};
use sonarr_indexers::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DailyEpisodeSearchCriteria,
    DailySeasonSearchCriteria, DownloadProtocol, Indexer, IndexerError, IndexerFlags,
    SearchCriteria, SearchCriteriaBase, SearchEpisodeInfo, SearchMode, SeasonSearchCriteria,
    SeriesSearchInfo, SingleEpisodeSearchCriteria, SpecialEpisodeSearchCriteria,
};
use sonarr_indexers::{IndexerDefinition, RequestChain, RequestGenerator};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const RECENT_FEED: &str = include_str!("fixtures/filelist/RecentFeed.json");

fn settings(base_url: &str) -> FileListSettings {
    FileListSettings {
        username: "someuser".into(),
        passkey: "somepass".into(),
        base_url: base_url.into(),
        ..Default::default()
    }
}

fn indexer(server: &MockServer) -> FileList {
    let indexer = FileList::new(
        IndexerDefinition {
            id: 9,
            name: "FileList".into(),
            ..Default::default()
        },
        settings(&server.uri()),
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(Duration::ZERO);
    indexer
}

fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

// --- FileListFixture -------------------------------------------------------

#[tokio::test]
async fn should_parse_recent_feed_from_filelist() {
    let server = MockServer::start().await;
    // "someuser:somepass"
    Mock::given(method("GET"))
        .and(path("/api.php"))
        .and(query_param("action", "latest-torrents"))
        .and(query_param("category", "23,21,27"))
        .and(header("authorization", "Basic c29tZXVzZXI6c29tZXBhc3M="))
        .and(header("accept", "application/json"))
        .respond_with(json_response(RECENT_FEED))
        .expect(1)
        .mount(&server)
        .await;

    let releases = indexer(&server).fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 2);

    let t = &releases[0];
    let base = server.uri();
    assert_eq!(t.guid, "FileList-1234");
    assert_eq!(t.title, "Mankind.Divided.2019.S01E01.1080p.WEB-DL");
    assert_eq!(t.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        t.download_url,
        format!("{base}/download.php?id=1234&passkey=somepass")
    );
    assert_eq!(
        t.info_url.as_deref(),
        Some(format!("{base}/details.php?id=1234").as_str())
    );
    assert!(t.comment_url.as_deref().unwrap_or("").is_empty());
    assert_eq!(t.indexer, "FileList");
    // upstream: DateTime.Parse("2019-01-22 22:20:19").ToUniversalTime() (host local time)
    let naive = NaiveDate::from_ymd_opt(2019, 1, 22)
        .unwrap()
        .and_hms_opt(22, 20, 19)
        .unwrap();
    let expected = Local
        .from_local_datetime(&naive)
        .earliest()
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(t.publish_date, expected);
    assert_eq!(t.size, 830512414);
    assert_eq!(t.info_hash, None);
    assert_eq!(t.magnet_url, None);
    assert_eq!(t.peers, Some(2 + 12));
    assert_eq!(t.seeders, Some(12));
    assert_eq!(t.imdb_id.as_deref(), Some("tt1232322"));
    assert_eq!(t.indexer_flags, IndexerFlags::NONE);
}

#[tokio::test]
async fn should_reject_non_json_content_type() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<html/>", "text/html"))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Other(ref m) if m.contains("Unexpected response header 'text/html'")),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_map_http_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "30"))
        .mount(&server)
        .await;
    let err = indexer(&server).fetch_recent().await.unwrap_err();
    assert!(matches!(
        err,
        IndexerError::RequestLimitReached { retry_after: Some(d) } if d == Duration::from_secs(30)
    ));

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let err = indexer(&server).test().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Auth(ref m) if m.contains("invalid credentials") && m.contains("403")),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_flag_freeleech_and_internal() {
    let server = MockServer::start().await;
    let body = r#"[{"id":"5","name":"X","freeleech":1,"internal":true,"imdb":"tt12","upload_date":"2019-01-22 22:20:19","seeders":1,"leechers":0,"size":1}]"#;
    Mock::given(method("GET"))
        .respond_with(json_response(body))
        .mount(&server)
        .await;
    let releases = indexer(&server).fetch_recent().await.unwrap();
    assert_eq!(
        releases[0].indexer_flags,
        IndexerFlags::FREELEECH | IndexerFlags::INTERNAL
    );
    assert_eq!(releases[0].imdb_id.as_deref(), Some("tt0000012"));
    assert_eq!(releases[0].guid, "FileList-5");
}

#[tokio::test]
async fn test_requires_results() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_response("[]"))
        .mount(&server)
        .await;
    assert!(matches!(
        indexer(&server).test().await,
        Err(IndexerError::Other(_))
    ));

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_response(RECENT_FEED))
        .mount(&server)
        .await;
    indexer(&server).test().await.unwrap();
}

#[tokio::test]
async fn search_falls_back_to_names_when_imdb_returns_nothing() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("type", "imdb"))
        .respond_with(json_response("[]"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("type", "name"))
        .and(query_param("query", "Series Title"))
        .respond_with(json_response(RECENT_FEED))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("type", "name"))
        .and(query_param("query", "Other & Title"))
        .respond_with(json_response("[]"))
        .expect(1)
        .mount(&server)
        .await;
    let releases = indexer(&server)
        .search(&single_episode(SearchMode::Default))
        .await
        .unwrap();
    assert_eq!(releases.len(), 2);
}

// --- settings --------------------------------------------------------------

#[test]
fn settings_defaults_names_and_validation() {
    let d = FileListSettings::default();
    assert_eq!(d.base_url, "https://filelist.io");
    assert_eq!(d.categories, vec![23, 21, 27]);
    assert!(d.anime_categories.is_empty());
    let failures = d.validate();
    assert!(failures.iter().any(|f| f.property_name == "Username"));
    assert!(failures.iter().any(|f| f.property_name == "Passkey"));

    let mut s: FileListSettings = serde_json::from_str(
        r#"{"username":"u","passkey":"p","baseUrl":"https://filelist.io","categories":[],"animeCategories":[24]}"#,
    )
    .unwrap();
    assert!(s.validate().is_empty());
    s.anime_categories.clear();
    assert!(s
        .validate()
        .iter()
        .any(|f| f.error_message == "Either 'Categories' or 'Anime Categories' must be provided"));
    let v = serde_json::to_value(&s).unwrap();
    assert!(v.get("animeCategories").is_some());
}

// --- request generator -----------------------------------------------------

fn generator() -> FileListRequestGenerator {
    let mut s = settings("https://filelist.io/");
    s.anime_categories = vec![24];
    FileListRequestGenerator::new(s)
}

fn base(mode: SearchMode, episodes: Vec<(i32, i32)>) -> SearchCriteriaBase {
    SearchCriteriaBase {
        series: SeriesSearchInfo {
            imdb_id: Some("tt1234567".into()),
            ..Default::default()
        },
        scene_titles: vec![" Series Title ".into(), "Other & Title".into()],
        episodes: episodes
            .into_iter()
            .map(|(s, e)| SearchEpisodeInfo {
                season_number: s,
                episode_number: e,
                ..Default::default()
            })
            .collect(),
        search_mode: mode,
        ..Default::default()
    }
}

fn single_episode(mode: SearchMode) -> SearchCriteria {
    SearchCriteria::SingleEpisode(SingleEpisodeSearchCriteria {
        base: base(mode, vec![(1, 2)]),
        season_number: 1,
        episode_number: 2,
    })
}

fn urls(chain: &RequestChain, tier: usize) -> Vec<String> {
    chain.tier(tier).iter().map(|p| p[0].url.clone()).collect()
}

const PREFIX: &str = "https://filelist.io/api.php?action=search-torrents";

#[test]
fn recent_request_combines_distinct_categories() {
    let mut s = settings("https://filelist.io/");
    s.anime_categories = vec![24, 21];
    let chain = FileListRequestGenerator::new(s).recent_requests();
    let req = &chain.tier(0)[0][0];
    assert_eq!(
        req.url,
        "https://filelist.io/api.php?action=latest-torrents&category=23,21,27,24"
    );
    assert_eq!(req.method, HttpMethod::Get);
    assert_eq!(req.accept.as_deref(), Some("application/json"));
    assert_eq!(
        req.basic_auth,
        Some(("someuser".to_string(), "somepass".to_string()))
    );
    assert!(!format!("{req:?}").contains("somepass"));
}

#[test]
fn no_requests_without_categories() {
    let mut s = settings("https://filelist.io");
    s.categories.clear();
    let g = FileListRequestGenerator::new(s);
    assert_eq!(g.recent_requests().all_tiers().count(), 0);
    assert_eq!(
        g.search_requests(&single_episode(SearchMode::Default))
            .all_tiers()
            .count(),
        0
    );
}

#[test]
fn single_episode_default_searches_imdb_then_names() {
    let chain = generator().search_requests(&single_episode(SearchMode::Default));
    assert_eq!(chain.tiers(), 2);
    assert_eq!(
        urls(&chain, 0),
        vec![format!(
            "{PREFIX}&category=23,21,27&type=imdb&query=tt1234567&season=1&episode=2"
        )]
    );
    assert_eq!(
        urls(&chain, 1),
        vec![
            format!("{PREFIX}&category=23,21,27&type=name&query=Series%20Title&season=1&episode=2"),
            format!(
                "{PREFIX}&category=23,21,27&type=name&query=Other%20%26%20Title&season=1&episode=2"
            ),
        ]
    );
}

#[test]
fn single_episode_search_modes() {
    let chain = generator().search_requests(&single_episode(SearchMode::SearchId));
    assert_eq!(chain.tiers(), 2);
    assert_eq!(urls(&chain, 0).len(), 1);
    assert!(urls(&chain, 1).is_empty());

    let chain = generator().search_requests(&single_episode(SearchMode::SearchTitle));
    assert_eq!(chain.tiers(), 2);
    let tier0 = urls(&chain, 0);
    assert_eq!(tier0.len(), 2);
    assert!(tier0.iter().all(|u| u.contains("type=name")));
    assert!(urls(&chain, 1).is_empty());
}

#[test]
fn names_only_when_no_imdb_id() {
    let mut criteria = single_episode(SearchMode::Default);
    if let SearchCriteria::SingleEpisode(c) = &mut criteria {
        c.base.series.imdb_id = None;
    }
    let chain = generator().search_requests(&criteria);
    // the first tier stays empty, so no second tier is started
    assert_eq!(chain.tiers(), 1);
    assert_eq!(urls(&chain, 0).len(), 2);
}

#[test]
fn season_search() {
    let criteria = SearchCriteria::Season(SeasonSearchCriteria {
        base: base(SearchMode::Default, vec![(3, 1)]),
        season_number: 3,
    });
    let chain = generator().search_requests(&criteria);
    assert_eq!(
        urls(&chain, 0),
        vec![format!(
            "{PREFIX}&category=23,21,27&type=imdb&query=tt1234567&season=3"
        )]
    );
    assert_eq!(urls(&chain, 1).len(), 2);
    assert!(urls(&chain, 1)[0].ends_with("&type=name&query=Series%20Title&season=3"));
}

#[test]
fn anime_episode_search_tiers() {
    let criteria = SearchCriteria::AnimeEpisode(AnimeEpisodeSearchCriteria {
        base: base(SearchMode::Default, vec![(2, 5)]),
        season_number: 2,
        episode_number: 5,
        absolute_episode_number: 30,
        is_season_search: false,
    });
    let chain = generator().search_requests(&criteria);
    assert_eq!(chain.tiers(), 4);
    assert_eq!(
        urls(&chain, 0),
        vec![format!(
            "{PREFIX}&category=24&type=imdb&query=tt1234567&season=0&episode=30"
        )]
    );
    assert_eq!(
        urls(&chain, 1),
        vec![format!(
            "{PREFIX}&category=24&type=imdb&query=tt1234567&season=2&episode=5"
        )]
    );
    assert_eq!(urls(&chain, 2).len(), 2);
    assert!(urls(&chain, 2)[0].ends_with("&type=name&query=Series%20Title&season=0&episode=30"));
    assert!(urls(&chain, 3)[1].ends_with("&type=name&query=Other%20%26%20Title&season=2&episode=5"));
}

#[test]
fn anime_season_search_tiers() {
    let criteria = SearchCriteria::AnimeSeason(AnimeSeasonSearchCriteria {
        base: base(SearchMode::Default, vec![(2, 5)]),
        season_number: 2,
        season_scene_titles: vec![],
    });
    let chain = generator().search_requests(&criteria);
    assert_eq!(chain.tiers(), 2);
    assert_eq!(
        urls(&chain, 0),
        vec![format!(
            "{PREFIX}&category=24&type=imdb&query=tt1234567&season=2"
        )]
    );
    assert_eq!(urls(&chain, 1).len(), 2);
}

#[test]
fn anime_searches_need_anime_categories() {
    let g = FileListRequestGenerator::new(settings("https://filelist.io"));
    let criteria = SearchCriteria::AnimeSeason(AnimeSeasonSearchCriteria {
        base: base(SearchMode::Default, vec![(2, 5)]),
        season_number: 2,
        season_scene_titles: vec![],
    });
    assert_eq!(g.search_requests(&criteria).all_tiers().count(), 0);
}

#[test]
fn daily_and_special_searches_are_not_supported() {
    let g = generator();
    let daily = SearchCriteria::DailyEpisode(DailyEpisodeSearchCriteria {
        base: base(SearchMode::Default, vec![(2019, 1)]),
        air_date: NaiveDate::from_ymd_opt(2019, 1, 22).unwrap(),
    });
    let daily_season = SearchCriteria::DailySeason(DailySeasonSearchCriteria {
        base: base(SearchMode::Default, vec![(2019, 1)]),
        year: 2019,
    });
    let special = SearchCriteria::Special(SpecialEpisodeSearchCriteria {
        base: base(SearchMode::Default, vec![(0, 1)]),
        episode_query_titles: vec!["x".into()],
    });
    for c in [daily, daily_season, special] {
        assert_eq!(g.search_requests(&c).all_tiers().count(), 0);
    }
}
