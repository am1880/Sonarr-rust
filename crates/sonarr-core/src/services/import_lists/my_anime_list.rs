//! MyAnimeList user lists (upstream `ImportLists/MyAnimeList/*`); OAuth runs
//! through Sonarr's services.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeDelta, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http::{
    fetch_items, json, test_connection, HttpList, ListRequest, ListResponse, ACCEPT_JSON,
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

const OAUTH_PATH: &str = "oauth/myanimelist/authorize";
const REDIRECT_PATH: &str = "oauth/myanimelist/auth";
const RENEW_PATH: &str = "oauth/myanimelist/renew";

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "MyAnimeListImport",
    name: "MyAnimeList",
    config_contract: "MyAnimeListSettings",
    list_type: ImportListType::Other,
    min_refresh_interval: TimeDelta::hours(6),
    fields,
    default_settings,
    build,
};

/// `MyAnimeListStatus` (label, API status name).
const STATUSES: &[(i32, &str, Option<&str>)] = &[
    (0, "All", None),
    (1, "Watching", Some("watching")),
    (2, "Completed", Some("completed")),
    (3, "On Hold", Some("on_hold")),
    (4, "Dropped", Some("dropped")),
    (5, "Plan to Watch", Some("plan_to_watch")),
];

/// Upstream `MyAnimeListSettings`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MyAnimeListSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    #[serde(deserialize_with = "lenient_i32")]
    pub list_status: i32,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    #[serde(deserialize_with = "de_datetime", serialize_with = "ser_datetime")]
    pub expires: Option<DateTime<Utc>>,
    pub sign_in: Option<String>,
}

impl Default for MyAnimeListSettings {
    fn default() -> Self {
        Self {
            base_url: "https://api.myanimelist.net/v2".into(),
            list_status: 0,
            access_token: None,
            refresh_token: None,
            expires: None,
            sign_in: None,
        }
    }
}

impl std::fmt::Debug for MyAnimeListSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MyAnimeListSettings")
            .field("access_token", &"<redacted>")
            .field("list_status", &self.list_status)
            .finish_non_exhaustive()
    }
}

fn fields() -> Vec<ProviderField> {
    let options: Vec<(i32, &str)> = STATUSES.iter().map(|(v, l, _)| (*v, *l)).collect();
    let mut f = vec![field(0, "listStatus", "List Status")
        .help("Type of list you want to import from, set to 'All' for all lists")
        .labelled_options(&options)];
    f.extend(oauth_token_fields(false));
    f.push(field(99, "signIn", "Authenticate with MyAnimeList").kind("oAuth"));
    f
}

fn default_settings() -> Value {
    provider::to_value(&MyAnimeListSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(MyAnimeListImport {
        env,
        settings: Mutex::new(provider::settings(settings)?),
        raw: settings.clone(),
        dirty: Mutex::new(false),
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MalResponse {
    #[serde(rename = "data", deserialize_with = "null_default")]
    animes: Vec<MalItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MalItem {
    node: Option<MalNode>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MalNode {
    id: i32,
    #[serde(deserialize_with = "null_default")]
    title: String,
}

/// Upstream `MyAnimeListParser`.
pub(crate) fn parse(content: &str) -> ImportListResult<Vec<ImportListItem>> {
    let response: MalResponse = json(content)?;
    Ok(response
        .animes
        .into_iter()
        .filter_map(|a| a.node)
        .map(|n| ImportListItem {
            title: n.title,
            mal_id: n.id,
            ..Default::default()
        })
        .collect())
}

/// Upstream `MyAnimeListImport`.
pub struct MyAnimeListImport {
    env: ListEnv,
    settings: Mutex<MyAnimeListSettings>,
    raw: Value,
    dirty: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MyAnimeListImport {
    fn current(&self) -> MyAnimeListSettings {
        lock(&self.settings).clone()
    }

    async fn refresh_token(&self) -> ImportListResult<()> {
        tracing::trace!("Refreshing Token");
        let refresh = self.current().refresh_token.unwrap_or_default();
        let url = join(&self.env.services, RENEW_PATH);
        let Some(token) = oauth::renew(&self.env.http, url, &refresh, "MAL").await? else {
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

#[async_trait]
impl HttpList for MyAnimeListImport {
    fn client(&self) -> &reqwest::Client {
        &self.env.http
    }

    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>> {
        let s = self.current();
        let base = s.base_url.trim().trim_end_matches('/');
        let mut url = Url::parse(&format!("{base}/users/@me/animelist"))
            .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("fields", "list_status")
                .append_pair("limit", "1000");
            if let Some((_, _, Some(status))) =
                STATUSES.iter().find(|(v, _, _)| *v == s.list_status)
            {
                q.append_pair("status", status);
            }
        }
        let token = s.access_token.unwrap_or_default();
        let request =
            ListRequest::get(url, ACCEPT_JSON).header("Authorization", format!("Bearer {token}"));
        Ok(vec![vec![vec![request]]])
    }

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
        parse(&response.content)
    }
}

#[async_trait]
impl ImportList for MyAnimeListImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        let s = self.current();
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", &s.base_url);
        r.require(
            !s.access_token
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty(),
            "SignIn",
            "Must authenticate with MyAnimeList",
        );
        if !STATUSES.iter().any(|(v, _, _)| *v == s.list_status) {
            r.fail("ListStatus", format!("Invalid status: {}", s.list_status));
        }
        r.finish()
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        if self
            .current()
            .expires
            .is_none_or(|e| e < Utc::now() + Duration::minutes(5))
        {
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
            "startoauth" => {
                let authorize = join(&self.env.services, OAUTH_PATH);
                let redirect = join(&self.env.services, REDIRECT_PATH);
                oauth::start(authorize.as_str(), None, redirect.as_str(), query)
            }
            "getoauthtoken" => {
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
