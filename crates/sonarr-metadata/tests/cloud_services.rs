//! Scene mapping, daily series and TheXEM client tests. Ported from
//! upstream `SceneMappingProxyFixture` and `DailySeriesDataProxyFixture`
//! (live-API integration tests upstream); the scene-mapping and daily-series
//! fixtures are trimmed real responses from services.sonarr.tv, the XEM
//! fixtures are hand-written in TheXEM's response shape.

use std::collections::HashSet;

use sonarr_metadata::{
    CloudUrls, DailySeriesDataProxy, DailySeriesSource, MetadataError, SceneMappingProxy,
    SceneMappingSource, XemProxy, XemSource,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn json(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

async fn server() -> (MockServer, CloudUrls) {
    let server = MockServer::start().await;
    let urls = CloudUrls::with_single_base(&server.uri()).unwrap();
    (server, urls)
}

#[tokio::test]
async fn fetch_should_return_list_of_mappings() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/services/scenemapping"))
        .respond_with(json(include_str!("fixtures/scenemapping.json")))
        .expect(1)
        .mount(&server)
        .await;

    let mappings = SceneMappingProxy::with_client(reqwest::Client::new(), urls)
        .fetch()
        .await
        .unwrap();

    assert_eq!(mappings.len(), 9);
    assert!(mappings.iter().all(|m| m
        .search_term
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())));
    assert!(mappings
        .iter()
        .all(|m| m.title.as_deref().is_some_and(|s| !s.trim().is_empty())));
    assert!(mappings.iter().any(|m| m.season_number.unwrap_or(-1) > 0));

    let animaniacs = &mappings[0];
    assert_eq!(
        animaniacs.mapping_id.as_deref(),
        Some("s-5ff34ab202a31eed604226de")
    );
    assert_eq!(animaniacs.tvdb_id, 72879);
    assert_eq!(animaniacs.season_number, Some(6));
    assert_eq!(animaniacs.scene_season_number, Some(6));
    assert_eq!(animaniacs.scene_origin.as_deref(), Some("tvdb"));
    assert_eq!(animaniacs.comment.as_deref(), Some("NTb/CHX/BTW"));
    assert_eq!(
        animaniacs.filter_regex.as_deref(),
        Some("-(?:NTb|CHX|BTW)$")
    );
    assert_eq!(animaniacs.search_mode, None);

    let adventure_time = mappings.iter().find(|m| m.tvdb_id == 152831).unwrap();
    assert_eq!(
        adventure_time.title.as_deref(),
        Some("Adventure Time With Finn and Jake")
    );
    assert_eq!(
        adventure_time.search_term.as_deref(),
        Some("Adventure Time")
    );
    assert_eq!(adventure_time.season_number, Some(-1));
    assert_eq!(adventure_time.scene_season_number, None);
}

#[tokio::test]
async fn scene_mapping_http_error_propagates() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = SceneMappingProxy::with_client(reqwest::Client::new(), urls)
        .fetch()
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::Http(_)));
}

#[tokio::test]
async fn should_get_list_of_daily_series() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/services/dailyseries"))
        .respond_with(json(include_str!("fixtures/dailyseries.json")))
        .mount(&server)
        .await;

    let list = DailySeriesDataProxy::with_client(reqwest::Client::new(), urls)
        .get_daily_series_ids()
        .await;
    assert_eq!(list, vec![70336, 71256, 71424, 71753, 71998]);
    assert_eq!(list.iter().collect::<HashSet<_>>().len(), list.len());
}

#[tokio::test]
async fn daily_series_failure_returns_empty() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(502))
        .mount(&server)
        .await;
    let list = DailySeriesDataProxy::with_client(reqwest::Client::new(), urls)
        .get_daily_series_ids()
        .await;
    assert!(list.is_empty());

    // Connection refused.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let urls = CloudUrls::with_single_base(&format!("http://127.0.0.1:{port}")).unwrap();
    let list = DailySeriesDataProxy::with_client(reqwest::Client::new(), urls)
        .get_daily_series_ids()
        .await;
    assert!(list.is_empty());
}

