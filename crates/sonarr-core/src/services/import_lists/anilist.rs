//! AniList user lists (upstream v4 `ImportLists/AniList/*`): the user's
//! anime list through AniList's GraphQL API, paged by `hasNextPage`, with
//! OAuth through Servarr's auth service.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeDelta, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http::{execute, ListRequest, ListResponse, ACCEPT_JSON};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::oauth;
use super::provider::{self, join, ImportList, ImportListDef, ListEnv};
use super::schema::{
    de_datetime, field, null_default, oauth_token_fields, ser_datetime, FieldExt, Rules,
};
use super::trakt::patch_tokens;
use crate::services::providers::{ProviderFailure, ProviderField};

/// Upstream `AniListImportBase` constants.
const OAUTH_URL: &str = "https://anilist.co/api/v2/oauth/authorize";
const REDIRECT_PATH: &str = "v1/anilist_sonarr/auth";
const RENEW_PATH: &str = "v1/anilist_sonarr/renew";
const CLIENT_ID: &str = "13780";

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "AniListImport",
    name: "AniList List",
    config_contract: "AniListSettings",
    list_type: ImportListType::Other,
    min_refresh_interval: TimeDelta::hours(12),
    fields,
    default_settings,
    build,
};

/// Upstream `AniListAPI.QueryList` (AniList returns at most 50 items per
/// page).
const QUERY_LIST: &str = r"
            query ($id: String, $statusType: [MediaListStatus], $page: Int) {
                Page(page: $page) {
                    pageInfo {
                        currentPage
                        lastPage
                        hasNextPage
                    }
                    mediaList(userName: $id, type: ANIME, status_in: $statusType) {
                        status
                        progress
                        media {
                            id
                            format
                            title {
                                userPreferred
                                romaji
                            }
                            status
                            episodes
                            startDate {
                                year
                                month
                                day
                            }
                            endDate {
                                year
                                month
                                day
                            }
                        }
                    }
                }
            }
        ";

/// Upstream `AniListSettings`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AniListSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    #[serde(deserialize_with = "de_datetime", serialize_with = "ser_datetime")]
    pub expires: Option<DateTime<Utc>>,
    pub sign_in: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub username: String,
    pub import_current: bool,
    pub import_planning: bool,
    pub import_completed: bool,
    pub import_dropped: bool,
    pub import_paused: bool,
    pub import_repeating: bool,
    pub import_finished: bool,
    pub import_releasing: bool,
    pub import_unreleased: bool,
    pub import_cancelled: bool,
    pub import_hiatus: bool,
}

impl Default for AniListSettings {
    fn default() -> Self {
        Self {
            base_url: "https://graphql.anilist.co".into(),
            access_token: None,
            refresh_token: None,
            expires: None,
            sign_in: Some("startOAuth".into()),
            username: String::new(),
            import_current: true,
            import_planning: true,
            import_completed: false,
            import_dropped: false,
            import_paused: false,
            import_repeating: false,
            import_finished: true,
            import_releasing: true,
            import_unreleased: false,
            import_cancelled: false,
            import_hiatus: false,
        }
    }
}

impl std::fmt::Debug for AniListSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AniListSettings")
            .field("access_token", &"<redacted>")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

const SECTION_IMPORT: &str = "Import List Status";

