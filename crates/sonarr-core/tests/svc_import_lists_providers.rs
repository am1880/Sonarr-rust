//! Import list providers against wiremock: fetch + parse of response
//! shapes hand-made from upstream's resource classes, settings validation,
//! tests and request actions.

use std::collections::{BTreeSet, HashMap};

use serde_json::{json, Value};
use sonarr_core::app::AppContext;
use sonarr_core::services::import_lists::{
    install_endpoints, ImportListEndpoints, ImportListError,
};
use sonarr_core::services::providers::{
    ImportListDefinition, ImportListExtra, ImportListService, ProviderDefinition,
};
use sonarr_db::{Database, DbKind};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn env() -> (AppContext, MockServer) {
    let server = MockServer::start().await;
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let ctx = AppContext::new(db, None, std::env::temp_dir(), reqwest::Client::new());
    install_endpoints(
        &ctx,
        ImportListEndpoints::with_single_base(&server.uri()).unwrap(),
    );
    (ctx, server)
}

fn definition(implementation: &str, contract: &str, settings: Value) -> ImportListDefinition {
    ProviderDefinition {
        id: 0,
        name: format!("My {implementation}"),
        implementation: implementation.into(),
        config_contract: contract.into(),
        settings,
        tags: BTreeSet::new(),
        extra: ImportListExtra {
            enable_automatic_add: true,
            ..Default::default()
        },
    }
}