fn xem(urls: CloudUrls) -> XemProxy {
    XemProxy::with_client(reqwest::Client::new(), urls)
}

#[tokio::test]
async fn xem_series_ids() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/xem/havemap"))
        .and(query_param("origin", "tvdb"))
        .respond_with(json(include_str!("fixtures/xem_havemap.json")))
        .expect(1)
        .mount(&server)
        .await;

    let ids = xem(urls).get_xem_series_ids().await.unwrap();
    assert_eq!(ids, vec![73255, 79151, 248741]);
}

#[tokio::test]
async fn xem_series_ids_failure_result() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/xem/havemap"))
        .respond_with(json(
            r#"{"result":"failure","data":[],"message":"database is down"}"#,
        ))
        .mount(&server)
        .await;
    let err = xem(urls).get_xem_series_ids().await.unwrap_err();
    assert!(matches!(err, MetadataError::Xem(m) if m == "database is down"));
}

#[tokio::test]
async fn xem_series_ids_ignored_failure_is_empty() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/xem/havemap"))
        .respond_with(json(
            r#"{"result":"failure","data":[],"message":"no single connection found"}"#,
        ))
        .mount(&server)
        .await;
    assert!(xem(urls).get_xem_series_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn xem_scene_mappings() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/xem/all"))
        .and(query_param("id", "73255"))
        .and(query_param("origin", "tvdb"))
        .respond_with(json(include_str!("fixtures/xem_all_73255.json")))
        .expect(1)
        .mount(&server)
        .await;

    let mappings = xem(urls).get_scene_tvdb_mappings(73255).await.unwrap();
    // The entry without a scene numbering is dropped.
    assert_eq!(mappings.len(), 2);
    let second = mappings[1];
    let scene = second.scene.unwrap();
    let tvdb = second.tvdb.unwrap();
    assert_eq!((scene.season, scene.episode, scene.absolute), (1, 2, 2));
    assert_eq!((tvdb.season, tvdb.episode, tvdb.absolute), (1, 3, 3));
}

#[tokio::test]
async fn xem_scene_mappings_for_unknown_show_is_empty() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/xem/all"))
        .respond_with(json(
            r#"{"result":"failure","data":{},"message":"no show with the tvdb_id 1 found"}"#,
        ))
        .mount(&server)
        .await;
    assert!(xem(urls)
        .get_scene_tvdb_mappings(1)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn xem_scene_names() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .and(path("/xem/allNames"))
        .and(query_param("seasonNumbers", "True"))
        .and(query_param("origin", "tvdb"))
        .respond_with(json(include_str!("fixtures/xem_allnames.json")))
        .expect(1)
        .mount(&server)
        .await;

    let names = xem(urls).get_scene_tvdb_names().await.unwrap();
    let summary: Vec<_> = names
        .iter()
        .map(|m| {
            (
                m.tvdb_id,
                m.mapping_id.clone().unwrap(),
                m.title.clone().unwrap(),
                m.scene_season_number,
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                73255,
                "x-73255_S-1_House".to_owned(),
                "House".to_owned(),
                Some(-1)
            ),
            (
                73255,
                "x-73255_S1_House_M_D".to_owned(),
                "House M D".to_owned(),
                Some(1)
            ),
            (
                79151,
                "x-79151_S1_Fate_Zero".to_owned(),
                "Fate Zero".to_owned(),
                Some(1)
            ),
        ]
    );
    assert!(names.iter().all(|m| m.search_term == m.title));
}

#[tokio::test]
async fn xem_http_error_propagates() {
    let (server, urls) = server().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let err = xem(urls).get_scene_tvdb_names().await.unwrap_err();
    assert!(matches!(err, MetadataError::Http(_)));
}
