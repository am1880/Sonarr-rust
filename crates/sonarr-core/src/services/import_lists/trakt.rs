//! Trakt lists: a user's list, the popular lists and a user's watch /
//! watched / collection lists (upstream `ImportLists/Trakt/**`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeDelta, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http::{
    execute, fetch_items, json, test_connection, HttpList, ListRequest, ListResponse, ACCEPT_JSON,
};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::oauth;
use super::provider::{self, join, ImportList, ImportListDef, ListEnv};
use super::schema::{
    de_datetime, field, lenient_i32, null_default, oauth_token_fields, ser_datetime, url_slug,
    FieldExt, Rules,
};
use crate::services::providers::{ProviderFailure, ProviderField};

const OAUTH_URL: &str = "https://trakt.tv/oauth/authorize";
const REDIRECT_URI: &str = "https://auth.servarr.com/v1/trakt_sonarr/auth";
const RENEW_PATH: &str = "v1/trakt_sonarr/renew";
/// Sonarr's public Trakt application id (upstream `ClientId`).
pub(crate) const CLIENT_ID: &str =
    "d44ba57cab40c31eb3f797dcfccd203500796539125b333883ec1d94aa62ed4c";

/// Which Trakt list implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraktKind {
    List,
    Popular,
    User,
}

const fn def(
    implementation: &'static str,
    name: &'static str,
    config_contract: &'static str,
    fields: fn() -> Vec<ProviderField>,
    default_settings: fn() -> Value,
    build: provider::BuildFn,
) -> ImportListDef {
    ImportListDef {
        implementation,
        name,
        config_contract,
        list_type: ImportListType::Trakt,
        min_refresh_interval: TimeDelta::hours(12),
        fields,
        default_settings,
        build,
    }
}

pub(crate) const LIST_DEF: ImportListDef = def(
    "TraktListImport",
    "Trakt List",
    "TraktListSettings",
    || fields(TraktKind::List),
    || default_settings(TraktKind::List),
    |env, s| build(TraktKind::List, env, s),
);
pub(crate) const POPULAR_DEF: ImportListDef = def(
    "TraktPopularImport",
    "Trakt Popular List",
    "TraktPopularSettings",
    || fields(TraktKind::Popular),
    || default_settings(TraktKind::Popular),
    |env, s| build(TraktKind::Popular, env, s),
);
pub(crate) const USER_DEF: ImportListDef = def(
    "TraktUserImport",
    "Trakt User",
    "TraktUserSettings",
    || fields(TraktKind::User),
    || default_settings(TraktKind::User),
    |env, s| build(TraktKind::User, env, s),
);

/// `TraktPopularListType`.
const POPULAR_LIST_TYPES: &[(i32, &str)] = &[
    (0, "Trending Shows"),
    (1, "Popular Shows"),
    (2, "Anticipated Shows"),
    (3, "Top Watched Shows By Week"),
    (4, "Top Watched Shows By Month"),
    (5, "Top Watched Shows By Year"),
    (6, "Top Watched Shows Of All Time"),
    (7, "Recommended Shows By Week"),
    (8, "Recommended Shows By Month"),
    (9, "Recommended Shows By Year"),
    (10, "Recommended Shows Of All Time"),
];
/// `TraktUserListType`.
const USER_LIST_TYPES: &[(i32, &str)] = &[
    (0, "User Watch List"),
    (1, "User Watched List"),
    (2, "User Collection List"),
];
/// `TraktUserWatchedListType`.
const WATCHED_LIST_TYPES: &[(i32, &str)] = &[(0, "All"), (1, "In Progress"), (2, "100% Watched")];
/// `TraktUserWatchSorting` (no `[FieldOption]` labels).
const WATCH_SORTING: &[(i32, &str)] = &[(0, "Rank"), (1, "Added"), (2, "Title"), (3, "Released")];

