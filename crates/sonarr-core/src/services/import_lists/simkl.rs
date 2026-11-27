//! Simkl user lists (upstream `ImportLists/Simkl/**`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeDelta, Utc};
use reqwest::Url;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use super::http::{
    execute, fetch_items, json, test_connection, HttpList, ListRequest, ListResponse, ACCEPT_JSON,
};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::oauth;
use super::provider::{self, join, ImportList, ImportListDef, ListEnv};
use super::schema::{
    de_datetime, field, lenient_i32, null_default, oauth_token_fields, ser_datetime, FieldExt,
    Rules,
};
use super::trakt::patch_tokens;
use crate::services::providers::{ProviderFailure, ProviderField};

const OAUTH_URL: &str = "https://simkl.com/oauth/authorize";
const REDIRECT_URI: &str = "https://auth.servarr.com/v1/simkl_sonarr/auth";
const RENEW_PATH: &str = "v1/simkl_sonarr/renew";
/// Sonarr's public Simkl application id (upstream `ClientId`).
const CLIENT_ID: &str = "3281c139f576b2f59c1389b22337140b6b087ee17e000e89dbafdcf20af6dac7";

pub(crate) const USER_DEF: ImportListDef = ImportListDef {
    implementation: "SimklUserImport",
    name: "Simkl User Watchlist",
    config_contract: "SimklUserSettings",
    list_type: ImportListType::Simkl,
    min_refresh_interval: TimeDelta::hours(6),
    fields,
    default_settings,
    build,
};

/// `SimklUserListType` (URL segment, label).
const LIST_TYPES: &[(i32, &str, &str)] = &[
    (0, "watching", "Watching"),
    (1, "plantowatch", "Plan To Watch"),
    (2, "hold", "Hold"),
    (3, "completed", "Completed"),
    (4, "dropped", "Dropped"),
];
/// `SimklUserShowType`.
const SHOW_TYPES: &[(i32, &str)] = &[(0, "Shows"), (1, "Anime")];

/// Upstream `SimklUserSettings`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SimklUserSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    #[serde(deserialize_with = "de_datetime", serialize_with = "ser_datetime")]
    pub expires: Option<DateTime<Utc>>,
    pub auth_user: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub sign_in: String,
    #[serde(deserialize_with = "lenient_i32")]
    pub list_type: i32,
    #[serde(deserialize_with = "lenient_i32")]
    pub show_type: i32,
}

impl Default for SimklUserSettings {
    fn default() -> Self {
        Self {
            base_url: "https://api.simkl.com".into(),
            access_token: None,
            refresh_token: None,
            expires: None,
            auth_user: None,
            sign_in: "startOAuth".into(),
            list_type: 0,
            show_type: 0,
        }
    }
}

impl std::fmt::Debug for SimklUserSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimklUserSettings")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl SimklUserSettings {
    fn access(&self) -> &str {
        self.access_token.as_deref().unwrap_or_default()
    }

    fn refresh(&self) -> &str {
        self.refresh_token.as_deref().unwrap_or_default()
    }

    /// Upstream `SimklSettingsBaseValidator`.
    pub fn validate(&self) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", &self.base_url);
        let has_access = !self.access().trim().is_empty();
        r.require(has_access, "SignIn", "Must authenticate with Simkl");
        if has_access && !self.refresh().trim().is_empty() {
            r.require(
                self.expires.is_some(),
                "SignIn",
                "Must authenticate with Simkl",
            );
        }
        r.finish()
    }
}

fn fields() -> Vec<ProviderField> {
    let mut f = oauth_token_fields(true);
    let labelled: Vec<(i32, &str)> = LIST_TYPES.iter().map(|(v, _, l)| (*v, *l)).collect();
    f.push(
        field(1, "listType", "List Type")
            .help("Type of list you're seeking to import from")
            .labelled_options(&labelled),
    );
    f.push(
        field(1, "showType", "Show Type")
            .help("Type of show you're seeking to import from")
            .plain_options(SHOW_TYPES),
    );
    f.push(field(99, "signIn", "Authenticate with Simkl").kind("oAuth"));
    f
}

fn default_settings() -> Value {
    provider::to_value(&SimklUserSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(SimklUserImport {
        env,
        settings: Mutex::new(provider::settings(settings)?),
        raw: settings.clone(),
        dirty: Mutex::new(false),
    }))
}

