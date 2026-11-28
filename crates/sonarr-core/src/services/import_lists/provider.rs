//! The `ImportList` trait, what providers are built with, and the
//! implementation registry (upstream `IImportList` and the container's list
//! of implementations).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::Url;
use serde_json::{json, Value};

use super::model::{ImportListItem, ImportListResult, ImportListType};
use super::{anilist, custom, imdb, my_anime_list, plex, plex_rss, simkl, sonarr, trakt};
use crate::app::AppContext;
use crate::services::providers::{ProviderFailure, ProviderField};

/// One import list provider (upstream `IImportList`).
#[async_trait]
pub trait ImportList: Send + Sync {
    /// Upstream `Settings.Validate()`.
    fn validate(&self) -> Vec<ProviderFailure>;

    /// Upstream `Fetch()`: the list's items. `last_info_sync` is the
    /// list's `ImportListStatus.LastInfoSync`. The caller records the
    /// outcome in the status table.
    async fn fetch(
        &self,
        last_info_sync: Option<DateTime<Utc>>,
    ) -> ImportListResult<Vec<ImportListItem>>;

    /// Upstream `Test()`: every failure, warnings included.
    async fn test(&self) -> Vec<ProviderFailure>;

    /// Upstream `RequestAction`.
    async fn request_action(
        &self,
        _action: &str,
        _query: &HashMap<String, String>,
    ) -> ImportListResult<Value> {
        Ok(json!({}))
    }

    /// Settings the provider changed itself (renewed OAuth tokens), to be
    /// stored (upstream `ImportListRepository.UpdateSettings`).
    fn updated_settings(&self) -> Option<Value> {
        None
    }
}

/// External endpoints the lists talk to; tests point them at a mock server
/// with [`install_endpoints`] before first use.
#[derive(Debug, Clone)]
pub struct ImportListEndpoints {
    /// `https://plex.tv` (pins, ping).
    pub plex_tv: Url,
    /// `https://discover.provider.plex.tv` (watchlist).
    pub plex_discover: Url,
    /// `https://www.imdb.com` (list export).
    pub imdb: Url,
    /// `https://auth.servarr.com` (Trakt / Simkl token renewal).
    pub servarr_auth: Url,
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap_or_else(|_| unreachable!("constant URL {s}"))
}

impl Default for ImportListEndpoints {
    fn default() -> Self {
        Self {
            plex_tv: url("https://plex.tv"),
            plex_discover: url("https://discover.provider.plex.tv"),
            imdb: url("https://www.imdb.com"),
            servarr_auth: url("https://auth.servarr.com"),
        }
    }
}

impl ImportListEndpoints {
    /// Every endpoint at one base URL.
    pub fn with_single_base(base: &str) -> Option<Self> {
        let base = Url::parse(base).ok()?;
        Some(Self {
            plex_tv: base.clone(),
            plex_discover: base.clone(),
            imdb: base.clone(),
            servarr_auth: base,
        })
    }
}

/// The endpoints of this context.
pub fn endpoints(ctx: &AppContext) -> Arc<ImportListEndpoints> {
    ctx.extensions().get_or_init(ImportListEndpoints::default)
}

/// Sets the endpoints of this context; only effective before the first
/// list was built.
pub fn install_endpoints(ctx: &AppContext, endpoints: ImportListEndpoints) {
    let _ = ctx.extensions().get_or_init(|| endpoints);
}

/// What a provider is built with.
#[derive(Clone)]
pub struct ListEnv {
    pub http: reqwest::Client,
    pub endpoints: Arc<ImportListEndpoints>,
    /// `Config.PlexClientIdentifier`.
    pub plex_client_identifier: String,
    /// `services.sonarr.tv` base (MyAnimeList OAuth).
    pub services: Url,
    pub definition_id: i32,
    pub definition_name: String,
}

impl std::fmt::Debug for ListEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListEnv")
            .field("definition_id", &self.definition_id)
            .field("definition_name", &self.definition_name)
            .finish_non_exhaustive()
    }
}

/// Joins `path` onto `base` keeping the base's path.
pub(crate) fn join(base: &Url, path: &str) -> Url {
    let mut s = base.as_str().trim_end_matches('/').to_string();
    s.push('/');
    s.push_str(path.trim_start_matches('/'));
    Url::parse(&s).unwrap_or_else(|_| base.clone())
}

/// Builds a provider from its settings document.
pub type BuildFn = fn(ListEnv, &Value) -> ImportListResult<Arc<dyn ImportList>>;

/// One implementation (upstream class + settings class).
#[derive(Clone, Copy)]
pub struct ImportListDef {
    /// Stored in `ImportLists.Implementation`.
    pub implementation: &'static str,
    /// Upstream `Name` (English).
    pub name: &'static str,
    pub config_contract: &'static str,
    pub list_type: ImportListType,
    pub min_refresh_interval: TimeDelta,
    pub fields: fn() -> Vec<ProviderField>,
    pub default_settings: fn() -> Value,
    pub build: BuildFn,
}

impl std::fmt::Debug for ImportListDef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportListDef")
            .field("implementation", &self.implementation)
            .finish_non_exhaustive()
    }
}

/// Every import list implementation.
pub fn implementations() -> &'static [ImportListDef] {
    const DEFS: &[ImportListDef] = &[
        anilist::DEF,
        custom::DEF,
        imdb::DEF,
        my_anime_list::DEF,
        plex::DEF,
        plex_rss::DEF,
        simkl::USER_DEF,
        sonarr::DEF,
        trakt::LIST_DEF,
        trakt::POPULAR_DEF,
        trakt::USER_DEF,
    ];
    DEFS
}

/// The implementation named `implementation` (case-insensitive).
pub fn find(implementation: &str) -> Option<&'static ImportListDef> {
    implementations()
        .iter()
        .find(|d| d.implementation.eq_ignore_ascii_case(implementation))
}

/// Deserialises a settings document leniently.
pub(crate) fn settings<T: serde::de::DeserializeOwned + Default>(
    value: &Value,
) -> ImportListResult<T> {
    if value.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(value.clone())
        .map_err(|e| super::model::ImportListError::Other(format!("Invalid settings: {e}")))
}

/// Serialises default settings.
pub(crate) fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or_else(|_| json!({}))
}
