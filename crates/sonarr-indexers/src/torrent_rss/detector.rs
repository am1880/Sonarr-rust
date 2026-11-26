//! Feed format auto-detection (upstream `TorrentRssSettingsDetector`).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{TorrentRssIndexerRequestGenerator, TorrentRssIndexerSettings};
use crate::common::{execute, IndexerResponse, RequestGenerator, RssParser};
use crate::{IndexerError, ReleaseInfo};

/// Upstream `ValidSizeThreshold`: 2 MiB.
const VALID_SIZE_THRESHOLD: i64 = 2 * 1024 * 1024;
const EZRSS_NAMESPACE: &str = "http://xmlns.ezrss.it/0.1/";
const EZRSS_DTD: &str = "http://xmlns.ezrss.it/0.1/dtd/";

/// How a torrent RSS feed should be parsed (upstream
/// `TorrentRssIndexerParserSettings`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentRssIndexerParserSettings {
    #[serde(rename = "useEZTVFormat")]
    pub use_eztv_format: bool,
    pub parse_seeders_in_description: bool,
    pub use_enclosure_url: bool,
    pub use_enclosure_length: bool,
    pub parse_size_in_description: bool,
    pub size_element_name: Option<String>,
}

/// Detects parser settings for a feed (upstream
/// `ITorrentRssSettingsDetector`). `Ok(None)` means the feed could not be
/// fetched.
#[async_trait]
pub trait DetectTorrentRssSettings: Send + Sync {
    async fn detect(
        &self,
        settings: &TorrentRssIndexerSettings,
    ) -> Result<Option<TorrentRssIndexerParserSettings>, IndexerError>;
}

/// Fetches the feed once and works out how to parse it.
#[derive(Debug, Clone)]
pub struct TorrentRssSettingsDetector {
    client: reqwest::Client,
}

impl TorrentRssSettingsDetector {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }

    /// Detection on an already-fetched response (upstream
    /// `GetParserSettings`).
    pub fn detect_from_response(
        response: &IndexerResponse,
        settings: &TorrentRssIndexerSettings,
    ) -> Result<Option<TorrentRssIndexerParserSettings>, IndexerError> {
        if let Some(s) = ezrss_parser_settings(response, settings)? {
            return Ok(Some(s));
        }
        generic_parser_settings(response, settings).map(Some)
    }
}

#[async_trait]
impl DetectTorrentRssSettings for TorrentRssSettingsDetector {
    async fn detect(
        &self,
        settings: &TorrentRssIndexerSettings,
    ) -> Result<Option<TorrentRssIndexerParserSettings>, IndexerError> {
        tracing::debug!("Evaluating TorrentRss feed");

        let generator = TorrentRssIndexerRequestGenerator {
            settings: settings.clone(),
        };
        let chain = generator.recent_requests();
        let Some(request) = chain.first_request() else {
            return Ok(None);
        };

        let response = match execute(&self.client, request).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("Unable to connect to indexer: {}", e);
                return Ok(None);
            }
        };

        Self::detect_from_response(&response, settings)
    }
}

fn is_eztv_feed(response: &IndexerResponse) -> Result<bool, IndexerError> {
    let document = RssParser::load_document(response)?;
    let Some(root) = document.root.as_ref() else {
        return Err(IndexerError::Parse(
            "Could not parse IndexerResponse into XML.".into(),
        ));
    };

    if root.namespace_of_prefix("torrent") == Some(EZRSS_NAMESPACE) {
        tracing::trace!("Identified feed as EZTV compatible by EZTV Namespace");
        return Ok(true);
    }

    if document.doctype_system_id.as_deref() == Some(EZRSS_DTD) {
        tracing::trace!("Identified feed as EZTV compatible by EZTV DTD");
        return Ok(true);
    }

    if document
        .all_elements()
        .iter()
        .any(|e| e.default_namespace.as_deref() == Some(EZRSS_NAMESPACE))
    {
        tracing::trace!("Identified feed as EZTV compatible by EZTV Namespace");
        return Ok(true);
    }

    Ok(false)
}

fn parse_releases(
    parser: &RssParser,
    response: &IndexerResponse,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    parser.parse_response(response).map_err(|e| {
        tracing::debug!("Unable to parse indexer feed: {}", e);
        IndexerError::UnsupportedFeed(format!("Unable to parse indexer: {e}"))
    })
}

fn is_valid_download_url(url: &str) -> bool {
    !url.trim().is_empty()
        && (url.starts_with("magnet:") || url.starts_with("http:") || url.starts_with("https:"))
}

