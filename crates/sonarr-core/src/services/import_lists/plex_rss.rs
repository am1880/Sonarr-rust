//! Plex Watchlist RSS (upstream v4 `ImportLists/Rss/RssImportBase*` and
//! `ImportLists/Rss/Plex/*`): the RSS feed Plex publishes for a watchlist,
//! with `tvdb://`, `imdb://` or `tmdb://` GUIDs.

use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use regex::Regex;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sonarr_indexers::common::xml::{load_feed_document, XmlElement};

use super::http::{fetch_items, test_connection, HttpList, ListRequest, ListResponse};
use super::model::{ImportListError, ImportListItem, ImportListResult, ImportListType};
use super::provider::{self, ImportList, ImportListDef, ListEnv};
use super::schema::{field, null_default, Rules};
use crate::services::providers::{ProviderFailure, ProviderField};

pub(crate) const DEF: ImportListDef = ImportListDef {
    implementation: "PlexRssImport",
    name: "Plex Watchlist RSS",
    config_contract: "PlexRssImportSettings",
    list_type: ImportListType::Plex,
    min_refresh_interval: TimeDelta::hours(6),
    fields,
    default_settings,
    build,
};

/// Upstream `HttpAccept.Rss`.
const ACCEPT_RSS: &str = "application/rss+xml, text/rss+xml, application/xml, text/xml";

/// Upstream `PlexRssImportSettings` (`RssImportBaseSettings`: the
/// `BaseUrl` of the settings base is not a field).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlexRssImportSettings {
    #[serde(deserialize_with = "null_default")]
    pub url: String,
}

fn fields() -> Vec<ProviderField> {
    let mut url = field(0, "url", "RSS URL");
    url.help_link = Some("https://app.plex.tv/desktop/#!/settings/watchlist".into());
    vec![url]
}

fn default_settings() -> Value {
    provider::to_value(&PlexRssImportSettings::default())
}

fn build(env: ListEnv, settings: &Value) -> ImportListResult<Arc<dyn ImportList>> {
    Ok(Arc::new(PlexRssImport {
        env,
        settings: provider::settings(settings)?,
    }))
}

/// Upstream `PlexRssImport`.
pub struct PlexRssImport {
    env: ListEnv,
    settings: PlexRssImportSettings,
}

static IMDB_ID: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)(tt\d{7,8})").ok());

/// .NET `int.TryParse` on a GUID with one scheme prefix removed.
fn int_id(guid: &str, scheme: &str) -> i32 {
    guid.replace(scheme, "").trim().parse().unwrap_or(0)
}

/// Upstream `PlexRssImportParser.ProcessItem`: shows only, identified by
/// their GUID.
fn process_item(item: &XmlElement) -> Option<ImportListItem> {
    if item.try_get_value("category", "") != "show" {
        return None;
    }
    let mut info = ImportListItem {
        title: item.try_get_value("title", "Unknown"),
        ..Default::default()
    };
    let guid = item.try_get_value("guid", "");
    if !guid.trim().is_empty() {
        if let Some(rest) = guid.strip_prefix("imdb://") {
            info.imdb_id = IMDB_ID
                .as_ref()
                .and_then(|r| r.captures(rest))
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string());
        }
        info.tvdb_id = int_id(&guid, "tvdb://");
        info.tmdb_id = int_id(&guid, "tmdb://");
    }
    if info.imdb_id.is_none() && info.tvdb_id == 0 && info.tmdb_id == 0 {
        tracing::warn!(
            "Each item in the RSS feed must have a guid element with a IMDB ID, TVDB ID or TMDB ID: '{}'",
            info.title
        );
        return None;
    }
    Some(info)
}