fn fields() -> Vec<ProviderField> {
    let checkbox = |order: i32, name: &str, label: &str, help: &str| {
        let mut f = field(order, name, label).kind("checkbox").help(help);
        f.section = Some(SECTION_IMPORT.into());
        f
    };
    let mut f = oauth_token_fields(false);
    f.push(field(1, "username", "Username").help("Username for the List to import from"));
    f.extend([
        checkbox(
            2,
            "importCurrent",
            "Import Watching",
            "List: Currently Watching",
        ),
        checkbox(
            3,
            "importPlanning",
            "Import Planning",
            "List: Planning to Watch",
        ),
        checkbox(
            4,
            "importCompleted",
            "Import Completed",
            "List: Completed Watching",
        ),
        checkbox(5, "importDropped", "Import Dropped", "List: Dropped"),
        checkbox(6, "importPaused", "Import Paused", "List: On Hold"),
        checkbox(
            7,
            "importRepeating",
            "Import Repeating",
            "List: Currently Re-watching",
        ),
        checkbox(
            8,
            "importFinished",
            "Import Finished",
            "Media: All episodes have aired",
        ),
        checkbox(
            9,
            "importReleasing",
            "Import Releasing",
            "Media: Currently airing new episodes",
        ),
        checkbox(
            10,
            "importUnreleased",
            "Import Not Yet Released",
            "Media: Airing has not yet started",
        ),
        checkbox(
            11,
            "importCancelled",
            "Import Cancelled",
            "Media: Series is cancelled",
        ),
        checkbox(
            12,
            "importHiatus",
            "Import Hiatus",
            "Media: Series on Hiatus",
        ),
    ]);
    f.push(field(99, "signIn", "Authenticate with AniList").kind("oAuth"));
    f
}

fn default_settings() -> Value {
    provider::to_value(&AniListSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(AniListImport {
        env,
        settings: Mutex::new(provider::settings(settings)?),
        raw: settings.clone(),
        dirty: Mutex::new(false),
    }))
}

