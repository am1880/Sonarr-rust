//! SkyHook client tests against recorded (trimmed) real SkyHook responses,
//! served by wiremock. Ported from upstream `SkyHookProxyFixture` and
//! `SkyHookProxySearchFixture`, which run against the live API.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sonarr_metadata::{
    CloudUrls, MediaCoverType, MetadataError, SeriesMetadataSource, SeriesStatus, SeriesType,
    SkyHookProxy, SEASON_TYPE_OFFICIAL,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SHOW_75978: &str = include_str!("fixtures/show_75978.json");
const SEARCH_SIMPSONS: &str = include_str!("fixtures/search_the_simpsons.json");
const SEARCH_IMDB: &str = include_str!("fixtures/search_imdb_tt0496424.json");
const NOT_FOUND: &str = include_str!("fixtures/not_found.json");

async fn setup() -> (MockServer, SkyHookProxy) {
    let server = MockServer::start().await;
    let urls = CloudUrls::with_single_base(&server.uri()).unwrap();
    let proxy = SkyHookProxy::with_client(reqwest::Client::new(), urls);
    (server, proxy)
}

fn json(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "application/json")
}

async fn mount_show(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/en/75978"))
        .respond_with(json(SHOW_75978))
        .mount(server)
        .await;
}

#[tokio::test]
async fn should_be_able_to_get_series_detail() {
    let (server, proxy) = setup().await;
    mount_show(&server).await;

    let info = proxy
        .get_series_info(75978, "eng", SEASON_TYPE_OFFICIAL)
        .await
        .unwrap();
    let s = &info.series;

    assert_eq!(s.title, "Family Guy");
    assert_eq!(s.tvdb_id, 75978);
    assert_eq!(s.tmdb_id, 1434);
    assert_eq!(s.tv_rage_id, 3506);
    assert_eq!(s.tv_maze_id, 84);
    assert_eq!(s.imdb_id.as_deref(), Some("tt0182576"));
    assert!(s.mal_ids.is_empty());
    assert!(s.ani_list_ids.is_empty());
    assert_eq!(s.title_slug.as_deref(), Some("family-guy"));
    assert!(s.overview.as_deref().is_some_and(|o| !o.trim().is_empty()));
    assert_eq!(s.network.as_deref(), Some("FOX"));
    assert_eq!(s.runtime, 22);
    assert_eq!(s.air_time.as_deref(), Some("20:00"));
    assert_eq!(s.year, 1999);
    assert_eq!(
        s.first_aired.unwrap().to_rfc3339(),
        "1999-01-31T00:00:00+00:00"
    );
    assert_eq!(
        s.last_aired.unwrap().to_rfc3339(),
        "2026-05-17T00:00:00+00:00"
    );
    assert_eq!(s.status, SeriesStatus::Continuing);
    assert_eq!(s.ratings.votes, 394107);
    assert!((s.ratings.value - 8.1).abs() < 1e-9);
    assert_eq!(s.genres, vec!["Animation", "Comedy"]);
    assert_eq!(s.original_country.as_deref(), Some("usa"));
    assert_eq!(s.original_language.as_deref(), Some("eng"));
    assert_eq!(s.original_title.as_deref(), Some("Family Guy"));
    assert_eq!(s.certification.as_deref(), Some("TV-MA"));
    assert_eq!(s.series_type, SeriesType::Standard);
    assert!(s.monitored);

    // Images: all four cover types SkyHook sends are recognised.
    let covers: Vec<_> = s.images.iter().map(|i| i.cover_type).collect();
    assert_eq!(
        covers,
        vec![
            MediaCoverType::Banner,
            MediaCoverType::Poster,
            MediaCoverType::Fanart,
            MediaCoverType::Clearlogo
        ]
    );

    // Actors: headshot only when an image is present.
    assert_eq!(s.actors.len(), 4);
    assert_eq!(s.actors[0].name, "Seth MacFarlane");
    assert_eq!(s.actors[0].character.as_deref(), Some("Peter Griffin"));
    assert_eq!(s.actors[0].images.len(), 1);
    assert_eq!(s.actors[0].images[0].cover_type, MediaCoverType::Headshot);
    assert!(s.actors[3].images.is_empty());

    // Seasons: the duplicated season 2 is dropped; specials unmonitored.
    let seasons: Vec<_> = s
        .seasons
        .iter()
        .map(|x| (x.season_number, x.monitored, x.images.len()))
        .collect();
    assert_eq!(seasons, vec![(0, false, 2), (1, true, 2), (2, true, 2)]);

    // Season types.
    assert_eq!(s.season_types.len(), 2);
    assert_eq!(s.season_types[0].kind.as_deref(), Some("official"));
    assert_eq!(s.season_types[0].name.as_deref(), Some("Aired Order"));
    assert_eq!(s.season_types[0].episode_count, 457);
    assert_eq!(s.season_types[1].kind.as_deref(), Some("dvd"));

    // Translations keep their raw ISO code.
    let langs: Vec<_> = s.translations.iter().map(|t| t.language.as_str()).collect();
    assert_eq!(langs, vec!["ces", "eng", "pt", "zhtw"]);
    assert_eq!(s.translations[0].title, "Griffinovi");

    validate_episodes(&info.episodes);
}