/// Simkl ids arrive as strings or numbers.
fn id_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Ids {
    #[serde(deserialize_with = "id_string")]
    imdb: Option<String>,
    #[serde(deserialize_with = "id_string")]
    tvdb: Option<String>,
    #[serde(deserialize_with = "id_string")]
    mal: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Props {
    #[serde(deserialize_with = "null_default")]
    title: String,
    #[serde(deserialize_with = "null_default")]
    ids: Ids,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SeriesResource {
    show: Option<Props>,
    anime_type: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklResponse {
    shows: Option<Vec<SeriesResource>>,
    anime: Option<Vec<SeriesResource>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Activities {
    tv_shows: Option<TvActivity>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TvActivity {
    all: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UserSettings {
    account: Option<Account>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Account {
    id: i64,
}

fn parse_id(s: &Option<String>) -> i32 {
    s.as_deref()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// Upstream `SimklParser`.
pub(crate) fn parse(content: &str) -> ImportListResult<Vec<ImportListItem>> {
    let response: Option<SimklResponse> = json(content)?;
    let Some(response) = response else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for show in response.anime.unwrap_or_default() {
        let Some(props) = show.show else { continue };
        let tvdb = parse_id(&props.ids.tvdb);
        let supported = matches!(
            show.anime_type
                .as_deref()
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("tv" | "ona" | "ova" | "special")
        );
        if tvdb > 0 && supported {
            out.push(ImportListItem {
                title: props.title,
                imdb_id: props.ids.imdb,
                tvdb_id: tvdb,
                mal_id: parse_id(&props.ids.mal),
                ..Default::default()
            });
        } else {
            tracing::warn!(
                "Skipping info grabbing for '{}' because it is an unsupported content type.",
                props.title
            );
        }
    }
    for show in response.shows.unwrap_or_default() {
        let Some(props) = show.show else { continue };
        out.push(ImportListItem {
            tvdb_id: parse_id(&props.ids.tvdb),
            title: props.title,
            imdb_id: props.ids.imdb,
            ..Default::default()
        });
    }
    Ok(out)
}

/// Upstream `SimklUserImport` (+ `SimklImportBase`).
pub struct SimklUserImport {
    env: ListEnv,
    settings: Mutex<SimklUserSettings>,
    raw: Value,
    dirty: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SimklUserImport {
    fn current(&self) -> SimklUserSettings {
        lock(&self.settings).clone()
    }

    fn api(&self, path: &str, token: &str) -> ImportListResult<ListRequest> {
        let base = self.current().base_url;
        let url = Url::parse(&format!("{}/{path}", base.trim().trim_end_matches('/')))
            .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
        Ok(ListRequest::get(url, ACCEPT_JSON)
            .header("simkl-api-key", CLIENT_ID)
            .bearer(token))
    }

    async fn refresh_token(&self) -> ImportListResult<()> {
        tracing::trace!("Refreshing Token");
        let refresh = self.current().refresh_token.unwrap_or_default();
        let url = join(&self.env.endpoints.servarr_auth, RENEW_PATH);
        let Some(token) = oauth::renew(&self.env.http, url, &refresh, "simkl").await? else {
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

    /// Upstream `GetLastActivity`: now when unknown.
    async fn last_activity(&self) -> DateTime<Utc> {
        let token = self.current().access_token.unwrap_or_default();
        let Ok(request) = self.api("sync/activities", &token) else {
            return Utc::now();
        };
        match execute(&self.env.http, &request).await {
            Ok(response) => serde_json::from_str::<Activities>(&response.content)
                .ok()
                .and_then(|a| a.tv_shows)
                .and_then(|t| t.all)
                .and_then(|a| super::schema::parse_datetime(&a))
                .unwrap_or_else(Utc::now),
            Err(_) => {
                tracing::warn!("Error fetching user activity");
                Utc::now()
            }
        }
    }

    async fn user_id(&self, access_token: &str) -> Option<String> {
        let request = self.api("users/settings", access_token).ok()?;
        match execute(&self.env.http, &request).await {
            Ok(response) => serde_json::from_str::<UserSettings>(&response.content)
                .ok()
                .and_then(|s| s.account)
                .map(|a| a.id.to_string()),
            Err(_) => {
                tracing::warn!("Error refreshing simkl access token");
                None
            }
        }
    }
}

#[async_trait]
impl HttpList for SimklUserImport {
    fn client(&self) -> &reqwest::Client {
        &self.env.http
    }

    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>> {
        let s = self.current();
        let show = SHOW_TYPES
            .iter()
            .find(|(v, _)| *v == s.show_type)
            .map(|(_, n)| n.to_lowercase())
            .unwrap_or_else(|| s.show_type.to_string());
        let list = LIST_TYPES
            .iter()
            .find(|(v, _, _)| *v == s.list_type)
            .map(|(_, n, _)| (*n).to_string())
            .unwrap_or_else(|| s.list_type.to_string());
        let request = self.api(&format!("sync/all-items/{show}/{list}"), s.access())?;
        Ok(vec![vec![vec![request]]])
    }

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
        response.pre_process("Simkl API")?;
        parse(&response.content)
    }
}

#[async_trait]
impl ImportList for SimklUserImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        self.current().validate()
    }

    async fn fetch(
        &self,
        last_info_sync: Option<DateTime<Utc>>,
    ) -> ImportListResult<Vec<ImportListItem>> {
        let s = self.current();
        // Simkl does not expire tokens today; renew if it ever does.
        if !s.refresh().trim().is_empty()
            && s.expires
                .is_none_or(|e| e < Utc::now() + Duration::minutes(5))
        {
            self.refresh_token().await?;
        }
        if let Some(last) = last_info_sync {
            let activity = self.last_activity().await;
            if activity < last - Duration::hours(2) {
                return Err(ImportListError::Unchanged);
            }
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
                let auth_user = self.user_id(&token.access_token).await;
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
