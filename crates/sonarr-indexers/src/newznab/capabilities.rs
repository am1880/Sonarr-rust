//! Newznab capabilities (`t=caps`), ported from upstream
//! `NewznabCapabilities.cs` and `NewznabCapabilitiesProvider.cs`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::parser::check_error;
use super::settings::NewznabSettings;
use crate::common::xml::{load_feed_document, XmlElement as XElement};
use crate::common::{execute, IndexerRequest, IndexerResponse};
use crate::IndexerError;

/// What an indexer supports (upstream `NewznabCapabilities`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewznabCapabilities {
    pub default_page_size: i32,
    pub max_page_size: i32,
    /// `None` when basic search is unavailable.
    pub supported_search_parameters: Option<Vec<String>>,
    /// `None` when tv-search is unavailable.
    pub supported_tv_search_parameters: Option<Vec<String>>,
    pub supports_aggregate_id_search: bool,
    pub text_search_engine: String,
    pub tv_text_search_engine: String,
    pub categories: Vec<NewznabCategory>,
}

impl Default for NewznabCapabilities {
    fn default() -> Self {
        Self {
            default_page_size: 100,
            max_page_size: 100,
            supported_search_parameters: Some(vec!["q".into()]),
            // This should remain 'rid' for older newznab installs.
            supported_tv_search_parameters: Some(
                ["q", "rid", "season", "ep"].map(String::from).to_vec(),
            ),
            supports_aggregate_id_search: false,
            // This should remain 'sphinx' for older newznab installs.
            text_search_engine: "sphinx".into(),
            tv_text_search_engine: "sphinx".into(),
            categories: Vec::new(),
        }
    }
}

impl NewznabCapabilities {
    pub(crate) fn supports_search_param(&self, param: &str) -> bool {
        self.supported_search_parameters
            .as_ref()
            .is_some_and(|p| p.iter().any(|v| v == param))
    }

    pub(crate) fn supports_tv_param(&self, param: &str) -> bool {
        self.supported_tv_search_parameters
            .as_ref()
            .is_some_and(|p| p.iter().any(|v| v == param))
    }

    /// Upstream `GetProviderPageSize`: the default page size clamped to
    /// `[min(100, max), max]`.
    pub fn page_size(&self) -> i32 {
        let max = self.max_page_size;
        self.default_page_size.clamp(max.min(100), max)
    }

    /// Upstream `Newznab.TestCapabilities`: whether the indexer supports the
    /// search parameters Sonarr needs.
    pub fn supports_required_search_parameters(&self) -> bool {
        if self.supports_search_param("q") {
            return true;
        }
        ["q", "tvdbid", "rid"]
            .iter()
            .any(|v| self.supports_tv_param(v))
            && ["season", "ep"].iter().all(|v| self.supports_tv_param(v))
    }
}

/// A Newznab category (upstream `NewznabCategory`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewznabCategory {
    pub id: i32,
    pub name: String,
    pub description: String,
    pub subcategories: Vec<NewznabCategory>,
}

const CACHE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Fetches and caches indexer capabilities (upstream
/// `NewznabCapabilitiesProvider`). Share one instance (in an [`Arc`])
/// between all Newznab/Torznab indexers.
#[derive(Debug)]
pub struct NewznabCapabilitiesProvider {
    client: reqwest::Client,
    cache: Mutex<HashMap<String, (Instant, Arc<NewznabCapabilities>)>>,
}

impl NewznabCapabilitiesProvider {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// A provider using the default indexer HTTP client.
    pub fn with_default_client() -> Result<Self, IndexerError> {
        Ok(Self::new(crate::common::http_client()?))
    }

    /// Capabilities for `settings`, cached for 7 days per settings value.
    pub async fn get_capabilities(
        &self,
        settings: &NewznabSettings,
    ) -> Result<Arc<NewznabCapabilities>, IndexerError> {
        let key =
            serde_json::to_string(settings).map_err(|e| IndexerError::Other(e.to_string()))?;

        if let Some(cached) = self.cached(&key) {
            return Ok(cached);
        }

        let caps = Arc::new(self.fetch_capabilities(settings).await?);

        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(key, (Instant::now(), caps.clone()));
        }

        Ok(caps)
    }

    /// Drops all cached capabilities.
    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    fn cached(&self, key: &str) -> Option<Arc<NewznabCapabilities>> {
        let mut cache = self.cache.lock().ok()?;
        match cache.get(key) {
            Some((at, caps)) if at.elapsed() < CACHE_TTL => Some(caps.clone()),
            Some(_) => {
                cache.remove(key);
                None
            }
            None => None,
        }
    }

    async fn fetch_capabilities(
        &self,
        settings: &NewznabSettings,
    ) -> Result<NewznabCapabilities, IndexerError> {
        let mut url = format!(
            "{}{}?t=caps",
            settings.base_url.trim_end_matches('/'),
            settings.api_path.trim_end_matches('/')
        );
        if !settings.api_key.trim().is_empty() {
            url.push_str("&apikey=");
            url.push_str(&settings.api_key);
        }

        let request = IndexerRequest::rss(url);
        let response = match execute(&self.client, &request).await {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!(
                    "Failed to get newznab api capabilities from {}: {}",
                    settings.base_url,
                    e
                );
                return Err(e);
            }
        };

        match parse_capabilities(&response) {
            Ok(caps) => Ok(caps),
            Err(CapsError::Xml(e)) => {
                tracing::debug!(
                    "Failed to parse newznab api capabilities for {}: {}",
                    settings.base_url,
                    e
                );
                Err(IndexerError::Parse(e))
            }
            Err(CapsError::Indexer(e @ IndexerError::Auth(_))) => {
                tracing::debug!(
                    "Failed to parse newznab api capabilities for {}, invalid API key",
                    settings.base_url
                );
                Err(e)
            }
            Err(CapsError::Indexer(e)) => {
                tracing::error!(
                    "Failed to determine newznab api capabilities for {} ({}), using the defaults instead till Sonarr restarts: {}",
                    settings.base_url,
                    request.redacted_url(),
                    e
                );
                Ok(NewznabCapabilities::default())
            }
            Err(CapsError::Data(e)) => {
                tracing::error!(
                    "Failed to determine newznab api capabilities for {}, using the defaults instead till Sonarr restarts: {}",
                    settings.base_url,
                    e
                );
                Ok(NewznabCapabilities::default())
            }
        }
    }
}