/// Upstream `RssImportBaseParser.ParseResponse` with the Plex item parser.
pub(crate) fn parse_feed(response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
    // `PreProcess`.
    if response.status != 200 {
        return Err(ImportListError::Response(format!(
            "Request resulted in an unexpected StatusCode [{}]",
            response.status
        )));
    }
    if response
        .content_type
        .as_deref()
        .is_some_and(|c| c.contains("text/xml"))
        && !response.accept.contains("text/xml")
    {
        return Err(ImportListError::Response(
            "Request responded with html content. Site is likely blocked or unavailable.".into(),
        ));
    }
    let document = load_feed_document(&response.content)
        .map_err(|e| ImportListError::Response(format!("Unable to parse the RSS feed: {e}")))?;
    Ok(document
        .rss_items()
        .into_iter()
        .filter_map(process_item)
        .collect())
}

#[async_trait]
impl HttpList for PlexRssImport {
    fn client(&self) -> &reqwest::Client {
        &self.env.http
    }

    async fn requests(&self) -> ImportListResult<Vec<Vec<Vec<ListRequest>>>> {
        let url = Url::parse(self.settings.url.trim())
            .map_err(|e| ImportListError::Other(format!("Invalid URL: {e}")))?;
        Ok(vec![vec![vec![ListRequest::get(url, ACCEPT_RSS)]]])
    }

    fn parse(&self, response: &ListResponse) -> ImportListResult<Vec<ImportListItem>> {
        parse_feed(response)
    }
}

#[async_trait]
impl ImportList for PlexRssImport {
    fn validate(&self) -> Vec<ProviderFailure> {
        let mut r = Rules::default();
        r.not_empty("Url", &self.settings.url);
        r.finish()
    }

    async fn fetch(&self, _last: Option<DateTime<Utc>>) -> ImportListResult<Vec<ImportListItem>> {
        fetch_items(self).await
    }

    async fn test(&self) -> Vec<ProviderFailure> {
        test_connection(self).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Plex watchlist feed (shape of `rss.plex.tv/<uuid>`; the movie and
    /// the GUID-less show are skipped).
    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">
<channel><title>Watchlist</title>
<item><title>Shōgun</title><guid isPermaLink="false">tvdb://392573</guid><category>show</category><pubDate>Mon, 01 Jan 2024 00:00:00 +0000</pubDate></item>
<item><title>The Bear</title><guid isPermaLink="false">imdb://tt14452776</guid><category>show</category></item>
<item><title>Fallout</title><guid isPermaLink="false">tmdb://106379</guid><category>show</category></item>
<item><title>Dune: Part Two</title><guid isPermaLink="false">imdb://tt15239678</guid><category>movie</category></item>
<item><title>No Ids &amp; Co</title><guid isPermaLink="false">plex://show/5d9c0</guid><category>show</category></item>
</channel></rss>"#;

    fn response(content: &str) -> ListResponse {
        ListResponse {
            status: 200,
            content: content.to_string(),
            content_type: Some("application/rss+xml".into()),
            accept: ACCEPT_RSS,
            redirected: false,
        }
    }

    #[test]
    fn parses_shows_by_guid() {
        let items = parse_feed(&response(FEED)).unwrap();
        let view: Vec<_> = items
            .iter()
            .map(|i| (i.title.as_str(), i.tvdb_id, i.imdb_id.as_deref(), i.tmdb_id))
            .collect();
        assert_eq!(
            view,
            vec![
                ("Shōgun", 392573, None, 0),
                ("The Bear", 0, Some("tt14452776"), 0),
                ("Fallout", 0, None, 106379),
            ]
        );
    }

    #[test]
    fn unexpected_status_is_an_error() {
        let mut r = response(FEED);
        r.status = 500;
        assert!(parse_feed(&r).is_err());
    }

    #[test]
    fn listed_with_upstream_name_and_type() {
        let def = provider::find("PlexRssImport").unwrap();
        assert_eq!(def.name, "Plex Watchlist RSS");
        assert_eq!(def.config_contract, "PlexRssImportSettings");
        assert_eq!(def.list_type, ImportListType::Plex);
        assert_eq!(def.min_refresh_interval, TimeDelta::hours(6));
        let fields = (def.fields)();
        assert_eq!(fields[0].name, "url");
        assert_eq!(fields[0].label.as_deref(), Some("RSS URL"));
    }
}