fn validate_episodes(episodes: &[sonarr_metadata::RemoteEpisode]) {
    assert_eq!(episodes.len(), 5);

    // Upstream ValidateEpisodes: unique season/episode pairs, at least one
    // regular season, at least one overview and title.
    let mut counts = HashMap::new();
    for e in episodes {
        *counts
            .entry((e.season_number, e.episode_number))
            .or_insert(0) += 1;
        assert_ne!(e.season_number + e.episode_number, 0);
        assert!(!e
            .images
            .iter()
            .any(|i| i.cover_type == MediaCoverType::Screenshot && i.remote_url.contains("-940.")));
    }
    assert!(counts.values().all(|c| *c == 1));
    assert!(episodes.iter().any(|e| e.season_number > 0));
    assert!(episodes
        .iter()
        .any(|e| e.overview.as_deref().is_some_and(|o| !o.trim().is_empty())));
    assert!(episodes
        .iter()
        .any(|e| e.title.as_deref().is_some_and(|t| !t.trim().is_empty())));

    let special = &episodes[0];
    assert_eq!(special.tvdb_id, 181165);
    assert_eq!((special.season_number, special.episode_number), (0, 1));
    assert_eq!(special.aired_before_season_number, Some(4));
    assert_eq!(special.aired_before_episode_number, Some(28));
    assert_eq!(special.aired_after_season_number, None);
    assert_eq!(special.absolute_episode_number, None);
    assert_eq!(special.air_date.as_deref(), Some("2006-05-21"));
    assert_eq!(
        special.air_date_utc.unwrap().to_rfc3339(),
        "2006-05-22T00:00:00+00:00"
    );
    assert_eq!(special.runtime, 90);
    assert_eq!(special.images.len(), 1);
    assert_eq!(special.images[0].cover_type, MediaCoverType::Screenshot);

    let finale = &episodes[1];
    assert_eq!(finale.finale_type.as_deref(), Some("season"));
    assert_eq!(finale.aired_after_season_number, Some(17));

    let pilot = &episodes[2];
    assert_eq!(pilot.title.as_deref(), Some("Death Has a Shadow"));
    assert_eq!(pilot.absolute_episode_number, Some(1));
    assert_eq!(pilot.ratings.votes, 0);

    let rated = &episodes[4];
    assert_eq!(rated.ratings.votes, 1234);
    assert!((rated.ratings.value - 7.6).abs() < 1e-9);
    assert!(rated.images.is_empty());
}

#[tokio::test]
async fn should_not_have_period_at_start_of_title_slug() {
    let (server, proxy) = setup().await;
    mount_show(&server).await;
    let info = proxy
        .get_series_info(75978, "eng", "official")
        .await
        .unwrap();
    assert!(!info.series.title_slug.unwrap().starts_with('.'));
}

#[tokio::test]
async fn empty_language_defaults_to_english() {
    let (server, proxy) = setup().await;
    mount_show(&server).await;
    let info = proxy.get_series_info(75978, "", "official").await.unwrap();
    assert_eq!(info.series.tvdb_id, 75978);
}

