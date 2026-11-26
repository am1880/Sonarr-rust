//! Ports of upstream `FanzubFixture` and `FanzubRequestGeneratorFixture`.

use chrono::{TimeZone, Utc};
use sonarr_indexers::fanzub::{Fanzub, FanzubRequestGenerator, FanzubSettings};
use sonarr_indexers::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DownloadProtocol, Indexer,
    SearchCriteria, SearchCriteriaBase, SeasonSearchCriteria,
};
use sonarr_indexers::{IndexerDefinition, RequestGenerator};
use wiremock::matchers::{method, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

#[tokio::test]
async fn should_parse_recent_feed_from_fanzub() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("cat", "anime"))
        .and(query_param("max", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("fanzub/fanzub.xml")))
        .mount(&server)
        .await;

    let settings = FanzubSettings {
        base_url: format!("{}/rss/", server.uri()),
        ..Default::default()
    };
    let indexer = Fanzub::new(
        IndexerDefinition::new(1, "Fanzub"),
        settings,
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    let releases = indexer.fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 3);
    let r = &releases[0];
    assert_eq!(r.title, "[Vivid] Hanayamata - 10 [A33D6606]");
    assert_eq!(r.download_protocol, DownloadProtocol::Usenet);
    assert_eq!(
        r.download_url,
        "http://fanzub.com/nzb/296464/Vivid%20Hanayamata%20-%2010.nzb"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.indexer, "Fanzub");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2014, 9, 13, 12, 56, 53).unwrap()
    );
    assert_eq!(r.size, 556246858);
    assert_eq!(r.seeders, None);

    indexer.test().await.unwrap();
}

fn base() -> SearchCriteriaBase {
    SearchCriteriaBase {
        scene_titles: vec!["Naruto Shippuuden".into()],
        ..Default::default()
    }
}

fn generator(standard: bool) -> FanzubRequestGenerator {
    FanzubRequestGenerator::new(FanzubSettings {
        base_url: "http://127.0.0.1:1234/".into(),
        anime_standard_format_search: standard,
        ..Default::default()
    })
}

fn season_criteria() -> SearchCriteria {
    SearchCriteria::Season(SeasonSearchCriteria {
        base: base(),
        season_number: 1,
    })
}

fn anime_criteria() -> SearchCriteria {
    SearchCriteria::AnimeEpisode(AnimeEpisodeSearchCriteria {
        base: base(),
        absolute_episode_number: 9,
        season_number: 1,
        episode_number: 9,
        is_season_search: false,
    })
}

fn anime_season_criteria() -> SearchCriteria {
    SearchCriteria::AnimeSeason(AnimeSeasonSearchCriteria {
        base: base(),
        season_number: 3,
        season_scene_titles: Vec::new(),
    })
}

fn single_url(criteria: &SearchCriteria, standard: bool) -> String {
    let results = generator(standard).search_requests(criteria);
    assert_eq!(results.all_tiers().count(), 1);
    results
        .first_request()
        .map(|r| r.url.clone())
        .unwrap_or_default()
}

#[test]
fn should_not_search_season() {
    let results = generator(false).search_requests(&season_criteria());
    assert_eq!(results.all_tiers().count(), 0);
}

#[test]
fn should_search_season() {
    let url = single_url(&season_criteria(), true);
    assert!(
        url.contains("q=\"Naruto+Shippuuden%20S01\"|\"Naruto+Shippuuden%20-%20S01\""),
        "{url}"
    );
}

#[test]
fn should_use_only_absolute_numbering_for_anime_search() {
    let url = single_url(&anime_criteria(), false);
    assert!(
        url.contains("q=\"Naruto+Shippuuden%2009\"|\"Naruto+Shippuuden%20-%2009\""),
        "{url}"
    );
}

#[test]
fn should_also_use_standard_numbering_for_anime_search() {
    let url = single_url(&anime_criteria(), true);
    assert!(
        url.contains("q=\"Naruto+Shippuuden%2009\"|\"Naruto+Shippuuden%20-%2009\"|\"Naruto+Shippuuden%20S01E09\"|\"Naruto+Shippuuden%20-%20S01E09\""),
        "{url}"
    );
}

#[test]
fn should_search_by_standard_season_number() {
    let url = single_url(&anime_season_criteria(), true);
    assert!(
        url.contains("q=\"Naruto+Shippuuden%20S03\"|\"Naruto+Shippuuden%20-%20S03\""),
        "{url}"
    );
}

#[test]
fn should_validate_settings() {
    assert!(FanzubSettings::default().validate().is_valid());
    let bad = FanzubSettings {
        base_url: "fanzub.com".into(),
        ..Default::default()
    };
    assert!(!bad.validate().is_valid());
}
