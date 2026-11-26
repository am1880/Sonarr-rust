//! Port of upstream `NewznabCapabilitiesProviderFixture`.

mod newznab_common;

use newznab_common::*;
use sonarr_indexers::newznab::{NewznabCapabilitiesProvider, NewznabSettings};
use sonarr_indexers::IndexerError;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Fixture {
    server: MockServer,
    settings: NewznabSettings,
    subject: NewznabCapabilitiesProvider,
    caps: String,
}

impl Fixture {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let settings = NewznabSettings {
            base_url: server.uri(),
            ..Default::default()
        };
        Self {
            server,
            settings,
            subject: NewznabCapabilitiesProvider::new(reqwest::Client::new()),
            caps: fixture("newznab/newznab_caps.xml"),
        }
    }

    async fn given_caps_response(&self, caps: &str) {
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(caps))
            .mount(&self.server)
            .await;
    }
}

#[tokio::test]
async fn should_not_request_same_caps_twice() {
    let f = Fixture::new().await;
    f.given_caps_response(&f.caps).await;

    f.subject.get_capabilities(&f.settings).await.unwrap();
    f.subject.get_capabilities(&f.settings).await.unwrap();

    assert_eq!(f.server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn should_report_pagesize() {
    let f = Fixture::new().await;
    f.given_caps_response(&f.caps).await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    assert_eq!(caps.default_page_size, 25);
    assert_eq!(caps.max_page_size, 60);
}

#[tokio::test]
async fn should_use_default_pagesize_if_missing() {
    let f = Fixture::new().await;
    f.given_caps_response(&f.caps.replace("<limits", "<abclimits"))
        .await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    assert_eq!(caps.default_page_size, 100);
    assert_eq!(caps.max_page_size, 100);
}

#[tokio::test]
async fn should_throw_if_failed_to_get() {
    let f = Fixture::new().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&f.server)
        .await;

    let err = f.subject.get_capabilities(&f.settings).await.unwrap_err();
    assert!(
        matches!(err, IndexerError::HttpStatus { status: 500, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn should_throw_if_xml_invalid() {
    let f = Fixture::new().await;
    f.given_caps_response(&f.caps.replace("<limits", "<>"))
        .await;

    let err = f.subject.get_capabilities(&f.settings).await.unwrap_err();
    assert!(matches!(err, IndexerError::Parse(_)), "{err:?}");
}

#[tokio::test]
async fn should_not_throw_on_xml_data_unexpected() {
    let f = Fixture::new().await;
    f.given_caps_response(&f.caps.replace("5030", "asdf")).await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    // Falls back to the defaults.
    assert_eq!(caps.default_page_size, 100);
    assert!(caps.categories.is_empty());
}

#[tokio::test]
async fn should_use_default_searchengine_if_missing() {
    let f = Fixture::new().await;
    f.given_caps_response(&f.caps).await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    assert_eq!(caps.text_search_engine, "sphinx");
    assert_eq!(caps.tv_text_search_engine, "sphinx");
}

#[tokio::test]
async fn should_use_specified_searchengine() {
    let f = Fixture::new().await;
    f.given_caps_response(
        &f.caps
            .replace("<search ", "<search searchEngine=\"raw\" ")
            .replace("<tv-search ", "<tv-search searchEngine=\"raw2\" "),
    )
    .await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    assert_eq!(caps.text_search_engine, "raw");
    assert_eq!(caps.tv_text_search_engine, "raw2");
}

// --- Additional coverage ---------------------------------------------------

#[tokio::test]
async fn parses_categories_and_search_params() {
    let f = Fixture::new().await;
    f.given_caps_response(
        r#"<caps><searching>
            <search available="yes" supportedParams="q"/>
            <tv-search available="yes" supportedParams="q,tvdbid,season,ep"/>
           </searching>
           <categories><category id="5000" name="TV" description="tv">
             <subcat id="5070" name="Anime"/></category></categories></caps>"#,
    )
    .await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    assert_eq!(
        caps.supported_search_parameters,
        Some(vec!["q".to_string()])
    );
    assert_eq!(
        caps.supported_tv_search_parameters,
        Some(["q", "tvdbid", "season", "ep"].map(String::from).to_vec())
    );
    assert!(caps.supports_aggregate_id_search);
    assert_eq!(caps.categories.len(), 1);
    assert_eq!(caps.categories[0].description, "tv");
    assert_eq!(caps.categories[0].subcategories[0].id, 5070);
}

#[tokio::test]
async fn unavailable_searches_are_none() {
    let f = Fixture::new().await;
    f.given_caps_response(r#"<caps><searching><search available="no"/></searching></caps>"#)
        .await;

    let caps = f.subject.get_capabilities(&f.settings).await.unwrap();
    assert_eq!(caps.supported_search_parameters, None);
    assert_eq!(caps.supported_tv_search_parameters, None);
    assert!(!caps.supports_aggregate_id_search);
}

#[tokio::test]
async fn api_key_errors_are_not_swallowed() {
    let f = Fixture::new().await;
    f.given_caps_response(&fixture("newznab/unauthorized.xml"))
        .await;

    let err = f.subject.get_capabilities(&f.settings).await.unwrap_err();
    assert!(matches!(err, IndexerError::Auth(_)), "{err:?}");

    // Failures are not cached.
    let _ = f.subject.get_capabilities(&f.settings).await;
    assert_eq!(f.server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn sends_api_key_and_path() {
    let mut f = Fixture::new().await;
    f.given_caps_response(&f.caps).await;
    f.settings.api_key = "secret".into();
    f.settings.api_path = "/api/v1/api/".into();

    f.subject.get_capabilities(&f.settings).await.unwrap();

    let requests = f.server.received_requests().await.unwrap();
    assert_eq!(requests[0].url.path(), "/api/v1/api");
    assert_eq!(requests[0].url.query(), Some("t=caps&apikey=secret"));
}