/// Upstream v4 always asks SkyHook v1 for English (`shows/en/{id}`); v4 has
/// no per-series metadata language or episode order, and the v2 endpoint
/// returns different title slugs.
#[tokio::test]
async fn lookup_uses_v4_english_route_whatever_the_language() {
    let (server, proxy) = setup().await;
    mount_show(&server).await;
    let info = proxy.get_series_info(75978, "spa", "dvd").await.unwrap();
    assert_eq!(info.series.tvdb_id, 75978);
}

#[tokio::test]
async fn daily_series_lookup_sets_series_type() {
    let (server, proxy) = setup().await;
    mount_show(&server).await;
    let proxy = proxy.with_daily_series(Arc::new(HashSet::from([75978])));
    let info = proxy
        .get_series_info(75978, "eng", "official")
        .await
        .unwrap();
    assert_eq!(info.series.series_type, SeriesType::Daily);
}

#[tokio::test]
async fn getting_details_of_invalid_series() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .and(path(format!("/skyhook/shows/en/{}", i32::MAX)))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_raw(NOT_FOUND.as_bytes().to_vec(), "application/json"),
        )
        .mount(&server)
        .await;

    let err = proxy
        .get_series_info(i32::MAX, "eng", "official")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::SeriesNotFound { tvdb_id } if tvdb_id == i32::MAX));
}

#[tokio::test]
async fn server_error_is_unavailable() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let err = proxy
        .get_series_info(1, "eng", "official")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::Unavailable(_)), "{err:?}");
}

#[tokio::test]
async fn connection_failure_is_unavailable() {
    // Grab a free port and close it again so nothing listens there.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let urls = CloudUrls::with_single_base(&format!("http://127.0.0.1:{port}")).unwrap();
    let proxy = SkyHookProxy::with_client(reqwest::Client::new(), urls);
    let err = proxy
        .get_series_info(1, "eng", "official")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::Unavailable(_)), "{err:?}");
    let err = proxy
        .search_for_new_series("house", "eng")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::Unavailable(_)), "{err:?}");
}

#[tokio::test]
async fn invalid_show_body_is_parse_error() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .respond_with(json("<html>oops</html>"))
        .mount(&server)
        .await;
    let err = proxy
        .get_series_info(1, "eng", "official")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::Parse(_)), "{err:?}");
}

#[tokio::test]
async fn successful_search() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/en/"))
        .and(query_param("term", "the simpsons"))
        .respond_with(json(SEARCH_SIMPSONS))
        .expect(1)
        .mount(&server)
        .await;

    let result = proxy
        .search_for_new_series("  The Simpsons ", "eng")
        .await
        .unwrap();

    assert_eq!(result.len(), 3);
    assert_eq!(result[0].title, "The Simpsons");
    assert_eq!(result[0].tvdb_id, 71663);
    assert_eq!(result[0].year, 1989);
    assert_eq!(result[0].certification.as_deref(), Some("TV-PG"));
    assert_eq!(result[1].title, "Fortnite x The Simpsons");
    assert_eq!(result[1].status, SeriesStatus::Ended);
    // No rating / content rating in the response.
    assert_eq!(result[2].ratings.votes, 0);
    assert_eq!(result[2].certification, None);
}

#[tokio::test]
async fn should_search_by_imdb() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/en/"))
        .and(query_param("term", "imdb:tt0496424"))
        .respond_with(json(SEARCH_IMDB))
        .expect(1)
        .mount(&server)
        .await;

    let result = proxy
        .search_for_new_series_by_imdb_id("tt0496424", "eng")
        .await
        .unwrap();
    assert_eq!(result[0].title, "30 Rock");
}

#[tokio::test]
async fn should_not_search_by_imdb_if_invalid() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .respond_with(json("[]"))
        .expect(0)
        .mount(&server)
        .await;

    let result = proxy
        .search_for_new_series_by_imdb_id("4565se", "eng")
        .await
        .unwrap();
    assert!(result.is_empty());
}

