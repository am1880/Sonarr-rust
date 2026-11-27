//! The Plex watchlist through plex.tv (upstream `ImportLists/Plex/*` and
//! the parts of `Notifications/Plex/PlexTv/*` it uses: the PIN sign-in, the
//! token ping and the watchlist request).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http::{
    execute, fetch_items, json, test_connection, HttpList, ListRequest, ListResponse, ACCEPT_JSON,
};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::provider::{self, join, ImportList, ImportListDef, ListEnv};
use super::schema::{field, null_default, FieldExt, Rules};
use crate::services::providers::{ProviderFailure, ProviderField};

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "PlexImport",
    name: "Plex Watchlist",
    config_contract: "PlexListSettings",
    list_type: ImportListType::Plex,
    min_refresh_interval: TimeDelta::hours(6),
    fields,
    default_settings,
    build,
};

const APP_NAME: &str = "Sonarr";
const MAX_PAGES: usize = 10;
const PAGE_SIZE: usize = 100;
/// `PlexMediaType.Show`.
const PLEX_MEDIA_TYPE_SHOW: i32 = 2;

/// Upstream `PlexListSettings`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlexListSettings {
    pub base_url: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub access_token: String,
    #[serde(deserialize_with = "null_default")]
    pub sign_in: String,
}

impl Default for PlexListSettings {
    fn default() -> Self {
        Self {
            base_url: None,
            access_token: String::new(),
            sign_in: "startOAuth".into(),
        }
    }
}

