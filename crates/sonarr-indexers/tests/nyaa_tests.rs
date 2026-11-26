//! Ports of upstream `NyaaFixture` and `NyaaRequestGeneratorFixture`.

use chrono::{TimeZone, Utc};
use sonarr_indexers::nyaa::{Nyaa, NyaaRequestGenerator, NyaaSettings};
use sonarr_indexers::rss_util::{IndexerContext, RequestGenerator, RssIndexerCore};
use sonarr_indexers::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DownloadProtocol, Indexer,
    SearchCriteria, SearchCriteriaBase, SeasonSearchCriteria, SingleEpisodeSearchCriteria,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

fn base(titles: &[&str]) -> SearchCriteriaBase {
    SearchCriteriaBase {
        scene_titles: titles.iter().map(|t| t.to_string()).collect(),
        ..Default::default()
    }
}

fn generator(standard: bool) -> NyaaRequestGenerator {
    NyaaRequestGenerator {
        settings: NyaaSettings {
            base_url: "http://127.0.0.1:1234/".into(),
            anime_standard_format_search: standard,
            ..Default::default()
        },
    }
}

fn season_criteria() -> SearchCriteria {
    SearchCriteria::Season(SeasonSearchCriteria {
        base: base(&["Naruto Shippuuden"]),
        season_number: 1,
    })
}

fn anime_criteria() -> SearchCriteria {
    SearchCriteria::AnimeEpisode(AnimeEpisodeSearchCriteria {
        base: base(&["Naruto Shippuuden"]),
        absolute_episode_number: 9,
        season_number: 1,
        episode_number: 9,
        is_season_search: false,
    })
}

fn anime_season_criteria(titles: &[&str], season_titles: &[&str]) -> SearchCriteria {
    SearchCriteria::AnimeSeason(AnimeSeasonSearchCriteria {
        base: base(titles),
        season_number: 3,
        season_scene_titles: season_titles.iter().map(|t| t.to_string()).collect(),
    })
}

fn urls(chain: &sonarr_indexers::rss_util::RequestChain, tier: usize) -> Vec<String> {
    chain
        .tier(tier)
        .iter()
        .filter_map(|p| p.first().map(|r| r.url.clone()))
        .collect()
}

#[tokio::test]
async fn should_parse_2021_recent_feed_from_nyaa() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(query_param("page", "rss"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("nyaa/Nyaa2021.xml")))
        .mount(&server)
        .await;

    let settings = NyaaSettings {
        base_url: server.uri(),
        ..Default::default()
    };
    let nyaa = Nyaa::with_core(
        settings,
        RssIndexerCore::with_client(reqwest::Client::new(), IndexerContext::new(1, "Nyaa")),
    );
    let releases = nyaa.fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 3);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "[Foxy-Subs] Mahouka Koukou no Yuutousei - 08 [720p] [3194D881].mkv"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(r.download_url, "https://nyaa.si/download/1424896.torrent");
    assert_eq!(r.info_url.as_deref(), Some("https://nyaa.si/view/1424896"));
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.indexer, "Nyaa");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2021, 8, 24, 22, 18, 46).unwrap()
    );
    assert_eq!(r.size, 639211930);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.seeders, Some(4));
    assert_eq!(r.peers, Some(3 + 4));

    nyaa.test().await.unwrap();
}

#[test]
fn should_not_search_season() {
    let results = generator(false).search_requests(&season_criteria());
    assert_eq!(results.all_tiers().count(), 0);
}

#[test]
fn should_search_season() {
    let results = generator(true).search_requests(&season_criteria());
    assert_eq!(results.all_tiers().count(), 1);
    let url = &results.first_request().unwrap().url;
    assert!(url.contains("term=Naruto+Shippuuden+s01"), "{url}");
}

#[test]
fn should_use_only_absolute_numbering_for_anime_search() {
    let results = generator(false).search_requests(&anime_criteria());
    let pages = urls(&results, 0);
    assert_eq!(pages.len(), 2);
    assert!(pages[0].contains("term=Naruto+Shippuuden+9"));
    assert!(pages[1].contains("term=Naruto+Shippuuden+09"));
}

#[test]
fn should_also_use_standard_numbering_for_anime_search() {
    let results = generator(true).search_requests(&anime_criteria());
    let pages = urls(&results, 0);
    assert_eq!(pages.len(), 3);
    assert!(pages[0].contains("term=Naruto+Shippuuden+9"));
    assert!(pages[1].contains("term=Naruto+Shippuuden+09"));
    assert!(pages[2].contains("term=Naruto+Shippuuden+s01e09"));
}

#[test]
fn should_search_by_standard_season_number() {
    let results =
        generator(true).search_requests(&anime_season_criteria(&["Naruto Shippuuden"], &[]));
    assert_eq!(results.all_tiers().count(), 1);
    let url = &results.first_request().unwrap().url;
    assert!(url.contains("term=Naruto+Shippuuden+s03"), "{url}");
}

#[test]
fn should_search_season_title_alias_without_the_season_number() {
    let results = generator(true).search_requests(&anime_season_criteria(
        &["Naruto Shippuuden"],
        &["Naruto Shippuuden"],
    ));
    let pages = urls(&results, 0);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains("term=Naruto+Shippuuden"));
    assert!(!pages[0].contains("s03"));
}

#[test]
fn should_search_season_title_alias_when_standard_format_search_is_disabled() {
    let results = generator(false).search_requests(&anime_season_criteria(
        &["Naruto Shippuuden"],
        &["Naruto Shippuuden"],
    ));
    let pages = urls(&results, 0);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains("term=Naruto+Shippuuden"));
    assert!(!pages[0].contains("s03"));
}

#[test]
fn should_only_search_the_season_title_without_the_season_number() {
    let results = generator(true).search_requests(&anime_season_criteria(
        &["Naruto", "Naruto Shippuuden"],
        &["Naruto Shippuuden"],
    ));
    let pages = urls(&results, 0);
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().any(|p| p.contains("term=Naruto+s03")));
    assert!(pages
        .iter()
        .any(|p| p.contains("term=Naruto+Shippuuden") && !p.contains("s03")));
}

#[test]
fn should_build_recent_and_single_episode_urls() {
    let g = generator(true);
    assert_eq!(
        g.recent_requests().first_request().unwrap().url,
        "http://127.0.0.1:1234/?page=rss&cats=1_0&filter=1"
    );
    let results = g.search_requests(&SearchCriteria::SingleEpisode(
        SingleEpisodeSearchCriteria {
            base: base(&["My Show"]),
            season_number: 2,
            episode_number: 5,
        },
    ));
    assert_eq!(
        results.first_request().unwrap().url,
        "http://127.0.0.1:1234/?page=rss&cats=1_0&filter=1&term=My+Show+s02e05"
    );
}

#[test]
fn should_validate_settings() {
    let s = NyaaSettings {
        base_url: "https://nyaa.si".into(),
        ..Default::default()
    };
    assert!(s.validate().is_valid());
    assert!(!NyaaSettings::default().validate().is_valid());
    let parsed: NyaaSettings =
        serde_json::from_str(r#"{"baseUrl":"https://nyaa.si","animeStandardFormatSearch":true}"#)
            .unwrap();
    assert!(parsed.anime_standard_format_search);
    assert_eq!(parsed.additional_parameters, "&cats=1_0&filter=1");
}