#[tokio::test]
async fn id_prefixed_searches_send_skyhook_terms() {
    let (server, proxy) = setup().await;
    for term in ["tmdb:1434", "anilist:21", "mal:5114"] {
        Mock::given(method("GET"))
            .and(path("/skyhook/search/en/"))
            .and(query_param("term", term))
            .respond_with(json("[]"))
            .expect(1)
            .mount(&server)
            .await;
    }

    assert!(proxy
        .search_for_new_series_by_tmdb_id(1434, "eng")
        .await
        .unwrap()
        .is_empty());
    assert!(proxy
        .search_for_new_series_by_ani_list_id(21, "eng")
        .await
        .unwrap()
        .is_empty());
    assert!(proxy
        .search_for_new_series_by_my_anime_list_id(5114, "eng")
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn tvdb_prefixed_search_fetches_the_show() {
    let (server, proxy) = setup().await;
    mount_show(&server).await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/en/"))
        .respond_with(json("[]"))
        .expect(0)
        .mount(&server)
        .await;

    for term in ["tvdb:75978", "tvdbid:75978", "tvdbid: 75978 "] {
        let result = proxy.search_for_new_series(term, "eng").await.unwrap();
        assert_eq!(result.len(), 1, "{term}");
        assert_eq!(result[0].title, "Family Guy");
    }
}

#[tokio::test]
async fn no_search_result() {
    let (server, proxy) = setup().await;
    // tvdbid:289578 → SkyHook 404 → empty.
    Mock::given(method("GET"))
        .and(path("/skyhook/shows/en/289578"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/skyhook/search/en/"))
        .and(query_param("term", "adjalkwdjkalwdjklawjdlkajd"))
        .respond_with(json("[]"))
        .mount(&server)
        .await;

    for term in [
        "tvdbid:",
        "tvdbid: 99999999999999999999",
        "tvdbid: 0",
        "tvdbid: -12",
        "tvdbid:289578",
        "adjalkwdjkalwdjklawjdlKAJD",
    ] {
        let result = proxy.search_for_new_series(term, "eng").await.unwrap();
        assert!(result.is_empty(), "{term}");
    }
}

#[tokio::test]
async fn path_search_term_is_rejected() {
    let (_server, proxy) = setup().await;
    let err = proxy
        .search_for_new_series("/tv/Family Guy", "eng")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::InvalidSearchTerm(_)));
}

#[tokio::test]
async fn search_http_error_is_unavailable() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let err = proxy
        .search_for_new_series("house", "eng")
        .await
        .unwrap_err();
    match err {
        MetadataError::Unavailable(m) => {
            assert!(m.contains("Unable to communicate with SkyHook"), "{m}")
        }
        other => panic!("unexpected {other:?}"),
    }

    // A tvdb: lookup failing with a server error is also unavailable.
    let err = proxy
        .search_for_new_series("tvdb:5", "eng")
        .await
        .unwrap_err();
    assert!(matches!(err, MetadataError::Unavailable(_)));
}

#[tokio::test]
async fn search_invalid_response_is_unavailable() {
    let (server, proxy) = setup().await;
    Mock::given(method("GET"))
        .respond_with(json(r#"{"not":"a list"}"#))
        .mount(&server)
        .await;
    let err = proxy
        .search_for_new_series("house", "eng")
        .await
        .unwrap_err();
    match err {
        MetadataError::Unavailable(m) => assert!(m.contains("Invalid response"), "{m}"),
        other => panic!("unexpected {other:?}"),
    }
}

/// A mock implementation, to show core can stub the trait.
struct Fixed;

#[async_trait::async_trait]
impl SeriesMetadataSource for Fixed {
    async fn get_series_info(
        &self,
        tvdb_id: i32,
        _language: &str,
        _season_type: &str,
    ) -> sonarr_metadata::Result<sonarr_metadata::SeriesInfo> {
        Err(MetadataError::SeriesNotFound { tvdb_id })
    }

    async fn search_for_new_series(
        &self,
        term: &str,
        _language: &str,
    ) -> sonarr_metadata::Result<Vec<sonarr_metadata::RemoteSeries>> {
        Err(MetadataError::Unavailable(term.to_owned()))
    }
}

#[tokio::test]
async fn trait_default_methods_route_through_search() {
    let source: Arc<dyn SeriesMetadataSource> = Arc::new(Fixed);
    match source
        .search_for_new_series_by_imdb_id("496424", "eng")
        .await
    {
        Err(MetadataError::Unavailable(term)) => assert_eq!(term, "imdb:tt0496424"),
        other => panic!("unexpected {other:?}"),
    }
}