impl std::fmt::Debug for PlexListSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlexListSettings")
            .field("access_token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

fn fields() -> Vec<ProviderField> {
    vec![
        field(0, "accessToken", "Access Token").hidden().secret(),
        field(99, "signIn", "Authenticate with Plex.tv").kind("oAuth"),
    ]
}

fn default_settings() -> Value {
    provider::to_value(&PlexListSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(PlexImport {
        env,
        settings: provider::settings(settings)?,
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlexResponse {
    #[serde(rename = "MediaContainer")]
    media_container: Option<WatchlistContainer>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WatchlistContainer {
    #[serde(rename = "Metadata", deserialize_with = "null_default")]
    items: Vec<WatchlistItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WatchlistItem {
    #[serde(deserialize_with = "null_default")]
    title: String,
    year: i32,
    #[serde(rename = "Guid", deserialize_with = "null_default")]
    guids: Vec<Guid>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Guid {
    #[serde(deserialize_with = "null_default")]
    id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PinResponse {
    auth_token: Option<String>,
}

/// Upstream `PlexParser`.
pub(crate) fn parse_watchlist(content: &str) -> ImportListResult<Vec<ImportListItem>> {
    let response: PlexResponse = json(content)?;
    let items = response.media_container.unwrap_or_default().items;
    let find = |guids: &[Guid], prefix: &str| {
        let scheme = format!("{prefix}://");
        guids
            .iter()
            .find(|g| g.id.starts_with(&scheme))
            .map(|g| g.id.replace(&scheme, ""))
    };
    Ok(items
        .iter()
        .map(|item| ImportListItem {
            tvdb_id: find(&item.guids, "tvdb")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            tmdb_id: find(&item.guids, "tmdb")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            imdb_id: find(&item.guids, "imdb"),
            title: item.title.clone(),
            year: item.year,
            ..Default::default()
        })
        .collect())
}

/// Upstream `PlexImport`.
pub struct PlexImport {
    env: ListEnv,
    settings: PlexListSettings,
}

impl PlexImport {
    fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// Upstream `PlexTvProxy.BuildRequest`.
    fn plex_tv(&self, path: &str) -> Url {
        let mut url = join(&self.env.endpoints.plex_tv, path);
        url.query_pairs_mut()
            .append_pair("X-Plex-Client-Identifier", &self.env.plex_client_identifier)
            .append_pair("X-Plex-Product", APP_NAME)
            .append_pair("X-Plex-Platform", "Windows")
            .append_pair("X-Plex-Platform-Version", "7")
            .append_pair("X-Plex-Device-Name", APP_NAME)
            .append_pair("X-Plex-Version", Self::version());
        url
    }

    /// Upstream `PlexTvService.Ping` (failures only traced).
    async fn ping(&self) {
        let mut url = self.plex_tv("api/v2/ping");
        url.query_pairs_mut()
            .append_pair("X-Plex-Token", &self.settings.access_token);
        if let Err(e) = execute(&self.env.http, &ListRequest::get(url, ACCEPT_JSON)).await {
            tracing::trace!("Unable to ping plex.tv: {e}");
        }
    }

    /// Upstream `PlexTvService.GetWatchlist`.
    fn watchlist_request(&self, page: usize) -> ListRequest {
        let mut url = join(
            &self.env.endpoints.plex_discover,
            "library/sections/watchlist/all",
        );
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("clientID", &self.env.plex_client_identifier)
                .append_pair("context[device][product]", APP_NAME)
                .append_pair("context[device][platform]", "Windows")
                .append_pair("context[device][platformVersion]", "7")
                .append_pair("context[device][version]", Self::version())
                .append_pair("includeFields", "title,type,year,ratingKey")
                .append_pair("excludeElements", "Image")
                .append_pair("includeGuids", "1")
                .append_pair("sort", "watchlistedAt:desc")
                .append_pair("type", &PLEX_MEDIA_TYPE_SHOW.to_string())
                .append_pair("X-Plex-Container-Size", &PAGE_SIZE.to_string())
                .append_pair("X-Plex-Container-Start", &(page * PAGE_SIZE).to_string());
            if !self.settings.access_token.trim().is_empty() {
                q.append_pair("X-Plex-Token", &self.settings.access_token);
            }
        }
        ListRequest::get(url, ACCEPT_JSON)
    }

    fn query<'a>(query: &'a HashMap<String, String>, key: &str) -> ImportListResult<&'a str> {
        query
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| ImportListError::BadRequest(format!("QueryParam {key} invalid.")))
    }
}

#[async_trait]
impl HttpList for PlexImport {
    fn client(&self) -> &reqwest::Client {
        &self.env.http
    }

    fn page_size(&self) -> usize {
        PAGE_SIZE
    }

    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>> {
        self.ping().await;
        Ok(vec![vec![(0..MAX_PAGES)
            .map(|page| self.watchlist_request(page))
            .collect()]])
    }

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
        response.pre_process("Plex API")?;
        parse_watchlist(&response.content)
    }
}

#[async_trait]
impl ImportList for PlexImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        r.require(
            !self.settings.access_token.trim().is_empty(),
            "SignIn",
            "Must authenticate with Plex",
        );
        r.finish()
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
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
                let mut url = self.plex_tv("api/v2/pins");
                url.query_pairs_mut().append_pair("strong", "True");
                Ok(json!({
                    "url": url.as_str(),
                    "method": "POST",
                    "headers": { "Accept": ACCEPT_JSON },
                }))
            }
            "continueoauth" => {
                let callback = Self::query(query, "callbackUrl")?;
                let id: i32 = Self::query(query, "id")?
                    .parse()
                    .map_err(|_| ImportListError::BadRequest("QueryParam id invalid.".into()))?;
                let code = Self::query(query, "code")?;
                let mut params = Url::parse("https://app.plex.tv/")
                    .unwrap_or_else(|_| unreachable!("constant URL"));
                params
                    .query_pairs_mut()
                    .append_pair("clientID", &self.env.plex_client_identifier)
                    .append_pair("forwardUrl", callback)
                    .append_pair("code", code)
                    .append_pair("context[device][product]", APP_NAME)
                    .append_pair("context[device][platform]", "Windows")
                    .append_pair("context[device][platformVersion]", "7")
                    .append_pair("context[device][version]", Self::version());
                Ok(json!({
                    "oauthUrl": format!(
                        "https://app.plex.tv/auth/#!?{}",
                        params.query().unwrap_or_default()
                    ),
                    "pinId": id,
                }))
            }
            "getoauthtoken" => {
                let pin_id: i32 = Self::query(query, "pinId")?
                    .parse()
                    .map_err(|_| ImportListError::BadRequest("QueryParam pinId invalid.".into()))?;
                let url = self.plex_tv(&format!("api/v2/pins/{pin_id}"));
                let mut request = ListRequest::get(url, ACCEPT_JSON);
                request.method = Method::GET;
                let response = execute(&self.env.http, &request).await.map_err(|_| {
                    ImportListError::BadRequest("Unable to connect to plex.tv".into())
                })?;
                let pin: PinResponse = serde_json::from_str(&response.content).unwrap_or_default();
                Ok(json!({ "accessToken": pin.auth_token }))
            }
            _ => Ok(json!({})),
        }
    }
}