/// The settings of the three Trakt lists (`TraktSettingsBase` plus the
/// list-specific properties; [`default_settings`] keeps each list's own).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraktSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    #[serde(deserialize_with = "de_datetime", serialize_with = "ser_datetime")]
    pub expires: Option<DateTime<Utc>>,
    pub auth_user: Option<String>,
    #[serde(deserialize_with = "lenient_i32")]
    pub limit: i32,
    pub trakt_additional_parameters: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub sign_in: String,
    // List / User
    pub username: Option<String>,
    // List
    pub listname: Option<String>,
    // Popular / User
    #[serde(deserialize_with = "lenient_i32")]
    pub trakt_list_type: i32,
    // Popular
    pub rating: Option<String>,
    pub genres: Option<String>,
    pub years: Option<String>,
    // User
    #[serde(deserialize_with = "lenient_i32")]
    pub trakt_watched_list_type: i32,
    #[serde(deserialize_with = "lenient_i32")]
    pub trakt_watch_sorting: i32,
}

impl Default for TraktSettings {
    fn default() -> Self {
        Self {
            base_url: "https://api.trakt.tv".into(),
            access_token: None,
            refresh_token: None,
            expires: None,
            auth_user: None,
            limit: 100,
            trakt_additional_parameters: None,
            sign_in: "startOAuth".into(),
            username: None,
            listname: None,
            trakt_list_type: 0,
            rating: None,
            genres: None,
            years: None,
            trakt_watched_list_type: 0,
            trakt_watch_sorting: 0,
        }
    }
}

impl std::fmt::Debug for TraktSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TraktSettings")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

fn opt(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or_default()
}

impl TraktSettings {
    fn access(&self) -> &str {
        opt(&self.access_token)
    }

    /// Upstream `TraktSettingsBaseValidator` and the list validators.
    pub fn validate(&self, kind: TraktKind) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", &self.base_url);
        let has_access = !self.access().trim().is_empty();
        let has_refresh = !opt(&self.refresh_token).trim().is_empty();
        r.require(has_access, "SignIn", "Must authenticate with Trakt");
        if has_access {
            r.require(has_refresh, "SignIn", "Must authenticate with Trakt");
        }
        if has_access && has_refresh {
            r.require(
                self.expires.is_some(),
                "SignIn",
                "Must authenticate with Trakt",
            );
        }
        r.require(self.limit > 0, "Limit", "Must be integer greater than 0");
        match kind {
            TraktKind::List => {
                r.not_empty("Username", opt(&self.username));
                r.not_empty("Listname", opt(&self.listname));
            }
            TraktKind::Popular => {
                let rating = opt(&self.rating).trim();
                if !rating.is_empty() && !is_range(rating, true) {
                    r.fail("Rating", "Not a valid rating");
                }
                let years = opt(&self.years).trim();
                if !years.is_empty() && !is_range(years, false) {
                    r.fail("Years", "Not a valid year or range of years");
                }
            }
            TraktKind::User => {
                r.not_empty("AuthUser", opt(&self.auth_user));
            }
        }
        r.finish()
    }
}

/// `^\d+\-\d+$` (`required_range`) or `^\d+(\-\d+)?$`.
fn is_range(value: &str, required_range: bool) -> bool {
    let digits = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit());
    match value.split_once('-') {
        Some((a, b)) => digits(a) && digits(b),
        None => !required_range && digits(value),
    }
}

