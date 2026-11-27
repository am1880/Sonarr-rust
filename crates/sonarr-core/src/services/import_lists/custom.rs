//! A custom list URL returning `[{"title": .., "tvdbId": ..}]` (upstream
//! `ImportLists/Custom/*`).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::{execute, json, unable_to_connect, ListRequest, ACCEPT_JSON};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::provider::{self, ImportList, ImportListDef, ListEnv};
use super::schema::{field, null_default, FieldExt, Rules};
use crate::services::providers::{ProviderFailure, ProviderField};

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "CustomImport",
    name: "Custom List",
    config_contract: "CustomSettings",
    list_type: ImportListType::Advanced,
    min_refresh_interval: TimeDelta::hours(6),
    fields,
    default_settings,
    build,
};

/// Upstream `CustomSettings`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomSettings {
    #[serde(deserialize_with = "null_default")]
    pub base_url: String,
}

fn fields() -> Vec<ProviderField> {
    vec![field(0, "baseUrl", "List URL").help("The URL for the series list")]
}

fn default_settings() -> Value {
    provider::to_value(&CustomSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(CustomImport {
        env,
        settings: provider::settings(settings)?,
    }))
}

/// Upstream `CustomSeries`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CustomSeries {
    #[serde(deserialize_with = "null_default")]
    title: String,
    tvdb_id: i32,
}

/// Upstream `CustomImport` + `CustomImportProxy`.
pub struct CustomImport {
    env: ListEnv,
    settings: CustomSettings,
}

impl CustomImport {
    async fn get_series(&self) -> ImportListResult<Vec<CustomSeries>> {
        let base = self.settings.base_url.trim();
        if base.is_empty() {
            return Ok(Vec::new());
        }
        let url = Url::parse(base.trim_end_matches('/'))
            .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
        let response = execute(&self.env.http, &ListRequest::get(url, ACCEPT_JSON)).await?;
        json(&response.content)
    }
}

#[async_trait]
impl ImportList for CustomImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", &self.settings.base_url);
        r.finish()
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        Ok(self
            .get_series()
            .await?
            .into_iter()
            .map(|s| ImportListItem {
                title: if s.title.trim().is_empty() {
                    format!("TvdbId: {}", s.tvdb_id)
                } else {
                    s.title
                },
                tvdb_id: s.tvdb_id,
                ..Default::default()
            })
            .collect())
    }

    async fn test(&self) -> Vec<ProviderFailure> {
        match self.get_series().await {
            Ok(_) => Vec::new(),
            Err(ImportListError::Http { status: 401, .. }) => {
                vec![ProviderFailure::error("BaseUrl", "Authentication Failure")]
            }
            Err(ImportListError::Http { message, .. }) => vec![ProviderFailure::error(
                "BaseUrl",
                format!("Unable to make the request to that URL. StatusCode: {message}"),
            )],
            Err(e) => {
                tracing::error!("Unable to connect to import list: {e}");
                vec![unable_to_connect(&e)]
            }
        }
    }
}