/// Why parsing capabilities failed.
pub(crate) enum CapsError {
    /// Malformed or unexpected XML (upstream `XmlException`): fatal.
    Xml(String),
    /// An `<error>` element (API key errors are fatal, others fall back to
    /// the defaults).
    Indexer(IndexerError),
    /// Unexpected attribute data: falls back to the defaults.
    Data(String),
}

/// Parses a `t=caps` response.
pub(crate) fn parse_capabilities(
    response: &IndexerResponse,
) -> Result<NewznabCapabilities, CapsError> {
    let doc = load_feed_document(&response.content).map_err(|e| CapsError::Xml(e.to_string()))?;

    check_error(&doc, response).map_err(CapsError::Indexer)?;

    let root = doc
        .root_named("caps")
        .ok_or_else(|| CapsError::Xml("Unexpected XML".into()))?;

    let mut caps = NewznabCapabilities::default();

    if let Some(limits) = root.element("limits") {
        caps.default_page_size = parse_int_attr(limits, "default")?;
        caps.max_page_size = parse_int_attr(limits, "max")?;
    }

    if let Some(searching) = root.element("searching") {
        match searching.element("search") {
            Some(search) if search.attribute("available") == Some("yes") => {
                if let Some(params) = search.attribute("supportedParams") {
                    caps.supported_search_parameters = Some(split_params(params));
                }
                if let Some(engine) = search.attribute("searchEngine") {
                    caps.text_search_engine = engine.to_string();
                }
            }
            _ => caps.supported_search_parameters = None,
        }

        match searching.element("tv-search") {
            Some(search) if search.attribute("available") == Some("yes") => {
                if let Some(params) = search.attribute("supportedParams") {
                    caps.supported_tv_search_parameters = Some(split_params(params));
                    caps.supports_aggregate_id_search = true;
                }
                if let Some(engine) = search.attribute("searchEngine") {
                    caps.tv_text_search_engine = engine.to_string();
                }
            }
            _ => caps.supported_tv_search_parameters = None,
        }
    }

    if let Some(categories) = root.element("categories") {
        for category in categories.elements("category") {
            let mut cat = parse_category(category)?;
            for sub in category.elements("subcat") {
                cat.subcategories.push(parse_category(sub)?);
            }
            caps.categories.push(cat);
        }
    }

    Ok(caps)
}

fn split_params(params: &str) -> Vec<String> {
    params.split(',').map(str::to_string).collect()
}

fn parse_category(element: &XElement) -> Result<NewznabCategory, CapsError> {
    Ok(NewznabCategory {
        id: parse_int_attr(element, "id")?,
        name: element
            .attribute("name")
            .ok_or_else(|| CapsError::Data("category without name".into()))?
            .to_string(),
        description: element
            .attribute("description")
            .unwrap_or_default()
            .to_string(),
        subcategories: Vec::new(),
    })
}

fn parse_int_attr(element: &XElement, name: &str) -> Result<i32, CapsError> {
    let value = element
        .attribute(name)
        .ok_or_else(|| CapsError::Data(format!("<{}> without '{name}'", element.local_name)))?;
    value.trim().parse().map_err(|_| {
        CapsError::Data(format!(
            "Invalid '{name}' value '{value}' in <{}>",
            element.local_name
        ))
    })
}
