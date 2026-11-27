//! IMDb list exports (upstream `ImportLists/Imdb/*`).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::{fetch_items, test_connection, HttpList, ListRequest, ListResponse};
use super::model::{ImportListItem, ImportListResult, ImportListType};
use super::provider::{self, join, ImportList, ImportListDef, ListEnv};
use super::schema::{field, FieldExt, Rules};
use crate::services::providers::{ProviderFailure, ProviderField};

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "ImdbListImport",
    name: "IMDb List",
    config_contract: "ImdbListSettings",
    list_type: ImportListType::Other,
    min_refresh_interval: TimeDelta::hours(12),
    fields,
    default_settings,
    build,
};

/// Upstream `ImdbListSettings`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImdbListSettings {
    pub base_url: Option<String>,
    pub list_id: Option<String>,
}

fn fields() -> Vec<ProviderField> {
    vec![field(1, "listId", "List ID").help("IMDb list ID (e.g ls12345678)")]
}

fn default_settings() -> Value {
    provider::to_value(&ImdbListSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(ImdbListImport {
        env,
        settings: provider::settings(settings)?,
    }))
}

/// Upstream `ImdbListImport`.
pub struct ImdbListImport {
    env: ListEnv,
    settings: ImdbListSettings,
}

/// Upstream `ImdbListParser`: the CSV export, `Const` (column 1) and
/// `Title` (column 5) of every row after the header.
pub(crate) fn parse_export(content: &str) -> Vec<ImportListItem> {
    content
        .split(['\r', '\n'])
        .filter(|r| !r.is_empty())
        .skip(1)
        .map(|r| r.split(',').collect::<Vec<_>>())
        .filter(|cols| cols.len() > 5)
        .map(|cols| ImportListItem {
            imdb_id: Some(cols[1].to_string()),
            title: cols[5].to_string(),
            ..Default::default()
        })
        .collect()
}

#[async_trait]
impl HttpList for ImdbListImport {
    fn client(&self) -> &reqwest::Client {
        &self.env.http
    }

    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>> {
        let list_id = self.settings.list_id.clone().unwrap_or_default();
        let url = join(&self.env.endpoints.imdb, &format!("list/{list_id}/export"));
        let mut request = ListRequest::get(url, "*/*");
        request.suppress_http_error = true;
        Ok(vec![vec![vec![request]]])
    }

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
        response.pre_process("Imdb")?;
        Ok(parse_export(&response.content))
    }
}

#[async_trait]
impl ImportList for ImdbListImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        if let Some(id) = &self.settings.list_id {
            let valid =
                id.len() > 2 && id.starts_with("ls") && id[2..].chars().all(|c| c.is_ascii_digit());
            r.require(
                valid,
                "ListId",
                "List ID mist be an IMDb List ID of the form 'ls12345678'",
            );
        }
        r.finish()
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        fetch_items(self).await
    }

    async fn test(&self) -> Vec<ProviderFailure> {
        test_connection(self).await
    }
}
