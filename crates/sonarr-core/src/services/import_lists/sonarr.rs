//! Another Sonarr instance (upstream `ImportLists/Sonarr/*`).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http::{execute, json, unable_to_connect, ListRequest, ACCEPT_JSON};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::provider::{self, ImportList, ImportListDef, ListEnv};
use super::schema::{
    field, filtered, lenient_i32_list, null_default, string_list, FieldExt, Rules,
};
use crate::models::Season;
use crate::services::providers::{ProviderFailure, ProviderField};

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "SonarrImport",
    name: "Sonarr",
    config_contract: "SonarrSettings",
    list_type: ImportListType::Program,
    min_refresh_interval: TimeDelta::minutes(5),
    fields,
    default_settings,
    build,
};

/// Upstream `SonarrSettings`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SonarrSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_default")]
    pub api_key: String,
    #[serde(deserialize_with = "null_default")]
    pub sync_season_monitoring: bool,
    #[serde(deserialize_with = "lenient_i32_list")]
    pub profile_ids: Vec<i32>,
    #[serde(deserialize_with = "lenient_i32_list")]
    pub tag_ids: Vec<i32>,
    #[serde(deserialize_with = "string_list")]
    pub root_folder_paths: Vec<String>,
    #[serde(deserialize_with = "lenient_i32_list")]
    pub language_profile_ids: Vec<i32>,
}

impl std::fmt::Debug for SonarrSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SonarrSettings")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl SonarrSettings {
    /// Upstream `SonarrSettingsValidator`.
    pub fn validate(&self) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", &self.base_url);
        r.not_empty("ApiKey", &self.api_key);
        r.finish()
    }
}

fn fields() -> Vec<ProviderField> {
    vec![
        field(0, "baseUrl", "Full URL")
            .help("URL, including port, of the Sonarr instance to import from"),
        field(1, "apiKey", "API Key")
            .help("API Key of the Sonarr instance to import from")
            .secret(),
        field(2, "syncSeasonMonitoring", "Sync Season Monitoring")
            .help(
                "Sync season monitoring from Sonarr instance, if enabled 'Monitor' will be ignored",
            )
            .kind("checkbox"),
        field(3, "profileIds", "Quality Profiles")
            .help("Quality Profiles from the source instance to import from")
            .provider_action("getProfiles"),
        field(4, "tagIds", "Tags")
            .help("Tags from the source instance to import from")
            .provider_action("getTags"),
        field(5, "rootFolderPaths", "Root Folders")
            .help("Root Folders from the source instance to import from")
            .provider_action("getRootFolders"),
        field(6, "languageProfileIds", "Language Profiles")
            .help("Language Profiles from the source instance to import from")
            .provider_action("getLanguageProfiles"),
    ]
}

fn default_settings() -> Value {
    provider::to_value(&SonarrSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(SonarrImport {
        env,
        settings: provider::settings(settings)?,
    }))
}

/// Upstream `SonarrSeries`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RemoteSeries {
    #[serde(deserialize_with = "null_default")]
    title: String,
    tvdb_id: i32,
    quality_profile_id: i32,
    language_profile_id: i32,
    #[serde(deserialize_with = "null_default")]
    root_folder_path: String,
    #[serde(deserialize_with = "null_default")]
    seasons: Vec<RemoteSeason>,
    #[serde(deserialize_with = "null_default")]
    tags: Vec<i32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RemoteSeason {
    season_number: i32,
    monitored: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Named {
    id: i32,
    #[serde(deserialize_with = "null_default")]
    name: String,
    #[serde(deserialize_with = "null_default")]
    label: String,
    #[serde(deserialize_with = "null_default")]
    path: String,
}

/// Upstream `SonarrImport` + `SonarrV3Proxy`.
pub struct SonarrImport {
    env: ListEnv,
    settings: SonarrSettings,
}

impl SonarrImport {
    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        resource: &str,
    ) -> ImportListResult<Vec<T>> {
        let s = &self.settings;
        if s.base_url.trim().is_empty() || s.api_key.trim().is_empty() {
            return Ok(Vec::new());
        }
        let base = s.base_url.trim_end_matches('/');
        let url = Url::parse(&format!("{base}/{}", resource.trim_start_matches('/')))
            .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
        let request = ListRequest::get(url, ACCEPT_JSON).header("X-Api-Key", s.api_key.clone());
        let response = execute(&self.env.http, &request).await?;
        // Upstream does not follow redirects here: one means a wrong URL
        // base.
        if response.redirected || response.status >= 300 {
            return Err(ImportListError::Http {
                status: if response.redirected {
                    302
                } else {
                    response.status
                },
                message: "Redirect".into(),
            });
        }
        json(&response.content)
    }

    fn options<F: Fn(&Named) -> (Value, String)>(items: &[Named], map: F) -> Value {
        let mut options: Vec<(Value, String)> = items.iter().map(map).collect();
        options.sort_by_key(|(_, name)| name.to_lowercase());
        json!({
            "options": options
                .into_iter()
                .map(|(value, name)| json!({ "value": value, "name": name }))
                .collect::<Vec<_>>()
        })
    }
}