fn fields(kind: TraktKind) -> Vec<ProviderField> {
    let mut f = oauth_token_fields(true);
    match kind {
        TraktKind::List => {
            f.push(field(1, "username", "Username").help("Username for the List to import from"));
            f.push(field(2, "listname", "List Name").help(
                "List name for import, list must be public or you must have access to the list",
            ));
        }
        TraktKind::Popular => {
            f.push(
                field(1, "traktListType", "List Type")
                    .help("Type of list you're seeking to import from")
                    .labelled_options(POPULAR_LIST_TYPES),
            );
            f.push(field(2, "rating", "Rating").help("Filter series by rating range (0-100)"));
            f.push(field(4, "genres", "Genres").help(
                "Filter series by Trakt Genre Slug (Comma Separated) Only for Popular Lists",
            ));
            f.push(field(5, "years", "Years").help("Filter series by year or year range"));
        }
        TraktKind::User => {
            f.push(
                field(1, "traktListType", "List Type")
                    .help("Type of list you're seeking to import from")
                    .labelled_options(USER_LIST_TYPES),
            );
            f.push(
                field(2, "traktWatchedListType", "Watched List Filter")
                    .help("If List Type is Watched, select the series type you want to import")
                    .labelled_options(WATCHED_LIST_TYPES),
            );
            f.push(
                field(3, "traktWatchSorting", "Watch List Sorting")
                    .help("If List Type is Watched, select the order to sort the list")
                    .plain_options(WATCH_SORTING),
            );
            f.push(
                field(4, "username", "Username")
                    .help("Username for the List to import from (leave empty to use Auth User)"),
            );
        }
    }
    f.push(field(5, "limit", "Limit").help("Limit the number of series to get"));
    f.push(
        field(6, "traktAdditionalParameters", "Additional Parameters")
            .help("Additional Trakt API parameters")
            .advanced(),
    );
    f.push(field(99, "signIn", "Authenticate with Trakt").kind("oAuth"));
    f
}

fn default_settings(kind: TraktKind) -> Value {
    let mut settings = TraktSettings::default();
    if kind == TraktKind::Popular {
        // `TraktPopularListType.Popular`.
        settings.trakt_list_type = 1;
    }
    let mut value = provider::to_value(&settings);
    let drop: &[&str] = match kind {
        TraktKind::List => &[
            "traktListType",
            "rating",
            "genres",
            "years",
            "traktWatchedListType",
            "traktWatchSorting",
        ],
        TraktKind::Popular => &[
            "username",
            "listname",
            "traktWatchedListType",
            "traktWatchSorting",
        ],
        TraktKind::User => &["listname", "rating", "genres", "years"],
    };
    if let Some(obj) = value.as_object_mut() {
        for key in drop {
            obj.remove(*key);
        }
    }
    value
}

fn build(kind: TraktKind, env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(TraktImport {
        kind,
        env,
        settings: Mutex::new(provider::settings(settings)?),
        raw: settings.clone(),
        dirty: Mutex::new(false),
    }))
}