fn ok_json(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn fetch(ctx: &AppContext, d: &ImportListDefinition) -> Vec<(String, i32, Option<String>)> {
    let live = ImportListService::new(ctx).instance(d).await.unwrap();
    live.list
        .fetch(None)
        .await
        .unwrap()
        .into_iter()
        .map(|i| (i.title, i.tvdb_id, i.imdb_id))
        .collect()
}

fn no_query() -> HashMap<String, String> {
    HashMap::new()
}

// ---------------------------------------------------------------------------
// SonarrImport
// ---------------------------------------------------------------------------

fn sonarr_settings(base: &str, extra: Value) -> Value {
    let mut s = json!({
        "baseUrl": base,
        "apiKey": "remote-key",
        "syncSeasonMonitoring": false,
        "profileIds": [],
        "tagIds": [],
        "rootFolderPaths": [],
        "languageProfileIds": []
    });
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

async fn mount_remote_series(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/api/v3/series"))
        .and(header("X-Api-Key", "remote-key"))
        .respond_with(ok_json(json!([
            {"title": "Show A", "tvdbId": 1, "qualityProfileId": 1, "languageProfileId": 1,
             "rootFolderPath": "/tv/", "tags": [2], "monitored": true,
             "seasons": [{"seasonNumber": 1, "monitored": true}, {"seasonNumber": 2, "monitored": false}]},
            {"title": "Show B", "tvdbId": 2, "qualityProfileId": 2, "languageProfileId": 1,
             "rootFolderPath": "/anime/", "tags": [], "seasons": []},
            {"title": "Show C", "tvdbId": 3, "qualityProfileId": 1, "languageProfileId": 1,
             "rootFolderPath": "/tv/", "tags": null, "seasons": null}
        ])))
        .mount(server)
        .await;
}

#[tokio::test]
async fn sonarr_import_fetches_and_filters() {
    let (ctx, server) = env().await;
    mount_remote_series(&server).await;
    let all = definition(
        "SonarrImport",
        "SonarrSettings",
        sonarr_settings(&server.uri(), json!({})),
    );
    let titles: Vec<String> = fetch(&ctx, &all).await.into_iter().map(|i| i.0).collect();
    assert_eq!(titles, vec!["Show A", "Show B", "Show C"]);

    let filtered = definition(
        "SonarrImport",
        "SonarrSettings",
        sonarr_settings(&server.uri(), json!({"profileIds": [1], "tagIds": [2]})),
    );
    assert_eq!(
        fetch(&ctx, &filtered).await,
        vec![("Show A".into(), 1, None)]
    );

    let by_root = definition(
        "SonarrImport",
        "SonarrSettings",
        sonarr_settings(&server.uri(), json!({"rootFolderPaths": ["/ANIME"]})),
    );
    assert_eq!(
        fetch(&ctx, &by_root).await,
        vec![("Show B".into(), 2, None)]
    );

    let seasons = definition(
        "SonarrImport",
        "SonarrSettings",
        sonarr_settings(
            &server.uri(),
            json!({"syncSeasonMonitoring": true, "tagIds": [2]}),
        ),
    );
    let live = ImportListService::new(&ctx)
        .instance(&seasons)
        .await
        .unwrap();
    let items = live.list.fetch(None).await.unwrap();
    assert_eq!(items[0].seasons.len(), 2);
    assert!(items[0].seasons[0].monitored);
    assert!(!items[0].seasons[1].monitored);
}

#[tokio::test]
async fn sonarr_import_validation_test_and_actions() {
    let (ctx, server) = env().await;
    let svc = ImportListService::new(&ctx);
    let empty = definition(
        "SonarrImport",
        "SonarrSettings",
        json!({"baseUrl": "", "apiKey": ""}),
    );
    let failures = svc.validate_settings(&empty).await;
    let props: Vec<&str> = failures.iter().map(|f| f.property_name.as_str()).collect();
    assert_eq!(props, vec!["BaseUrl", "BaseUrl", "ApiKey"]);
    assert_eq!(failures[2].error_message, "'Api Key' must not be empty.");

    Mock::given(method("GET"))
        .and(path("/api/v3/series"))
        .and(header("X-Api-Key", "bad"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let bad = definition(
        "SonarrImport",
        "SonarrSettings",
        sonarr_settings(&server.uri(), json!({"apiKey": "bad"})),
    );
    let failures = svc.test(&bad).await.unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "ApiKey");
    assert_eq!(failures[0].error_message, "API Key is invalid");

    Mock::given(method("GET"))
        .and(path("/api/v3/qualityprofile"))
        .respond_with(ok_json(
            json!([{"id": 2, "name": "b HD"}, {"id": 1, "name": "Any"}]),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/tag"))
        .respond_with(ok_json(
            json!([{"id": 3, "label": "zz"}, {"id": 4, "label": "aa"}]),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/rootfolder"))
        .respond_with(ok_json(
            json!([{"id": 1, "path": "/tv"}, {"id": 2, "path": "/anime"}]),
        ))
        .mount(&server)
        .await;
    let good = definition(
        "SonarrImport",
        "SonarrSettings",
        sonarr_settings(&server.uri(), json!({})),
    );
    let profiles = svc
        .request_action(&good, "getProfiles", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        profiles,
        json!({"options": [{"value": 1, "name": "Any"}, {"value": 2, "name": "b HD"}]})
    );
    let tags = svc
        .request_action(&good, "gettags", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tags["options"][0], json!({"value": 4, "name": "aa"}));
    let roots = svc
        .request_action(&good, "getRootFolders", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        roots["options"],
        json!([{"value": "/anime", "name": "/anime"}, {"value": "/tv", "name": "/tv"}])
    );
    let unknown = svc
        .request_action(&good, "nope", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unknown, json!({}));
    let no_key = definition(
        "SonarrImport",
        "SonarrSettings",
        json!({"baseUrl": server.uri()}),
    );
    let devices = svc
        .request_action(&no_key, "getProfiles", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(devices, json!({"devices": []}));
}

// ---------------------------------------------------------------------------
// CustomImport
// ---------------------------------------------------------------------------

#[tokio::test]
async fn custom_import_fetches_tvdb_ids() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/my/list"))
        .respond_with(ok_json(
            json!([{"title": "Family Guy", "tvdbId": 75978}, {"tvdbId": 81189}]),
        ))
        .mount(&server)
        .await;
    let d = definition(
        "CustomImport",
        "CustomSettings",
        json!({"baseUrl": format!("{}/my/list/", server.uri())}),
    );
    assert_eq!(
        fetch(&ctx, &d).await,
        vec![
            ("Family Guy".into(), 75978, None),
            ("TvdbId: 81189".into(), 81189, None)
        ]
    );
    let svc = ImportListService::new(&ctx);
    assert!(svc.test(&d).await.unwrap().is_empty());
    let missing = definition(
        "CustomImport",
        "CustomSettings",
        json!({"baseUrl": format!("{}/missing", server.uri())}),
    );
    let failures = svc.test(&missing).await.unwrap();
    assert_eq!(failures[0].property_name, "BaseUrl");
    assert_eq!(
        failures[0].error_message,
        "Unable to make the request to that URL. StatusCode: NotFound"
    );
    let invalid = definition(
        "CustomImport",
        "CustomSettings",
        json!({"baseUrl": "ftp:/x"}),
    );
    assert!(!svc.validate_settings(&invalid).await.is_empty());
}

// ---------------------------------------------------------------------------
// ImdbListImport
// ---------------------------------------------------------------------------

#[tokio::test]
async fn imdb_list_parses_the_csv_export() {
    let (ctx, server) = env().await;
    let csv = "Position,Const,Created,Modified,Description,Title,URL,Title Type\r\n\
               1,tt0496424,2024-01-01,2024-01-01,,30 Rock,https://www.imdb.com/title/tt0496424/,TV Series\r\n\
               2,tt0182576,2024-01-01,2024-01-01,,Family Guy,https://www.imdb.com/title/tt0182576/,TV Series\r\n\
               short,row\r\n";
    Mock::given(method("GET"))
        .and(path("/list/ls123456/export"))
        .respond_with(ResponseTemplate::new(200).set_body_string(csv))
        .mount(&server)
        .await;
    let d = definition(
        "ImdbListImport",
        "ImdbListSettings",
        json!({"listId": "ls123456"}),
    );
    assert_eq!(
        fetch(&ctx, &d).await,
        vec![
            ("30 Rock".into(), 0, Some("tt0496424".into())),
            ("Family Guy".into(), 0, Some("tt0182576".into()))
        ]
    );
    let svc = ImportListService::new(&ctx);
    let bad = definition(
        "ImdbListImport",
        "ImdbListSettings",
        json!({"listId": "ur123"}),
    );
    let failures = svc.validate_settings(&bad).await;
    assert_eq!(failures[0].property_name, "ListId");
    // A missing list: the export answers 404, which the parser rejects.
    let missing = definition(
        "ImdbListImport",
        "ImdbListSettings",
        json!({"listId": "ls999"}),
    );
    let live = svc.instance(&missing).await.unwrap();
    assert!(matches!(
        live.list.fetch(None).await,
        Err(ImportListError::Response(_))
    ));
}

// ---------------------------------------------------------------------------
// PlexImport
// ---------------------------------------------------------------------------

#[tokio::test]
async fn plex_watchlist_parses_guids_and_pages() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/ping"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/watchlist/all"))
        .and(query_param("X-Plex-Token", "plex-token"))
        .and(query_param("X-Plex-Container-Start", "0"))
        .and(query_param("type", "2"))
        .respond_with(ok_json(json!({"MediaContainer": {"size": 2, "Metadata": [
            {"ratingKey": "5d77", "title": "Family Guy", "year": 1999, "type": "show",
             "Guid": [{"id": "imdb://tt0182576"}, {"id": "tmdb://1434"}, {"id": "tvdb://75978"}]},
            {"ratingKey": "5d78", "title": "30 Rock", "year": 2006, "type": "show",
             "Guid": [{"id": "imdb://tt0496424"}]}
        ]}})))
        .expect(1)
        .mount(&server)
        .await;
    let d = definition(
        "PlexImport",
        "PlexListSettings",
        json!({"accessToken": "plex-token", "signIn": "startOAuth"}),
    );
    let live = ImportListService::new(&ctx).instance(&d).await.unwrap();
    let items = live.list.fetch(None).await.unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].tvdb_id, 75978);
    assert_eq!(items[0].tmdb_id, 1434);
    assert_eq!(items[0].imdb_id.as_deref(), Some("tt0182576"));
    assert_eq!(items[0].year, 1999);
    assert_eq!(items[1].tvdb_id, 0);
    assert_eq!(items[1].imdb_id.as_deref(), Some("tt0496424"));

    let svc = ImportListService::new(&ctx);
    let unsigned = definition("PlexImport", "PlexListSettings", json!({}));
    let failures = svc.validate_settings(&unsigned).await;
    assert_eq!(failures[0].property_name, "SignIn");
    assert_eq!(failures[0].error_message, "Must authenticate with Plex");

    let start = svc
        .request_action(&d, "startOAuth", &[])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(start["method"], "POST");
    assert!(start["url"].as_str().unwrap().contains("/api/v2/pins?"));
    assert!(start["url"].as_str().unwrap().contains("strong=True"));

    Mock::given(method("GET"))
        .and(path("/api/v2/pins/42"))
        .respond_with(ok_json(
            json!({"id": 42, "code": "abcd", "authToken": "new-token"}),
        ))
        .mount(&server)
        .await;
    let token = svc
        .request_action(&d, "getOAuthToken", &[("pinId".into(), "42".into())])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(token, json!({"accessToken": "new-token"}));
    let missing = svc.request_action(&d, "getOAuthToken", &[]).await;
    assert!(missing.is_err());
}

// ---------------------------------------------------------------------------
// Trakt
// ---------------------------------------------------------------------------

fn trakt_settings(base: &str, extra: Value) -> Value {
    let mut s = json!({
        "baseUrl": base,
        "accessToken": "trakt-access",
        "refreshToken": "trakt-refresh",
        "expires": "2999-01-01T00:00:00Z",
        "authUser": "me",
        "limit": 100,
        "signIn": "startOAuth"
    });
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

#[tokio::test]
async fn trakt_list_fetches_with_headers() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/users/someone/lists/my-best-shows/items/show,season,episode"))
        .and(query_param("limit", "100"))
        .and(header("trakt-api-version", "2"))
        .and(header("Authorization", "Bearer trakt-access"))
        .respond_with(ok_json(json!([
            {"type": "show", "show": {"title": "Family Guy", "year": 1999,
             "ids": {"trakt": 1, "slug": "family-guy", "tvdb": 75978, "imdb": "tt0182576", "tmdb": 1434}}},
            {"type": "movie", "movie": {"title": "Not a show"}}
        ])))
        .mount(&server)
        .await;
    let d = definition(
        "TraktListImport",
        "TraktListSettings",
        trakt_settings(
            &server.uri(),
            json!({"username": "someone", "listname": "My Best Shows!"}),
        ),
    );
    assert_eq!(
        fetch(&ctx, &d).await,
        vec![("Family Guy".into(), 75978, Some("tt0182576".into()))]
    );
}

#[tokio::test]
async fn trakt_popular_and_user_lists_parse_their_shapes() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/shows/popular"))
        .and(query_param("years", "2000-2010"))
        .and(query_param("genres", "comedy"))
        .respond_with(ok_json(json!([
            {"title": "The Office", "year": 2005, "ids": {"tvdb": 73244, "imdb": "tt0386676"}}
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/shows/trending"))
        .respond_with(ok_json(json!([
            {"watchers": 5, "show": {"title": "Severance", "ids": {"tvdb": 371980}}}
        ])))
        .mount(&server)
        .await;
    let popular = definition(
        "TraktPopularImport",
        "TraktPopularSettings",
        trakt_settings(
            &server.uri(),
            json!({"traktListType": 1, "years": "2000-2010", "genres": "Comedy"}),
        ),
    );
    assert_eq!(
        fetch(&ctx, &popular).await,
        vec![("The Office".into(), 73244, None)]
    );
    let trending = definition(
        "TraktPopularImport",
        "TraktPopularSettings",
        trakt_settings(&server.uri(), json!({"traktListType": 0})),
    );
    assert_eq!(
        fetch(&ctx, &trending).await,
        vec![("Severance".into(), 371980, None)]
    );

    let watched = json!([
        {"show": {"title": "Done", "aired_episodes": 2, "ids": {"tvdb": 1}},
         "seasons": [{"number": 0, "episodes": [{"plays": 1}]}, {"number": 1, "episodes": [{"plays": 1}, {"plays": 1}]}]},
        {"show": {"title": "Halfway", "aired_episodes": 4, "ids": {"tvdb": 2}},
         "seasons": [{"number": 1, "episodes": [{"plays": 1}]}]}
    ]);
    Mock::given(method("GET"))
        .and(path("/users/me/watched/shows"))
        .and(query_param("extended", "full"))
        .respond_with(ok_json(watched))
        .mount(&server)
        .await;
    for (filter, expected) in [
        (0, vec!["Done", "Halfway"]),
        (1, vec!["Halfway"]),
        (2, vec!["Done"]),
    ] {
        let d = definition(
            "TraktUserImport",
            "TraktUserSettings",
            trakt_settings(
                &server.uri(),
                json!({"traktListType": 1, "traktWatchedListType": filter}),
            ),
        );
        let titles: Vec<String> = fetch(&ctx, &d).await.into_iter().map(|i| i.0).collect();
        assert_eq!(titles, expected, "filter {filter}");
    }
    Mock::given(method("GET"))
        .and(path("/users/other/watchlist/shows/added"))
        .respond_with(ok_json(
            json!([{"show": {"title": "Queued", "ids": {"tvdb": 9}}}]),
        ))
        .mount(&server)
        .await;
    let watchlist = definition(
        "TraktUserImport",
        "TraktUserSettings",
        trakt_settings(
            &server.uri(),
            json!({"traktListType": 0, "traktWatchSorting": 1, "username": "other"}),
        ),
    );
    assert_eq!(
        fetch(&ctx, &watchlist).await,
        vec![("Queued".into(), 9, None)]
    );
}

#[tokio::test]
async fn trakt_validation_and_oauth_actions() {
    let (ctx, server) = env().await;
    let svc = ImportListService::new(&ctx);
    let d = definition(
        "TraktPopularImport",
        "TraktPopularSettings",
        trakt_settings(
            &server.uri(),
            json!({"limit": 0, "rating": "high", "years": "1999"}),
        ),
    );
    let failures = svc.validate_settings(&d).await;
    let props: Vec<&str> = failures.iter().map(|f| f.property_name.as_str()).collect();
    assert_eq!(props, vec!["Limit", "Rating"]);
    let unsigned = definition("TraktListImport", "TraktListSettings", json!({}));
    let failures = svc.validate_settings(&unsigned).await;
    assert!(failures
        .iter()
        .any(|f| f.property_name == "SignIn" && f.error_message == "Must authenticate with Trakt"));
    assert!(failures.iter().any(|f| f.property_name == "Username"));

    let start = svc
        .request_action(
            &d,
            "startOAuth",
            &[(
                "callbackUrl".into(),
                "http://localhost:8989/oauth.html".into(),
            )],
        )
        .await
        .unwrap()
        .unwrap();
    let url = start["oauthUrl"].as_str().unwrap();
    assert!(url.starts_with("https://trakt.tv/oauth/authorize?client_id="));
    assert!(url.contains("redirect_uri=https%3A%2F%2Fauth.servarr.com%2Fv1%2Ftrakt_sonarr%2Fauth"));
    assert!(url.contains("state=http%3A%2F%2Flocalhost%3A8989%2Foauth.html"));

    Mock::given(method("GET"))
        .and(path("/users/settings"))
        .and(header("Authorization", "Bearer fresh"))
        .respond_with(ok_json(
            json!({"user": {"username": "Me", "ids": {"slug": "me-slug"}}}),
        ))
        .mount(&server)
        .await;
    let token = svc
        .request_action(
            &d,
            "getOAuthToken",
            &[
                ("access_token".into(), "fresh".into()),
                ("expires_in".into(), "7776000".into()),
                ("refresh_token".into(), "fresh-refresh".into()),
            ],
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(token["accessToken"], "fresh");
    assert_eq!(token["refreshToken"], "fresh-refresh");
    assert_eq!(token["authUser"], "me-slug");
    assert!(token["expires"].as_str().unwrap().ends_with('Z'));
}

#[tokio::test]
async fn trakt_renews_an_expired_token_and_stores_it() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/v1/trakt_sonarr/renew"))
        .and(query_param("refresh_token", "trakt-refresh"))
        .respond_with(ok_json(json!({"access_token": "renewed", "expires_in": 3600, "refresh_token": "renewed-refresh"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/shows/trending"))
        .and(header("Authorization", "Bearer renewed"))
        .respond_with(ok_json(
            json!([{"show": {"title": "S", "ids": {"tvdb": 5}}}]),
        ))
        .mount(&server)
        .await;
    let svc = ImportListService::new(&ctx);
    let d = svc
        .create(definition(
            "TraktPopularImport",
            "TraktPopularSettings",
            trakt_settings(
                &server.uri(),
                json!({"traktListType": 0, "expires": "2000-01-01T00:00:00Z"}),
            ),
        ))
        .await
        .unwrap();
    let result = sonarr_core::services::import_lists::fetch::fetch_single(&ctx, &d)
        .await
        .unwrap();
    assert_eq!(result.series.len(), 1);
    assert!(!result.any_failure);
    let stored = svc.get(d.id).await.unwrap();
    assert_eq!(stored.settings["accessToken"], "renewed");
    assert_eq!(stored.settings["refreshToken"], "renewed-refresh");
    assert_eq!(stored.settings["traktListType"], 0);
    assert_ne!(stored.settings["expires"], "2000-01-01T00:00:00Z");
}

// ---------------------------------------------------------------------------
// Simkl / MyAnimeList
// ---------------------------------------------------------------------------

#[tokio::test]
async fn simkl_user_list_parses_shows_and_anime() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/sync/all-items/shows/plantowatch"))
        .and(header("simkl-api-key", "3281c139f576b2f59c1389b22337140b6b087ee17e000e89dbafdcf20af6dac7"))
        .respond_with(ok_json(json!({
            "shows": [{"show": {"title": "Severance", "year": 2022, "ids": {"simkl": 1, "tvdb": "371980", "imdb": "tt11280740"}}}],
            "anime": [
                {"show": {"title": "Frieren", "ids": {"tvdb": "424536", "mal": "52991"}}, "anime_type": "tv"},
                {"show": {"title": "A Movie", "ids": {"tvdb": "1"}}, "anime_type": "movie"},
                {"show": {"title": "Weird", "ids": {"tvdb": "2"}}, "anime_type": "music video"}
            ]
        })))
        .mount(&server)
        .await;
    let d = definition(
        "SimklUserImport",
        "SimklUserSettings",
        json!({"baseUrl": server.uri(), "accessToken": "simkl", "listType": 1, "showType": 0,
               "expires": "0001-01-01T00:00:00Z"}),
    );
    let live = ImportListService::new(&ctx).instance(&d).await.unwrap();
    let items = live.list.fetch(None).await.unwrap();
    let got: Vec<(String, i32, i32)> = items
        .iter()
        .map(|i| (i.title.clone(), i.tvdb_id, i.mal_id))
        .collect();
    assert_eq!(
        got,
        vec![
            ("Frieren".into(), 424536, 52991),
            ("Severance".into(), 371980, 0)
        ]
    );

    // No activity since the last sync: nothing fetched, counted as a
    // failure so nothing is cleaned.
    Mock::given(method("GET"))
        .and(path("/sync/activities"))
        .respond_with(ok_json(
            json!({"tv_shows": {"all": "2020-01-01T00:00:00Z"}}),
        ))
        .mount(&server)
        .await;
    let last = chrono::Utc::now();
    assert!(matches!(
        live.list.fetch(Some(last)).await,
        Err(ImportListError::Unchanged)
    ));
}

#[tokio::test]
async fn my_anime_list_parses_nodes() {
    let (ctx, server) = env().await;
    Mock::given(method("GET"))
        .and(path("/users/@me/animelist"))
        .and(query_param("status", "watching"))
        .and(query_param("limit", "1000"))
        .and(header("Authorization", "Bearer mal"))
        .respond_with(ok_json(json!({"data": [
            {"node": {"id": 52991, "title": "Sousou no Frieren"}, "list_status": {"status": "watching"}}
        ]})))
        .mount(&server)
        .await;
    let d = definition(
        "MyAnimeListImport",
        "MyAnimeListSettings",
        json!({"baseUrl": server.uri(), "listStatus": 1, "accessToken": "mal",
               "refreshToken": "r", "expires": "2999-01-01T00:00:00Z"}),
    );
    let live = ImportListService::new(&ctx).instance(&d).await.unwrap();
    let items = live.list.fetch(None).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].mal_id, 52991);
    assert_eq!(items[0].title, "Sousou no Frieren");
    let svc = ImportListService::new(&ctx);
    let bad = definition(
        "MyAnimeListImport",
        "MyAnimeListSettings",
        json!({"listStatus": 9}),
    );
    let props: Vec<String> = svc
        .validate_settings(&bad)
        .await
        .into_iter()
        .map(|f| f.property_name)
        .collect();
    assert_eq!(props, vec!["SignIn", "ListStatus"]);
    let _ = no_query();
}

// ---------------------------------------------------------------------------
// Catalogue
// ---------------------------------------------------------------------------

#[tokio::test]
async fn catalogue_and_schema_templates() {
    let (ctx, _server) = env().await;
    let svc = ImportListService::new(&ctx);
    let mut names: Vec<String> = svc
        .implementations()
        .into_iter()
        .map(|i| i.implementation)
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "AniListImport",
            "CustomImport",
            "ImdbListImport",
            "MyAnimeListImport",
            "PlexImport",
            "PlexRssImport",
            "SimklUserImport",
            "SonarrImport",
            "TraktListImport",
            "TraktPopularImport",
            "TraktUserImport"
        ]
    );
    let templates = svc.default_definitions();
    let names: Vec<&str> = templates.iter().map(|(i, _, _)| i.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    let (_, sonarr, presets) = templates
        .iter()
        .find(|(i, _, _)| i.implementation == "SonarrImport")
        .unwrap();
    assert!(presets.is_empty());
    assert!(!sonarr.extra.enable_automatic_add);
    assert_eq!(sonarr.settings["profileIds"], json!([]));
    let fields: Vec<String> = svc.fields(sonarr).into_iter().map(|f| f.name).collect();
    assert_eq!(
        fields,
        vec![
            "baseUrl",
            "apiKey",
            "syncSeasonMonitoring",
            "profileIds",
            "tagIds",
            "rootFolderPaths",
            "languageProfileIds"
        ]
    );
    // IMDb's default settings are valid (null list id), so automatic add
    // starts enabled as upstream.
    let (_, imdb, _) = templates
        .iter()
        .find(|(i, _, _)| i.implementation == "ImdbListImport")
        .unwrap();
    assert!(imdb.extra.enable_automatic_add);
    let (info, popular, _) = templates
        .iter()
        .find(|(i, _, _)| i.implementation == "TraktPopularImport")
        .unwrap();
    assert_eq!(info.list_type, 2);
    assert_eq!(info.min_refresh_interval, chrono::TimeDelta::hours(12));
    assert_eq!(popular.settings["traktListType"], 1);
    assert_eq!(popular.settings["baseUrl"], "https://api.trakt.tv");
    let list_type = svc
        .fields(popular)
        .into_iter()
        .find(|f| f.name == "traktListType")
        .unwrap();
    let options = list_type.select_options.unwrap();
    assert_eq!(options.len(), 11);
    assert_eq!(options[1].name, "Popular Shows");
    assert_eq!(options[1].hint.as_deref(), Some("(1)"));
}