#[async_trait]
impl ImportList for SonarrImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        self.settings.validate()
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        let s = &self.settings;
        let remote: Vec<RemoteSeries> = self.get("/api/v3/series").await?;
        let mut out = Vec::new();
        for item in remote {
            if !s.profile_ids.is_empty() && !s.profile_ids.contains(&item.quality_profile_id) {
                continue;
            }
            if !s.language_profile_ids.is_empty()
                && !s.language_profile_ids.contains(&item.language_profile_id)
            {
                continue;
            }
            if !s.tag_ids.is_empty() && !s.tag_ids.iter().any(|t| item.tags.contains(t)) {
                continue;
            }
            if !s.root_folder_paths.is_empty() {
                let root = item.root_folder_path.to_lowercase();
                if !s
                    .root_folder_paths
                    .iter()
                    .any(|p| root.contains(&p.to_lowercase()))
                {
                    continue;
                }
            }
            let mut info = ImportListItem {
                tvdb_id: item.tvdb_id,
                title: item.title,
                ..Default::default()
            };
            if s.sync_season_monitoring {
                info.seasons = item
                    .seasons
                    .iter()
                    .map(|season| Season {
                        season_number: season.season_number,
                        monitored: season.monitored,
                        ..Default::default()
                    })
                    .collect();
            }
            out.push(info);
        }
        Ok(out)
    }

    async fn test(&self) -> Vec<ProviderFailure> {
        match self.get::<RemoteSeries>("/api/v3/series").await {
            Ok(_) => Vec::new(),
            Err(ImportListError::Http { status: 401, .. }) => {
                tracing::error!("API Key is invalid");
                vec![ProviderFailure::error("ApiKey", "API Key is invalid")]
            }
            Err(ImportListError::Http { status, .. }) if (300..400).contains(&status) => {
                tracing::error!("Sonarr returned redirect and is invalid");
                vec![ProviderFailure::error(
                    "BaseUrl",
                    "Sonarr URL is invalid, are you missing a URL base?",
                )]
            }
            Err(e) => {
                tracing::error!("Unable to connect to import list: {e}");
                vec![unable_to_connect(&e)]
            }
        }
    }

    async fn request_action(
        &self,
        action: &str,
        _query: &HashMap<String, String>,
    ) -> ImportListResult<Value> {
        if self.settings.api_key.trim().is_empty() {
            return Ok(json!({ "devices": [] }));
        }
        let failures = filtered(&self.settings.validate(), &["ApiKey"]);
        if !failures.is_empty() {
            return Err(ImportListError::Validation(failures));
        }
        let action = action.to_ascii_lowercase();
        Ok(match action.as_str() {
            "getprofiles" => {
                let items: Vec<Named> = self.get("/api/v3/qualityprofile").await?;
                Self::options(&items, |d| (json!(d.id), d.name.clone()))
            }
            "getlanguageprofiles" => {
                let items: Vec<Named> = self.get("/api/v3/languageprofile").await?;
                Self::options(&items, |d| (json!(d.id), d.name.clone()))
            }
            "gettags" => {
                let items: Vec<Named> = self.get("/api/v3/tag").await?;
                Self::options(&items, |d| (json!(d.id), d.label.clone()))
            }
            "getrootfolders" => {
                let items: Vec<Named> = self.get("api/v3/rootfolder").await?;
                Self::options(&items, |d| (json!(d.path), d.path.clone()))
            }
            _ => json!({}),
        })
    }
}