// Wire resources (upstream `TraktAPI.cs`).

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SeriesIds {
    imdb: Option<String>,
    tvdb: Option<i32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SeriesResource {
    #[serde(deserialize_with = "null_default")]
    title: String,
    #[serde(deserialize_with = "null_default")]
    ids: SeriesIds,
    aired_episodes: i32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktResponse {
    show: Option<SeriesResource>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WatchedSeason {
    number: Option<i32>,
    #[serde(deserialize_with = "null_default")]
    episodes: Vec<Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WatchedResponse {
    show: Option<SeriesResource>,
    #[serde(deserialize_with = "null_default")]
    seasons: Vec<WatchedSeason>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UserSettingsResponse {
    user: Option<UserResource>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UserResource {
    ids: Option<UserIds>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UserIds {
    slug: Option<String>,
}

fn item(show: &SeriesResource, with_imdb: bool) -> ImportListItem {
    ImportListItem {
        title: show.title.clone(),
        tvdb_id: show.ids.tvdb.unwrap_or(0),
        imdb_id: if with_imdb {
            show.ids.imdb.clone()
        } else {
            None
        },
        ..Default::default()
    }
}

/// Upstream `TraktParser` / `TraktPopularParser` / `TraktUserParser`.
pub(crate) fn parse(
    kind: TraktKind,
    list_type: i32,
    watched_type: i32,
    content: &str,
) -> ImportListResult<Vec<ImportListItem>> {
    let shows: Vec<ImportListItem> = match (kind, list_type) {
        (TraktKind::List, _) => {
            let responses: Option<Vec<TraktResponse>> = json(content)?;
            responses
                .unwrap_or_default()
                .iter()
                .filter_map(|r| r.show.as_ref().map(|s| item(s, true)))
                .collect()
        }
        (TraktKind::Popular, 1) => {
            let series: Option<Vec<SeriesResource>> = json(content)?;
            series
                .unwrap_or_default()
                .iter()
                .map(|s| item(s, false))
                .collect()
        }
        (TraktKind::User, 1) => {
            let watched: Option<Vec<WatchedResponse>> = json(content)?;
            watched
                .unwrap_or_default()
                .iter()
                .filter_map(|w| {
                    let show = w.show.as_ref()?;
                    let watched_episodes: usize = w
                        .seasons
                        .iter()
                        .filter(|s| s.number.is_some_and(|n| n > 0))
                        .map(|s| s.episodes.len())
                        .sum();
                    let aired = usize::try_from(show.aired_episodes).unwrap_or(0);
                    let keep = match watched_type {
                        1 => watched_episodes < aired,
                        2 => watched_episodes == aired,
                        _ => true,
                    };
                    keep.then(|| item(show, false))
                })
                .collect()
        }
        _ => {
            let responses: Option<Vec<TraktResponse>> = json(content)?;
            responses
                .unwrap_or_default()
                .iter()
                .filter_map(|r| r.show.as_ref().map(|s| item(s, false)))
                .collect()
        }
    };
    Ok(shows)
}

/// Upstream `TraktImportBase` and its three subclasses.
pub struct TraktImport {
    kind: TraktKind,
    env: ListEnv,
    settings: Mutex<TraktSettings>,
    /// The stored settings document, patched with renewed tokens.
    raw: Value,
    dirty: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TraktImport {
    fn current(&self) -> TraktSettings {
        lock(&self.settings).clone()
    }

    fn api_request(&self, url: Url, token: &str) -> ListRequest {
        ListRequest::get(url, ACCEPT_JSON)
            .header("trakt-api-version", "2")
            .header("trakt-api-key", CLIENT_ID)
            .bearer(token)
    }

    fn list_url(&self, s: &TraktSettings) -> ImportListResult<Url> {
        let base = s.base_url.trim();
        let link = match self.kind {
            TraktKind::List => format!(
                "{base}/users/{}/lists/{}/items/show,season,episode?limit={}",
                opt(&s.username).trim(),
                url_slug(opt(&s.listname)),
                s.limit
            ),
            TraktKind::Popular => {
                let path = match s.trakt_list_type {
                    0 => "/shows/trending",
                    1 => "/shows/popular",
                    2 => "/shows/anticipated",
                    3 => "/shows/watched/weekly",
                    4 => "/shows/watched/monthly",
                    5 => "/shows/watched/yearly",
                    6 => "/shows/watched/all",
                    7 => "/shows/recommended/weekly",
                    8 => "/shows/recommended/monthly",
                    // Upstream maps "all time" to yearly as well.
                    9 | 10 => "/shows/recommended/yearly",
                    _ => "",
                };
                format!(
                    "{base}{path}?years={}&genres={}&ratings={}&limit={}{}",
                    opt(&s.years),
                    opt(&s.genres).to_lowercase(),
                    opt(&s.rating),
                    s.limit,
                    opt(&s.trakt_additional_parameters)
                )
            }
            TraktKind::User => {
                let user = if opt(&s.username).trim().is_empty() {
                    opt(&s.auth_user).trim()
                } else {
                    opt(&s.username).trim()
                };
                match s.trakt_list_type {
                    1 => format!(
                        "{base}/users/{user}/watched/shows?extended=full&limit={}",
                        s.limit
                    ),
                    2 => format!("{base}/users/{user}/collection/shows?limit={}", s.limit),
                    _ => {
                        let sorting = match s.trakt_watch_sorting {
                            1 => "added",
                            2 => "title",
                            3 => "released",
                            _ => "rank",
                        };
                        format!(
                            "{base}/users/{user}/watchlist/shows/{sorting}?limit={}",
                            s.limit
                        )
                    }
                }
            }
        };
        Url::parse(&link).map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))
    }

    /// Upstream `RefreshToken`.
    async fn refresh_token(&self) -> ImportListResult<()> {
        tracing::trace!("Refreshing Token");
        let refresh = self.current().refresh_token.unwrap_or_default();
        let url = join(&self.env.endpoints.servarr_auth, RENEW_PATH);
        let Some(token) = oauth::renew(&self.env.http, url, &refresh, "trakt").await? else {
            return Ok(());
        };
        let mut s = lock(&self.settings);
        s.access_token = token.access_token;
        s.expires = Some(Utc::now() + Duration::seconds(token.expires_in));
        if token.refresh_token.is_some() {
            s.refresh_token = token.refresh_token;
        }
        *lock(&self.dirty) = true;
        Ok(())
    }

    /// Upstream `GetUserName`.
    async fn user_name(&self, access_token: &str) -> Option<String> {
        let base = self.current().base_url;
        let url = Url::parse(&format!("{}/users/settings", base.trim_end_matches('/'))).ok()?;
        let request = self.api_request(url, access_token);
        match execute(&self.env.http, &request).await {
            Ok(response) => serde_json::from_str::<UserSettingsResponse>(&response.content)
                .ok()
                .and_then(|r| r.user)
                .and_then(|u| u.ids)
                .and_then(|i| i.slug),
            Err(_) => {
                tracing::warn!("Error refreshing trakt access token");
                None
            }
        }
    }
}

#[async_trait]
impl HttpList for TraktImport {
    fn client(&self) -> &reqwest::Client {
        &self.env.http
    }

    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>> {
        let s = self.current();
        let url = self.list_url(&s)?;
        Ok(vec![vec![vec![self.api_request(url, s.access())]]])
    }

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
        response.pre_process("Trakt API")?;
        let s = self.current();
        parse(
            self.kind,
            s.trakt_list_type,
            s.trakt_watched_list_type,
            &response.content,
        )
    }
}

#[async_trait]
impl ImportList for TraktImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        self.current().validate(self.kind)
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        let expires = self.current().expires;
        tracing::trace!("Access token expires at {expires:?}");
        if expires.is_none_or(|e| e < Utc::now() + Duration::minutes(5)) {
            self.refresh_token().await?;
        }
        fetch_items(self).await
    }

    async fn test(&self) -> Vec<ProviderFailure> {
        test_connection(self).await
    }

    async fn request_action(
        &self,
        action: &str,
        query: &HashMap<String, String>,
    ) -> ImportListResult<Value> {
        match action.to_ascii_lowercase().as_str() {
            "startoauth" => oauth::start(OAUTH_URL, Some(CLIENT_ID), REDIRECT_URI, query),
            "getoauthtoken" => {
                let token = oauth::returned_token(query)?;
                let auth_user = self.user_name(&token.access_token).await;
                Ok(json!({
                    "accessToken": token.access_token,
                    "expires": oauth::json_date(token.expires),
                    "refreshToken": token.refresh_token,
                    "authUser": auth_user,
                }))
            }
            _ => Ok(json!({})),
        }
    }

    fn updated_settings(&self) -> Option<Value> {
        if !*lock(&self.dirty) {
            return None;
        }
        Some(patch_tokens(
            &self.raw,
            &provider::to_value(&self.current()),
        ))
    }
}

/// `raw` with the token properties of `current` (renewal changes nothing
/// else).
pub(crate) fn patch_tokens(raw: &Value, current: &Value) -> Value {
    let mut out = raw.clone();
    if !out.is_object() {
        out = json!({});
    }
    if let (Some(obj), Some(cur)) = (out.as_object_mut(), current.as_object()) {
        for key in ["accessToken", "refreshToken", "expires"] {
            if let Some(v) = cur.get(key) {
                obj.insert(key.to_string(), v.clone());
            }
        }
    }
    out
}