fn validate_releases(releases: &[ReleaseInfo]) -> Result<(), IndexerError> {
    if releases.is_empty() {
        return Err(IndexerError::UnsupportedFeed(
            "Empty feed, cannot check if feed is parsable.".into(),
        ));
    }

    if releases.iter().any(|r| r.title.trim().is_empty()) {
        return Err(IndexerError::UnsupportedFeed(
            "Feed contains releases without title.".into(),
        ));
    }

    if releases
        .iter()
        .any(|r| !is_valid_download_url(&r.download_url))
    {
        return Err(IndexerError::UnsupportedFeed(
            "Failed to find a valid download url in the feed.".into(),
        ));
    }

    let mut guids: Vec<&str> = releases.iter().map(|r| r.guid.as_str()).collect();
    let total = guids.len();
    guids.sort_unstable();
    guids.dedup();
    if guids.len() != total {
        return Err(IndexerError::UnsupportedFeed(
            "Feed contains releases with same guid, rejecting malformed rss feed.".into(),
        ));
    }

    Ok(())
}

fn validate_release_size(
    releases: &[ReleaseInfo],
    settings: &TorrentRssIndexerSettings,
) -> Result<(), IndexerError> {
    if !settings.allow_zero_size && releases.iter().any(|r| r.size == 0) {
        return Err(IndexerError::UnsupportedFeed(
            "Feed doesn't contain the release content size.".into(),
        ));
    }

    if releases
        .iter()
        .any(|r| r.size != 0 && r.size < VALID_SIZE_THRESHOLD)
    {
        return Err(IndexerError::UnsupportedFeed(
            "Size of one more releases lower than 2.0 MB, feed must contain release content size."
                .into(),
        ));
    }

    Ok(())
}

fn ezrss_parser_settings(
    response: &IndexerResponse,
    settings: &TorrentRssIndexerSettings,
) -> Result<Option<TorrentRssIndexerParserSettings>, IndexerError> {
    if !is_eztv_feed(response)? {
        return Ok(None);
    }

    tracing::trace!("Feed has Ezrss schema");

    let releases = parse_releases(&RssParser::ezrss(), response)?;

    match validate_releases(&releases).and_then(|_| validate_release_size(&releases, settings)) {
        Ok(()) => {
            tracing::debug!("Feed was parseable by Ezrss Parser");
            Ok(Some(TorrentRssIndexerParserSettings {
                use_eztv_format: true,
                ..Default::default()
            }))
        }
        Err(e) => {
            tracing::trace!("Feed wasn't parsable by Ezrss Parser: {}", e);
            Ok(None)
        }
    }
}

fn generic_parser_settings(
    response: &IndexerResponse,
    settings: &TorrentRssIndexerSettings,
) -> Result<TorrentRssIndexerParserSettings, IndexerError> {
    let mut parser = RssParser {
        use_enclosure_url: true,
        use_enclosure_length: true,
        parse_seeders_in_description: true,
        ..RssParser::torrent()
    };

    let document = RssParser::load_document(response)?;
    let Some(item) = document.rss_items().into_iter().next() else {
        return Err(IndexerError::UnsupportedFeed(
            "Empty feed, cannot check if feed is parsable.".into(),
        ));
    };

    let mut result = TorrentRssIndexerParserSettings {
        use_enclosure_url: true,
        use_enclosure_length: true,
        parse_seeders_in_description: true,
        ..Default::default()
    };

    if item.element("enclosure").is_none() {
        parser.use_enclosure_url = false;
        result.use_enclosure_url = false;
    }

    let releases = parse_releases(&parser, response)?;
    validate_releases(&releases)?;

    if !releases.iter().any(|r| r.seeders.is_some()) {
        tracing::trace!("Feed doesn't have Seeders in Description, disabling option.");
        parser.parse_seeders_in_description = false;
        result.parse_seeders_in_description = false;
    }

    if !releases.iter().any(|r| r.size < VALID_SIZE_THRESHOLD) {
        tracing::trace!("Feed has valid size in enclosure.");
        return Ok(result);
    }

    parser.use_enclosure_length = false;
    result.use_enclosure_length = false;

    for name in ["size", "Size"] {
        parser.size_element_name = Some(name.to_string());
        result.size_element_name = Some(name.to_string());

        let releases = parse_releases(&parser, response)?;
        validate_releases(&releases)?;

        if !releases.iter().any(|r| r.size < VALID_SIZE_THRESHOLD) {
            tracing::trace!("Feed has valid size in Size element.");
            return Ok(result);
        }
    }

    parser.size_element_name = None;
    result.size_element_name = None;
    parser.parse_size_in_description = true;
    result.parse_size_in_description = true;

    let releases = parse_releases(&parser, response)?;
    validate_releases(&releases)?;

    let valid = releases
        .iter()
        .filter(|r| r.size >= VALID_SIZE_THRESHOLD)
        .count();
    if valid > releases.len() / 2 {
        if releases.iter().any(|r| r.size < VALID_SIZE_THRESHOLD) {
            tracing::debug!("Feed contains very small releases.");
        }
        tracing::trace!("Feed has valid size in description.");
        return Ok(result);
    }

    parser.parse_size_in_description = false;
    result.parse_size_in_description = false;

    tracing::debug!("Feed doesn't have release size.");

    let releases = parse_releases(&parser, response)?;
    validate_releases(&releases)?;
    validate_release_size(&releases, settings)?;

    Ok(result)
}