/// Upstream `PageInfo`.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct PageInfo {
    pub current_page: i32,
    pub last_page: i32,
    pub has_next_page: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MediaTitles {
    user_preferred: Option<String>,
    /// Upstream's `UserRomaji`: the query asks for `romaji`, so this is
    /// always null there too.
    user_romaji: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Media {
    id: i32,
    status: Option<String>,
    title: Option<MediaTitles>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MediaListEntry {
    media: Option<Media>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MediaPage {
    page_info: Option<PageInfo>,
    media_list: Option<Vec<MediaListEntry>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct MediaPageData {
    page: Option<MediaPage>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MediaPageResponse {
    data: Option<MediaPageData>,
}

/// Upstream `AniListParser.ValidateMediaStatus`.
fn media_status_wanted(settings: &AniListSettings, status: Option<&str>) -> bool {
    match status {
        Some("FINISHED") => settings.import_finished,
        Some("RELEASING") => settings.import_releasing,
        Some("NOT_YET_RELEASED") => settings.import_unreleased,
        Some("CANCELLED") => settings.import_cancelled,
        Some("HIATUS") => settings.import_hiatus,
        _ => false,
    }
}

/// Upstream `AniListParser.ParseResponse`: the page's entries whose media
/// status is wanted, and the page info (`None` when the response has no
/// list).
pub(crate) fn parse_page(
    settings: &AniListSettings,
    response: &ListResponse,
) -> ImportListResult<(Vec<ImportListItem>, Option<PageInfo>)> {
    if response.status != 200 {
        return Err(ImportListError::Response(format!(
            "Anilist API call resulted in an unexpected StatusCode [{}]",
            response.status
        )));
    }
    if response
        .content_type
        .as_deref()
        .is_some_and(|c| !c.contains("text/json"))
        && response.accept.contains("text/json")
    {
        return Err(ImportListError::Response(
            "Anilist API responded with html content. Site is likely blocked or unavailable."
                .into(),
        ));
    }
    let parsed: MediaPageResponse = serde_json::from_str(&response.content)
        .map_err(|e| ImportListError::Response(format!("Unable to parse response: {e}")))?;
    let Some(page) = parsed.data.and_then(|d| d.page) else {
        return Ok((Vec::new(), None));
    };
    let Some(list) = page.media_list else {
        return Ok((Vec::new(), None));
    };
    let items = list
        .into_iter()
        .filter_map(|e| e.media)
        .filter(|m| media_status_wanted(settings, m.status.as_deref()))
        .map(|m| {
            let title = m
                .title
                .and_then(|t| t.user_preferred.or(t.user_romaji))
                .unwrap_or_default();
            ImportListItem {
                ani_list_id: m.id,
                title,
                ..Default::default()
            }
        })
        .collect();
    Ok((items, page.page_info))
}

/// Upstream `AniListRequestGenerator.BuildStatusFilter`.
fn status_filter(s: &AniListSettings) -> Vec<&'static str> {
    [
        (s.import_completed, "COMPLETED"),
        (s.import_current, "CURRENT"),
        (s.import_dropped, "DROPPED"),
        (s.import_paused, "PAUSED"),
        (s.import_planning, "PLANNING"),
        (s.import_repeating, "REPEATING"),
    ]
    .into_iter()
    .filter_map(|(on, status)| on.then_some(status))
    .collect()
}

/// Upstream `AniListAPI.BuildQuery(QueryList, { id, statusType, page })`.
pub(crate) fn query_body(s: &AniListSettings, page: i32) -> String {
    json!({
        "query": QUERY_LIST,
        "variables": {
            "id": s.username,
            "statusType": status_filter(s),
            "page": page,
        },
    })
    .to_string()
}

/// Upstream `AniListImport`.
pub struct AniListImport {
    env: ListEnv,
    settings: Mutex<AniListSettings>,
    raw: Value,
    dirty: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AniListImport {
    fn current(&self) -> AniListSettings {
        lock(&self.settings).clone()
    }

    /// Upstream `AniListRequestGenerator.GetRequest(page)`.
    fn request(&self, page: i32) -> ImportListResult<ListRequest> {
        let s = self.current();
        let url = Url::parse(s.base_url.trim())
            .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
        let request = ListRequest::post(url, ACCEPT_JSON, "application/json", query_body(&s, page));
        Ok(request.bearer(s.access_token.as_deref().unwrap_or_default()))
    }

    async fn page(&self, page: i32) -> ImportListResult<(Vec<ImportListItem>, Option<PageInfo>)> {
        let response = execute(&self.env.http, &self.request(page)?).await?;
        parse_page(&self.current(), &response)
    }

    /// Upstream `CheckToken`: renews the token when it expires within five
    /// minutes.
    async fn check_token(&self) -> ImportListResult<()> {
        let s = self.current();
        tracing::trace!("Access token expires at {:?}", s.expires);
        if s.expires
            .is_some_and(|e| e >= Utc::now() + Duration::minutes(5))
        {
            return Ok(());
        }
        tracing::trace!("Refreshing Token");
        let refresh = s.refresh_token.unwrap_or_default();
        let url = join(&self.env.endpoints.servarr_auth, RENEW_PATH);
        let Some(token) = oauth::renew(&self.env.http, url, &refresh, "AniList").await? else {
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
}

/// Upstream `IsValidItem`.
fn is_valid_item(item: &ImportListItem) -> bool {
    !(item.title.trim().is_empty() && item.imdb().is_none() && item.tmdb_id == 0)
}

#[async_trait]
impl ImportList for AniListImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        let s = self.current();
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", &s.base_url);
        let blank = |v: &Option<String>| v.as_deref().unwrap_or_default().trim().is_empty();
        let message = "Must authenticate with AniList";
        // Access token, then (when there is one) refresh token, then (when
        // there are both) expiry: one failure, all on `SignIn`.
        if blank(&s.access_token) || blank(&s.refresh_token) || s.expires.is_none() {
            r.fail("SignIn", message);
        }
        r.not_empty("Username", &s.username);
        if !(s.import_current
            || s.import_planning
            || s.import_completed
            || s.import_dropped
            || s.import_paused
            || s.import_repeating)
        {
            r.fail("ImportCurrent", "At least one status type must be selected");
        }
        r.finish()
    }

    /// Upstream `AniListImport.FetchItems`: pages until the server reports
    /// no next page.
    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        self.check_token().await?;
        let mut items = Vec::new();
        let mut page = 1;
        loop {
            let (found, info) = self.page(page).await?;
            items.extend(found.into_iter().filter(is_valid_item));
            match info {
                Some(info) if info.has_next_page => page = info.current_page + 1,
                _ => break,
            }
        }
        Ok(items)
    }

    /// Upstream `AniListImport.TestConnection`: pages while every result of
    /// a page was filtered out and there are more.
    async fn test(&self) -> Vec<ProviderFailure> {
        let mut page = 1;
        loop {
            match self.page(page).await {
                Ok((found, info)) => {
                    let more = info.is_some_and(|i| i.has_next_page);
                    if !found.is_empty() {
                        return Vec::new();
                    }
                    match info {
                        Some(info) if more => page = info.current_page + 1,
                        _ => {
                            return vec![ProviderFailure::warning(
                                "",
                                "No results were returned from your import list, please check your settings and the log for details.",
                            )]
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("Unable to connect to import list: {e}");
                    return vec![ProviderFailure::error(
                        "",
                        format!("Unable to connect to import list: {e}. Check the log surrounding this error for details."),
                    )];
                }
            }
        }
    }

    async fn request_action(
        &self,
        action: &str,
        query: &HashMap<String, String>,
    ) -> ImportListResult<Value> {
        match action {
            "startOAuth" => {
                let redirect = join(&self.env.endpoints.servarr_auth, REDIRECT_PATH);
                oauth::start(OAUTH_URL, Some(CLIENT_ID), redirect.as_str(), query)
            }
            "getOAuthToken" => {
                let token = oauth::returned_token(query)?;
                Ok(json!({
                    "accessToken": token.access_token,
                    "expires": oauth::json_date(token.expires),
                    "refreshToken": token.refresh_token,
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

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"{"data":{"Page":{"pageInfo":{"currentPage":1,"lastPage":2,"hasNextPage":true},"mediaList":[
        {"status":"CURRENT","progress":3,"media":{"id":16498,"format":"TV","title":{"userPreferred":"Shingeki no Kyojin","romaji":"Shingeki no Kyojin"},"status":"FINISHED","episodes":25}},
        {"status":"PLANNING","progress":0,"media":{"id":1,"format":"TV","title":{"userPreferred":"Cowboy Bebop"},"status":"FINISHED","episodes":26}},
        {"status":"CURRENT","progress":0,"media":{"id":2,"format":"TV","title":{"userPreferred":"Cancelled Show"},"status":"CANCELLED","episodes":3}},
        {"status":"CURRENT","progress":0,"media":{"id":3,"format":"TV","title":{"userPreferred":"Coming Soon"},"status":"NOT_YET_RELEASED"}},
        {"status":"CURRENT","progress":0,"media":{"id":4,"format":"TV","title":{"romaji":"Romaji Only"},"status":"RELEASING"}}
    ]}}}"#;

    fn response(content: &str) -> ListResponse {
        ListResponse {
            status: 200,
            content_type: Some("application/json; charset=utf-8".into()),
            accept: ACCEPT_JSON,
            content: content.into(),
            redirected: false,
        }
    }

    #[test]
    fn parses_entries_with_wanted_media_status() {
        let (items, info) = parse_page(&AniListSettings::default(), &response(PAGE)).unwrap();
        let view: Vec<_> = items
            .iter()
            .map(|i| (i.ani_list_id, i.title.as_str()))
            .collect();
        // Defaults: finished and releasing media only; the romaji-only
        // title is empty, as upstream reads `userRomaji`.
        assert_eq!(
            view,
            vec![(16498, "Shingeki no Kyojin"), (1, "Cowboy Bebop"), (4, "")]
        );
        assert!(!is_valid_item(&items[2]));
        assert_eq!(
            info,
            Some(PageInfo {
                current_page: 1,
                last_page: 2,
                has_next_page: true
            })
        );

        let settings = AniListSettings {
            import_cancelled: true,
            import_unreleased: true,
            ..AniListSettings::default()
        };
        let (items, _) = parse_page(&settings, &response(PAGE)).unwrap();
        assert_eq!(items.len(), 5);
    }

    #[test]
    fn missing_list_and_bad_status() {
        let (items, info) =
            parse_page(&AniListSettings::default(), &response(r#"{"data":null}"#)).unwrap();
        assert!(items.is_empty() && info.is_none());
        let mut r = response(PAGE);
        r.status = 500;
        let err = parse_page(&AniListSettings::default(), &r).unwrap_err();
        assert!(err.to_string().contains("unexpected StatusCode"), "{err}");
    }

    #[test]
    fn query_variables_follow_the_settings() {
        let settings = AniListSettings {
            username: "someone".into(),
            import_completed: true,
            ..AniListSettings::default()
        };
        let body: Value = serde_json::from_str(&query_body(&settings, 3)).unwrap();
        assert_eq!(body["variables"]["id"], "someone");
        assert_eq!(body["variables"]["page"], 3);
        assert_eq!(
            body["variables"]["statusType"],
            json!(["COMPLETED", "CURRENT", "PLANNING"])
        );
        assert!(body["query"]
            .as_str()
            .unwrap()
            .contains("mediaList(userName: $id"));
    }

    #[test]
    fn listed_with_upstream_name_fields_and_defaults() {
        let def = provider::find("AniListImport").unwrap();
        assert_eq!(def.name, "AniList List");
        assert_eq!(def.config_contract, "AniListSettings");
        assert_eq!(def.min_refresh_interval, TimeDelta::hours(12));
        let names: Vec<String> = (def.fields)().into_iter().map(|f| f.name).collect();
        assert_eq!(names.first().map(String::as_str), Some("accessToken"));
        assert!(names.contains(&"importHiatus".to_string()));
        assert_eq!(names.last().map(String::as_str), Some("signIn"));
        let defaults = (def.default_settings)();
        assert_eq!(defaults["baseUrl"], "https://graphql.anilist.co");
        assert_eq!(defaults["signIn"], "startOAuth");
        assert_eq!(defaults["importCurrent"], true);
        assert_eq!(defaults["importCompleted"], false);
    }

    fn list(settings: AniListSettings) -> AniListImport {
        let env = ListEnv {
            http: reqwest::Client::new(),
            endpoints: Arc::new(Default::default()),
            plex_client_identifier: String::new(),
            services: Url::parse("https://services.sonarr.tv/v1/").unwrap(),
            definition_id: 1,
            definition_name: "AniList".into(),
        };
        AniListImport {
            env,
            raw: provider::to_value(&settings),
            settings: Mutex::new(settings),
            dirty: Mutex::new(false),
        }
    }

    #[tokio::test]
    async fn oauth_start_url_matches_upstream() {
        let l = list(AniListSettings::default());
        let q = HashMap::from([(
            "callbackUrl".to_string(),
            "http://localhost:8989/oauth.html".to_string(),
        )]);
        let v = l.request_action("startOAuth", &q).await.unwrap();
        assert_eq!(
            v["oauthUrl"],
            "https://anilist.co/api/v2/oauth/authorize?client_id=13780&response_type=code&redirect_uri=https%3A%2F%2Fauth.servarr.com%2Fv1%2Fanilist_sonarr%2Fauth&state=http%3A%2F%2Flocalhost%3A8989%2Foauth.html"
        );
    }

    #[test]
    fn validation_messages() {
        let failures = list(AniListSettings::default()).validate();
        let view: Vec<_> = failures
            .iter()
            .map(|f| (f.property_name.as_str(), f.error_message.as_str()))
            .collect();
        assert_eq!(view[0], ("SignIn", "Must authenticate with AniList"));
        assert_eq!(view[1].0, "Username");
        let ok = AniListSettings {
            username: "someone".into(),
            access_token: Some("a".into()),
            refresh_token: Some("r".into()),
            expires: Some(Utc::now()),
            ..AniListSettings::default()
        };
        assert!(list(ok.clone()).validate().is_empty());
        let none = AniListSettings {
            import_current: false,
            import_planning: false,
            ..ok
        };
        assert_eq!(list(none).validate()[0].property_name, "ImportCurrent");
    }
}
